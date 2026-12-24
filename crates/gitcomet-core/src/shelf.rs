//! The shelf: chosen working-tree changes saved as patch files, apart from
//! Git's stash.
//!
//! Each entry is a folder under the repository's common Git directory, so all
//! linked worktrees share one shelf. Nothing here touches `refs/stash`.
//!
//! | File | Content |
//! | --- | --- |
//! | `meta.txt` | Five lines: id, creation time in seconds, branch, base commit, name. |
//! | `files.txt` | Per file, NUL-terminated: status letter, patch file, path, old path. |
//! | `file-<n>.patch` | One file's patch. |
//! | `changes.patch` | Every file's patch, concatenated. |

use crate::domain::CommitId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const META_FILE: &str = "meta.txt";
pub const FILES_FILE: &str = "files.txt";
pub const CHANGES_FILE: &str = "changes.patch";
const ID_PREFIX: &str = "shelf-";
/// Longest name a shelf entry takes, in bytes.
pub const MAX_NAME_BYTES: usize = 200;

/// The folder under the common Git directory that holds the shelf.
pub fn directory_name() -> String {
    format!("{}-shelf", crate::identity::current().directory_name())
}

/// An entry's folder name: `shelf-<seconds>-<nanoseconds>`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ShelfId(Arc<str>);

impl ShelfId {
    /// Accepts only `shelf-` followed by digits and dashes, so an id can never
    /// name a path outside the shelf.
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(ID_PREFIX)?;
        (!rest.is_empty()
            && text.len() <= 64
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-'))
        .then(|| Self(text.into()))
    }

    pub fn for_time(time: SystemTime) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self(format!("{ID_PREFIX}{}-{:09}", since.as_secs(), since.subsec_nanos()).into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ShelfId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How a shelved file differed from `HEAD`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ShelfFileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

impl ShelfFileStatus {
    pub fn letter(self) -> char {
        match self {
            Self::Modified => 'M',
            Self::Added => 'A',
            Self::Deleted => 'D',
            Self::Renamed => 'R',
            Self::Untracked => 'U',
        }
    }

    pub fn from_letter(letter: &str) -> Option<Self> {
        Some(match letter {
            "M" => Self::Modified,
            "A" => Self::Added,
            "D" => Self::Deleted,
            "R" => Self::Renamed,
            "U" => Self::Untracked,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Modified => "Modified",
            Self::Added => "Added",
            Self::Deleted => "Deleted",
            Self::Renamed => "Renamed",
            Self::Untracked => "Untracked",
        }
    }
}

/// A patch file's name inside an entry: `file-<n>.patch`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PatchName(Arc<str>);

impl PatchName {
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix("file-")?.strip_suffix(".patch")?;
        (!digits.is_empty() && digits.len() <= 9 && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| Self(text.into()))
    }

    pub fn numbered(n: usize) -> Self {
        Self(format!("file-{n}.patch").into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfFile {
    pub status: ShelfFileStatus,
    pub patch: PatchName,
    /// Repository-relative, with `/` separators.
    pub path: PathBuf,
    /// The path before a rename.
    pub old_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfEntry {
    pub id: ShelfId,
    /// Seconds since the Unix epoch.
    pub time: i64,
    /// The branch checked out when the entry was made; `None` when detached.
    pub branch: Option<String>,
    pub base: CommitId,
    pub name: String,
    pub files: Vec<ShelfFile>,
}

impl ShelfEntry {
    pub fn system_time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(u64::try_from(self.time).unwrap_or_default())
    }

    pub fn file(&self, path: &Path) -> Option<&ShelfFile> {
        self.files.iter().find(|file| file.path == path)
    }

    pub fn meta_text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}\n",
            self.id,
            self.time,
            self.branch.as_deref().unwrap_or(""),
            self.base.0,
            self.name
        )
    }

    pub fn files_text(&self) -> String {
        let mut out = String::new();
        for file in &self.files {
            out.push(file.status.letter());
            out.push('\0');
            out.push_str(file.patch.as_str());
            out.push('\0');
            out.push_str(&path_text(&file.path));
            out.push('\0');
            if let Some(old) = &file.old_path {
                out.push_str(&path_text(old));
            }
            out.push('\0');
        }
        out
    }

    /// Reads an entry from its two index files. `None` when either is
    /// malformed or names a path that could leave the working folder.
    pub fn parse(folder: &str, meta: &str, files: &str) -> Option<Self> {
        let id = ShelfId::parse(folder)?;
        let mut lines = meta.split('\n');
        if ShelfId::parse(lines.next()?)? != id {
            return None;
        }
        let time = lines.next()?.parse().ok()?;
        let branch = Some(lines.next()?.to_owned()).filter(|branch| !branch.is_empty());
        let base = lines.next()?;
        if !matches!(base.len(), 40 | 64) || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let name = lines.next()?.to_owned();

        let mut fields = files.split('\0');
        let mut parsed = Vec::new();
        while let Some(status) = fields.next() {
            if status.is_empty() && fields.clone().next().is_none() {
                break;
            }
            let status = ShelfFileStatus::from_letter(status)?;
            let patch = PatchName::parse(fields.next()?)?;
            let path = safe_relative_path(fields.next()?)?;
            let old_path = match fields.next()? {
                "" => None,
                old => Some(safe_relative_path(old)?),
            };
            if (status == ShelfFileStatus::Renamed) != old_path.is_some() {
                return None;
            }
            parsed.push(ShelfFile {
                status,
                patch,
                path,
                old_path,
            });
        }
        if parsed.is_empty() {
            return None;
        }
        Some(Self {
            id,
            time,
            branch,
            base: CommitId(base.into()),
            name,
            files: parsed,
        })
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A repository-relative path with no empty, `.` or `..` component and no
/// root or drive.
fn safe_relative_path(text: &str) -> Option<PathBuf> {
    if text.is_empty() || text.contains('\\') || text.contains(':') || text.starts_with('/') {
        return None;
    }
    text.split('/')
        .all(|part| !matches!(part, "" | "." | ".."))
        .then(|| PathBuf::from(text))
}

/// What to shelve, bound to the `HEAD` the dialog showed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfRequest {
    pub name: String,
    pub paths: Vec<PathBuf>,
    pub keep_local: bool,
    pub expected_head: CommitId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ShelfRequestError {
    #[error("Enter a name for the shelf entry.")]
    EmptyName,
    #[error("Use a name on one line of at most 200 bytes.")]
    BadName,
    #[error("Select at least one file to shelve.")]
    NoFiles,
}

impl ShelfRequest {
    pub fn validate(&self) -> Result<(), ShelfRequestError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(ShelfRequestError::EmptyName);
        }
        if name.len() > MAX_NAME_BYTES || name.contains(['\n', '\r', '\0']) {
            return Err(ShelfRequestError::BadName);
        }
        if self.paths.is_empty() {
            return Err(ShelfRequestError::NoFiles);
        }
        Ok(())
    }
}

/// What came back from a restore.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShelfRestoreOutcome {
    /// Files left with conflict markers.
    pub conflicted: Vec<PathBuf>,
    /// Whether the entry is still on the shelf.
    pub entry_kept: bool,
}

#[cfg(test)]
mod tests;
