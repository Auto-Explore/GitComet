//! An identity for one Git operation, without changing repository or process
//! configuration. Backends must refuse unsupported overrides rather than
//! silently creating a commit as somebody else.
use crate::error::{Error, ErrorKind};
use crate::services::Result;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitIdentity {
    pub name: String,
    pub email: String,
}

impl CommitIdentity {
    pub fn validate(&self) -> Result<()> {
        if [&self.name, &self.email].iter().any(|value| {
            value.trim().is_empty()
                || value
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>'))
        }) {
            return Err(Error::new(ErrorKind::Backend(
                "invalid operation commit identity".into(),
            )));
        }
        Ok(())
    }
    /// Sets only this child command's environment; never the parent process.
    pub fn apply(&self, command: &mut std::process::Command) -> Result<()> {
        self.validate()?;
        command
            .env("GIT_AUTHOR_NAME", &self.name)
            .env("GIT_AUTHOR_EMAIL", &self.email)
            .env("GIT_COMMITTER_NAME", &self.name)
            .env("GIT_COMMITTER_EMAIL", &self.email);
        Ok(())
    }
}

/// Called outside the store's state lock before scheduling a commit. Each
/// window has its own resolver. Return None to use Git's own configuration.
pub type CommitIdentityResolver = Arc<dyn Fn(&Path) -> Option<CommitIdentity> + Send + Sync>;

/// The user as Git would record them, for one role in a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitIdentityState {
    Known(CommitIdentity),
    /// Git refuses to commit. `reason` is Git's own text, for display only.
    Missing {
        reason: String,
    },
}

impl CommitIdentityState {
    fn known(&self) -> std::result::Result<&CommitIdentity, &str> {
        match self {
            Self::Known(identity) => Ok(identity),
            Self::Missing { reason } => Err(reason),
        }
    }
}

/// Everyone a commit made now could be from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitAuthors {
    /// The user, as the author of a new commit.
    pub author: CommitIdentityState,
    /// The user, as the committer. `author.*` and `committer.*` can make this
    /// someone other than `author`.
    pub committer: CommitIdentityState,
    /// The author a stopped cherry-pick keeps.
    pub picked: Option<CommitIdentity>,
    /// The author an amend keeps; `None` before the first commit.
    pub amended: Option<CommitIdentity>,
}

/// Where a commit's author comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitAuthorSource {
    User,
    AmendedCommit,
    PickedCommit,
}

/// Who one commit will be from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitAuthorship<'a> {
    pub author: &'a CommitIdentity,
    pub source: CommitAuthorSource,
    pub committer: &'a CommitIdentity,
}

impl CommitAuthors {
    /// Who the next commit will be from, or Git's reason for refusing it.
    pub fn for_commit(&self, amend: bool) -> std::result::Result<CommitAuthorship<'_>, &str> {
        let kept = if amend {
            (&self.amended, CommitAuthorSource::AmendedCommit)
        } else {
            (&self.picked, CommitAuthorSource::PickedCommit)
        };
        // Git asks for the user's own author identity only when it keeps none.
        let (author, source) = match kept {
            (Some(author), source) => (author, source),
            (None, _) => (self.author.known()?, CommitAuthorSource::User),
        };
        Ok(CommitAuthorship {
            author,
            source,
            committer: self.committer.known()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(name: &str) -> CommitIdentity {
        CommitIdentity {
            name: name.into(),
            email: format!("{name}@example.invalid"),
        }
    }

    fn missing(reason: &str) -> CommitIdentityState {
        CommitIdentityState::Missing {
            reason: reason.into(),
        }
    }

    fn authors() -> CommitAuthors {
        CommitAuthors {
            author: CommitIdentityState::Known(identity("author")),
            committer: CommitIdentityState::Known(identity("committer")),
            picked: Some(identity("picked")),
            amended: Some(identity("amended")),
        }
    }

    #[test]
    fn a_commit_is_from_the_user_unless_git_keeps_an_author() {
        let mut authors = authors();
        for (amend, name, source) in [
            (true, "amended", CommitAuthorSource::AmendedCommit),
            (false, "picked", CommitAuthorSource::PickedCommit),
        ] {
            let shown = authors.for_commit(amend).unwrap();
            assert_eq!((shown.author, shown.source), (&identity(name), source));
            assert_eq!(shown.committer, &identity("committer"));
        }
        authors.picked = None;
        let shown = authors.for_commit(false).unwrap();
        assert_eq!(shown.author, &identity("author"));
        assert_eq!(shown.source, CommitAuthorSource::User);
    }

    #[test]
    fn a_missing_identity_matters_only_to_a_commit_that_needs_it() {
        let mut authors = authors();
        authors.author = missing("no author");
        assert!(authors.for_commit(true).is_ok());
        assert!(authors.for_commit(false).is_ok());
        authors.picked = None;
        assert_eq!(authors.for_commit(false), Err("no author"));

        authors.committer = missing("no committer");
        assert_eq!(authors.for_commit(true), Err("no committer"));
    }
}
