use crate::domain::{CommitId, Remote};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Equality for the complete, ordered set of push URLs. URLs may include
/// credentials, so neither the original bytes nor the digest are logged.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct PushDestinations([u8; 32]);

impl PushDestinations {
    pub fn from_urls(urls: impl IntoIterator<Item = impl AsRef<[u8]>>) -> Self {
        let mut digest = Sha256::new();
        for url in urls {
            let bytes = url.as_ref();
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        Self(digest.finalize().into())
    }
}

impl std::fmt::Debug for PushDestinations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PushDestinations(..)")
    }
}

/// Both parts of a remote configuration read from the same snapshot.
#[derive(Default, Debug)]
pub struct RemoteListing {
    pub remotes: Vec<Remote>,
    pub push_destinations: BTreeMap<String, PushDestinations>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum TagPushMode {
    FollowAnnotated,
    All,
}

impl TagPushMode {
    pub const ALL: [Self; 2] = [Self::FollowAnnotated, Self::All];

    pub fn index(self) -> usize {
        match self {
            Self::FollowAnnotated => 0,
            Self::All => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FollowAnnotated => "Push with annotated tags",
            Self::All => "Push with all tags",
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            Self::FollowAnnotated => "--follow-tags",
            Self::All => "--tags",
        }
    }
}

/// A branch push and its tag policy, resolved before showing a preview or
/// starting authentication. Retries retain both the destination and the policy.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct TagPushRequest {
    pub check_default_branch: bool,
    pub mode: TagPushMode,
    pub remote: String,
    /// Supplied by callers that have a remote configuration snapshot.
    pub expected_destinations: Option<PushDestinations>,
    pub branch: String,
    pub local_branch: String,
    pub head: CommitId,
    pub set_upstream: bool,
    pub previous_upstream: Option<crate::domain::Upstream>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TagPushPreview {
    /// Unique names of tags that would be created on at least one push URL.
    pub new_tags: Vec<String>,
    /// Tags rejected on at least one destination, kept out of the new-tag count.
    pub conflicting_tags: Vec<String>,
    pub rejected_branches: Vec<String>,
    pub destinations: Vec<String>,
}
