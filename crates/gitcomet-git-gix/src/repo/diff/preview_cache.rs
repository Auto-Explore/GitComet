//! The previews saved on disk: written once, reused by content, and removed
//! when nothing has shown them for a while.

use super::worktree_git_cache_files_match;
use crate::repo::bare_lifecycle::{HeldFileLock, names};
use gitcomet_core::domain::SideLease;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::Result;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// How the names of saved previews start.
const SAVED_PREFIXES: [&str; 3] = ["preview-", "worktree-", "utf8-"];
/// How the names of `tempfile`'s files start. One that is old and not locked
/// was left behind by a process that was stopped.
const TEMPORARY_PREFIX: &str = ".tmp";

const LIMITS: Limits = Limits {
    age: Duration::from_secs(7 * 24 * 60 * 60),
    bytes: 256 * 1024 * 1024,
};
/// Bytes saved between two prunes in one process.
const PRUNE_AFTER_BYTES: u64 = 32 * 1024 * 1024;
/// What a file counts for at least, so that both limits also bound how many
/// small files there are.
const MIN_FILE_BYTES: u64 = 16 * 1024;

/// Milliseconds to wait for a prune to finish removing one file.
const PRUNE_WAITS: usize = 200;

/// What pruning leaves besides the previews that are shown.
#[derive(Clone, Copy)]
struct Limits {
    age: Duration,
    bytes: u64,
}

/// A preview on disk. Dropping the lease lets a prune remove it.
#[must_use = "a preview nobody holds may be pruned"]
pub(in crate::repo) struct SavedPreview {
    pub(in crate::repo) lease: SideLease,
    /// Whether this call wrote the file.
    pub(in crate::repo) created: bool,
}

pub(in crate::repo) fn preview_cache_dir() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(directory) = tests::DIRECTORY.with_borrow(Clone::clone) {
        return Ok(directory);
    }
    let directory = gitcomet_core::fs_utils::private_product_cache_dir("gitcomet-diff")?;
    static PRUNED: Once = Once::new();
    PRUNED.call_once(|| start_prune(&directory));
    Ok(directory)
}

/// Holds the saved preview at `path`, or `None` when there is none, also
/// because a prune just removed it. Check its content under the lease.
pub(in crate::repo) fn lease_saved_preview(path: &Path) -> Option<SideLease> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    lock_shown(&file);
    names(path, &file).then(|| SideLease::saved(path.to_owned(), file))
}

/// Keeps a prune from removing `file` until it is closed.
fn lock_shown(file: &File) {
    for _ in 0..PRUNE_WAITS {
        match file.try_lock_shared() {
            // A prune holds the file alone while it removes it.
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            // Where files cannot be locked, a prune removes none either.
            Ok(()) | Err(TryLockError::Error(_)) => return,
        }
    }
}

/// Move `tmp_file` to the content-addressed `cache_path`, keeping an existing
/// regular file only when its bytes are identical.
pub(in crate::repo) fn persist_worktree_git_cache_file(
    mut tmp_file: tempfile::NamedTempFile,
    cache_path: &Path,
) -> Result<SavedPreview> {
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).map_err(Error::from)?;
    }
    // Locked before it has its name, so that a prune never finds it unused.
    lock_shown(tmp_file.as_file());
    for attempt in 0..PRUNE_WAITS {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        match tmp_file.persist_noclobber(cache_path) {
            Ok(file) => {
                prune_after_saving(&file, cache_path);
                return Ok(SavedPreview {
                    lease: SideLease::saved(cache_path.to_owned(), file),
                    created: true,
                });
            }
            Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp_file = err.file;
            }
            Err(err) => return Err(Error::from(err.error)),
        }
        // A symlink is replaced even when the bytes it reaches match: its
        // target is outside our control and can change after the compare.
        match std::fs::symlink_metadata(cache_path) {
            Ok(metadata) if metadata.is_file() => {
                let Some(lease) = lease_saved_preview(cache_path) else {
                    continue;
                };
                if worktree_git_cache_files_match(&tmp_file, cache_path)? {
                    // The path is content-addressed. Keeping an identical winner is
                    // both cheaper and semantically important: replacing it changes
                    // filesystem metadata that open diff rows use as a freshness
                    // guard, despite the normalized bytes being unchanged.
                    return Ok(SavedPreview {
                        lease,
                        created: false,
                    });
                }
            }
            // Pruned just now, or still being pruned: until that is done,
            // Windows denies access to the file. The name may already be taken
            // again, by a preview that is in use, so it is not removed below.
            Err(_) => continue,
            Ok(_) => {}
        }

        // A corrupt file or the exceptionally unlikely hash collision must
        // not make the cache return bytes that do not match its identity.
        std::fs::remove_file(cache_path).map_err(Error::from)?;
    }
    Err(
        Error::new(ErrorKind::Backend("the file kept changing".into()))
            .with_context("save preview", Some(cache_path)),
    )
}

fn counted_bytes(len: u64) -> u64 {
    len.max(MIN_FILE_BYTES)
}

fn prune_after_saving(file: &File, cache_path: &Path) {
    static SAVED_BYTES: AtomicU64 = AtomicU64::new(0);
    let bytes = counted_bytes(file.metadata().map_or(0, |metadata| metadata.len()));
    let saved = SAVED_BYTES.fetch_add(bytes, Ordering::Relaxed) + bytes;
    if saved >= PRUNE_AFTER_BYTES
        && SAVED_BYTES.swap(0, Ordering::Relaxed) >= PRUNE_AFTER_BYTES
        && let Some(directory) = cache_path.parent()
    {
        start_prune(directory);
    }
}

/// Prunes off the thread that is opening a diff.
fn start_prune(directory: &Path) {
    let directory = directory.to_owned();
    let _ = std::thread::Builder::new()
        .name("preview-prune".into())
        .spawn(move || prune(&directory, LIMITS, SystemTime::now()));
}

/// Removes the previews in `directory` that nothing shows: those saved longer
/// ago than the age limit, then the oldest until the rest meets the size limit.
fn prune(directory: &Path, limits: Limits, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut kept = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let saved = SAVED_PREFIXES.iter().any(|prefix| name.starts_with(prefix));
        if !saved && !name.starts_with(TEMPORARY_PREFIX) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let path = entry.path();
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let old = now
            .duration_since(modified)
            .is_ok_and(|age| age > limits.age);
        if old && remove_unused(&path) {
            continue;
        }
        if saved {
            kept.push((modified, counted_bytes(metadata.len()), path));
        }
    }
    let mut total = kept.iter().map(|(_, bytes, _)| bytes).sum::<u64>();
    kept.sort_unstable();
    for (_, bytes, path) in kept {
        if total <= limits.bytes {
            break;
        }
        if remove_unused(&path) {
            total -= bytes;
        }
    }
}

/// Removes the preview at `path` under its own exclusive lock, which a diff
/// that shows it prevents, in this process or another one. Whoever opened it
/// just before finds that it no longer has its name.
fn remove_unused(path: &Path) -> bool {
    // Some network file systems lock a file alone only for a writer.
    let Ok(file) = OpenOptions::new().read(true).write(true).open(path) else {
        return false;
    };
    if file.try_lock().is_err() {
        return false;
    }
    let held = HeldFileLock(file);
    names(path, &held.0) && std::fs::remove_file(path).is_ok()
}

#[cfg(test)]
mod tests;
