//! Finds Git repositories that live inside another repository's working
//! folder without being registered as its submodules.
//!
//! The scan only reads the file system: it never runs Git and never changes
//! anything on disk.

use crate::services::CancellationToken;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Folder names that never hold a nested repository worth offering: build
/// output, package caches and virtual environments. Hidden folders are skipped
/// as well.
const SKIPPED_DIR_NAMES: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "Pods",
    "venv",
    "__pycache__",
    "coverage",
    "DerivedData",
    "tmp",
];

/// How far a scan may go before it stops.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NestedScanLimits {
    /// The deepest folder level visited, where 1 is a direct child of the root.
    pub max_depth: usize,
    /// The most folders looked at before the scan stops and reports
    /// truncation. Skipped folders do not count.
    pub max_dirs: usize,
}

impl Default for NestedScanLimits {
    fn default() -> Self {
        Self {
            max_depth: 4,
            max_dirs: 4000,
        }
    }
}

/// One repository found inside the scanned folder.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct NestedRepo {
    /// The repository's working folder, canonicalized.
    pub root: PathBuf,
    /// Its path relative to the scanned folder, written with `/`.
    pub relative_path: String,
}

/// The repositories a scan found.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NestedScan {
    /// Sorted by relative path.
    pub repos: Vec<NestedRepo>,
    /// The folder limit stopped the scan before it had looked everywhere.
    pub truncated: bool,
}

impl NestedScan {
    /// Drops every repository whose root is one of `excluded`, compared after
    /// canonicalization.
    pub fn without(mut self, excluded: impl IntoIterator<Item = PathBuf>) -> Self {
        let excluded: Vec<PathBuf> = excluded
            .into_iter()
            .map(crate::path_utils::canonicalize_or_original)
            .collect();
        self.repos
            .retain(|repo| !excluded.iter().any(|path| same_path(path, &repo.root)));
        self
    }
}

/// Whether two canonical paths name the same folder, ignoring case on
/// platforms whose disks usually ignore it.
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let mut a = a.components();
        let mut b = b.components();
        loop {
            match (a.next(), b.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) if x.as_os_str().eq_ignore_ascii_case(y.as_os_str()) => {}
                _ => return false,
            }
        }
    } else {
        a == b
    }
}

/// Walks `root` breadth-first and returns the repositories inside it.
pub fn scan_nested_repos(
    root: &Path,
    limits: NestedScanLimits,
    cancellation: &CancellationToken,
) -> NestedScan {
    let root = crate::path_utils::canonicalize_or_original(root.to_path_buf());
    let mut found: BTreeMap<String, NestedRepo> = BTreeMap::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((root.clone(), 0));
    let mut visited = 0usize;
    let mut truncated = false;

    'scan: while let Some((dir, depth)) = queue.pop_front() {
        if cancellation.is_cancelled() {
            truncated = true;
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancellation.is_cancelled() {
                truncated = true;
                break 'scan;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            // `DirEntry::file_type` does not follow symbolic links, so a link
            // to a folder is neither reported nor descended into.
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&name) {
                continue;
            }
            // One folder can hold any number of others, so each counts.
            if visited >= limits.max_dirs {
                truncated = true;
                break 'scan;
            }
            visited += 1;
            let path = entry.path();
            let child_depth = depth + 1;
            if is_repository_root(&path) {
                let canonical = crate::path_utils::canonicalize_or_original(path.clone());
                let Some(relative_path) = relative_path(&root, &canonical) else {
                    continue;
                };
                let key = if cfg!(any(windows, target_os = "macos")) {
                    relative_path.to_lowercase()
                } else {
                    relative_path.clone()
                };
                found.entry(key).or_insert(NestedRepo {
                    root: canonical,
                    relative_path,
                });
                continue;
            }
            if child_depth < limits.max_depth {
                queue.push_back((path, child_depth));
            }
        }
    }

    let mut repos: Vec<NestedRepo> = found.into_values().collect();
    repos.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    NestedScan { repos, truncated }
}

fn is_repository_root(path: &Path) -> bool {
    repository_storage(path)
        .is_some_and(|dir| dir.join("objects").is_dir() && dir.join("refs").is_dir())
}

fn repository_storage(path: &Path) -> Option<PathBuf> {
    let dot_git = path.join(".git");
    let entry = dot_git.symlink_metadata().ok()?;
    let git_dir = if entry.is_dir() {
        dot_git
    } else if entry.is_file() {
        let target = gix_discover::path::from_gitdir_file(&dot_git).ok()?;
        target.symlink_metadata().ok()?.is_dir().then_some(target)?
    } else {
        return None;
    };
    if !has_valid_head(&git_dir) {
        return None;
    }
    match read_worktree_path(&git_dir.join("commondir")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(git_dir),
        Ok(common_dir) => {
            if entry.is_dir() {
                read_worktree_path(&git_dir.join("gitdir")).ok()?;
            }
            Some(common_dir)
        }
        Err(_) => None,
    }
}

fn read_worktree_path(path: &Path) -> io::Result<PathBuf> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    gix_discover::path::from_plain_file_relative_to_file(path).ok_or(io::ErrorKind::NotFound)?
}

fn has_valid_head(git_dir: &Path) -> bool {
    const HEAD_PREFIX_BYTES: u64 = 256;
    let Ok(file) = crate::filesystem::open_regular_file(&git_dir.join("HEAD")) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(HEAD_PREFIX_BYTES).read_to_end(&mut head).is_err() {
        return false;
    }
    let head = head.trim_ascii_end();
    if let Some(target) = head.strip_prefix(b"ref:") {
        return target.trim_ascii_start().starts_with(b"refs/");
    }
    matches!(head.len(), 40 | 64) && head.iter().all(u8::is_ascii_hexdigit)
}

fn relative_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests;
