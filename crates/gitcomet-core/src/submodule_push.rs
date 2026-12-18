//! The push guard for submodule commits a push would publish before the
//! submodule's own remote has them: nobody could check those out.

use crate::domain::{CommitId, SubmodulePointer};
use crate::error::{Error, ErrorKind};
use crate::services::{GitRepository, Result};
use std::fmt;

/// Whether a push checks its outgoing commits for unpushed submodule commits.
/// `Skip` answers the user's "Push anyway" for one push.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmodulePushGuard {
    Check,
    Skip,
}

/// The submodule commits that stopped a push, newest recording first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnpushedSubmodulePointers(pub Vec<SubmodulePointer>);

impl fmt::Display for UnpushedSubmodulePointers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let paths = self
            .0
            .iter()
            .map(|pointer| pointer.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        write!(
            f,
            "Push stopped: the commits to push record submodule commits their remotes do not have ({paths}). Push the submodules first."
        )
    }
}

/// Refuses the push of `tips` when they record submodule commits missing from
/// the submodules' remotes. A check that cannot run lets the push go, like
/// Git itself without `push.recurseSubmodules=check`.
pub fn refuse_unpushed_submodule_pointers(
    repo: &dyn GitRepository,
    guard: SubmodulePushGuard,
    tips: &[CommitId],
) -> Result<()> {
    if guard == SubmodulePushGuard::Skip || tips.is_empty() {
        return Ok(());
    }
    let pointers = repo.unpushed_submodule_pointers(tips).unwrap_or_default();
    if pointers.is_empty() {
        return Ok(());
    }
    Err(Error::new(ErrorKind::UnpushedSubmodulePointers(
        UnpushedSubmodulePointers(pointers),
    )))
}

/// The same guard for a push of the checked-out branch.
pub fn refuse_unpushed_submodule_pointers_at_head(
    repo: &dyn GitRepository,
    guard: SubmodulePushGuard,
) -> Result<()> {
    if guard == SubmodulePushGuard::Skip {
        return Ok(());
    }
    match repo.head_commit_id() {
        Ok(Some(head)) => refuse_unpushed_submodule_pointers(repo, guard, &[head]),
        Ok(None) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_refusal_names_every_submodule() {
        let pointer = |path: &str| SubmodulePointer {
            path: PathBuf::from(path),
            commit: CommitId("c".into()),
        };
        let refusal = UnpushedSubmodulePointers(vec![pointer("mods/child"), pointer("vendor/lib")]);
        assert_eq!(
            refusal.to_string(),
            "Push stopped: the commits to push record submodule commits their remotes do not have (mods/child, vendor/lib). Push the submodules first."
        );
    }
}
