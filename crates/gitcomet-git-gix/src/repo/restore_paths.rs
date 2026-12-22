//! "Restore to this commit": files as a commit has them, written to the
//! worktree only.

use super::GixRepo;
use super::apply_change::{PATHS_PER_COMMAND, repo_path_bytes};
use super::discard::checkout_blocker;
use super::history::peel_commit;
use super::patch::write_pathspec_file;
use crate::util::{
    describe_path_list, disable_fsmonitor, path_buf_from_git_bytes, push_literal_paths,
    push_literal_pathspec_file, run_git_capture_bytes_cancellable, run_git_with_output,
    validate_hex_commit_id,
};
use gitcomet_core::domain::{CommitId, RestorePathsLosses, RestorePathsTarget};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{
    CancellationToken, CommandOutput, RESTORE_PATHS_UNCHANGED_SENTINEL, Result,
};
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};

const GITLINK_MODE: &str = "160000";

/// What a tree or the index holds under some paths.
#[derive(Default)]
struct Listing {
    files: FxHashSet<PathBuf>,
    submodules: FxHashSet<PathBuf>,
    conflicted: FxHashSet<PathBuf>,
    /// Marked assume-unchanged or skip-worktree. Git reports no edits in
    /// these, yet a restore overwrites them.
    flagged: FxHashSet<PathBuf>,
}

/// A restore that can go ahead once its losses are agreed to.
struct RestorePlan {
    commit: String,
    /// The requested paths in the commit or the worktree. The others have
    /// nothing to restore, and Git refuses a pathspec matching nothing.
    paths: Vec<PathBuf>,
    losses: RestorePathsLosses,
    unchanged: bool,
}

fn restore_error(message: String) -> Error {
    Error::new(ErrorKind::Backend(message))
}

fn sorted(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = paths.into_iter().collect();
    paths.sort_unstable();
    paths
}

fn describe_paths(paths: impl IntoIterator<Item = PathBuf>) -> String {
    let names: Vec<String> = sorted(paths)
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    describe_path_list(&names)
}

/// What `losses` takes away that `agreed` leaves out.
fn not_agreed(losses: &RestorePathsLosses, agreed: &RestorePathsLosses) -> FxHashSet<PathBuf> {
    let extra = |now: &[PathBuf], shown: &[PathBuf]| {
        let shown: FxHashSet<&PathBuf> = shown.iter().collect();
        now.iter()
            .filter(|path| !shown.contains(path))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut paths = extra(&losses.removed, &agreed.removed);
    paths.extend(extra(&losses.overwritten, &agreed.overwritten));
    paths.into_iter().collect()
}

impl GixRepo {
    pub(super) fn preview_restore_paths_impl(
        &self,
        commit_id: &CommitId,
        paths: &[PathBuf],
        cancellation: &CancellationToken,
    ) -> Result<Option<RestorePathsTarget>> {
        let plan = self.plan_restore(commit_id, paths, cancellation)?;
        Ok((!plan.unchanged).then(|| RestorePathsTarget {
            commit_id: commit_id.clone(),
            paths: plan.paths,
            agreed: plan.losses,
        }))
    }

    pub(super) fn restore_paths_from_commit_with_output_impl(
        &self,
        target: &RestorePathsTarget,
    ) -> Result<CommandOutput> {
        let plan =
            self.plan_restore(&target.commit_id, &target.paths, &CancellationToken::new())?;
        let extra = not_agreed(&plan.losses, &target.agreed);
        if !extra.is_empty() {
            return Err(restore_error(format!(
                "{} changed since the confirmation; nothing was restored",
                describe_paths(extra)
            )));
        }

        let revision = target.commit_id.short();
        let command = match target.paths.as_slice() {
            [path] => format!("git restore --source={revision} {}", path.display()),
            paths => format!("git restore --source={revision} {} items", paths.len()),
        };
        if plan.unchanged {
            return Ok(CommandOutput {
                command,
                stdout: RESTORE_PATHS_UNCHANGED_SENTINEL.into(),
                stderr: String::new(),
                exit_code: Some(0),
            });
        }
        let paths = plan
            .paths
            .iter()
            .map(|path| repo_path_bytes(path))
            .collect::<Result<Vec<_>>>()?;
        let pathspec = write_pathspec_file(paths.iter().map(Vec::as_slice))?;
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("restore")
            .arg(format!("--source={}", plan.commit))
            .args(["--worktree", "--no-overlay", "--no-recurse-submodules"]);
        push_literal_pathspec_file(&mut cmd, pathspec.path());
        run_git_with_output(cmd, &command)
    }

    fn plan_restore(
        &self,
        commit_id: &CommitId,
        paths: &[PathBuf],
        cancellation: &CancellationToken,
    ) -> Result<RestorePlan> {
        if paths.is_empty() || paths.iter().any(|path| path.as_os_str().is_empty()) {
            return Err(restore_error("There is nothing to restore".into()));
        }
        validate_hex_commit_id(commit_id)?;
        let commit = peel_commit(&self.repo(), commit_id.as_ref())?
            .id
            .to_string();
        let at_commit = self.listing(&["ls-tree", "-r", "-z", &commit], paths, cancellation)?;
        let in_index = self.listing(&["ls-files", "--stage", "-v", "-z"], paths, cancellation)?;
        refuse_unrestorable(commit_id, paths, &at_commit, &in_index)?;

        let on_disk = |path: &Path| {
            std::fs::symlink_metadata(self.spec.workdir.join(path))
                .is_ok_and(|metadata| !metadata.is_dir())
        };
        let flagged: FxHashSet<PathBuf> = in_index
            .flagged
            .iter()
            .filter(|path| on_disk(path))
            .cloned()
            .collect();
        let removed: FxHashSet<&Path> = in_index
            .files
            .difference(&at_commit.files)
            .map(PathBuf::as_path)
            .filter(|path| on_disk(path))
            .collect();
        let restorable: FxHashSet<&Path> = at_commit
            .files
            .iter()
            .map(PathBuf::as_path)
            .chain(removed.iter().copied())
            .flat_map(Path::ancestors)
            .collect();
        let (restorable, others): (Vec<PathBuf>, Vec<PathBuf>) = paths
            .iter()
            .cloned()
            .partition(|path| restorable.contains(path.as_path()));
        let untracked: Vec<PathBuf> = others.into_iter().filter(|path| on_disk(path)).collect();
        if !untracked.is_empty() {
            return Err(restore_error(format!(
                "{} is not tracked and commit {} does not have it",
                describe_paths(untracked),
                commit_id.short()
            )));
        }

        let mut changed = self.names_from_diff(&[&commit], paths, cancellation)?;
        changed.extend(flagged.iter().cloned());

        // A file deleted from the worktree has nothing to lose.
        let edited = self.names_from_diff(&["--diff-filter=d"], paths, cancellation)?;
        let mut overwritten: FxHashSet<PathBuf> = edited.intersection(&changed).cloned().collect();
        overwritten.extend(flagged);
        let mut blockers = FxHashSet::default();
        for path in changed.intersection(&at_commit.files) {
            if let Some(blocker) = checkout_blocker(&self.spec.workdir, path, &removed) {
                blockers.insert(blocker);
            } else if !in_index.files.contains(path) && on_disk(path) {
                overwritten.insert(path.clone());
            }
        }
        if !blockers.is_empty() {
            return Err(restore_error(format!(
                "{} is in the way; move or delete it first",
                describe_paths(blockers)
            )));
        }

        Ok(RestorePlan {
            paths: restorable,
            losses: RestorePathsLosses {
                removed: sorted(removed.iter().map(|path| path.to_path_buf())),
                overwritten: sorted(overwritten),
            },
            unchanged: changed.is_empty(),
            commit,
        })
    }

    /// Reads the `<fields>\t<path>` records `ls-tree` and `ls-files --stage -v`
    /// print. Only the latter starts with a one-letter tag.
    fn listing(
        &self,
        args: &[&str],
        paths: &[PathBuf],
        cancellation: &CancellationToken,
    ) -> Result<Listing> {
        let mut listing = Listing::default();
        for chunk in paths.chunks(PATHS_PER_COMMAND) {
            let mut cmd = self.git_workdir_cmd();
            cmd.args(args);
            push_literal_paths(&mut cmd, chunk);
            let label = format!("git {}", args[0]);
            let output = run_git_capture_bytes_cancellable(cmd, &label, cancellation)?;
            for record in output.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
                let unexpected = || restore_error(format!("Unexpected {label} output"));
                let tab = record
                    .iter()
                    .position(|byte| *byte == b'\t')
                    .ok_or_else(unexpected)?;
                let path = path_buf_from_git_bytes(&record[tab + 1..], "restored path")?;
                let fields = std::str::from_utf8(&record[..tab]).map_err(|_| unexpected())?;
                let mut fields = fields.split(' ').peekable();
                if let Some(tag) = fields.next_if(|field| field.len() == 1) {
                    if tag.eq_ignore_ascii_case("S") || tag.chars().all(char::is_lowercase) {
                        listing.flagged.insert(path.clone());
                    }
                    if tag.eq_ignore_ascii_case("M") {
                        listing.conflicted.insert(path.clone());
                    }
                }
                if fields.next() == Some(GITLINK_MODE) {
                    listing.submodules.insert(path);
                } else {
                    listing.files.insert(path);
                }
            }
        }
        listing.flagged.retain(|path| listing.files.contains(path));
        Ok(listing)
    }

    /// Files under `paths` that `git diff <args>` finds different from the
    /// worktree. Contents are compared, so a file only touched is not listed.
    fn names_from_diff(
        &self,
        args: &[&str],
        paths: &[PathBuf],
        cancellation: &CancellationToken,
    ) -> Result<FxHashSet<PathBuf>> {
        let mut names = FxHashSet::default();
        for chunk in paths.chunks(PATHS_PER_COMMAND) {
            let mut cmd = self.git_workdir_cmd();
            cmd.args(["--no-optional-locks", "-c", "diff.autoRefreshIndex=true"]);
            disable_fsmonitor(&mut cmd);
            cmd.args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--ignore-submodules=all",
                "--name-only",
                "-z",
            ])
            .args(args);
            push_literal_paths(&mut cmd, chunk);
            let output =
                run_git_capture_bytes_cancellable(cmd, "git diff --name-only", cancellation)?;
            for name in output.split(|byte| *byte == 0).filter(|n| !n.is_empty()) {
                names.insert(path_buf_from_git_bytes(name, "restored path")?);
            }
        }
        Ok(names)
    }
}

fn refuse_unrestorable(
    commit_id: &CommitId,
    paths: &[PathBuf],
    at_commit: &Listing,
    in_index: &Listing,
) -> Result<()> {
    if !in_index.conflicted.is_empty() {
        return Err(restore_error(format!(
            "Resolve the conflicts in {} first",
            describe_paths(in_index.conflicted.iter().cloned())
        )));
    }
    let no_files = at_commit.files.is_empty() && in_index.files.is_empty();
    if no_files && !(at_commit.submodules.is_empty() && in_index.submodules.is_empty()) {
        return Err(restore_error(format!(
            "{} holds only submodules, which cannot be restored",
            describe_paths(paths.iter().cloned())
        )));
    }
    let moved: Vec<PathBuf> = at_commit
        .submodules
        .symmetric_difference(&in_index.submodules)
        .cloned()
        .collect();
    if !moved.is_empty() {
        return Err(restore_error(format!(
            "{} is a submodule either now or in {}, but not both; restore the other files on \
             their own",
            describe_paths(moved),
            commit_id.short()
        )));
    }
    Ok(())
}
