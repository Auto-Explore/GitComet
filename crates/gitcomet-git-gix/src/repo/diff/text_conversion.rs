//! A filtered path's text view: its diff driver's `textconv`, shown only
//! where it changes the bytes the file view would otherwise show.

use super::{
    cached_preview_blob_matches, copy_and_hash, copy_git_stdout_to_temp_file,
    worktree_git_cache_files_match,
};
use crate::repo::{GixRepo, TEMP_FILE_MEMO_LIMIT};
use crate::util::run_git_parsed_stdout_cancellable;
use gitcomet_core::domain::{FileDiffTextSource, SideLease, WeakSideLease};
use gitcomet_core::error::Error;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::text_format::TextConversion;
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Git ignores an alias named like one of its commands, so this never is.
const TEXTCONV_ALIAS: &str = "textconv-worktree-file";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::repo) enum SideLeaseKey {
    Blob {
        id: gix::ObjectId,
        path: PathBuf,
        fingerprint: u64,
    },
    Worktree {
        path: PathBuf,
        fingerprint: u64,
        content: u64,
    },
}

/// Conversions a diff still shows. Entries are weak, so an external
/// program's output is reused only while a diff holds it.
pub(in crate::repo) type SideLeases = std::sync::Mutex<FxHashMap<SideLeaseKey, WeakSideLease>>;

/// Insert into a map of weak entries, dropping the dead ones at the cap.
pub(in crate::repo) fn keep_while_shown<K: Hash + Eq, V>(
    shown: &mut FxHashMap<K, V>,
    key: K,
    value: V,
    alive: impl Fn(&V) -> bool,
) {
    if shown.len() >= TEMP_FILE_MEMO_LIMIT {
        shown.retain(|_, entry| alive(entry));
    }
    if shown.len() >= TEMP_FILE_MEMO_LIMIT {
        shown.clear();
    }
    shown.insert(key, value);
}

impl GixRepo {
    fn live_side_lease(&self, key: &SideLeaseKey) -> Option<SideLease> {
        self.side_leases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)?
            .upgrade()
    }

    fn keep_side_lease(&self, key: SideLeaseKey, lease: &SideLease) {
        keep_while_shown(
            &mut self
                .side_leases
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
            key,
            lease.downgrade(),
            |lease| lease.upgrade().is_some(),
        );
    }

    /// `blob_id` as `git diff` reads it: smudged, then through textconv. The
    /// lease has a file only when that differs from the stored bytes.
    pub(super) fn converted_blob_lease(
        &self,
        blob_id: gix::ObjectId,
        path: &Path,
        conversion: &TextConversion,
        cancellation: &CancellationToken,
    ) -> Result<SideLease> {
        let key = SideLeaseKey::Blob {
            id: blob_id,
            path: path.to_path_buf(),
            fingerprint: conversion.fingerprint,
        };
        if let Some(lease) = self.live_side_lease(&key) {
            return Ok(lease);
        }
        let mut path_arg = std::ffi::OsString::from("--path=");
        path_arg.push(path);
        let mut command = self.git_workdir_cmd();
        command
            .arg("-c")
            // Git's own cache writes `refs/notes/textconv`.
            .arg(format!("diff.{}.cachetextconv=false", conversion.driver))
            .args(["--no-replace-objects", "cat-file", "--textconv"])
            .arg(path_arg)
            .arg(blob_id.to_string());
        let file = copy_git_stdout_to_temp_file(command, "git cat-file --textconv", cancellation)?;
        let unchanged = cached_preview_blob_matches(
            &self.large_file_read_repo(),
            file.path(),
            blob_id,
            cancellation,
        );
        cancellation.check_cancelled()?;
        let lease = if unchanged {
            SideLease::unchanged()
        } else {
            SideLease::file(file)
        };
        self.keep_side_lease(key, &lease);
        Ok(lease)
    }

    /// The worktree file through textconv, as `git diff` reads it. `None`
    /// when that equals `shown_otherwise`, the bytes the view shows without it.
    pub(super) fn converted_worktree_source(
        &self,
        path: &Path,
        conversion: &TextConversion,
        shown_otherwise: Option<&Path>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        cancellation.check_cancelled()?;
        let mut command = self.git_workdir_cmd();
        command
            .arg("-c")
            // A `!` alias runs through Git's shell with the path as `"$@"`,
            // exactly as Git runs a textconv command.
            .arg(format!("alias.{TEXTCONV_ALIAS}=!{}", conversion.command))
            .arg(TEXTCONV_ALIAS)
            .arg(path);
        let mut file =
            tempfile::NamedTempFile::new_in(std::env::temp_dir()).map_err(Error::from)?;
        let mut content = FxHasher::default();
        let copying = cancellation.clone();
        let (mut file, content) = run_git_parsed_stdout_cancellable(
            command,
            "git textconv",
            false,
            cancellation,
            move |mut stdout| {
                copy_and_hash(&mut stdout, &mut file, &mut content, &copying)?;
                Ok((file, content.finish()))
            },
        )?;
        cancellation.check_cancelled()?;
        file.flush().map_err(Error::from)?;
        if let Some(shown_otherwise) = shown_otherwise
            && worktree_git_cache_files_match(&file, shown_otherwise)?
        {
            return Ok(None);
        }

        let key = SideLeaseKey::Worktree {
            path: path.to_path_buf(),
            fingerprint: conversion.fingerprint,
            content,
        };
        let lease = match self.live_side_lease(&key) {
            // A hash can collide; the bytes decide.
            Some(lease)
                if lease.path().is_some_and(|live| {
                    worktree_git_cache_files_match(&file, live).unwrap_or(false)
                }) =>
            {
                lease
            }
            _ => {
                let lease = SideLease::file(file);
                self.keep_side_lease(key, &lease);
                lease
            }
        };
        let mut identity = FxHasher::default();
        self.spec.workdir.hash(&mut identity);
        path.hash(&mut identity);
        conversion.fingerprint.hash(&mut identity);
        content.hash(&mut identity);
        let identity = format!("textconv-worktree:{:016x}", identity.finish());
        Ok(lease.path().map(Path::to_owned).map(|converted| {
            FileDiffTextSource::with_identity(converted, identity).with_lease(lease)
        }))
    }
}

/// The identity of a stored side read through `conversion`.
pub(super) fn converted_blob_identity(
    blob_id: gix::ObjectId,
    conversion: &TextConversion,
) -> String {
    format!("textconv:{blob_id}:{:016x}", conversion.fingerprint)
}
