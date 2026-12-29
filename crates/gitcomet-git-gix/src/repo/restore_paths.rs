//! "Restore to this commit": files as a commit has them, written to the
//! worktree only.

use super::GixRepo;
use super::apply_change::{PATHS_PER_COMMAND, repo_path_bytes};
use super::discard::checkout_blocker;
use super::history::peel_commit;
use super::patch::write_pathspec_file;
use crate::util::{
    describe_path_list, disable_fsmonitor, path_buf_from_git_bytes, push_literal_paths,
    push_literal_paths_in_any_case, push_literal_pathspec_file, run_git_capture_bytes_cancellable,
    run_git_with_output, validate_hex_commit_id,
};
use gitcomet_core::domain::{CommitId, RestorePathsLosses, RestorePathsTarget};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{
    CancellationToken, CommandOutput, RESTORE_PATHS_UNCHANGED_SENTINEL, Result,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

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

impl Listing {
    fn retain(&mut self, keep: impl Fn(&Path) -> bool) {
        for paths in [
            &mut self.files,
            &mut self.submodules,
            &mut self.conflicted,
            &mut self.flagged,
        ] {
            paths.retain(|path| keep(path));
        }
    }

    /// Adds the `<fields>\t<path>` records `ls-tree` and `ls-files --stage -v`
    /// print. Only the latter starts with a one-letter tag.
    fn read(&mut self, output: &[u8], label: &str) -> Result<()> {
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
                    self.flagged.insert(path.clone());
                }
                if tag.eq_ignore_ascii_case("M") {
                    self.conflicted.insert(path.clone());
                }
            }
            if fields.next() == Some(GITLINK_MODE) {
                self.submodules.insert(path);
            } else {
                self.files.insert(path);
            }
        }
        self.flagged.retain(|path| self.files.contains(path));
        Ok(())
    }
}

/// A path as a disk that ignores case compares it.
fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// The paths a restore was asked for, as Git is asked about them.
struct Requested<'a> {
    paths: &'a [PathBuf],
    ignore_case: bool,
}

impl Requested<'_> {
    fn push(&self, cmd: &mut Command, chunk: &[PathBuf]) {
        if self.ignore_case {
            push_literal_paths_in_any_case(cmd, chunk);
        } else {
            push_literal_paths(cmd, chunk);
        }
    }
}

/// A restore that can go ahead once its losses are agreed to.
struct RestorePlan {
    commit: String,
    /// The requested paths in the commit or the worktree. The others have
    /// nothing to restore.
    paths: Vec<PathBuf>,
    losses: RestorePathsLosses,
    /// The files to write or remove. Git restores exactly these: it refuses a
    /// pathspec matching nothing, such as an unchanged file a sparse checkout
    /// left out.
    changed: Vec<PathBuf>,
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
        Ok((!plan.changed.is_empty()).then(|| RestorePathsTarget {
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
            paths => format!("git restore --source={revision} {} files", paths.len()),
        };
        if plan.changed.is_empty() {
            return Ok(CommandOutput {
                command,
                stdout: RESTORE_PATHS_UNCHANGED_SENTINEL.into(),
                stderr: String::new(),
                exit_code: Some(0),
            });
        }
        let changed = plan
            .changed
            .iter()
            .map(|path| repo_path_bytes(path))
            .collect::<Result<Vec<_>>>()?;
        let pathspec = write_pathspec_file(changed.iter().map(Vec::as_slice))?;
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("restore")
            .arg(format!("--source={}", plan.commit))
            .args(["--worktree", "--no-overlay", "--no-recurse-submodules"])
            .arg("--ignore-skip-worktree-bits");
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
        let ignore_case = self
            .repo()
            .filesystem_options()
            .is_ok_and(|options| options.ignore_case);
        let named = Requested {
            paths,
            ignore_case: false,
        };
        // The index may spell a file on such a disk unlike the commit does.
        let tracked = Requested { paths, ignore_case };
        let at_commit = self.listing(&["ls-tree", "-r", "-z", &commit], &named, cancellation)?;
        let mut in_index =
            self.listing(&["ls-files", "--stage", "-v", "-z"], &tracked, cancellation)?;
        let not_asked_for = if ignore_case {
            self.kept_under_another_spelling(&commit, paths, &at_commit, &in_index, cancellation)?
        } else {
            FxHashSet::default()
        };
        in_index.retain(|path| !not_asked_for.contains(path));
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
        let mut removed: FxHashSet<&Path> = in_index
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

        let mut changed = self.names_from_diff(&[&commit], &tracked, cancellation)?;
        changed.retain(|path| !not_asked_for.contains(path));
        changed.extend(flagged.iter().cloned());

        // A file deleted from the worktree has nothing to lose.
        let edited = self.names_from_diff(&["--diff-filter=d"], &tracked, cancellation)?;
        let mut overwritten: FxHashSet<PathBuf> = edited.intersection(&changed).cloned().collect();
        overwritten.extend(flagged);

        // One file under two spellings is written, not removed. Its edits are
        // already counted under the name the index has.
        let mut respelled = FxHashSet::default();
        if ignore_case {
            for (old, new) in self.respelled(&removed, &at_commit.files) {
                removed.remove(old);
                respelled.insert(new);
            }
        }
        changed.retain(|path| at_commit.files.contains(path) || removed.contains(path.as_path()));
        let mut blockers = FxHashSet::default();
        for path in changed.intersection(&at_commit.files) {
            if let Some(blocker) = checkout_blocker(&self.spec.workdir, path, &removed) {
                blockers.insert(blocker);
            } else if !in_index.files.contains(path)
                && !respelled.contains(path.as_path())
                && on_disk(path)
            {
                overwritten.insert(path.clone());
            }
        }
        if !blockers.is_empty() {
            return Err(restore_error(format!(
                "{} is in the way; move or delete it first",
                describe_paths(blockers)
            )));
        }

        // Where a file and a folder trade places, writing the one already
        // removes the other, and Git no longer finds it by name.
        let folders: FxHashSet<&Path> = at_commit
            .files
            .iter()
            .flat_map(|path| path.ancestors().skip(1))
            .collect();
        changed.retain(|path| {
            at_commit.files.contains(path)
                || !(folders.contains(path.as_path())
                    || path
                        .ancestors()
                        .skip(1)
                        .any(|parent| at_commit.files.contains(parent)))
        });

        Ok(RestorePlan {
            paths: restorable,
            losses: RestorePathsLosses {
                removed: sorted(removed.iter().map(|path| path.to_path_buf())),
                overwritten: sorted(overwritten),
            },
            changed: sorted(changed),
            commit,
        })
    }

    /// The files of `in_index` that `paths` name only when case is ignored, and
    /// that the commit has outside them. One folder on the disk can be tracked
    /// as both `Src` and `src`, and asking for one leaves the other alone.
    fn kept_under_another_spelling(
        &self,
        commit: &str,
        paths: &[PathBuf],
        at_commit: &Listing,
        in_index: &Listing,
        cancellation: &CancellationToken,
    ) -> Result<FxHashSet<PathBuf>> {
        let named: FxHashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let mut others: FxHashMap<String, Vec<&PathBuf>> = FxHashMap::default();
        for path in in_index.files.iter().chain(&in_index.submodules) {
            if !path.ancestors().any(|parent| named.contains(parent)) {
                others.entry(folded(path)).or_default().push(path);
            }
        }
        if others.is_empty() {
            return Ok(FxHashSet::default());
        }

        let mut cmd = self.git_workdir_cmd();
        cmd.args(["ls-tree", "-r", "-z", commit]);
        let output = run_git_capture_bytes_cancellable(cmd, "git ls-tree", cancellation)?;
        let mut whole = Listing::default();
        whole.read(&output, "git ls-tree")?;
        whole
            .retain(|path| !at_commit.files.contains(path) && !at_commit.submodules.contains(path));
        Ok(whole
            .files
            .iter()
            .chain(&whole.submodules)
            .filter_map(|path| others.get(&folded(path)))
            .flatten()
            .map(|path| (*path).clone())
            .collect())
    }

    /// The `removed` files that are a commit's file under another upper- and
    /// lowercase spelling, each with that file.
    fn respelled<'a>(
        &self,
        removed: &FxHashSet<&'a Path>,
        at_commit: &'a FxHashSet<PathBuf>,
    ) -> Vec<(&'a Path, &'a Path)> {
        let on_disk = |path: &Path| self.spec.workdir.join(path);
        let old_names: FxHashMap<String, &Path> =
            removed.iter().map(|path| (folded(path), *path)).collect();
        at_commit
            .iter()
            .filter_map(|new| Some((*old_names.get(&folded(new))?, new.as_path())))
            .filter(|(old, new)| {
                same_file::is_same_file(on_disk(old), on_disk(new)).unwrap_or(false)
            })
            .collect()
    }

    fn listing(
        &self,
        args: &[&str],
        requested: &Requested<'_>,
        cancellation: &CancellationToken,
    ) -> Result<Listing> {
        let mut listing = Listing::default();
        for chunk in requested.paths.chunks(PATHS_PER_COMMAND) {
            let mut cmd = self.git_workdir_cmd();
            cmd.args(args);
            requested.push(&mut cmd, chunk);
            let label = format!("git {}", args[0]);
            let output = run_git_capture_bytes_cancellable(cmd, &label, cancellation)?;
            listing.read(&output, &label)?;
        }
        Ok(listing)
    }

    /// Files under `paths` that `git diff <args>` finds different from the
    /// worktree. Contents are compared, so a file only touched is not listed.
    fn names_from_diff(
        &self,
        args: &[&str],
        requested: &Requested<'_>,
        cancellation: &CancellationToken,
    ) -> Result<FxHashSet<PathBuf>> {
        let mut names = FxHashSet::default();
        for chunk in requested.paths.chunks(PATHS_PER_COMMAND) {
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
            requested.push(&mut cmd, chunk);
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
