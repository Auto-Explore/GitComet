//! Blame metadata can repeat on non-adjacent lines. Only the text and
//! dictionary index are per-line. Nothing in the backend uses these types.
use super::invalid;
use crate::services::BlameLine;
use std::{
    collections::{HashMap, hash_map::Entry},
    io,
};

// Bound expansion of short and empty lines when restoring owned annotations.
const MAX_LINES: usize = 1_000_000;

#[derive(Clone, Copy, Hash, Eq, PartialEq, bitcode::Encode, bitcode::Decode)]
struct Metadata<'a> {
    commit_id: &'a str,
    author: &'a str,
    author_time_unix: Option<i64>,
    summary: &'a str,
    body: Option<&'a str>,
    prior_exists: bool,
    source_path: Option<&'a str>,
    prior_commit: Option<&'a str>,
}

#[derive(bitcode::Encode, bitcode::Decode)]
struct Table<'a> {
    metadata: Vec<Metadata<'a>>,
    indices: Vec<u32>,
    text: Vec<&'a str>,
}

impl Metadata<'_> {
    fn encoded_strings(self) -> usize {
        self.commit_id.len()
            + self.author.len()
            + self.summary.len()
            + self.body.map_or(0, str::len)
            + self.prior_commit.map_or(0, str::len)
    }
}

impl<'a> Table<'a> {
    fn build(lines: &'a [BlameLine], limit: usize) -> io::Result<Self> {
        if lines.len() > MAX_LINES {
            return Err(invalid());
        }
        let mut table = Self {
            metadata: Vec::new(),
            indices: Vec::with_capacity(lines.len()),
            text: Vec::with_capacity(lines.len()),
        };
        let mut remaining = limit;
        let mut lookup = HashMap::new();
        let mut previous = None;
        for annotation in lines {
            // Intentionally exhaustive. New fields require an explicit wire decision.
            let BlameLine {
                commit_id,
                author,
                author_time_unix,
                summary,
                body,
                line,
                prior_exists,
                source_path,
                prior_commit,
            } = annotation;
            let key = Metadata {
                commit_id,
                author,
                author_time_unix: *author_time_unix,
                summary,
                body: body.as_deref(),
                prior_exists: *prior_exists,
                source_path: source_path
                    .as_deref()
                    .map(|p| p.to_str().ok_or_else(invalid))
                    .transpose()?,
                prior_commit: prior_commit.as_deref(),
            };
            // Strings shared via Arc count once. Text and PathBuf are owned per line.
            remaining = remaining
                .checked_sub(line.len())
                .and_then(|r| r.checked_sub(key.source_path.map_or(0, str::len)))
                .ok_or_else(invalid)?;
            let id = match previous {
                Some((last, id)) if last == key => id,
                _ => match lookup.entry(key) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        remaining = remaining
                            .checked_sub(key.encoded_strings())
                            .ok_or_else(invalid)?;
                        let id = table.metadata.len() as u32;
                        table.metadata.push(key);
                        entry.insert(id);
                        id
                    }
                },
            };
            previous = Some((key, id));
            table.indices.push(id);
            table.text.push(line);
        }
        Ok(table)
    }

    fn restore(self, limit: usize) -> io::Result<Vec<BlameLine>> {
        let Self {
            metadata,
            indices,
            text,
        } = self;
        if indices.len() != text.len() || text.len() > MAX_LINES || metadata.len() > text.len() {
            return Err(invalid());
        }
        // Unlike the Arc fields, a historical PathBuf is copied per line.
        let mut remaining = limit;
        for item in &metadata {
            remaining = remaining
                .checked_sub(item.encoded_strings())
                .ok_or_else(invalid)?;
        }
        for (&idx, line) in indices.iter().zip(&text) {
            let item = metadata.get(idx as usize).ok_or_else(invalid)?;
            remaining = remaining
                .checked_sub(line.len())
                .and_then(|r| r.checked_sub(item.source_path.map_or(0, str::len)))
                .ok_or_else(invalid)?;
        }
        let templates: Vec<_> = metadata
            .into_iter()
            .map(|m| BlameLine {
                commit_id: m.commit_id.into(),
                author: m.author.into(),
                author_time_unix: m.author_time_unix,
                summary: m.summary.into(),
                body: m.body.map(Into::into),
                line: String::new(),
                prior_exists: m.prior_exists,
                source_path: m.source_path.map(Into::into),
                prior_commit: m.prior_commit.map(Into::into),
            })
            .collect();
        Ok(indices
            .into_iter()
            .zip(text)
            .map(|(i, line)| BlameLine {
                line: line.into(),
                ..templates[i as usize].clone()
            })
            .collect())
    }
}

pub(super) fn encode(lines: &[BlameLine], limit: usize) -> io::Result<Vec<u8>> {
    Ok(bitcode::encode(&Table::build(lines, limit)?))
}

pub(super) fn decode(bytes: &[u8], limit: usize) -> io::Result<Vec<BlameLine>> {
    let table: Table<'_> = bitcode::decode(bytes).map_err(|_| invalid())?;
    table.restore(limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_dictionary_references_are_rejected() {
        for indices in [vec![], vec![u32::MAX], vec![0, 0]] {
            let bytes = bitcode::encode(&Table {
                metadata: vec![],
                indices,
                text: vec!["x"],
            });
            assert!(decode(&bytes, 1024).is_err());
        }
    }
}
