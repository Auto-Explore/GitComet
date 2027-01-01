//! Generic building blocks for clients preparing several related revisions.
use super::GixRepo;
use crate::util::{
    RefTransaction, git_index_write_cmd_for, git_workdir_cmd_for, reject_cancelled_operation,
    run_git_capture, run_git_capture_cancellable, run_git_metadata_output, run_git_simple,
    run_git_with_output, run_git_worktree_sync, validate_hex_commit_id, validate_ref_like_arg,
};
use gitcomet_core::{
    domain::CommitId,
    error::{Error, ErrorKind},
    services::{
        BranchUpdate, CancellationToken, CommandOutput, GitBackend, GitRepository, RebaseRange,
        RefUpdate, RemoteRefUpdate, Result, SequencerState,
    },
};
use std::{collections::BTreeSet, path::Path};

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

#[derive(Debug)]
struct WorktreeRecoveryError {
    original: Error,
    recovery: Vec<Error>,
}

impl WorktreeRecoveryError {
    fn combine(original: Error, recovery: Vec<Error>, workdir: &Path) -> Error {
        let cause = Self { original, recovery };
        failed(cause.to_string())
            .with_source(cause)
            .with_context("recover branch-update worktrees", Some(workdir))
    }
}

impl std::fmt::Display for WorktreeRecoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; worktree recovery: ", self.original)?;
        for (index, error) in self.recovery.iter().enumerate() {
            if index > 0 {
                write!(f, "; ")?;
            }
            write!(f, "{error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for WorktreeRecoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.original)
    }
}

fn valid_updates(updates: &[RefUpdate]) -> Result<String> {
    if updates.is_empty() {
        return Err(failed("No refs were selected"));
    }
    let mut refs = BTreeSet::new();
    let mut input = String::new();
    for u in updates {
        validate_ref_like_arg(&u.reference, "reference")?;
        if !u.reference.starts_with("refs/")
            || !refs.insert(&u.reference)
            || u.reference.chars().any(char::is_whitespace)
        {
            return Err(failed("Invalid or duplicate transaction ref"));
        }
        validate_hex_commit_id(&u.new)?;
        if let Some(old) = &u.expected {
            validate_hex_commit_id(old)?;
        }
        let zero = "0".repeat(u.new.as_ref().len());
        input.push_str(&format!(
            "update {} {} {}\n",
            u.reference,
            u.new,
            u.expected.as_ref().map_or(zero.as_str(), AsRef::as_ref)
        ));
    }
    Ok(input)
}
impl GixRepo {
    pub(super) fn rebase_range_impl(&self, range: &RebaseRange) -> Result<CommandOutput> {
        for id in [&range.onto, &range.upstream, &range.expected_head] {
            validate_hex_commit_id(id)?;
        }
        if self.head_commit_id_impl()?.as_ref() != Some(&range.expected_head) {
            return Err(failed("The prepared branch head changed"));
        }
        if self.operation_state_on_disk()? {
            return Err(failed("Finish the current Git operation first"));
        }
        let mut status = self.git_workdir_cmd();
        status.args(["status", "--porcelain", "--untracked-files=all"]);
        if !run_git_capture(status, "git status")?.is_empty() {
            return Err(failed("The rebase worktree must be clean"));
        }
        let mut ancestry = self.git_workdir_cmd();
        ancestry.args([
            "merge-base",
            "--is-ancestor",
            range.upstream.as_ref(),
            range.expected_head.as_ref(),
        ]);
        if !run_git_metadata_output(ancestry, "git merge-base --is-ancestor")
            .map_err(|e| e.with_context("check rebase ancestry", Some(&self.spec.workdir)))?
            .status
            .success()
        {
            return Err(failed(
                "The replay boundary is not an ancestor of the prepared head",
            ));
        }
        let mut cmd = self.git_index_write_cmd();
        cmd.args([
            "-c",
            "rebase.updateRefs=false",
            "-c",
            "rebase.autoStash=false",
            "rebase",
            "--no-autostash",
            "--no-update-refs",
        ]);
        if range.preserve_merges {
            cmd.arg("--rebase-merges=no-rebase-cousins");
        }
        cmd.arg("--onto")
            .arg(range.onto.as_ref())
            .arg(range.upstream.as_ref());
        run_git_with_output(cmd, "git rebase --onto (captured revisions)")
    }
    pub(super) fn update_refs_impl(&self, updates: &[RefUpdate]) -> Result<CommandOutput> {
        let input = valid_updates(updates)?;
        RefTransaction::prepare(self.git_workdir_cmd(), &input, false)?.commit()?;
        Ok(CommandOutput::empty_success("git update-ref transaction"))
    }
    pub(super) fn apply_branch_updates_impl(
        &self,
        updates: &[BranchUpdate],
        recover: bool,
    ) -> Result<CommandOutput> {
        let mut refs: Vec<_> = updates.iter().map(|u| u.update.clone()).collect();
        valid_updates(&refs)?;
        let common_dir = self.common_dir_impl();
        let common = common_dir.canonicalize().map_err(|e| {
            failed(e.to_string())
                .with_source(e)
                .with_context("resolve repository common directory", Some(&common_dir))
        })?;
        let worktrees = self.list_worktrees_impl()?;
        let mut paths = BTreeSet::new();
        let mut syncs = Vec::new();
        for (index, u) in updates.iter().enumerate() {
            if !u.update.reference.starts_with("refs/heads/") {
                return Err(failed("Only branches can synchronize worktrees"));
            }
            let declared: BTreeSet<_> = u
                .worktrees
                .iter()
                .map(|p| {
                    p.canonicalize().map_err(|e| {
                        failed(e.to_string())
                            .with_source(e)
                            .with_context("resolve declared worktree", Some(p))
                    })
                })
                .collect::<Result<_>>()?;
            let actual: BTreeSet<_> = worktrees
                .iter()
                .filter(|w| w.branch.as_deref() == u.update.reference.strip_prefix("refs/heads/"))
                .map(|w| {
                    w.path.canonicalize().map_err(|e| {
                        failed(e.to_string())
                            .with_source(e)
                            .with_context("resolve checked-out worktree", Some(&w.path))
                    })
                })
                .collect::<Result<_>>()?;
            if declared != actual {
                return Err(failed(
                    "Checked-out worktrees changed since preparation. Refresh the transaction before applying.",
                ));
            }
            if recover {
                let mut current = self.git_workdir_cmd();
                current.args(["rev-parse", "--verify", &u.update.reference]);
                if let Ok(head) = run_git_capture(current, "git captured branch tip")
                    && head.trim() == u.update.new.as_ref()
                {
                    refs[index].expected = Some(u.update.new.clone());
                }
            }
            for path in &u.worktrees {
                if !paths.insert(path.canonicalize().map_err(|e| {
                    failed(e.to_string())
                        .with_source(e)
                        .with_context("resolve transaction worktree", Some(path))
                })?) {
                    return Err(failed("A worktree occurs more than once"));
                }
                let repo = crate::GixBackend.open(path)?;
                let mut common_cmd = git_workdir_cmd_for(path);
                common_cmd.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
                let dir = run_git_capture(common_cmd, "git common directory")?;
                if Path::new(dir.trim()).canonicalize().map_err(|e| {
                    failed(e.to_string()).with_source(e).with_context(
                        "resolve worktree common directory",
                        Some(Path::new(dir.trim())),
                    )
                })? != common
                {
                    return Err(failed("The worktree belongs to another repository"));
                }
                let mut branch = git_workdir_cmd_for(path);
                branch.args(["symbolic-ref", "HEAD"]);
                if run_git_capture(branch, "git symbolic-ref HEAD")?.trim() != u.update.reference
                    || repo.head_commit_id()? != refs[index].expected
                {
                    return Err(failed("A checked-out branch changed"));
                }
                let cancellation = CancellationToken::new();
                require_idle_checkout(repo.as_ref(), path, &cancellation)?;
                let old = u
                    .update
                    .expected
                    .as_ref()
                    .ok_or_else(|| failed("A checked-out branch has no old tip"))?;
                let from = if recover {
                    let mut index_cmd = git_index_write_cmd_for(path);
                    index_cmd.arg("write-tree");
                    let index_tree = run_git_capture(index_cmd, "git recovery index tree")?;
                    let tree = |revision: &CommitId| -> Result<String> {
                        let mut cmd = git_workdir_cmd_for(path);
                        cmd.args(["rev-parse", &format!("{}^{{tree}}", revision)]);
                        run_git_capture(cmd, "git recovery commit tree")
                    };
                    let from = if index_tree == tree(&u.update.new)? {
                        u.update.new.clone()
                    } else if index_tree == tree(old)? {
                        old.clone()
                    } else {
                        return Err(failed(
                            "Recovery found unexpected staged edits; files were preserved",
                        ));
                    };
                    let mut tracked = git_index_write_cmd_for(path);
                    // Compare contents against the recorded index, not HEAD:
                    // interrupted recovery may have already prepared the index.
                    // Porcelain diff also refreshes stale stat data for restored
                    // files, which diff-files can report as unsaved edits.
                    tracked.args([
                        "-c",
                        "diff.autoRefreshIndex=true",
                        "diff",
                        "--quiet",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--ignore-submodules=none",
                    ]);
                    let mut untracked = git_workdir_cmd_for(path);
                    untracked.args(["ls-files", "--others", "--exclude-standard"]);
                    if !run_git_metadata_output(tracked, "git diff --quiet for worktree recovery")
                        .map_err(|e| e.with_context("check worktree recovery changes", Some(path)))?
                        .status
                        .success()
                        || !run_git_capture(untracked, "git recovery untracked files")?.is_empty()
                    {
                        return Err(failed("Recovery found unsaved files; files were preserved"));
                    }
                    from
                } else {
                    require_clean_checkout(path, &cancellation)?;
                    old.clone()
                };
                sync_tree(path, &from, &u.update.new, None)?;
                syncs.push((path.as_path(), from, u.update.new.clone()));
            }
        }
        let input = valid_updates(&refs)?;
        let mut transaction =
            RefTransaction::prepare(self.git_workdir_cmd(), &input, !syncs.is_empty())?;
        sync_worktrees(&syncs, &mut transaction, &self.spec.workdir)?;
        transaction.commit()?;
        Ok(CommandOutput::empty_success(
            "apply prepared branches and worktrees",
        ))
    }
    pub(super) fn push_refs_impl(
        &self,
        remote: &str,
        updates: &[RemoteRefUpdate],
        atomic: bool,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote")?;
        if updates.is_empty() {
            return Err(failed("No branches were selected for publication"));
        }
        // `git push` reads a bare ID as a ref name first, so a tag or branch
        // named like the ID would be published in its place. A peel suffix
        // names the object only.
        let mut destinations = BTreeSet::new();
        let mut leases = Vec::with_capacity(updates.len());
        let mut refspecs = Vec::with_capacity(updates.len());
        let mut deleted = Vec::new();
        for update in updates {
            let (destination, expected, source) = match update {
                RemoteRefUpdate::Branch {
                    branch,
                    expected,
                    new,
                } => {
                    validate_ref_like_arg(branch, "branch")?;
                    validate_hex_commit_id(new)?;
                    (
                        format!("refs/heads/{branch}"),
                        expected.as_ref(),
                        format!("{new}^{{commit}}"),
                    )
                }
                RemoteRefUpdate::Tag { tag, new } => {
                    validate_ref_like_arg(tag, "tag")?;
                    validate_hex_commit_id(new)?;
                    (
                        format!("refs/tags/{tag}"),
                        None,
                        format!("{new}^{{object}}"),
                    )
                }
                RemoteRefUpdate::DeleteBranch { branch, expected } => {
                    validate_ref_like_arg(branch, "branch")?;
                    deleted.push(branch.clone());
                    (
                        format!("refs/heads/{branch}"),
                        Some(expected),
                        String::new(),
                    )
                }
            };
            if let Some(expected) = expected {
                validate_hex_commit_id(expected)?;
            }
            leases.push(format!(
                "--force-with-lease={destination}:{}",
                expected.map(AsRef::<str>::as_ref).unwrap_or_default()
            ));
            refspecs.push(format!("{source}:{destination}"));
            if !destinations.insert(destination) {
                return Err(failed("Duplicate publication ref"));
            }
        }
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["push", "--porcelain", "--no-follow-tags"]);
        if atomic {
            cmd.arg("--atomic");
        }
        cmd.args(leases).arg("--").arg(remote).args(refspecs);
        let output = run_git_with_output(cmd, "git push captured revisions with exact leases")?;
        Ok(if deleted.is_empty() {
            output
        } else {
            self.forget_pushed_deletes(remote, &deleted, output)
        })
    }
}
pub(super) fn require_idle_checkout(
    repo: &dyn GitRepository,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<()> {
    let mut marker_cmd = git_workdir_cmd_for(path);
    marker_cmd.args([
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "MERGE_HEAD",
    ]);
    let marker = run_git_capture_cancellable(marker_cmd, "git merge marker", cancellation)?;
    if repo.sequencer_state(cancellation)? != SequencerState::None
        || Path::new(marker.trim()).exists()
    {
        return Err(failed(format!(
            "Finish the current Git operation in {} first.",
            path.display()
        )));
    }
    Ok(())
}

pub(super) fn require_clean_checkout(path: &Path, cancellation: &CancellationToken) -> Result<()> {
    let mut status = git_workdir_cmd_for(path);
    status.args(["status", "--porcelain", "--untracked-files=all"]);
    if !run_git_capture_cancellable(status, "git status", cancellation)?.is_empty() {
        return Err(failed(format!(
            "Commit or stash changes in {} first, including untracked files.",
            path.display()
        )));
    }
    Ok(())
}

/// Keep the prepared locks through every worktree update and any rollback.
fn sync_worktrees(
    syncs: &[(&Path, CommitId, CommitId)],
    transaction: &mut RefTransaction,
    workdir: &Path,
) -> Result<()> {
    let mut attempted = 0;
    let result = syncs
        .iter()
        .try_for_each(|(path, old, new)| {
            reject_cancelled_operation()?;
            // A post-index-change hook runs after read-tree has replaced
            // the index, so even the command reporting failure may need undo.
            attempted += 1;
            sync_tree(path, old, new, Some(transaction))
        })
        .and_then(|()| reject_cancelled_operation());
    if let Err(error) = result {
        let recovery = gitcomet_core::git_operation::with_rollback(|| {
            syncs[..attempted]
                .iter()
                .rev()
                .filter_map(|(path, old, new)| rollback_tree(path, old, new, transaction).err())
                .collect::<Vec<_>>()
        });
        if recovery.is_empty() {
            return Err(error);
        }
        return Err(WorktreeRecoveryError::combine(error, recovery, workdir));
    }
    Ok(())
}

/// The dry run happens before any transaction holds locks. Actual updates and
/// rollback commands use the slot reserved together with update-ref.
fn sync_tree(
    path: &Path,
    old: &CommitId,
    new: &CommitId,
    transaction: Option<&mut RefTransaction>,
) -> Result<()> {
    let mut cmd = if transaction.is_none() {
        git_workdir_cmd_for(path)
    } else {
        git_index_write_cmd_for(path)
    };
    cmd.args(["read-tree", "-u", "-m"]);
    if transaction.is_none() {
        cmd.arg("--dry-run");
    }
    cmd.arg(old.as_ref()).arg(new.as_ref());
    let label = "git read-tree guarded worktree synchronization";
    match transaction {
        Some(tx) => {
            // A hook can remove a file after the clean checkout check.
            // A two-tree merge would silently recreate that file.
            if !transaction_diff_is_clean(path, &["diff-files", "--diff-filter=D"], tx)? {
                return Err(failed(format!(
                    "A tracked file was removed in {}. The deletion was preserved.",
                    path.display()
                )));
            }
            run_git_worktree_sync(cmd, label, &mut tx.reservation)
        }
        None => run_git_simple(cmd, label),
    }
}

fn transaction_diff_is_clean(
    path: &Path,
    args: &[&str],
    transaction: &mut RefTransaction,
) -> Result<bool> {
    let mut cmd = git_workdir_cmd_for(path);
    cmd.args(args).args([
        "--quiet",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--ignore-submodules=none",
        "--",
    ]);
    match run_git_worktree_sync(
        cmd,
        "git diff for worktree synchronization",
        &mut transaction.reservation,
    ) {
        Ok(()) => Ok(true),
        Err(error)
            if matches!(error.kind(), ErrorKind::Git(failure)
            if failure.id() == gitcomet_core::error::GitFailureId::CommandFailed
                && failure.exit_code() == Some(1)) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Reverse a completed read-tree only if the index still matches what we
/// wrote. The two-tree merge also protects subsequent working-file edits.
fn rollback_tree(
    path: &Path,
    old: &CommitId,
    new: &CommitId,
    transaction: &mut RefTransaction,
) -> Result<()> {
    let mut matches_index = |id: &CommitId| {
        transaction_diff_is_clean(path, &["diff-index", "--cached", id.as_ref()], transaction)
    };
    if matches_index(old)? {
        return Ok(());
    }
    if !matches_index(new)? {
        return Err(failed(format!(
            "The index changed in {}. Staged edits were preserved.",
            path.display()
        )));
    }
    sync_tree(path, new, old, Some(transaction))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;

    #[test]
    fn worktree_recovery_failure_keeps_every_cause_in_recovery_order() {
        let original = Error::new(ErrorKind::Backend("synchronization failed".into()))
            .with_source(std::io::Error::from_raw_os_error(5));
        let recovery = vec![
            Error::new(ErrorKind::Backend("second worktree failed".into()))
                .with_source(std::io::Error::from_raw_os_error(28)),
            Error::new(ErrorKind::Backend("first worktree failed".into()))
                .with_source(std::io::Error::from_raw_os_error(13)),
        ];
        let workdir = Path::new("transaction-workdir");
        let error = WorktreeRecoveryError::combine(original, recovery, workdir);
        assert!(matches!(
            error.kind(),
            ErrorKind::Backend(message)
                if message == "synchronization failed; worktree recovery: second worktree failed; first worktree failed"
        ));
        assert_eq!(error.context().unwrap().path(), Some(workdir));
        let cloned = error.clone();
        drop(error);
        let cause = cloned
            .source()
            .unwrap()
            .downcast_ref::<WorktreeRecoveryError>()
            .unwrap();
        assert_eq!(cause.recovery.len(), 2);
        for (error, expected) in std::iter::once(&cause.original)
            .chain(&cause.recovery)
            .zip([5, 28, 13])
        {
            assert_eq!(
                error
                    .source()
                    .unwrap()
                    .downcast_ref::<std::io::Error>()
                    .unwrap()
                    .raw_os_error(),
                Some(expected)
            );
        }
        assert!(std::ptr::addr_eq(cause.source().unwrap(), &cause.original));
        let no_recovery = WorktreeRecoveryError::combine(
            Error::new(ErrorKind::Backend("synchronization failed".into())),
            Vec::new(),
            workdir,
        );
        assert!(matches!(
            no_recovery.kind(),
            ErrorKind::Backend(message) if message == "synchronization failed; worktree recovery: "
        ));
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let out = gitcomet_core::test_support::git_fixture::git_command()
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        // Fixture Git reads system config (Git for Windows sets autocrlf=true),
        // but once another test installs the isolated environment the backend
        // does not. Pin line endings so both see the same checkout.
        gitcomet_core::test_support::git_fixture::append_config(
            dir.path(),
            &[
                ("core.autocrlf", "false"),
                ("core.eol", "lf"),
                ("user.name", "Test"),
                ("user.email", "test@example.invalid"),
                ("commit.gpgsign", "false"),
            ],
        );
        std::fs::write(dir.path().join("file"), "base\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "base"]);
        dir
    }
    fn id(s: String) -> CommitId {
        CommitId(s.into())
    }

    #[cfg(unix)]
    fn cancel_during_hook<T>(root: &Path, run: impl FnOnce() -> T) -> T {
        use gitcomet_core::git_operation::{self, GitOperationContext};
        use std::time::Duration;

        let context = GitOperationContext::new("test transaction", |_, _| {});
        let _scope = git_operation::attach(&context);
        std::thread::scope(|scope| {
            let marker = root.join(".git/hook-started");
            let (done, finished) = std::sync::mpsc::channel::<()>();
            let token = context.cancellation().clone();
            scope.spawn(move || {
                while !marker.is_file() {
                    if !matches!(
                        finished.recv_timeout(Duration::from_millis(5)),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        panic!("transaction ended before its hook ran");
                    }
                }
                token.cancel();
            });
            let result = run();
            drop(done);
            result
        })
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_ref_preparation_does_not_publish_or_keep_locks() {
        let d = fixture();
        let path = d.path();
        let repo = crate::GixBackend.open(path).unwrap();
        let update = RefUpdate {
            reference: "refs/heads/topic".into(),
            expected: None,
            new: id(git(path, &["rev-parse", "HEAD"])),
        };
        gitcomet_core::test_support::script::install_hook(
            path,
            "reference-transaction",
            "#!/bin/sh\ncat >/dev/null\n[ \"$1\" = prepared ] || exit 0\n: > .git/hook-started\nsleep 3\n",
        );
        let result = cancel_during_hook(path, || {
            repo.update_refs_with_output(std::slice::from_ref(&update))
        });
        assert!(matches!(result.unwrap_err().kind(), ErrorKind::Cancelled));
        assert!(git(path, &["branch", "--list", "topic"]).is_empty());
        std::fs::remove_file(path.join(".git/hooks/reference-transaction")).unwrap();
        repo.update_refs_with_output(&[update]).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_post_index_hook_restores_the_in_flight_worktree() {
        use crate::util::process_budget::{ProcessBudget, with_git_process_budget};
        static BUDGET: ProcessBudget = ProcessBudget::new(2, 0);
        let d = fixture();
        let path = d.path();
        let old = git(path, &["rev-parse", "HEAD"]);
        std::fs::write(path.join("file"), "next\n").unwrap();
        git(path, &["commit", "-am", "next"]);
        let new = git(path, &["rev-parse", "HEAD"]);
        git(path, &["reset", "--hard", &old]);
        let repo = crate::GixBackend.open(path).unwrap();
        let update = BranchUpdate {
            update: RefUpdate {
                reference: "refs/heads/main".into(),
                expected: Some(id(old.clone())),
                new: id(new),
            },
            worktrees: vec![path.to_owned()],
        };
        gitcomet_core::test_support::script::install_hook(
            path,
            "post-index-change",
            "#!/bin/sh\n[ \"$(cat file)\" = next ] || exit 0\n: > .git/hook-started\nsleep 3\n",
        );
        let run = || {
            cancel_during_hook(path, || {
                with_git_process_budget(&BUDGET, || {
                    repo.apply_branch_updates_with_output(std::slice::from_ref(&update))
                })
            })
        };
        assert!(matches!(run().unwrap_err().kind(), ErrorKind::Cancelled));
        assert_eq!(git(path, &["rev-parse", "HEAD"]), old);
        assert_eq!(git(path, &["show", ":file"]), "base");
        assert_eq!(
            std::fs::read_to_string(path.join("file")).unwrap(),
            "base\n"
        );
        assert_eq!(BUDGET.in_use(), 0);

        std::fs::remove_file(path.join(".git/hook-started")).unwrap();
        gitcomet_core::test_support::script::install_hook(
            path,
            "post-index-change",
            "#!/bin/sh\n[ \"$(cat file)\" = next ] || exit 0\nrm file\n: > .git/hook-started\nsleep 3\n",
        );
        let error = run().unwrap_err();
        assert!(
            error.to_string().contains("deletion was preserved"),
            "{error}"
        );
        assert!(!path.join("file").exists());
        assert_eq!(git(path, &["rev-parse", "HEAD"]), old);
        assert_eq!(BUDGET.in_use(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_verbose_rejecting_ref_hook_cannot_block_prepare_or_lose_its_diagnostics() {
        use crate::util::process_budget::{ProcessBudget, with_git_process_budget};
        static BUDGET: ProcessBudget = ProcessBudget::new(2, 0);
        let dir = fixture();
        let path = dir.path().to_owned();
        let old = git(&path, &["rev-parse", "HEAD"]);
        let input = format!("update refs/heads/test {old}\n");
        gitcomet_core::test_support::script::install_hook(
            &path,
            "reference-transaction",
            "#!/bin/sh\ncat >/dev/null\n[ \"$1\" = prepared ] || exit 0\ndd if=/dev/zero bs=1024 count=256 >&2 2>/dev/null\necho 'test hook rejected' >&2\nexit 1\n",
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = with_git_process_budget(&BUDGET, || {
                RefTransaction::prepare(git_workdir_cmd_for(&path), &input, true).map(drop)
            });
            let _ = tx.send(result);
        });
        let error = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("reference hook must not fill a pipe and block Git")
            .unwrap_err();
        worker.join().unwrap();
        assert!(error.to_string().contains("test hook rejected"));
        assert_eq!(BUDGET.peak(), 2);
        assert_eq!(BUDGET.in_use(), 0);
        std::fs::remove_file(dir.path().join(".git/hooks/reference-transaction")).unwrap();
        git(dir.path(), &["update-ref", "refs/heads/test", &old]);
    }

    #[test]
    fn dropping_a_prepared_transaction_aborts_and_releases_ref_locks() {
        let d = fixture();
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        std::fs::write(d.path().join("file"), "next\n").unwrap();
        git(d.path(), &["commit", "-am", "next"]);
        let new = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["update-ref", "refs/heads/main", old.as_ref()]);
        let input = valid_updates(&[RefUpdate {
            reference: "refs/heads/main".into(),
            expected: Some(old.clone()),
            new: new.clone(),
        }])
        .unwrap();
        use crate::util::process_budget::{ProcessBudget, with_git_process_budget};
        static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
        let transaction = with_git_process_budget(&BUDGET, || {
            RefTransaction::prepare(git_workdir_cmd_for(d.path()), &input, false)
        })
        .unwrap();
        assert_eq!(BUDGET.in_use(), 1);
        assert_eq!(
            git(d.path(), &["rev-parse", "refs/heads/main"]),
            old.as_ref()
        );
        drop(transaction);
        assert_eq!(BUDGET.in_use(), 0);
        git(
            d.path(),
            &["update-ref", "refs/heads/main", new.as_ref(), old.as_ref()],
        );
        assert_eq!(
            git(d.path(), &["rev-parse", "refs/heads/main"]),
            new.as_ref()
        );
    }

    #[test]
    fn explicit_range_does_not_move_other_refs_when_update_refs_is_configured() {
        let d = fixture();
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["checkout", "-b", "parent"]);
        std::fs::write(d.path().join("parent"), "parent").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-m", "parent"]);
        let cut = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["checkout", "-b", "child"]);
        std::fs::write(d.path().join("child"), "child").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-m", "child"]);
        let head = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["branch", "other"]);
        git(d.path(), &["checkout", "main"]);
        std::fs::write(d.path().join("trunk"), "trunk").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-m", "trunk"]);
        let onto = id(git(d.path(), &["rev-parse", "HEAD"]));
        let scratch = d.path().join("scratch");
        git(
            d.path(),
            &[
                "worktree",
                "add",
                "--detach",
                scratch.to_str().unwrap(),
                head.as_ref(),
            ],
        );
        git(d.path(), &["config", "rebase.updateRefs", "true"]);
        git(d.path(), &["config", "rebase.autoStash", "true"]);
        let repo = crate::GixBackend.open(&scratch).unwrap();
        repo.rebase_range_with_output(&RebaseRange {
            onto: onto.clone(),
            upstream: cut,
            expected_head: head.clone(),
            preserve_merges: true,
        })
        .unwrap();
        assert_eq!(git(d.path(), &["rev-parse", "child"]), head.as_ref());
        assert_eq!(git(d.path(), &["rev-parse", "other"]), head.as_ref());
        assert!(!scratch.join("parent").exists());
        assert!(scratch.join("child").exists());
        assert_ne!(old, onto);
    }
    #[test]
    fn stale_ref_aborts_all_updates() {
        let d = fixture();
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let head = id(git(d.path(), &["rev-parse", "HEAD"]));
        let updates = vec![
            RefUpdate {
                reference: "refs/heads/created".into(),
                expected: None,
                new: head.clone(),
            },
            RefUpdate {
                reference: "refs/heads/main".into(),
                expected: Some(id("a".repeat(40))),
                new: head,
            },
        ];
        assert!(repo.update_refs_with_output(&updates).is_err());
        assert!(
            !gitcomet_core::test_support::git_fixture::git_command()
                .current_dir(d.path())
                .args(["show-ref", "--verify", "refs/heads/created"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    #[test]
    fn checked_out_branch_is_synchronized_and_dirty_work_is_preserved() {
        let d = fixture();
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["checkout", "-b", "next"]);
        std::fs::write(d.path().join("file"), "new\n").unwrap();
        git(d.path(), &["commit", "-am", "new"]);
        let new = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["checkout", "main"]);
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let update = BranchUpdate {
            update: RefUpdate {
                reference: "refs/heads/main".into(),
                expected: Some(old),
                new: new.clone(),
            },
            worktrees: vec![d.path().to_path_buf()],
        };
        std::fs::write(d.path().join("file"), "unsaved\n").unwrap();
        assert!(
            repo.apply_branch_updates_with_output(std::slice::from_ref(&update))
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join("file")).unwrap(),
            "unsaved\n"
        );
        git(d.path(), &["restore", "file"]);
        use crate::util::process_budget::{ProcessBudget, with_git_process_budget};
        // Exactly enough capacity for the prepared transaction and its
        // sequential read-tree commands. A third slot is never available.
        static BUDGET: ProcessBudget = ProcessBudget::new(2, 0);
        with_git_process_budget(&BUDGET, || repo.apply_branch_updates_with_output(&[update]))
            .unwrap();
        assert_eq!(BUDGET.peak(), 2);
        assert_eq!(BUDGET.in_use(), 0);
        assert_eq!(git(d.path(), &["rev-parse", "HEAD"]), new.as_ref());
        assert!(git(d.path(), &["status", "--porcelain"]).is_empty());
    }
    #[test]
    fn atomic_publication_rejects_every_ref_if_one_lease_changed() {
        let d = fixture();
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "--bare"]);
        git(
            d.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(d.path(), &["push", "origin", "main:one", "main:two"]);
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        std::fs::write(d.path().join("file"), "new\n").unwrap();
        git(d.path(), &["commit", "-am", "new"]);
        let new = id(git(d.path(), &["rev-parse", "HEAD"]));
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let updates = vec![
            RemoteRefUpdate::Branch {
                branch: "one".into(),
                expected: Some(old.clone()),
                new: new.clone(),
            },
            RemoteRefUpdate::Branch {
                branch: "two".into(),
                expected: Some(id("a".repeat(40))),
                new,
            },
        ];
        assert!(
            repo.push_refs_with_lease_with_output("origin", &updates, true)
                .is_err()
        );
        assert_eq!(git(remote.path(), &["rev-parse", "one"]), old.as_ref());
        assert_eq!(git(remote.path(), &["rev-parse", "two"]), old.as_ref());
    }
    #[test]
    fn atomic_publication_creates_tags_and_deletes_branches_under_exact_leases() {
        let d = fixture();
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "--bare"]);
        git(
            d.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(d.path(), &["push", "origin", "main:gone"]);
        git(d.path(), &["fetch", "-q", "origin"]);
        git(
            d.path(),
            &["branch", "-q", "--track", "tracker", "origin/gone"],
        );
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        git(d.path(), &["tag", "-a", "-m", "release", "v1"]);
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let updates = [
            RemoteRefUpdate::Branch {
                branch: "fresh".into(),
                expected: None,
                new: old.clone(),
            },
            RemoteRefUpdate::Tag {
                tag: "v1".into(),
                new: id(git(d.path(), &["rev-parse", "refs/tags/v1"])),
            },
            RemoteRefUpdate::DeleteBranch {
                branch: "gone".into(),
                expected: old.clone(),
            },
        ];

        repo.push_refs_with_lease_with_output("origin", &updates, true)
            .unwrap();

        assert_eq!(git(remote.path(), &["rev-parse", "fresh"]), old.as_ref());
        assert_eq!(
            git(remote.path(), &["rev-parse", "refs/tags/v1"]),
            git(d.path(), &["rev-parse", "refs/tags/v1"])
        );
        assert!(git(remote.path(), &["branch", "--list", "gone"]).is_empty());
        assert!(git(d.path(), &["branch", "-r", "--list", "origin/gone"]).is_empty());
        assert!(
            !git(d.path(), &["config", "--list"]).contains("branch.tracker.merge"),
            "the branch tracking the deleted one is unlinked"
        );
        repo.push_refs_with_lease_with_output("origin", &updates[..2], true)
            .expect("the same branch and tag again are up to date");
        git(d.path(), &["tag", "-f", "-a", "-m", "moved", "v1"]);
        repo.push_refs_with_lease_with_output("origin", &updates[1..2], true)
            .expect("retry still sends the captured tag object");
        let moved = RemoteRefUpdate::Tag {
            tag: "v1".into(),
            new: id(git(d.path(), &["rev-parse", "refs/tags/v1"])),
        };
        assert!(
            repo.push_refs_with_lease_with_output("origin", &[moved], true)
                .is_err(),
            "a different tag already on the remote fails its lease"
        );
    }
    #[test]
    fn recovery_accepts_only_recorded_trees_and_preserves_later_edits() {
        for (autocrlf, refs_committed) in [
            ("false", false),
            ("false", true),
            ("true", false),
            ("true", true),
        ] {
            let d = fixture();
            git(d.path(), &["config", "core.autocrlf", autocrlf]);
            git(d.path(), &["config", "diff.autoRefreshIndex", "false"]);
            let old = id(git(d.path(), &["rev-parse", "HEAD"]));
            git(d.path(), &["checkout", "-b", "prepared"]);
            std::fs::write(d.path().join("file"), "prepared\n").unwrap();
            git(d.path(), &["commit", "-am", "prepared"]);
            let new = id(git(d.path(), &["rev-parse", "HEAD"]));
            git(d.path(), &["checkout", "main"]);
            let update = BranchUpdate {
                update: RefUpdate {
                    reference: "refs/heads/main".into(),
                    expected: Some(old.clone()),
                    new: new.clone(),
                },
                worktrees: vec![d.path().into()],
            };
            if refs_committed {
                git(
                    d.path(),
                    &["update-ref", "refs/heads/main", new.as_ref(), old.as_ref()],
                );
            } else {
                git(
                    d.path(),
                    &["read-tree", "-u", "-m", old.as_ref(), new.as_ref()],
                );
            }
            let recorded_tree = git(d.path(), &["write-tree"]);
            let original_bytes = std::fs::read(d.path().join("file")).unwrap();
            let repo = crate::GixBackend.open(d.path()).unwrap();
            let unsaved_edit = if autocrlf == "true" {
                "later unsaved edit\r\n"
            } else {
                "later unsaved edit\n"
            };
            std::fs::write(d.path().join("file"), unsaved_edit).unwrap();
            assert!(
                repo.recover_branch_updates_with_output(std::slice::from_ref(&update))
                    .is_err()
            );
            assert_eq!(
                std::fs::read_to_string(d.path().join("file")).unwrap(),
                unsaved_edit
            );
            assert_eq!(git(d.path(), &["write-tree"]), recorded_tree);
            assert_eq!(
                git(d.path(), &["rev-parse", "HEAD"]),
                if refs_committed {
                    new.as_ref()
                } else {
                    old.as_ref()
                }
            );
            // Restore the checkout's bytes, including CRLF when configured,
            // while keeping its cached stat information deterministically stale.
            std::fs::write(d.path().join("file"), original_bytes).unwrap();
            crate::test_support::set_file_mtime(
                d.path().join("file"),
                filetime::FileTime::from_unix_time(
                    filetime::FileTime::now().unix_seconds() - 120,
                    0,
                ),
            )
            .unwrap();
            repo.recover_branch_updates_with_output(std::slice::from_ref(&update))
                .unwrap();
            assert_eq!(git(d.path(), &["rev-parse", "HEAD"]), new.as_ref());
            assert!(git(d.path(), &["status", "--porcelain"]).is_empty());
            repo.recover_branch_updates_with_output(&[update]).unwrap();
        }
    }
    #[test]
    fn omitted_checked_out_worktree_rejects_the_whole_transaction() {
        let d = fixture();
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let head = id(git(d.path(), &["rev-parse", "HEAD"]));
        let updates = [
            BranchUpdate {
                update: RefUpdate {
                    reference: "refs/heads/main".into(),
                    expected: Some(head.clone()),
                    new: head.clone(),
                },
                worktrees: Vec::new(),
            },
            BranchUpdate {
                update: RefUpdate {
                    reference: "refs/heads/created".into(),
                    expected: None,
                    new: head,
                },
                worktrees: Vec::new(),
            },
        ];
        assert!(repo.apply_branch_updates_with_output(&updates).is_err());
        assert!(
            !gitcomet_core::test_support::git_fixture::git_command()
                .current_dir(d.path())
                .args(["show-ref", "--verify", "refs/heads/created"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    #[test]
    fn clean_pending_merge_blocks_rebase_and_branch_application() {
        let d = fixture();
        let head = id(git(d.path(), &["rev-parse", "HEAD"]));
        std::fs::write(d.path().join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
        let repo = crate::GixBackend.open(d.path()).unwrap();
        assert!(
            repo.rebase_range_with_output(&RebaseRange {
                onto: head.clone(),
                upstream: head.clone(),
                expected_head: head.clone(),
                preserve_merges: false
            })
            .is_err()
        );
        assert!(
            repo.apply_branch_updates_with_output(&[BranchUpdate {
                update: RefUpdate {
                    reference: "refs/heads/main".into(),
                    expected: Some(head.clone()),
                    new: head
                },
                worktrees: vec![d.path().into()]
            }])
            .is_err()
        );
        assert!(d.path().join(".git/MERGE_HEAD").exists());
    }
    #[test]
    fn unsupported_atomic_push_reports_no_updates_and_allows_explicit_fallback() {
        let d = fixture();
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "--bare"]);
        git(
            remote.path(),
            &["config", "receive.advertiseAtomic", "false"],
        );
        git(
            d.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(d.path(), &["push", "origin", "main:one"]);
        let old = id(git(d.path(), &["rev-parse", "HEAD"]));
        std::fs::write(d.path().join("file"), "new\n").unwrap();
        git(d.path(), &["commit", "-am", "new"]);
        let new = id(git(d.path(), &["rev-parse", "HEAD"]));
        let repo = crate::GixBackend.open(d.path()).unwrap();
        let updates = [RemoteRefUpdate::Branch {
            branch: "one".into(),
            expected: Some(old.clone()),
            new: new.clone(),
        }];
        assert!(
            repo.push_refs_with_lease_with_output("origin", &updates, true)
                .unwrap_err()
                .to_string()
                .contains("does not support --atomic")
        );
        assert_eq!(git(remote.path(), &["rev-parse", "one"]), old.as_ref());
        repo.push_refs_with_lease_with_output("origin", &updates, false)
            .unwrap();
        assert_eq!(git(remote.path(), &["rev-parse", "one"]), new.as_ref());
    }
}
