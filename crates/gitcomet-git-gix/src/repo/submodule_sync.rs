//! Keeping first-level submodules in step with what their parent records:
//! which recorded commits the submodules' remotes lack and pushing them, how
//! far each checkout drifted, and moving checkouts to the recorded commit
//! without losing work in them.

use super::GixRepo;
use crate::util::{
    git_workdir_cmd_for, path_buf_from_git_bytes, push_literal_paths, run_git_background_output,
    run_git_capture, run_git_simple, run_git_with_output, submodule_script_path,
    validate_hex_commit_id, validate_ref_like_arg,
};
use gitcomet_core::commit_identity::CommitIdentity;
use gitcomet_core::domain::{
    CommitId, FileStatus, FileStatusKind, Submodule, SubmoduleDrift, SubmodulePointer,
    SubmoduleStatus, SubmoduleSync, short_commit_id,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::remote_url::RemoteUrlPolicy;
use gitcomet_core::services::{
    CancellationToken, CommandOutput, CommitOperationOutcome, GitHooks, Result,
    SubmoduleTrustDecision,
};
use gitcomet_core::submodule_checkout::{
    SubmoduleCheckoutBlocked, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport,
    SubmoduleCheckoutRisk, SubmoduleFollowReport, SubmodulePointerSnapshot,
};
use rustc_hash::FxHashSet;
use std::path::{Component, Path, PathBuf};

const GITLINK_MODE: &[u8] = b"160000";

impl GixRepo {
    pub(super) fn unpushed_submodule_pointers_impl(
        &self,
        tips: &[CommitId],
    ) -> Result<Vec<SubmodulePointer>> {
        if tips.is_empty() || !self.spec.workdir.join(".gitmodules").is_file() {
            return Ok(Vec::new());
        }
        for tip in tips {
            validate_hex_commit_id(tip)?;
        }
        // Only loaded checkouts can be asked what their remote has, and the
        // pathspec keeps Git from diffing every outgoing commit's whole tree.
        let loaded =
            super::submodules::loaded_submodule_paths(&self.reopen_repo()?, &self.spec.workdir)?;
        if loaded.is_empty() {
            return Ok(Vec::new());
        }
        let mut cmd = self.git_workdir_cmd();
        // `log.showSignature` would print verification text into the
        // NUL-separated fields and hide the pointer a signed commit records.
        // A merge's own pointer, such as one picked to resolve a conflict,
        // shows only in its diff against the first parent.
        cmd.arg("log")
            .arg("--no-show-signature")
            .arg("--format=")
            .arg("--raw")
            .arg("--diff-merges=first-parent")
            .arg("--no-abbrev")
            .arg("-z")
            .arg("--no-renames")
            .args(tips.iter().map(AsRef::as_ref))
            .arg("--not")
            .arg("--remotes");
        push_literal_paths(&mut cmd, &loaded);
        // The push's own cancellation reaches this through its operation.
        let output = run_git_background_output(
            cmd,
            "git log --raw --not --remotes",
            &CancellationToken::new(),
        )?;
        if !output.status.success() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "could not list the commits to push: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))));
        }
        let mut newest: Vec<SubmodulePointer> = Vec::new();
        for pointer in parse_raw_gitlinks(&output.stdout) {
            if newest.iter().all(|seen| seen.path != pointer.path) {
                newest.push(pointer);
            }
        }
        let mut unpushed = Vec::new();
        for pointer in newest {
            let workdir = self.spec.workdir.join(&pointer.path);
            if !commit_exists(&workdir, &pointer.commit) {
                continue;
            }
            if !commit_on_remote(&workdir, &pointer.commit)? {
                unpushed.push(pointer);
            }
        }
        Ok(unpushed)
    }

    pub(super) fn push_submodule_commit_with_output_impl(
        &self,
        pointer: &SubmodulePointer,
    ) -> Result<CommandOutput> {
        validate_submodule_path(&pointer.path)?;
        validate_hex_commit_id(&pointer.commit)?;
        let workdir = self.spec.workdir.join(&pointer.path);
        let mut refs = git_workdir_cmd_for(&workdir);
        refs.arg("for-each-ref")
            .arg("--format=%(HEAD)%00%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)")
            .arg(format!("--contains={}", pointer.commit.as_ref()))
            .arg("refs/heads");
        let output = run_git_background_output(
            refs,
            "git for-each-ref --contains refs/heads",
            &CancellationToken::new(),
        )?;
        let branches = if output.status.success() {
            parse_branches_with_upstream(&output.stdout)
        } else {
            Vec::new()
        };
        let Some(branch) = branches
            .iter()
            .find(|branch| branch.current)
            .or_else(|| branches.first())
        else {
            return Err(Error::new(ErrorKind::Backend(format!(
                "No branch with an upstream in {} holds {}. Put the commit on a branch there, set its upstream and push it.",
                pointer.path.display(),
                short_commit_id(pointer.commit.as_ref())
            ))));
        };
        validate_ref_like_arg(&branch.remote, "remote name")?;
        validate_ref_like_arg(&branch.refname, "branch name")?;
        validate_ref_like_arg(&branch.remote_ref, "branch name")?;
        let mut push = git_workdir_cmd_for(&workdir);
        push.arg("push")
            .arg("--")
            .arg(&branch.remote)
            .arg(format!("{}:{}", branch.refname, branch.remote_ref));
        run_git_with_output(push, "git push")
    }

    pub(super) fn record_submodule_commit_impl(
        &self,
        path: &Path,
        message: &str,
        identity: Option<&CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        self.commit_submodule_only(path, SubmoduleRecord::New(message), identity, hooks)
    }

    pub(super) fn amend_submodule_record_impl(
        &self,
        path: &Path,
        expected_head: &CommitId,
        identity: Option<&CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        if self.head_commit_id_impl()?.as_ref() != Some(expected_head) {
            return Err(Error::new(ErrorKind::Backend(format!(
                "HEAD moved since {} was recorded at {}. Stage {} and commit to record it again.",
                path.display(),
                short_commit_id(expected_head.as_ref()),
                path.display()
            ))));
        }
        self.commit_submodule_only(path, SubmoduleRecord::Amend, identity, hooks)
    }

    /// `git commit --only <path>`: the submodule as checked out, and nothing
    /// else that is staged.
    fn commit_submodule_only(
        &self,
        path: &Path,
        record: SubmoduleRecord<'_>,
        identity: Option<&CommitIdentity>,
        hooks: GitHooks,
    ) -> Result<CommitOperationOutcome> {
        validate_submodule_path(path)?;
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("commit");
        match record {
            SubmoduleRecord::New(message) => cmd.arg("-m").arg(message),
            SubmoduleRecord::Amend => cmd.arg("--amend").arg("--no-edit"),
        };
        if let Some(identity) = identity {
            identity.apply(&mut cmd)?;
        }
        if hooks.skipped() {
            cmd.arg("--no-verify");
        }
        cmd.arg("--only");
        push_literal_paths(&mut cmd, &[path.to_path_buf()]);
        self.with_commit_outcome(|| run_git_simple(cmd, "git commit --only"))
    }
}

enum SubmoduleRecord<'a> {
    New(&'a str),
    /// Keeps the commit's message.
    Amend,
}

/// What a discard does with one first-level gitlink among its paths.
enum GitlinkDiscard {
    /// The pointer goes back to `target`, and the checkout follows.
    Restore(GitlinkRestore),
    /// The plain discard handles it, such as a gitlink new in the index.
    Plain,
    /// Nothing to discard.
    Unchanged,
}

struct GitlinkRestore {
    /// The staged pointer goes back to HEAD's, so the index is reset first.
    unstage: bool,
    target: CommitId,
    row: Submodule,
}

/// Decides what discarding a gitlink does, as `git checkout -- <file>` would
/// for a file: a change in the checkout goes back to the index pointer and
/// keeps what is staged; only a staged change alone takes the index back to
/// HEAD's pointer.
fn route_gitlink_discard(
    row: &Submodule,
    staged: Option<FileStatusKind>,
    unstaged: Option<FileStatusKind>,
    head_pointer: impl FnOnce() -> Result<Option<CommitId>>,
) -> Result<GitlinkDiscard> {
    if row.status == SubmoduleStatus::MergeConflict
        || staged == Some(FileStatusKind::Conflicted)
        || unstaged == Some(FileStatusKind::Conflicted)
    {
        return Err(Error::new(ErrorKind::Backend(
            "Cannot discard changes for conflicted submodules.".to_string(),
        )));
    }
    // A staged removal leaves an untracked checkout, with no index pointer
    // to go back to.
    let checkout_changed = unstaged.is_some_and(|kind| kind != FileStatusKind::Untracked);
    let to_index = checkout_changed || staged.is_none() && unstaged.is_some();
    Ok(match staged {
        None if unstaged.is_none() => GitlinkDiscard::Unchanged,
        Some(FileStatusKind::Added) if !checkout_changed => GitlinkDiscard::Plain,
        _ if to_index => GitlinkDiscard::Restore(GitlinkRestore {
            unstage: false,
            target: row.recorded_head.clone(),
            row: row.clone(),
        }),
        _ => match head_pointer()? {
            Some(target) => GitlinkDiscard::Restore(GitlinkRestore {
                unstage: true,
                target,
                row: row.clone(),
            }),
            None => GitlinkDiscard::Plain,
        },
    })
}

/// What one checkout kept before it moved.
#[derive(Default)]
struct CheckedOut {
    stashed: bool,
    kept_on_branch: Option<String>,
    moved: bool,
}

fn add_to_report(
    report: &mut SubmoduleCheckoutReport,
    path: &Path,
    target: &CommitId,
    done: CheckedOut,
) {
    if done.stashed {
        report.stashed.push(path.to_path_buf());
    }
    if let Some(branch) = done.kept_on_branch {
        report.kept_on_branch.push((path.to_path_buf(), branch));
    }
    if done.moved {
        report.checked_out.push(SubmodulePointer {
            path: path.to_path_buf(),
            commit: target.clone(),
        });
    }
}

impl GixRepo {
    pub(super) fn discard_worktree_changes_with_submodules_impl(
        &self,
        paths: &[&Path],
        policy: SubmoduleCheckoutPolicy,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<SubmoduleCheckoutReport> {
        if paths.is_empty() {
            return Ok(SubmoduleCheckoutReport::default());
        }
        let rows = self.submodule_rows_impl()?;
        let first_level = |path: &Path| rows.iter().find(|row| !row.nested && row.path == path);
        if !paths.iter().any(|path| first_level(path).is_some()) {
            return self
                .discard_worktree_changes_impl(paths)
                .map(|()| SubmoduleCheckoutReport::default());
        }
        let (restores, plain) = self.route_discard(paths, first_level)?;
        let risks = if policy == SubmoduleCheckoutPolicy::KeepCheckout {
            Vec::new()
        } else {
            self.checkout_risks(
                restores
                    .iter()
                    .map(|restore| (&restore.row, &restore.target)),
            )?
        };
        if policy == SubmoduleCheckoutPolicy::Guarded && !risks.is_empty() {
            return Err(blocked(risks));
        }
        if !plain.is_empty() {
            self.discard_worktree_changes_impl(&plain)?;
        }
        // One submodule that fails does not stop the rest, and what the
        // others already stashed or kept on a branch is still reported.
        let mut report = SubmoduleCheckoutReport::default();
        for restore in restores {
            let path = restore.row.path.clone();
            if let Err(error) =
                self.restore_gitlink(restore, policy, &risks, remote_url_policy, &mut report)
            {
                report.failed.push((path, error.to_string()));
            }
        }
        Ok(report)
    }

    fn restore_gitlink(
        &self,
        GitlinkRestore {
            unstage,
            target,
            row,
        }: GitlinkRestore,
        policy: SubmoduleCheckoutPolicy,
        risks: &[SubmoduleCheckoutRisk],
        remote_url_policy: RemoteUrlPolicy,
        report: &mut SubmoduleCheckoutReport,
    ) -> Result<()> {
        if unstage {
            let mut reset = self.git_workdir_cmd();
            reset.arg("reset").arg("-q").arg("--");
            push_literal_paths(&mut reset, [&row.path]);
            run_git_simple(reset, "git reset")?;
        }
        if policy == SubmoduleCheckoutPolicy::KeepCheckout {
            return Ok(());
        }
        if row.checked_out_head.is_some() {
            let risk = risks.iter().find(|risk| risk.path == row.path);
            let done = self.check_out_submodule_at(&row, &target, risk)?;
            add_to_report(report, &row.path, &target, done);
        } else if row.status == SubmoduleStatus::NotInitialized {
            match self.load_restored_submodule(&row.path, remote_url_policy)? {
                Some(pointer) => report.checked_out.push(pointer),
                None => report.not_loaded.push(row.path),
            }
        }
        Ok(())
    }

    /// Splits `paths` into the gitlinks a discard restores and the paths the
    /// plain discard handles.
    fn route_discard<'a>(
        &self,
        paths: &[&'a Path],
        first_level: impl Fn(&Path) -> Option<&'a Submodule>,
    ) -> Result<(Vec<GitlinkRestore>, Vec<&'a Path>)>
    where
        Submodule: 'a,
    {
        let status = self.status_impl()?;
        let repo = self.reopen_repo()?;
        let kind_in = |entries: &[FileStatus], path: &Path| {
            entries
                .iter()
                .find(|entry| entry.path == path)
                .map(|entry| entry.kind)
        };
        let mut restores = Vec::new();
        let mut plain = Vec::new();
        for path in paths.iter().copied() {
            let Some(row) = first_level(path) else {
                plain.push(path);
                continue;
            };
            match route_gitlink_discard(
                row,
                kind_in(&status.staged, path),
                kind_in(&status.unstaged, path),
                || super::submodules::head_gitlink_commit_id(&repo, path),
            )? {
                GitlinkDiscard::Restore(restore) => restores.push(restore),
                GitlinkDiscard::Plain => plain.push(path),
                GitlinkDiscard::Unchanged => {}
            }
        }
        Ok((restores, plain))
    }

    /// Loads a submodule whose pointer a discard restored when its source
    /// needs no approval; `None` when it does.
    fn load_restored_submodule(
        &self,
        path: &Path,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<Option<SubmodulePointer>> {
        match self.check_submodule_load_trust_impl(path, remote_url_policy)? {
            SubmoduleTrustDecision::Prompt { .. } => Ok(None),
            SubmoduleTrustDecision::Proceed => {
                self.load_submodule_with_output_impl(path, &[], remote_url_policy)?;
                Ok(self
                    .submodule_rows_impl()?
                    .into_iter()
                    .find(|row| !row.nested && row.path == path)
                    .map(|row| SubmodulePointer {
                        path: row.path,
                        commit: row.recorded_head,
                    }))
            }
        }
    }

    pub(super) fn update_submodule_to_recorded_impl(
        &self,
        path: &Path,
        policy: SubmoduleCheckoutPolicy,
    ) -> Result<SubmoduleCheckoutReport> {
        let Some(row) = self
            .submodule_rows_impl()?
            .into_iter()
            .find(|row| !row.nested && row.path == path)
        else {
            return Err(Error::new(ErrorKind::Backend(format!(
                "'{}' is not a submodule of this repository",
                path.display()
            ))));
        };
        if row.checked_out_head.is_none() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Submodule '{}' is not loaded. Load it first.",
                path.display()
            ))));
        }
        let mut report = SubmoduleCheckoutReport::default();
        if policy == SubmoduleCheckoutPolicy::KeepCheckout {
            return Ok(report);
        }
        let target = row.recorded_head.clone();
        let risk = self.checkout_risks([(&row, &target)])?.pop();
        if policy == SubmoduleCheckoutPolicy::Guarded
            && let Some(risk) = risk
        {
            return Err(blocked(vec![risk]));
        }
        let done = self.check_out_submodule_at(&row, &target, risk.as_ref())?;
        add_to_report(&mut report, &row.path, &target, done);
        Ok(report)
    }

    pub(super) fn submodule_pointer_snapshot_impl(
        &self,
    ) -> Result<Option<SubmodulePointerSnapshot>> {
        if !self.spec.workdir.join(".gitmodules").is_file() {
            return Ok(None);
        }
        if self
            .reopen_repo()?
            .config_snapshot()
            .boolean("submodule.recurse")
            == Some(true)
        {
            return Ok(None);
        }
        // Uncommitted work inside is checked after the operation, only for
        // the submodules whose pointer moved.
        let in_sync: Vec<SubmodulePointer> = self
            .submodule_rows_impl()?
            .into_iter()
            .filter(|row| !row.nested && row.status == SubmoduleStatus::UpToDate)
            .map(|row| SubmodulePointer {
                path: row.path,
                commit: row.recorded_head,
            })
            .collect();
        Ok((!in_sync.is_empty()).then_some(SubmodulePointerSnapshot { in_sync }))
    }

    pub(super) fn follow_submodule_pointers_impl(
        &self,
        snapshot: &SubmodulePointerSnapshot,
    ) -> Result<SubmoduleFollowReport> {
        let moved: Vec<Submodule> = self
            .submodule_rows_impl()?
            .into_iter()
            .filter(|row| {
                !row.nested
                    && snapshot.in_sync.iter().any(|before| {
                        before.path == row.path
                            && row.recorded_head != before.commit
                            && row.checked_out_head.as_ref() == Some(&before.commit)
                    })
            })
            .collect();
        let mut report = SubmoduleFollowReport::default();
        if moved.is_empty() {
            return Ok(report);
        }
        let changed =
            paths_with_inner_changes(&self.spec.workdir, moved.iter(), &CancellationToken::new())?;
        for row in moved {
            let pointer = SubmodulePointer {
                path: row.path.clone(),
                commit: row.recorded_head.clone(),
            };
            if changed.contains(&row.path) {
                report.left_with_changes.push(pointer);
                continue;
            }
            // One submodule that cannot follow (its new commit cannot be
            // fetched, say) does not stop the rest.
            match self.check_out_submodule_at(&row, &pointer.commit, None) {
                Ok(_) => report.checked_out.push(pointer),
                Err(error) => report.failed.push((pointer, error.to_string())),
            }
        }
        Ok(report)
    }

    /// What checking each row out at its target could lose, for the rows
    /// where that is anything.
    fn checkout_risks<'a>(
        &self,
        moves: impl IntoIterator<Item = (&'a Submodule, &'a CommitId)>,
    ) -> Result<Vec<SubmoduleCheckoutRisk>> {
        let moves: Vec<(&Submodule, &CommitId)> = moves
            .into_iter()
            .filter(|(row, _)| row.checked_out_head.is_some())
            .collect();
        if moves.is_empty() {
            return Ok(Vec::new());
        }
        let changed = paths_with_inner_changes(
            &self.spec.workdir,
            moves.iter().map(|(row, _)| *row),
            &CancellationToken::new(),
        )?;
        Ok(moves
            .into_iter()
            .filter_map(|(row, target)| {
                let checked_out = row.checked_out_head.clone()?;
                let has_inner_changes = changed.contains(&row.path);
                // A commit whose refs cannot be read counts as unreferenced,
                // so the guard keeps it on a branch rather than risk losing it.
                let unreferenced = checked_out != *target
                    && !commit_is_referenced(&self.spec.workdir.join(&row.path), &checked_out)
                        .unwrap_or(false);
                (has_inner_changes || unreferenced).then(|| SubmoduleCheckoutRisk {
                    path: row.path.clone(),
                    checked_out,
                    target: target.clone(),
                    has_inner_changes,
                    unreferenced,
                })
            })
            .collect())
    }

    /// Keeps whatever `risk` names, then detaches the submodule at `target`.
    fn check_out_submodule_at(
        &self,
        row: &Submodule,
        target: &CommitId,
        risk: Option<&SubmoduleCheckoutRisk>,
    ) -> Result<CheckedOut> {
        let submodule_workdir = self.spec.workdir.join(&row.path);
        let moves = row.checked_out_head.as_ref() != Some(target);
        // Read before anything is kept, so the answer does not depend on
        // what the stash below takes out of the checkout.
        let target_fetched = !moves || commit_exists(&submodule_workdir, target);
        let mut done = CheckedOut::default();
        if risk.is_some_and(|risk| risk.has_inner_changes) {
            done.stashed = self.stash_for_checkout(&submodule_workdir, target)?;
        }
        if let Some(risk) = risk.filter(|risk| risk.unreferenced) {
            match keep_on_branch(&submodule_workdir, &risk.checked_out) {
                Ok(branch) => done.kept_on_branch = Some(branch),
                Err(error) => {
                    return Err(give_back_stash(
                        &submodule_workdir,
                        &row.path,
                        done.stashed,
                        error,
                    ));
                }
            }
        }
        if !moves {
            return Ok(done);
        }
        let moved = if target_fetched {
            let mut checkout = git_workdir_cmd_for(&submodule_workdir);
            checkout
                .arg("checkout")
                .arg("-q")
                .arg("--detach")
                .arg(target.as_ref())
                .arg("--");
            run_git_simple(checkout, "git checkout --detach")
        } else {
            // Not fetched yet: Git fetches it the way `submodule update`
            // does, still without forcing over local changes.
            let mut update = self.git_workdir_cmd();
            update
                .arg("submodule")
                .arg("update")
                .arg("--checkout")
                .arg("--");
            push_literal_paths(&mut update, [submodule_script_path(&row.path)]);
            run_git_simple(update, "git submodule update --checkout")
        };
        // The checkout stayed where it was, so the changes kept for the move
        // go back into it rather than wait in a stash.
        moved
            .map_err(|error| give_back_stash(&submodule_workdir, &row.path, done.stashed, error))?;
        done.moved = true;
        Ok(done)
    }

    /// Stashes the submodule's changes; whether a new entry was made, since
    /// `stash push` saves nothing for changes it ignores (inside a nested
    /// submodule, say) and only a new entry may be popped back.
    fn stash_for_checkout(&self, submodule_workdir: &Path, target: &CommitId) -> Result<bool> {
        let parent = self
            .spec
            .workdir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.spec.workdir.display().to_string());
        let mut stash = git_workdir_cmd_for(submodule_workdir);
        stash.arg("stash").arg("push").arg("-m").arg(format!(
            "Before checking out {} to match {parent}",
            short_commit_id(target.as_ref())
        ));
        let before = stash_tip(submodule_workdir);
        run_git_simple(stash, "git stash push")?;
        Ok(stash_tip(submodule_workdir) != before)
    }
}

/// Keeps `commit` on a new branch in the submodule; returns its name.
fn keep_on_branch(submodule_workdir: &Path, commit: &CommitId) -> Result<String> {
    let branch = format!(
        "{}/kept-{}",
        gitcomet_core::identity::current().executable_name(),
        short_commit_id(commit.as_ref())
    );
    let mut keep = git_workdir_cmd_for(submodule_workdir);
    keep.arg("branch")
        .arg("--")
        .arg(&branch)
        .arg(commit.as_ref());
    run_git_simple(keep, "git branch")?;
    Ok(branch)
}

fn blocked(risks: Vec<SubmoduleCheckoutRisk>) -> Error {
    Error::new(ErrorKind::SubmoduleCheckoutBlocked(
        SubmoduleCheckoutBlocked(risks),
    ))
}

/// After a checkout that failed once this call had stashed the submodule's
/// changes: pops them back, or, when that fails too, says where they are.
fn give_back_stash(workdir: &Path, path: &Path, stashed: bool, error: Error) -> Error {
    if !stashed {
        return error;
    }
    let mut pop = git_workdir_cmd_for(workdir);
    pop.arg("stash").arg("pop").arg("-q").arg("--index");
    match run_git_simple(pop, "git stash pop") {
        Ok(()) => error,
        Err(pop_error) => Error::new(ErrorKind::Backend(format!(
            "{error}. The changes in {} stay in its stash (stash@{{0}}): putting them back failed: {pop_error}",
            path.display()
        ))),
    }
}

/// The newest stash entry's commit, if the repository has one.
fn stash_tip(workdir: &Path) -> Option<String> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("rev-parse")
        .arg("-q")
        .arg("--verify")
        .arg("refs/stash");
    run_git_capture(cmd, "git rev-parse refs/stash").ok()
}

/// Whether a branch, remote-tracking branch or tag holds `commit`.
fn commit_is_referenced(workdir: &Path, commit: &CommitId) -> Result<bool> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("for-each-ref")
        .arg("--count=1")
        .arg("--format=%(refname)")
        .arg(format!("--contains={}", commit.as_ref()))
        .arg("refs/heads")
        .arg("refs/remotes")
        .arg("refs/tags");
    let output = run_git_background_output(
        cmd,
        "git for-each-ref --contains",
        &CancellationToken::new(),
    )?;
    if !output.status.success() {
        return Err(Error::new(ErrorKind::Backend(
            "could not read which refs hold the submodule commit".into(),
        )));
    }
    Ok(!output.stdout.trim_ascii().is_empty())
}

/// Fills the sync facts of the loaded first-level rows of a listing of the
/// repository checked out at `workdir`.
pub(super) fn fill_first_level_sync_facts(
    workdir: &Path,
    rows: &mut [Submodule],
    cancellation: &CancellationToken,
) -> Result<()> {
    for row in rows.iter_mut().filter(|row| !row.nested) {
        cancellation.check_cancelled()?;
        let Some(checked_out) = row.checked_out_head.as_ref() else {
            continue;
        };
        let drift = commit_drift(
            &workdir.join(&row.path),
            &row.recorded_head,
            checked_out,
            cancellation,
        )?;
        // Inner changes come from the parent's status, which the store reads
        // anyway, rather than a second `git status` here.
        row.sync = Some(SubmoduleSync {
            drift,
            has_inner_changes: false,
        });
    }
    Ok(())
}

/// The loaded first-level submodules among `rows` with uncommitted changes
/// to tracked files inside.
fn paths_with_inner_changes<'a>(
    workdir: &Path,
    rows: impl Iterator<Item = &'a Submodule>,
    cancellation: &CancellationToken,
) -> Result<FxHashSet<PathBuf>> {
    let paths: Vec<PathBuf> = rows
        .filter(|row| !row.nested && row.checked_out_head.is_some())
        .map(|row| row.path.clone())
        .collect();
    if paths.is_empty() {
        return Ok(FxHashSet::default());
    }
    Ok(inner_change_flags(workdir, &paths, cancellation)?
        .into_iter()
        .filter_map(|(path, changed)| changed.then_some(path))
        .collect())
}

/// Which of `paths` have uncommitted changes to tracked files inside, per the
/// parent's `git status` submodule field (`S.M.`). Untracked files are left
/// out, as a commit or stash would leave them. `submodule.<name>.ignore` does
/// not apply: the sidebar shows those changes, and the guard must not move a
/// checkout over them.
fn inner_change_flags(
    workdir: &Path,
    paths: &[PathBuf],
    cancellation: &CancellationToken,
) -> Result<Vec<(PathBuf, bool)>> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain=v2")
        .arg("-z")
        .arg("--untracked-files=no")
        .arg("--ignore-submodules=none")
        .arg("--");
    push_literal_paths(&mut cmd, paths);
    let output = run_git_background_output(cmd, "git status --porcelain=v2", cancellation)?;
    if !output.status.success() {
        // The checkout guard must not read "no changes" from a failed status.
        return Err(Error::new(ErrorKind::Backend(format!(
            "could not read the submodules' status: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))));
    }
    let mut flags = Vec::new();
    let mut records = output.stdout.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        match record.first() {
            Some(b'1') => flags.extend(parse_submodule_record(record, ORDINARY_PATH_FIELD)),
            Some(b'2') => {
                flags.extend(parse_submodule_record(record, RENAMED_PATH_FIELD));
                // A rename record's original path follows as its own field.
                records.next();
            }
            _ => {}
        }
    }
    Ok(flags)
}

/// `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`.
const ORDINARY_PATH_FIELD: usize = 8;
/// A rename record has its score before the path.
const RENAMED_PATH_FIELD: usize = 9;

/// The path and whether the submodule field reports changes to tracked
/// files inside it.
fn parse_submodule_record(record: &[u8], path_field: usize) -> Option<(PathBuf, bool)> {
    let mut fields = record.splitn(path_field + 1, |byte| *byte == b' ');
    let changes = super::status::submodule_changes_field(fields.nth(2)?)?;
    let path = fields.nth(path_field - 3)?;
    let inner = changes.tracked_changes;
    path_buf_from_git_bytes(path, "submodule status path")
        .ok()
        .map(|path| (path, inner))
}

/// Commits `checked_out` has that `recorded` lacks, and the reverse, counted
/// in the submodule. `None` when either commit is missing there.
fn commit_drift(
    submodule_workdir: &Path,
    recorded: &CommitId,
    checked_out: &CommitId,
    cancellation: &CancellationToken,
) -> Result<Option<SubmoduleDrift>> {
    if recorded == checked_out {
        return Ok(Some(SubmoduleDrift::default()));
    }
    let mut cmd = git_workdir_cmd_for(submodule_workdir);
    cmd.arg("rev-list")
        .arg("--left-right")
        .arg("--count")
        .arg(format!("{}...{}", checked_out.as_ref(), recorded.as_ref()))
        .arg("--");
    let output = run_git_background_output(cmd, "git rev-list --left-right --count", cancellation)?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(parse_left_right_counts(&output.stdout))
}

fn parse_left_right_counts(stdout: &[u8]) -> Option<SubmoduleDrift> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut counts = text.split_ascii_whitespace();
    let ahead = counts.next()?.parse().ok()?;
    let behind = counts.next()?.parse().ok()?;
    Some(SubmoduleDrift { ahead, behind })
}

/// A gitlink path stays inside the parent's working tree.
fn validate_submodule_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(Error::new(ErrorKind::Backend(format!(
            "invalid submodule path: {}",
            path.display()
        ))));
    }
    Ok(())
}

/// Each gitlink a `git log --raw -z` adds or moves, newest first.
fn parse_raw_gitlinks(stdout: &[u8]) -> Vec<SubmodulePointer> {
    let mut gitlinks = Vec::new();
    let mut fields = stdout.split(|byte| *byte == 0);
    while let Some(meta) = fields.next() {
        let meta = meta.trim_ascii_start();
        let Some(meta) = meta.strip_prefix(b":") else {
            continue;
        };
        let Some(path) = fields.next() else {
            break;
        };
        let parts: Vec<&[u8]> = meta.split(|byte| *byte == b' ').collect();
        let [_, new_mode, _, new_id, status] = parts.as_slice() else {
            continue;
        };
        if *new_mode != GITLINK_MODE || status.first() == Some(&b'D') {
            continue;
        }
        let Ok(id) = std::str::from_utf8(new_id) else {
            continue;
        };
        let Ok(path) = path_buf_from_git_bytes(path, "git log --raw path") else {
            continue;
        };
        gitlinks.push(SubmodulePointer {
            path,
            commit: CommitId(id.into()),
        });
    }
    gitlinks
}

/// Whether the submodule's remote has `commit`: a remote-tracking branch
/// contains it, or a tag containing it is on a remote at the same object. A
/// local tag alone may never have been pushed.
fn commit_on_remote(workdir: &Path, commit: &CommitId) -> Result<bool> {
    if !refs_containing(workdir, commit, "refs/remotes")?.is_empty() {
        return Ok(true);
    }
    let tags = refs_containing(workdir, commit, "refs/tags")?;
    if tags.is_empty() {
        return Ok(false);
    }
    for remote in remote_names(workdir)? {
        // A remote that cannot be asked proves nothing; the prompt asks.
        if remote_tags(workdir, &remote)
            .is_some_and(|on_remote| tags.iter().any(|tag| on_remote.contains(tag)))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The refs under `prefix` that contain `commit`, as (name, object id).
fn refs_containing(
    workdir: &Path,
    commit: &CommitId,
    prefix: &str,
) -> Result<Vec<(String, String)>> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("for-each-ref")
        .arg("--format=%(refname)%00%(objectname)")
        .arg(format!("--contains={}", commit.as_ref()))
        .arg(prefix);
    let output = run_git_background_output(
        cmd,
        "git for-each-ref --contains",
        &CancellationToken::new(),
    )?;
    if !output.status.success() {
        return Ok(Vec::new());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (name, id) = line.split_once('\0')?;
            Some((name.to_string(), id.to_string()))
        })
        .collect())
}

fn remote_names(workdir: &Path) -> Result<Vec<String>> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("remote");
    let output = run_git_background_output(cmd, "git remote", &CancellationToken::new())?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect())
}

/// The tags `remote` has, as (name, object id), or `None` when it cannot be
/// asked.
fn remote_tags(workdir: &Path, remote: &str) -> Option<Vec<(String, String)>> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("ls-remote")
        .arg("--tags")
        .arg("--refs")
        .arg("--")
        .arg(remote);
    let output =
        run_git_background_output(cmd, "git ls-remote --tags", &CancellationToken::new()).ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (id, name) = line.split_once('\t')?;
                Some((name.trim().to_string(), id.trim().to_string()))
            })
            .collect(),
    )
}

fn commit_exists(workdir: &Path, commit: &CommitId) -> bool {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("cat-file")
        .arg("-e")
        .arg(format!("{}^{{commit}}", commit.as_ref()));
    run_git_background_output(cmd, "git cat-file -e", &CancellationToken::new())
        .is_ok_and(|output| output.status.success())
}

/// A local branch with an upstream, from `for-each-ref` with the format
/// `%(HEAD)%00%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)`.
#[derive(Debug, Eq, PartialEq)]
struct BranchWithUpstream {
    current: bool,
    refname: String,
    remote: String,
    remote_ref: String,
}

fn parse_branches_with_upstream(stdout: &[u8]) -> Vec<BranchWithUpstream> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let current = fields.next()? == "*";
            let refname = fields.next()?;
            let remote = fields.next()?;
            let remote_ref = fields.next()?;
            // A branch tracking a local branch (`.`) has no remote to push
            // to: pushing it would only move that local branch.
            (!remote.is_empty() && remote != "." && !remote_ref.is_empty()).then(|| {
                BranchWithUpstream {
                    current,
                    refname: refname.to_string(),
                    remote: remote.to_string(),
                    remote_ref: remote_ref.to_string(),
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_without_a_remote_upstream_cannot_be_pushed_to_one() {
        let stdout = b"*\0refs/heads/main\0\0\n \0refs/heads/local\0.\0refs/heads/main\n \0refs/heads/topic\0origin\0refs/heads/topic\n";
        assert_eq!(
            parse_branches_with_upstream(stdout),
            vec![BranchWithUpstream {
                current: false,
                refname: "refs/heads/topic".into(),
                remote: "origin".into(),
                remote_ref: "refs/heads/topic".into(),
            }]
        );
    }

    #[test]
    fn raw_gitlinks_keep_added_and_moved_pointers_only() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let z = "0".repeat(40);
        let raw = format!(
            ":160000 160000 {a} {b} M\0mods/child\0:100644 100644 {a} {b} M\0README\0:000000 160000 {z} {a} A\0libs/new\0:160000 000000 {a} {z} D\0libs/gone\0"
        );
        let pointer = |path: &str, id: &str| SubmodulePointer {
            path: PathBuf::from(path),
            commit: CommitId(id.into()),
        };
        assert_eq!(
            parse_raw_gitlinks(raw.as_bytes()),
            vec![pointer("mods/child", &b), pointer("libs/new", &a)]
        );
    }

    #[test]
    fn submodule_paths_outside_the_worktree_are_refused() {
        assert!(validate_submodule_path(Path::new("mods/child")).is_ok());
        for path in ["", "../elsewhere", "/abs/path", "mods/../../x"] {
            assert!(validate_submodule_path(Path::new(path)).is_err(), "{path}");
        }
    }

    #[test]
    fn submodule_records_report_changes_to_tracked_files_only() {
        let modified = b"1 .M SCM. 160000 160000 160000 aaaa bbbb fixtures/syntax test";
        assert_eq!(
            parse_submodule_record(modified, ORDINARY_PATH_FIELD),
            Some((PathBuf::from("fixtures/syntax test"), true))
        );
        let untracked = b"1 .M S..U 160000 160000 160000 aaaa bbbb vendor/lib";
        assert_eq!(
            parse_submodule_record(untracked, ORDINARY_PATH_FIELD),
            Some((PathBuf::from("vendor/lib"), false))
        );
        let moved_only = b"1 .M SC.. 160000 160000 160000 aaaa bbbb vendor/lib";
        assert_eq!(
            parse_submodule_record(moved_only, ORDINARY_PATH_FIELD),
            Some((PathBuf::from("vendor/lib"), false))
        );
        let renamed = b"2 R. S.M. 160000 160000 160000 aaaa bbbb R100 libs/new";
        assert_eq!(
            parse_submodule_record(renamed, RENAMED_PATH_FIELD),
            Some((PathBuf::from("libs/new"), true))
        );
        let plain_file = b"1 .M N... 100644 100644 100644 aaaa bbbb src/main.rs";
        assert_eq!(
            parse_submodule_record(plain_file, ORDINARY_PATH_FIELD),
            None
        );
    }

    #[test]
    fn left_right_counts_read_ahead_then_behind() {
        assert_eq!(
            parse_left_right_counts(b"2\t1\n"),
            Some(SubmoduleDrift {
                ahead: 2,
                behind: 1
            })
        );
        assert_eq!(parse_left_right_counts(b"garbage"), None);
    }
}
