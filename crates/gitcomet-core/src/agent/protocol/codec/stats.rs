//! Decode the existing Serde maps without silently overwriting two Linux
//! filenames that compare equal as Windows paths.
use super::Reply;
use crate::domain::{LineStats, UncommittedLineStats};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Deserializer, de};
use std::{fmt, io, path::PathBuf};

#[derive(Deserialize)]
struct Stats {
    staged: Counts,
    unstaged: Counts,
}

#[derive(Default)]
struct Counts {
    files: FxHashMap<PathBuf, LineStats>,
    duplicate: bool,
}

impl<'de> Deserialize<'de> for Counts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = Counts;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("line counts keyed by Git path")
            }

            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Counts, A::Error> {
                let mut counts = Counts::default();
                counts.files.reserve(map.size_hint().unwrap_or(0).min(4096));
                while let Some((path, value)) = map.next_entry()? {
                    counts.duplicate |= counts.files.insert(path, value).is_some();
                }
                Ok(counts)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

pub(super) fn decode_reply(bytes: &[u8]) -> io::Result<Reply> {
    let Stats { staged, unstaged } = super::decode(bytes)?;
    // The same file may legitimately have both staged and unstaged edits.
    // A collision is local to this request. Keep the stream usable.
    if staged.duplicate
        || unstaged.duplicate
        || staged.files.keys().any(|key| {
            unstaged
                .files
                .get_key_value(key)
                .is_some_and(|(other, _)| key.as_os_str() != other.as_os_str())
        })
    {
        return Ok(Reply::Unavailable);
    }
    Ok(Reply::Stats(UncommittedLineStats {
        staged: staged.files,
        unstaged: unstaged.files,
    }))
}
