use super::failure;
use crate::repo::oid_to_arc_str;
use gitcomet_core::domain::{Branch, BranchPublication, CommitId};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::ByteSlice as _;
use gix::error::MetadataValue;
use gix::prelude::ReferenceExt as _;
use gix::refs::file::find::ReferenceDecode;
use gix::refs::file::packed::SharedBufferSnapshot;
use itertools::{EitherOrBoth, Itertools as _};
use rustc_hash::FxHashMap;
use std::cell::OnceCell;
use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// The packed-refs files that the listings of one view borrow from.
#[derive(Default)]
pub(super) struct PackedRefs(OnceCell<(SharedBufferSnapshot, Box<PackedRefs>)>);

impl PackedRefs {
    /// Keeps `snapshot` for as long as the view, or finds it from an earlier
    /// listing.
    fn keep(&self, snapshot: SharedBufferSnapshot) -> &SharedBufferSnapshot {
        let (kept, newer) = self
            .0
            .get_or_init(|| (Arc::clone(&snapshot), Box::default()));
        if Arc::ptr_eq(kept, &snapshot) {
            kept
        } else {
            newer.keep(snapshot)
        }
    }
}

pub(super) type Refs<'v, 'r> = Box<dyn Iterator<Item = gix::Result<gix::Reference<'r>>> + 'v>;

/// A loose ref, or why gix could not read it and the name that it has.
type Loose = std::result::Result<gix::refs::Reference, (Option<gix::refs::FullName>, gix::Error)>;

/// The refs below `prefix`, by name, and the packed-refs file they go with.
///
/// Like Git, this reads the loose refs before the packed-refs file, while gix
/// reads the file first. Git writes a ref to the file before it deletes the
/// loose one, so a ref that is gone from its folder is in the file, unless it
/// was deleted.
pub(super) fn list<'v, 'r: 'v>(
    repo: &'r gix::Repository,
    prefix: &[u8],
    kept: &'v PackedRefs,
    cancellation: &CancellationToken,
) -> Result<(Refs<'v, 'r>, Option<&'v SharedBufferSnapshot>)> {
    let loose = loose_refs(repo, prefix, cancellation)?;
    let snapshot = repo.refs.cached_packed_buffer().map_err(failure)?;
    let snapshot = snapshot.map(|snapshot| kept.keep(snapshot));

    let namespace = repo.refs.namespace.as_ref();
    let prefix = match namespace {
        Some(namespace) => namespace
            .clone()
            .into_namespaced_prefix(prefix.as_bstr().try_into().map_err(failure)?),
        None => prefix.into(),
    };
    let packed = snapshot
        .map(|snapshot| snapshot.iter_prefixed(prefix))
        .transpose()
        .map_err(failure)?;
    let packed = packed.into_iter().flatten().map(move |packed| {
        let mut reference = gix::refs::Reference::from(packed?);
        if let Some(namespace) = namespace {
            reference.strip_namespace(namespace);
        }
        gix::Result::Ok(reference)
    });
    let refs = loose
        .into_iter()
        .merge_join_by(packed, |loose, packed| {
            let loose = match loose {
                Ok(loose) => Some(&loose.name),
                Err((name, _)) => name.as_ref(),
            };
            match (loose, packed) {
                (Some(loose), Ok(packed)) => loose.cmp(&packed.name),
                (None, _) => Ordering::Less,
                (_, Err(_)) => Ordering::Greater,
            }
        })
        // A loose ref takes the place of the packed one, also a broken one.
        .map(move |refs| {
            let reference = match refs {
                EitherOrBoth::Left(loose) | EitherOrBoth::Both(loose, _) => {
                    loose.map_err(|(_, error)| error)?
                }
                EitherOrBoth::Right(packed) => packed?,
            };
            Ok(reference.attach(repo))
        });
    Ok((Box::new(refs), snapshot))
}

/// Reads the loose refs below `prefix` at once, without those that Git deletes
/// meanwhile.
fn loose_refs(
    repo: &gix::Repository,
    prefix: &[u8],
    cancellation: &CancellationToken,
) -> Result<Vec<Loose>> {
    let prefix = prefix.as_bstr().try_into().map_err(failure)?;
    let mut pauses = [1, 2, 4, 8].map(Duration::from_millis).into_iter();
    loop {
        let mut refs = Vec::new();
        let mut again = false;
        for reference in repo.refs.loose_iter_prefixed(prefix).map_err(failure)? {
            cancellation.check_cancelled()?;
            let change = reference.as_ref().err().and_then(|error| {
                error
                    .iter_errors()
                    .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
                    .find(|error| changed_since_listed(error))
            });
            match change.map(std::io::Error::kind) {
                Some(std::io::ErrorKind::NotFound) => continue,
                Some(_) => again = true,
                None => {}
            }
            refs.push(reference.map_err(|error| (unread_loose_ref(repo, &error), error)));
        }
        match pauses.next() {
            Some(pause) if again => std::thread::sleep(pause),
            _ => return Ok(refs),
        }
    }
}

/// The name of the loose ref that gix could not read or decode, from the file
/// that `error` is about. An error from listing a folder is about no ref.
fn unread_loose_ref(repo: &gix::Repository, error: &gix::Error) -> Option<gix::refs::FullName> {
    let refs = &repo.refs;
    let path = match error.downcast_any_ref::<ReferenceDecode>() {
        Some(undecoded) => undecoded.relative_path.as_path(),
        None => {
            let path = error
                .metadata()
                .find_map(|values| match values.get("path")? {
                    MetadataValue::Path(path) => Some(path.as_path()),
                    _ => None,
                })?;
            let in_folder = |folder| path.strip_prefix(folder).ok();
            in_folder(refs.git_dir()).or_else(|| in_folder(refs.common_dir()?))?
        }
    };
    let name = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path).ok()?);
    let mut name = gix::refs::FullName::try_from(name.as_ref()).ok()?;
    if let Some(namespace) = &refs.namespace {
        name.strip_namespace(namespace);
    }
    Some(name)
}

/// Whether a loose ref, or a folder of them, changed after its name was read:
/// Git deleted it, or a folder and a ref took each other's name. Windows denies
/// access to what is being deleted, until the last program that had it open
/// closes it.
fn changed_since_listed(error: &std::io::Error) -> bool {
    match error.kind() {
        std::io::ErrorKind::NotFound
        | std::io::ErrorKind::NotADirectory
        | std::io::ErrorKind::IsADirectory => true,
        std::io::ErrorKind::PermissionDenied => cfg!(windows),
        _ => false,
    }
}

pub(crate) fn reflog_lines_rev(
    platform: &mut gix::refs::file::log::iter::Platform<'_, '_>,
    context: &str,
    limit: Option<usize>,
) -> Result<Vec<gix::refs::log::Line>> {
    if limit == Some(0) {
        return Ok(Vec::new());
    }

    let Some(iter) = platform.rev().map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix reflog {context}: {e}")))
            .with_source(e)
            .with_context("read Git reflog", None)
    })?
    else {
        return Ok(Vec::new());
    };

    let mut lines = Vec::with_capacity(limit.unwrap_or(0).min(512));
    for line in iter {
        let line =
            line.map_err(|e| Error::new(ErrorKind::Backend(format!("gix reflog {context}: {e}"))))?;
        lines.push(line);
        if let Some(limit) = limit
            && lines.len() >= limit
        {
            break;
        }
    }
    Ok(lines)
}

/// Whether the packed-refs file behind `snapshot` records the peeled object
/// of every annotated tag among the refs below `prefix`: of every ref when
/// its header says `fully-peeled`, of tags when it says `peeled`. An entry
/// without a peeled object is then no annotated tag, which is how Git reads
/// the file.
pub(super) fn packed_refs_record_peeled(
    repo: &gix::Repository,
    snapshot: Option<&SharedBufferSnapshot>,
    prefix: &[u8],
) -> bool {
    let Some(snapshot) = snapshot else {
        return false;
    };
    let mut header = [0u8; 128];
    let read = File::open(repo.refs.packed_refs_path())
        .and_then(|mut file| file.read(&mut header))
        .unwrap_or(0);
    let Some(traits) = header[..read]
        .split(|byte| *byte == b'\n')
        .next()
        .and_then(|line| line.strip_prefix(b"# pack-refs with:"))
    else {
        return false;
    };
    let says = |name: &[u8]| traits.split(|byte| *byte == b' ').any(|word| word == name);
    if !(says(b"fully-peeled") || (says(b"peeled") && prefix.starts_with(b"refs/tags/"))) {
        return false;
    }
    // The header was read after the snapshot was taken. It is the snapshot's
    // own if the file has not changed since, by gix's test of that.
    repo.refs
        .cached_packed_buffer()
        .ok()
        .flatten()
        .is_some_and(|current| Arc::ptr_eq(&current, snapshot))
}

#[cfg(test)]
thread_local! {
    /// The packed-refs lookups [`packed_entry_is_no_tag`] made on this thread.
    pub(crate) static PACKED_TAG_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `packed` has `reference` with the object it names now and no
/// peeled object. A loose ref of another value has taken the entry's place.
pub(super) fn packed_entry_is_no_tag(
    packed: &gix::refs::packed::Buffer,
    reference: &gix::refs::Reference,
) -> bool {
    let gix::refs::Target::Object(id) = &reference.target else {
        return false;
    };
    #[cfg(test)]
    PACKED_TAG_LOOKUPS.set(PACKED_TAG_LOOKUPS.get() + 1);
    reference.peeled.is_none()
        && packed
            .try_find(reference.name.as_ref())
            .ok()
            .flatten()
            .is_some_and(|entry| entry.object.is_none() && entry.target() == *id)
}

pub(crate) fn try_collect_loose_local_branches_fast(
    repo: &gix::Repository,
) -> Result<Option<Vec<Branch>>> {
    if crate::refs::backend(repo)? == crate::refs::RefBackend::Reftable {
        return Ok(None);
    }

    let packed_refs = repo.common_dir().join("packed-refs");
    if packed_refs.exists() {
        return Ok(None);
    }

    let root = repo.common_dir().join("refs").join("heads");
    if !root.exists() {
        return Ok(Some(Vec::new()));
    }

    let mut branches = Vec::new();
    let mut scratch = Vec::new();
    let mut target_ids = FxHashMap::default();
    let mut last_target = None;
    match collect_loose_local_branches_fast(
        &root,
        &root,
        &mut scratch,
        &mut target_ids,
        &mut last_target,
        &mut branches,
    ) {
        // Git may have packed a ref before its folder was read.
        Ok(true) if !packed_refs.exists() => {}
        Ok(_) => return Ok(None),
        // The listing the caller falls back to copes with a change by Git.
        Err(error)
            if std::error::Error::source(&error)
                .and_then(|source| source.downcast_ref())
                .is_some_and(changed_since_listed) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    }
    branches.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    Ok(Some(branches))
}

fn collect_loose_local_branches_fast(
    root: &Path,
    dir: &Path,
    scratch: &mut Vec<u8>,
    target_ids: &mut FxHashMap<gix::ObjectId, CommitId>,
    last_target: &mut Option<(gix::ObjectId, CommitId)>,
    branches: &mut Vec<Branch>,
) -> Result<bool> {
    for entry in std::fs::read_dir(dir).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "read refs dir {}: {e}",
            dir.display()
        )))
        .with_source(e)
        .with_context("read refs directory", Some(dir))
    })? {
        let entry = entry.map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "read refs dir entry {}: {e}",
                dir.display()
            )))
            .with_source(e)
            .with_context("read refs directory entry", Some(dir))
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "read refs file type {}: {e}",
                path.display()
            )))
            .with_source(e)
            .with_context("read ref file type", Some(&path))
        })?;

        if file_type.is_dir() {
            if !collect_loose_local_branches_fast(
                root,
                &path,
                scratch,
                target_ids,
                last_target,
                branches,
            )? {
                return Ok(false);
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        scratch.clear();
        File::open(&path)
            .and_then(|mut file| file.read_to_end(scratch))
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "read branch ref {}: {e}",
                    path.display()
                )))
                .with_source(e)
                .with_context("read branch ref", Some(&path))
            })?;

        let Some(target_id) = parse_loose_ref_target_id(scratch) else {
            return Ok(false);
        };

        let relative = path.strip_prefix(root).unwrap_or(path.as_path());
        let name = path_to_git_ref_name(relative);
        let target = cached_commit_id(target_ids, last_target, target_id);
        branches.push(Branch {
            name,
            target,
            upstream: None,
            divergence: None,
            publication: BranchPublication::NotMeasured,
            committed_at: None,
        });
    }
    Ok(true)
}

pub(crate) fn parse_loose_ref_target_id(buf: &[u8]) -> Option<gix::ObjectId> {
    let trimmed = buf.strip_suffix(b"\n").unwrap_or(buf);
    let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    if trimmed.starts_with(b"ref: ") {
        return None;
    }
    gix::ObjectId::from_hex(trimmed).ok()
}

pub(crate) fn path_to_git_ref_name(path: &Path) -> String {
    let mut name = String::new();
    for component in path.components() {
        if !name.is_empty() {
            name.push('/');
        }
        name.push_str(component.as_os_str().to_string_lossy().as_ref());
    }
    name
}

pub(crate) fn cached_commit_id(
    cache: &mut FxHashMap<gix::ObjectId, CommitId>,
    last_target: &mut Option<(gix::ObjectId, CommitId)>,
    target_id: gix::ObjectId,
) -> CommitId {
    if let Some((cached_oid, commit_id)) = last_target.as_ref()
        && *cached_oid == target_id
    {
        return commit_id.clone();
    }

    if let Some(commit_id) = cache.get(&target_id) {
        let commit_id = commit_id.clone();
        *last_target = Some((target_id, commit_id.clone()));
        return commit_id;
    }

    let commit_id = CommitId(oid_to_arc_str(&target_id));
    cache.insert(target_id, commit_id.clone());
    *last_target = Some((target_id, commit_id.clone()));
    commit_id
}
