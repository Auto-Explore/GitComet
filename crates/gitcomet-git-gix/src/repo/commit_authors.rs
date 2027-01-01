//! Whom Git would record for a commit made now.
use super::GixRepo;
use super::history::peel_commit;
use crate::util::{
    bytes_to_text_preserving_utf8, git_command_failed_error, run_git_background_output,
};
use gitcomet_core::commit_identity::{CommitAuthors, CommitIdentity, CommitIdentityState};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};

/// Git's exit code whenever it dies, whatever the reason.
const GIT_DIED: i32 = 128;

impl GixRepo {
    pub(super) fn commit_authors_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<CommitAuthors> {
        let author = self.git_ident("GIT_AUTHOR_IDENT", cancellation)?;
        let committer = self.git_ident("GIT_COMMITTER_IDENT", cancellation)?;
        let repo = self.repo();
        let picked = crate::refs::root_ref(&repo, crate::refs::RootRef::CherryPick)?
            .map(|id| kept_author(&repo, &id.to_string()))
            .transpose()?;
        let amended = self
            .head_commit_id_impl()?
            .map(|id| kept_author(&repo, id.as_ref()))
            .transpose()?;
        Ok(CommitAuthors {
            author,
            committer,
            picked,
            amended,
        })
    }

    /// Asks Git itself, since the answer depends on the environment, config
    /// includes and `user.useConfigOnly`.
    fn git_ident(
        &self,
        variable: &str,
        cancellation: &CancellationToken,
    ) -> Result<CommitIdentityState> {
        let var = |variable: &str| {
            let mut cmd = self.git_workdir_cmd();
            cmd.args(["var", variable]);
            run_git_background_output(cmd, &format!("git var {variable}"), cancellation)
        };
        let output = var(variable)?;
        if output.status.success() {
            return parse_ident(&bytes_to_text_preserving_utf8(&output.stdout))
                .map(CommitIdentityState::Known)
                .ok_or_else(|| {
                    Error::new(ErrorKind::Backend(format!(
                        "git var {variable} printed no identity"
                    )))
                });
        }
        // A broken config file fails the same way as a missing identity. The
        // pager needs the same setup and no identity, so it tells them apart.
        if output.status.code() == Some(GIT_DIED) && var("GIT_PAGER")?.status.success() {
            return Ok(CommitIdentityState::Missing {
                reason: last_line(&bytes_to_text_preserving_utf8(&output.stderr)),
            });
        }
        Err(git_command_failed_error(
            &format!("git var {variable}"),
            output,
        ))
    }
}

fn kept_author(repo: &gix::Repository, spec: &str) -> Result<CommitIdentity> {
    let commit = peel_commit(repo, spec)?;
    let author = commit
        .author()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix author {spec}: {e}"))))?;
    Ok(CommitIdentity {
        name: bytes_to_text_preserving_utf8(author.name),
        email: bytes_to_text_preserving_utf8(author.email),
    })
}

/// Reads `Name <email> <seconds> <zone>`.
fn parse_ident(line: &str) -> Option<CommitIdentity> {
    let (identity, _) = line.rsplit_once('>')?;
    let (name, email) = identity.rsplit_once('<')?;
    Some(CommitIdentity {
        name: name.trim().to_owned(),
        email: email.to_owned(),
    })
}

/// Git ends its advice with the actual reason.
fn last_line(stderr: &str) -> String {
    let line = stderr.trim_end().lines().next_back().unwrap_or_default();
    line.strip_prefix("fatal: ").unwrap_or(line).to_owned()
}
