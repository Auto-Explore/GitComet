use super::GixRepo;
use super::history_transaction::{require_clean_checkout, require_idle_checkout};
use crate::util::{GitPreviewBatch, git_command_failed_error, path_buf_from_git_bytes};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::plan::FlowBlocker;
use gitcomet_core::git_flow::preflight::{
    CheckAction, CheckMethod, FlowCheck, FlowPrediction, MergeInput,
};
use gitcomet_core::process::git_command;
use gitcomet_core::services::{CancellationToken, GitRepository, MergeFastForward, Result};
use std::fs;
use std::process::Command;
use tempfile::TempDir;

impl GixRepo {
    pub(super) fn check_flow_plan(
        &self,
        checks: &[FlowCheck],
        cancellation: &CancellationToken,
    ) -> Result<Vec<FlowPrediction>> {
        cancellation.check_cancelled()?;
        let mut scratch = None;
        let mut results = Vec::with_capacity(checks.len());
        let mut predictions = Vec::with_capacity(checks.len());
        for check in checks {
            cancellation.check_cancelled()?;
            let result = match &check.action {
                CheckAction::FastForward(branch) => self
                    .check_checkout(branch, cancellation)
                    .map(|()| Preview::Checked),
                CheckAction::NewWorktree(path) => super::worktrees::worktree_path_available(path)
                    .map(|available| {
                        if available {
                            Preview::Checked
                        } else {
                            let blocker = FlowBlocker::WorktreePathTaken { path: path.clone() };
                            Preview::Issue(FlowPrediction::Unavailable(blocker.to_string()))
                        }
                    }),
                CheckAction::Merge {
                    method,
                    source,
                    target,
                } => {
                    let scratch = match &scratch {
                        Some(scratch) => scratch,
                        None => scratch.insert(Scratch::new(&self.repo(), cancellation)?),
                    };
                    scratch.predict(*method, source, target, &results)
                }
            };
            let result = match result {
                Ok(result) => result,
                Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => return Err(error),
                Err(error) => Preview::Issue(FlowPrediction::Unavailable(error.to_string())),
            };
            match result {
                Preview::Checked => {
                    predictions.push(FlowPrediction::Clean);
                    results.push(None);
                }
                Preview::Clean(commit) => {
                    predictions.push(FlowPrediction::Clean);
                    results.push(Some(commit));
                }
                Preview::Issue(issue) => {
                    predictions.push(issue);
                    results.push(None);
                }
            }
        }
        cancellation.check_cancelled()?;
        Ok(predictions)
    }

    fn check_checkout(&self, branch: &str, cancellation: &CancellationToken) -> Result<()> {
        for worktree in self.list_worktrees_cancellable_impl(cancellation)? {
            if worktree.branch.as_deref() != Some(branch) {
                continue;
            }
            let path = &worktree.path;
            let repo = self
                .open_worktree_impl(path)
                .map_err(|error| error.with_context("Open worktree", Some(path)))?;
            if repo.spec().workdir != *path || repo.common_dir() != self.common_dir() {
                return Err(unavailable(&format!(
                    "The checkout at {} has changed.",
                    path.display()
                )));
            }
            require_idle_checkout(repo.as_ref(), path, cancellation)?;
            require_clean_checkout(path, cancellation)?;
        }
        Ok(())
    }
}

enum Preview {
    Checked,
    Clean(CommitId),
    Issue(FlowPrediction),
}

enum MergeKind<'a> {
    Merge,
    Squash,
    Replay(&'a CommitId),
}

struct Scratch<'a> {
    dir: TempDir,
    hash: gix::hash::Kind,
    batch: GitPreviewBatch<'a>,
}

impl<'a> Scratch<'a> {
    fn new(repo: &gix::Repository, cancellation: &'a CancellationToken) -> Result<Self> {
        let scratch = Self {
            dir: tempfile::tempdir()?,
            hash: repo.object_hash(),
            batch: GitPreviewBatch::new(cancellation),
        };
        scratch.checked(&[
            "init",
            "--quiet",
            "--bare",
            "--template=",
            &format!("--object-format={}", scratch.hash),
        ])?;
        let objects = std::path::absolute(repo.common_dir().join("objects"))?;
        let path = objects.as_os_str().as_encoded_bytes();
        if path.iter().any(|b| matches!(b, b'\n' | b'\r')) {
            return Err(unavailable(
                "The object directory has a line break in its path.",
            ));
        }
        fs::write(scratch.dir.path().join("objects/info/alternates"), path)?;
        Ok(scratch)
    }

    fn git(&self) -> Command {
        let mut command = git_command();
        for (name, _) in std::env::vars_os() {
            if name
                .as_encoded_bytes()
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"GIT_"))
            {
                command.env_remove(name);
            }
        }
        command
            .current_dir(self.dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.dir.path().join("empty-config"))
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_AUTHOR_NAME", "Preview")
            .env("GIT_AUTHOR_EMAIL", "preview@example.invalid")
            .env("GIT_COMMITTER_NAME", "Preview")
            .env("GIT_COMMITTER_EMAIL", "preview@example.invalid");
        command
    }

    fn checked(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut command = self.git();
        command.args(args);
        let output = self.batch.run(command, "Git Flow conflict check")?;
        if args[0] == "merge-base" && output.status.code() == Some(1) {
            return Err(unavailable(
                "Git couldn't find a common ancestor. Check for unrelated branches or a shallow clone.",
            ));
        }
        if !output.status.success() {
            return Err(git_command_failed_error(args[0], output));
        }
        Ok(output.stdout)
    }

    fn id(&self, bytes: &[u8]) -> Result<CommitId> {
        let oid = gix::ObjectId::from_hex(bytes.trim_ascii())
            .map_err(|_| unavailable("Git returned an invalid object ID."))?;
        if oid.kind() != self.hash {
            return Err(unavailable("Git returned an unexpected object format."));
        }
        Ok(CommitId(super::oid_to_arc_str(&oid)))
    }

    fn input(&self, input: &MergeInput, results: &[Option<CommitId>]) -> Result<Option<CommitId>> {
        match input {
            MergeInput::Commit(id) => self.id(id.as_ref().as_bytes()).map(Some),
            MergeInput::ResultOf(index) => results
                .get(*index)
                .cloned()
                .ok_or_else(|| unavailable("The preview refers to a step that has not run.")),
            MergeInput::Missing => Err(unavailable("A branch tip is missing from this plan.")),
        }
    }

    fn predict(
        &self,
        method: CheckMethod,
        source: &MergeInput,
        target: &MergeInput,
        results: &[Option<CommitId>],
    ) -> Result<Preview> {
        let (Some(source), Some(target)) =
            (self.input(source, results)?, self.input(target, results)?)
        else {
            return Ok(Preview::Issue(FlowPrediction::DependsOnResolution));
        };
        if target == source {
            return Ok(Preview::Clean(target));
        }
        let base = self.id(&self.checked(&["merge-base", target.as_ref(), source.as_ref()])?)?;
        if base == source {
            return Ok(Preview::Clean(target));
        }
        match method {
            CheckMethod::Rebase if base == target => Ok(Preview::Clean(source)),
            CheckMethod::Rebase => self.rebase(target, source),
            CheckMethod::Merge(MergeFastForward::Only | MergeFastForward::Allow)
                if base == target =>
            {
                Ok(Preview::Clean(source))
            }
            CheckMethod::Merge(MergeFastForward::Only) => {
                Ok(Preview::Issue(FlowPrediction::CannotFastForward))
            }
            CheckMethod::Merge(_) => self.merge(&target, &source, MergeKind::Merge),
            CheckMethod::Squash => self.merge(&target, &source, MergeKind::Squash),
        }
    }

    fn merge(&self, target: &CommitId, source: &CommitId, kind: MergeKind<'_>) -> Result<Preview> {
        let mut command = self.git();
        command.env("GIT_ATTR_SOURCE", target.as_ref()).args([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
        ]);
        if let MergeKind::Replay(parent) = kind {
            command.arg(format!("--merge-base={}", parent.as_ref()));
        }
        command.args([target.as_ref(), source.as_ref()]);
        let output = self.batch.run(command, "Git Flow conflict check")?;
        if output.status.code() == Some(129) {
            return Err(unavailable(
                "This version of Git doesn't support the required merge-tree options.",
            ));
        }
        if !matches!(output.status.code(), Some(0 | 1)) {
            return Err(git_command_failed_error("git merge-tree", output));
        }
        let mut fields = output.stdout.split(|byte| *byte == 0);
        let tree = self.id(fields.next().unwrap_or_default())?;
        if !output.status.success() {
            let paths = fields
                .take_while(|path| !path.is_empty())
                .map(|path| path_buf_from_git_bytes(path, "git merge-tree"))
                .collect::<Result<_>>()?;
            return Ok(Preview::Issue(FlowPrediction::Conflicts {
                paths,
                commit: matches!(kind, MergeKind::Replay(_)).then(|| source.clone()),
            }));
        }
        let mut args = vec![
            "commit-tree",
            tree.as_ref(),
            "-m",
            "Preview",
            "-p",
            target.as_ref(),
        ];
        if matches!(kind, MergeKind::Merge) {
            args.extend(["-p", source.as_ref()]);
        }
        Ok(Preview::Clean(self.id(&self.checked(&args)?)?))
    }

    fn rebase(&self, branch: CommitId, mut onto: CommitId) -> Result<Preview> {
        let range = format!("{}...{}", onto.as_ref(), branch.as_ref());
        let commits = self.checked(&[
            "rev-list",
            "--reverse",
            "--topo-order",
            "--parents",
            "--no-merges",
            "--cherry-pick",
            "--right-only",
            &range,
        ])?;
        for line in commits
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
        {
            let [commit, parent] = line.split(|b| *b == b' ').collect::<Vec<_>>()[..] else {
                return Err(unavailable("Git returned an unexpected rebase history."));
            };
            let commit = self.id(commit)?;
            let parent = self.id(parent)?;
            match self.merge(&onto, &commit, MergeKind::Replay(&parent))? {
                Preview::Clean(next) => onto = next,
                conflict => return Ok(conflict),
            }
        }
        Ok(Preview::Clean(onto))
    }
}

fn unavailable(reason: &str) -> Error {
    Error::new(ErrorKind::Backend(reason.to_owned()))
}
