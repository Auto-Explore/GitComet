//! Status of a repository inside a WSL distribution, read by the
//! distribution's own Git. Reading it in-process over the share is slow
//! (seconds where Git takes a tenth) and wrong: Windows cannot see executable
//! bits, so every executable file reads as modified.

use super::{
    GixRepo, map_porcelain_v2_status_char, remove_conflicted_paths_from_staged,
    sort_and_dedup_status_entries, submodule_changes_field,
};
use crate::util::{git_command_failed_error, git_workdir_cmd_at};
use crate::util::{path_buf_from_git_bytes, run_git_background_output};
use gitcomet_core::domain::{
    FileConflictKind, FileStatus, FileStatusKind, RepoStatus, SubmoduleChanges,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use std::path::PathBuf;

const ROUTED_STATUS: &str = "git status --porcelain=v2";

impl GixRepo {
    /// The status Git in the repository's distribution reports, or `None`
    /// for a repository that is not in one.
    pub(super) fn routed_status(
        &self,
        cancellation: &CancellationToken,
        staged_only: bool,
    ) -> Result<Option<RepoStatus>> {
        cancellation.check_cancelled()?;
        let Some(location) = self.wsl_location() else {
            return Ok(None);
        };
        // As in-process: a bare repository has no changes to report.
        if self.status_repo().workdir().is_none() {
            return Ok(Some(RepoStatus::default()));
        }
        let mut command = git_workdir_cmd_at(&self.spec.workdir, Some(&location));
        command.args(["--no-optional-locks", "status", "--porcelain=v2", "-z"]);
        // The staged list needs neither the untracked files nor a look
        // inside each submodule, the two slow parts of the scan.
        command.args(if staged_only {
            ["--untracked-files=no", "--ignore-submodules=dirty"]
        } else {
            ["--untracked-files=all", "--ignore-submodules=none"]
        });
        let output = run_git_background_output(command, ROUTED_STATUS, cancellation)?;
        if !output.status.success() {
            return Err(git_command_failed_error(ROUTED_STATUS, output));
        }
        parse_status(&output.stdout, staged_only).map(Some)
    }
}

/// `git status --porcelain=v2 -z` as a [`RepoStatus`], ordered and with
/// conflicted paths only in the unstaged list, as the in-process status is.
fn parse_status(output: &[u8], staged_only: bool) -> Result<RepoStatus> {
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut skipped_worktree_change = false;
    let mut records = output.split(|&byte| byte == 0);
    while let Some(record) = records.next() {
        let Some(&kind) = record.first() else {
            continue;
        };
        match kind {
            b'1' | b'2' => {
                let fields = if kind == b'1' { 8 } else { 9 };
                let (head, path) = split_fields(record, fields)?;
                if kind == b'2' {
                    // The rename's source follows as its own record.
                    records.next();
                }
                let xy = head[1].as_bytes();
                let path = match path_buf_from_git_bytes(path, ROUTED_STATUS) {
                    Ok(path) => path,
                    Err(_) if xy[0] == b'.' => {
                        skipped_worktree_change = true;
                        continue;
                    }
                    Err(_) => return Err(unrepresentable_change("a staged change")),
                };
                let submodule = submodule_changes_field(head[2].as_bytes())
                    .filter(|changes| *changes != SubmoduleChanges::default());
                if let Some(kind) = status_kind(xy[0]) {
                    staged.push(entry(path.clone(), kind, None, None));
                }
                if let Some(kind) = status_kind(xy[1]) {
                    unstaged.push(entry(path, kind, None, submodule));
                }
            }
            b'u' => {
                let (head, path) = split_fields(record, 10)?;
                let conflict = conflict_kind(head[1].as_bytes());
                let path = path_buf_from_git_bytes(path, ROUTED_STATUS)
                    .map_err(|_| unrepresentable_change("a merge conflict"))?;
                unstaged.push(entry(path, FileStatusKind::Conflicted, conflict, None));
            }
            b'?' => {
                // An untracked nested repository ends in `/`; the in-process
                // status names it without.
                let path = record.get(2..).unwrap_or_default();
                let path = path.strip_suffix(b"/").unwrap_or(path);
                let Ok(path) = path_buf_from_git_bytes(path, ROUTED_STATUS) else {
                    skipped_worktree_change = true;
                    continue;
                };
                unstaged.push(entry(path, FileStatusKind::Untracked, None, None));
            }
            _ => {}
        }
    }
    // Keep representable worktree entries visible, but never report a
    // clean worktree just because all its changes had non-UTF-8 names.
    if !staged_only && skipped_worktree_change && unstaged.is_empty() {
        return Err(unrepresentable_change("a worktree change"));
    }
    // Windows Path equality folds slash and backslash. Check before dedup
    // and before the two lists can be joined by path in the UI.
    #[cfg(windows)]
    if output.contains(&b'\\') {
        let mut names = std::collections::HashSet::new();
        for entry in staged.iter().chain(&unstaged) {
            if let Some(other) = names.replace(&entry.path)
                && other.as_os_str() != entry.path.as_os_str()
            {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "Windows cannot distinguish WSL paths {other:?} and {:?}. Use Git inside WSL to resolve these changes.",
                    entry.path
                ))));
            }
        }
    }
    sort_and_dedup_status_entries(&mut staged);
    sort_and_dedup_status_entries(&mut unstaged);
    remove_conflicted_paths_from_staged(
        &mut staged,
        unstaged
            .iter()
            .filter(|entry| entry.kind == FileStatusKind::Conflicted)
            .map(|entry| entry.path.clone()),
    );
    Ok(RepoStatus {
        staged: std::sync::Arc::new(staged),
        unstaged: std::sync::Arc::new(unstaged),
    })
}

fn unrepresentable_change(kind: &str) -> Error {
    Error::new(ErrorKind::Backend(format!(
        "Windows cannot display {kind} with a non-UTF-8 filename. Inspect it with git status inside WSL."
    )))
}

/// The first `count` space-separated fields after the record type, and the
/// path, which may itself hold spaces.
fn split_fields(record: &[u8], count: usize) -> Result<(Vec<&str>, &[u8])> {
    let mut fields = Vec::with_capacity(count);
    let mut rest = record;
    for _ in 0..count {
        let space = rest.iter().position(|&byte| byte == b' ').ok_or_else(|| {
            Error::new(ErrorKind::Backend(format!(
                "{ROUTED_STATUS}: a record is shorter than expected"
            )))
        })?;
        fields.push(std::str::from_utf8(&rest[..space]).unwrap_or_default());
        rest = &rest[space + 1..];
    }
    if fields.get(1).is_none_or(|xy| xy.len() != 2) {
        return Err(Error::new(ErrorKind::Backend(format!(
            "{ROUTED_STATUS}: a record has no status letters"
        ))));
    }
    Ok((fields, rest))
}

fn status_kind(letter: u8) -> Option<FileStatusKind> {
    map_porcelain_v2_status_char(char::from(letter))
}

/// The `XY` of an unmerged record, as `git status` names it.
fn conflict_kind(xy: &[u8]) -> Option<FileConflictKind> {
    Some(match xy {
        b"DD" => FileConflictKind::BothDeleted,
        b"AU" => FileConflictKind::AddedByUs,
        b"UD" => FileConflictKind::DeletedByThem,
        b"UA" => FileConflictKind::AddedByThem,
        b"DU" => FileConflictKind::DeletedByUs,
        b"AA" => FileConflictKind::BothAdded,
        b"UU" => FileConflictKind::BothModified,
        _ => return None,
    })
}

fn entry(
    path: PathBuf,
    kind: FileStatusKind,
    conflict: Option<FileConflictKind>,
    submodule: Option<SubmoduleChanges>,
) -> FileStatus {
    FileStatus {
        path,
        kind,
        conflict,
        submodule,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_porcelain_v2_status(output: &[u8]) -> Result<RepoStatus> {
        parse_status(output, false)
    }

    fn status(records: &[&str]) -> RepoStatus {
        let mut bytes = Vec::new();
        for record in records {
            bytes.extend_from_slice(record.as_bytes());
            bytes.push(0);
        }
        parse_porcelain_v2_status(&bytes).unwrap()
    }

    fn listed(entries: &[FileStatus]) -> Vec<(String, FileStatusKind)> {
        entries
            .iter()
            .map(|entry| (entry.path.to_string_lossy().replace('\\', "/"), entry.kind))
            .collect()
    }

    const OID: &str = "0123456789012345678901234567890123456789";

    #[test]
    fn every_record_type_lands_in_its_list() {
        let status = status(&[
            &format!("1 M. N... 100644 100644 100644 {OID} {OID} staged.txt"),
            &format!("1 .M N... 100755 100755 100755 {OID} {OID} scripts/run me.sh"),
            &format!("1 AM N... 000000 100644 100644 {OID} {OID} both.txt"),
            &format!("1 .A N... 000000 000000 100644 {OID} {OID} intent.txt"),
            &format!("2 R. N... 100644 100644 100644 {OID} {OID} R100 new name.txt"),
            "old name.txt",
            &format!("1 .D N... 100644 100644 000000 {OID} {OID} gone.txt"),
            &format!("1 .T N... 100644 100644 120000 {OID} {OID} link"),
            "? new/untracked file.txt",
            "! ignored.log",
        ]);
        assert_eq!(
            listed(&status.staged),
            [
                ("both.txt".into(), FileStatusKind::Added),
                ("new name.txt".into(), FileStatusKind::Renamed),
                ("staged.txt".into(), FileStatusKind::Modified),
            ]
        );
        assert_eq!(
            listed(&status.unstaged),
            [
                ("both.txt".into(), FileStatusKind::Modified),
                ("gone.txt".into(), FileStatusKind::Deleted),
                ("intent.txt".into(), FileStatusKind::Added),
                ("link".into(), FileStatusKind::Modified),
                ("new/untracked file.txt".into(), FileStatusKind::Untracked),
                ("scripts/run me.sh".into(), FileStatusKind::Modified),
            ]
        );
    }

    #[test]
    fn conflicts_are_unstaged_only_and_named() {
        let status = status(&[
            &format!("u UU N... 100644 100644 100644 100644 {OID} {OID} {OID} both.txt"),
            &format!("u DU N... 100644 000000 100644 100644 {OID} {OID} {OID} ours gone.txt"),
            &format!("1 M. N... 100644 100644 100644 {OID} {OID} both.txt"),
        ]);
        assert!(status.staged.is_empty());
        let conflicts: Vec<_> = status
            .unstaged
            .iter()
            .map(|entry| (entry.kind, entry.conflict))
            .collect();
        assert_eq!(
            conflicts,
            [
                (
                    FileStatusKind::Conflicted,
                    Some(FileConflictKind::BothModified)
                ),
                (
                    FileStatusKind::Conflicted,
                    Some(FileConflictKind::DeletedByUs)
                ),
            ]
        );
    }

    #[test]
    fn a_changed_submodule_says_what_changed_inside() {
        let status = status(&[&format!(
            "1 .M SC.U 160000 160000 160000 {OID} {OID} vendor/lib"
        )]);
        assert_eq!(
            status.unstaged[0].submodule,
            Some(SubmoduleChanges {
                commit_changed: true,
                tracked_changes: false,
                untracked: true,
            })
        );
    }

    #[test]
    fn a_copy_is_an_added_file_and_a_nested_repository_has_no_slash() {
        let status = status(&[
            &format!("2 C. N... 100644 100644 100644 {OID} {OID} C100 copied.txt"),
            "source.txt",
            "? nested/",
            &format!("1 .M S... 160000 160000 160000 {OID} {OID} vendor/quiet"),
        ]);
        assert_eq!(
            listed(&status.staged),
            [("copied.txt".to_owned(), FileStatusKind::Added)]
        );
        assert_eq!(
            listed(&status.unstaged),
            [
                ("nested".to_owned(), FileStatusKind::Untracked),
                ("vendor/quiet".to_owned(), FileStatusKind::Modified),
            ]
        );
        assert_eq!(status.unstaged[1].submodule, None);
    }

    #[cfg(windows)]
    #[test]
    fn distinct_linux_names_cannot_silently_merge_on_windows() {
        for records in [
            &b"? foo/bar\0? foo\\bar\0"[..],
            &b"1 A. N... 000000 100644 100644 a b foo/bar\0? foo\\bar\0"[..],
        ] {
            let err = parse_porcelain_v2_status(records).unwrap_err();
            assert!(err.to_string().contains("cannot distinguish WSL paths"));
        }
        let both =
            parse_porcelain_v2_status(b"1 MM N... 100644 100644 100644 a b foo\\bar\0").unwrap();
        assert_eq!(both.staged.len(), 1);
        assert_eq!(both.unstaged.len(), 1);
    }

    #[test]
    fn a_truncated_record_is_an_error() {
        assert!(parse_porcelain_v2_status(b"1 M. N... 100644\0").is_err());
        assert!(parse_porcelain_v2_status(b"").unwrap().unstaged.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn non_utf8_changes_do_not_hide_a_commit_conflict_or_dirty_worktree() {
        let dirty = b"1 .M N... 100644 100644 100644 a b bad\xff\0";
        assert!(parse_status(dirty, false).is_err());
        assert!(parse_status(dirty, true).unwrap().staged.is_empty());
        for records in [
            &b"1 A. N... 000000 100644 100644 a b bad\xff\0? visible\0"[..],
            &b"u UU N... 100644 100644 100644 100644 a b c bad\xff\0"[..],
        ] {
            for staged_only in [false, true] {
                let err = parse_status(records, staged_only).unwrap_err();
                assert!(err.to_string().contains("non-UTF-8"));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_windows_cannot_hold_is_left_out_and_the_rest_is_listed() {
        let status = parse_porcelain_v2_status(b"? caf\xe9.txt\0? plain.txt\0").unwrap();
        assert_eq!(
            listed(&status.unstaged),
            [("plain.txt".to_owned(), FileStatusKind::Untracked)]
        );
    }
}
