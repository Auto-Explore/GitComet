//! Keeping first-level submodules in step with what their parent records:
//! which recorded commits the submodules' remotes lack, and pushing them.

use super::GixRepo;
use crate::util::{
    git_workdir_cmd_for, path_buf_from_git_bytes, run_git_background_output, run_git_with_output,
    validate_hex_commit_id, validate_ref_like_arg,
};
use gitcomet_core::domain::{CommitId, SubmodulePointer, short_commit_id};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, CommandOutput, Result};
use std::path::{Component, Path};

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
        let mut cmd = self.git_workdir_cmd();
        // `log.showSignature` would print verification text into the
        // NUL-separated fields and hide the pointer a signed commit records.
        cmd.arg("log")
            .arg("--no-show-signature")
            .arg("--format=")
            .arg("--raw")
            .arg("--no-abbrev")
            .arg("-z")
            .arg("--no-renames")
            .args(tips.iter().map(AsRef::as_ref))
            .arg("--not")
            .arg("--remotes")
            .arg("--");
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
            if !workdir.join(".git").exists() || !commit_exists(&workdir, &pointer.commit) {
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

/// Whether a remote-tracking branch or a tag in the submodule holds `commit`.
/// Tags count because a submodule is often pinned to a release tag that no
/// remote branch contains.
fn commit_on_remote(workdir: &Path, commit: &CommitId) -> Result<bool> {
    let mut cmd = git_workdir_cmd_for(workdir);
    cmd.arg("for-each-ref")
        .arg("--count=1")
        .arg("--format=%(refname)")
        .arg(format!("--contains={}", commit.as_ref()))
        .arg("refs/remotes")
        .arg("refs/tags");
    let output = run_git_background_output(
        cmd,
        "git for-each-ref --contains refs/remotes refs/tags",
        &CancellationToken::new(),
    )?;
    Ok(output.status.success() && !output.stdout.trim_ascii().is_empty())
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
    use std::path::PathBuf;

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
}
