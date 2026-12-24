//! Git's commit-graph with its changed-path filters, which gix does not read.
//!
//! A filter tells of a commit and a path either that the commit left the path
//! as its first parent has it, or that it may not have. Whatever cannot be used
//! (a layer without filters, another version, damage) reads as "may have", which
//! costs a look at the trees and never hides a change.

use gix::commitgraph::{File, file::Commit, file::Position};
use smallvec::SmallVec;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

/// `BIDX` holds where each commit's filter ends, `BDAT` the filters.
const INDEX_CHUNK: [u8; 4] = *b"BIDX";
const DATA_CHUNK: [u8; 4] = *b"BDAT";
/// Version, hashes per path and bits per path, a word each.
const DATA_HEADER: usize = 12;
/// The seeds of the two hashes that all of a path's hashes derive from.
const SEEDS: [u32; 2] = [0x293a_e76f, 0x7e64_6e2c];

/// The layers of a commit-graph, oldest first. A commit's place is its position
/// counted over all of them, which is how a commit names its parents.
#[derive(Default)]
pub(in crate::repo) struct CommitGraph {
    layers: Vec<Layer>,
}

struct Layer {
    /// Commits in the layers below.
    base: u32,
    file: File,
    filters: Option<Filters>,
}

struct Filters {
    version: u32,
    hashes: u32,
    /// Big-endian ends of the filters, a word per commit.
    ends: Vec<u8>,
    data: Vec<u8>,
}

/// A path as filters hash it, with each directory above it: a commit that
/// changed the path changed those too.
pub(super) struct PathKey {
    hashes: Vec<[u32; 2]>,
    /// Version 1 hashes a C `char`, which is signed on some platforms and not
    /// on others, so a path outside ASCII may be in a filter under either.
    signed_hashes: Option<Vec<[u32; 2]>>,
}

impl PathKey {
    pub(super) fn new(path: &[u8]) -> Self {
        let hashes = |signed| {
            let slashes = path.iter().enumerate().filter(|(_, byte)| **byte == b'/');
            std::iter::once(path)
                .chain(slashes.map(|(at, _)| &path[..at]))
                .map(|path| SEEDS.map(|seed| murmur3(seed, path, signed)))
                .collect()
        };
        Self {
            hashes: hashes(false),
            signed_hashes: (!path.is_ascii()).then(|| hashes(true)),
        }
    }
}

/// The versions of filters that `commitGraph.changedPathsVersion` lets Git read,
/// of which -1 is any.
pub(in crate::repo) fn filter_versions(repo: &gix::Repository) -> &'static [u32] {
    let config = repo.config_snapshot();
    match config.integer("commitGraph.changedPathsVersion") {
        Some(-1) => &[1, 2],
        Some(1) => &[1],
        Some(2) => &[2],
        Some(_) => &[],
        None if config.boolean("commitGraph.readChangedPaths") == Some(false) => &[],
        None => &[1, 2],
    }
}

impl CommitGraph {
    /// The commit-graph of `repo`, or an empty one if there is none to read.
    pub(in crate::repo) fn of(repo: &gix::Repository) -> Self {
        let objects = repo.objects.store_ref().path();
        match repo.config_snapshot().boolean("core.commitGraph") {
            Some(false) => Self::default(),
            _ => Self::open(objects, repo.object_hash(), filter_versions(repo)),
        }
    }

    fn open(objects: &Path, hash: gix::hash::Kind, versions: &[u32]) -> Self {
        // A write that merges layers replaces the chain, then deletes the old
        // layers, so one that is gone by now is named by the chain no longer.
        Self::read(objects, hash, versions)
            .or_else(|| Self::read(objects, hash, versions))
            .unwrap_or_default()
    }

    fn read(objects: &Path, hash: gix::hash::Kind, versions: &[u32]) -> Option<Self> {
        let info = objects.join("info");
        let single = info.join("commit-graph");
        let paths: Vec<PathBuf> = if single.is_file() {
            vec![single]
        } else {
            let chain = info.join("commit-graphs");
            std::fs::read_to_string(chain.join("commit-graph-chain"))
                .ok()?
                .lines()
                .map(|id| chain.join(format!("graph-{id}.graph")))
                .collect()
        };
        let mut graph = Self::default();
        for path in paths {
            let file = File::at(&path).ok()?;
            if file.object_hash() != hash
                || usize::from(file.base_graph_count()) != graph.layers.len()
            {
                return None;
            }
            graph.layers.push(Layer {
                base: graph.len(),
                filters: Filters::read(&path, &file, versions),
                file,
            });
        }
        Some(graph)
    }

    /// Whether it has commits without a filter to read.
    pub(in crate::repo) fn lacks_filters(&self) -> bool {
        self.layers.iter().any(|layer| layer.filters.is_none())
    }

    pub(super) fn len(&self) -> u32 {
        self.layers.last().map_or(0, |layer| {
            layer.base.saturating_add(layer.file.num_commits())
        })
    }

    pub(super) fn place(&self, commit: &gix::oid) -> Option<u32> {
        self.layers
            .iter()
            .rev()
            .find_map(|layer| Some(layer.base + layer.file.lookup(commit)?.0))
    }

    fn at(&self, place: u32) -> (&Layer, Position) {
        let above = self.layers.partition_point(|layer| layer.base <= place);
        let layer = &self.layers[above - 1];
        (layer, Position(place - layer.base))
    }

    pub(super) fn commit(&self, place: u32) -> Commit<'_> {
        let (layer, position) = self.at(place);
        layer.file.commit_at(position)
    }

    /// The places of a commit's parents, or `None` if the graph is damaged.
    pub(super) fn parents(&self, place: u32) -> Option<SmallVec<[u32; 2]>> {
        let known = self.len();
        self.commit(place)
            .iter_parents()
            .map(|parent| Some(parent.ok()?.0).filter(|&parent| parent < known))
            .collect()
    }

    /// `false` only if the commit left the path as its first parent has it.
    pub(super) fn may_change(&self, place: u32, path: &PathKey) -> bool {
        let (layer, position) = self.at(place);
        let filters = layer.filters.as_ref();
        filters.is_none_or(|filters| filters.may_change(position.0 as usize, path))
    }
}

impl Filters {
    fn read(path: &Path, graph: &File, versions: &[u32]) -> Option<Self> {
        let mut file = std::fs::File::open(path).ok()?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header).ok()?;
        // An ID and an offset per chunk, then the end of the last one.
        let mut table = vec![[0u8; 12]; usize::from(header[6]) + 1];
        file.read_exact(table.as_flattened_mut()).ok()?;
        let offset = |entry: &[u8; 12]| {
            let bytes = entry.last_chunk::<8>().expect("twelve bytes hold eight");
            u64::from_be_bytes(*bytes)
        };
        let mut chunk = |id: [u8; 4]| {
            let at = table.iter().position(|entry| entry.starts_with(&id))?;
            let start = offset(&table[at]);
            let len = offset(table.get(at + 1)?).checked_sub(start)?;
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut bytes = Vec::new();
            (&mut file).take(len).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 == len).then_some(bytes)
        };
        let ends = chunk(INDEX_CHUNK)?;
        let mut data = chunk(DATA_CHUNK)?;
        // `graph` was mapped from this path before; a write may have replaced it.
        let mut checksum = vec![0u8; graph.checksum().as_bytes().len()];
        file.seek(SeekFrom::End(-(checksum.len() as i64))).ok()?;
        file.read_exact(&mut checksum).ok()?;
        if checksum != graph.checksum().as_bytes() || ends.len() != graph.num_commits() as usize * 4
        {
            return None;
        }
        let (words, _) = data.get(..DATA_HEADER)?.as_chunks::<4>();
        let (version, hashes) = (u32::from_be_bytes(words[0]), u32::from_be_bytes(words[1]));
        if !versions.contains(&version) || !(1..=32).contains(&hashes) {
            return None;
        }
        data.drain(..DATA_HEADER);
        Some(Self {
            version,
            hashes,
            ends,
            data,
        })
    }

    fn end(&self, commit: usize) -> usize {
        u32::from_be_bytes(self.ends.as_chunks::<4>().0[commit]) as usize
    }

    fn may_change(&self, commit: usize, path: &PathKey) -> bool {
        let start = commit.checked_sub(1).map_or(0, |before| self.end(before));
        // Git leaves the filter empty where it computed none.
        let filter = match self.data.get(start..self.end(commit)) {
            Some(filter) if !filter.is_empty() => filter,
            _ => return true,
        };
        let bits = filter.len() as u64 * 8;
        let holds = |hashes: &[[u32; 2]]| {
            hashes.iter().all(|[first, step]| {
                (0..self.hashes).all(|nth| {
                    let hash = first.wrapping_add(nth.wrapping_mul(*step));
                    let bit = u64::from(hash) % bits;
                    filter[(bit / 8) as usize] & (1 << (bit % 8)) != 0
                })
            })
        };
        holds(&path.hashes) || self.version == 1 && path.signed_hashes.as_deref().is_some_and(holds)
    }
}

/// 32-bit murmur3, over bytes widened as signed or unsigned.
fn murmur3(seed: u32, data: &[u8], signed: bool) -> u32 {
    let widen = |byte: u8| match signed {
        true => i32::from(byte as i8) as u32,
        false => u32::from(byte),
    };
    let mix = |word: u32| {
        word.wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593)
    };
    let mut hash = seed;
    let (words, tail) = data.as_chunks::<4>();
    for [a, b, c, d] in words {
        let word = widen(*a) | (widen(*b) << 8) | (widen(*c) << 16) | (widen(*d) << 24);
        hash = (hash ^ mix(word))
            .rotate_left(13)
            .wrapping_mul(5)
            .wrapping_add(0xe654_6b64);
    }
    if !tail.is_empty() {
        let bytes = tail.iter().enumerate();
        hash ^= mix(bytes.fold(0, |word, (at, byte)| word ^ (widen(*byte) << (8 * at))));
    }
    hash ^= data.len() as u32;
    hash = (hash ^ (hash >> 16)).wrapping_mul(0x85eb_ca6b);
    hash = (hash ^ (hash >> 13)).wrapping_mul(0xc2b2_ae35);
    hash ^ (hash >> 16)
}

#[cfg(test)]
mod tests {
    use super::{Filters, PathKey, murmur3};

    /// The values Git's own `t0095-bloom.sh` expects.
    #[test]
    fn murmur3_gives_the_hashes_git_tests_for() {
        assert_eq!(murmur3(0, b"", false), 0);
        assert_eq!(murmur3(0, b"Hello world!", false), 0x627b_0c2c);
        assert_eq!(
            murmur3(0, b"The quick brown fox jumps over the lazy dog", false),
            0x2e4f_f723
        );
        let high = [0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];
        assert_eq!(murmur3(0, &high, false), 0xa183_ccfd);
        assert_ne!(murmur3(0, &high, true), 0xa183_ccfd);
    }

    /// Git writes version 1 with signed bytes on x86 and with unsigned ones on
    /// 64-bit ARM Linux; version 2 is unsigned everywhere.
    #[test]
    fn a_version_1_filter_is_read_whichever_way_its_platform_widened_bytes() {
        const HASHES: u32 = 7;
        let filters = |version, signed| {
            let mut data = vec![0u8; 16];
            for path in ["döcs/file", "döcs"] {
                let [first, step] = super::SEEDS.map(|seed| murmur3(seed, path.as_bytes(), signed));
                for nth in 0..HASHES {
                    let bit = first.wrapping_add(nth.wrapping_mul(step)) % 128;
                    data[bit as usize / 8] |= 1 << (bit % 8);
                }
            }
            Filters {
                version,
                hashes: HASHES,
                ends: 16u32.to_be_bytes().to_vec(),
                data,
            }
        };
        let path = PathKey::new("döcs/file".as_bytes());
        assert!(filters(1, true).may_change(0, &path));
        assert!(filters(1, false).may_change(0, &path));
        assert!(filters(2, false).may_change(0, &path));
        for (version, signed) in [(1, true), (1, false), (2, false)] {
            let other = PathKey::new("döcs/other".as_bytes());
            assert!(!filters(version, signed).may_change(0, &other));
        }
    }
}
