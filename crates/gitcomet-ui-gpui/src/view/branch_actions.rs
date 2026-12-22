//! Borrow the branch facts used by one command, menu or palette snapshot.
//! A prompt or mutation must resolve them again against its current snapshot.

use super::{head_is_detached, mod_helpers::REPOSITORY_LOADING_REASON};
use gitcomet_core::domain::{Branch, Upstream, WORKING_TREE_REQUIRED_MESSAGE};
use gitcomet_core::tag_push::{TagPushMode, TagPushRequest};
use gitcomet_state::model::{LargeFileSettings, Loadable, RepoState};
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    pub(in crate::view) static LOCAL_BRANCH_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn local_branch<'a>(
    head: &Loadable<String>,
    branches: &'a Loadable<Arc<Vec<Branch>>>,
) -> Option<&'a Branch> {
    let head = head.ready()?;
    branches.ready()?.iter().find(|branch| {
        #[cfg(test)]
        LOCAL_BRANCH_COMPARISONS.set(LOCAL_BRANCH_COMPARISONS.get() + 1);
        branch.name == *head
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum PushRequest<'a> {
    Push,
    SetUpstream { remote: &'a str },
    Unavailable(&'static str),
}

impl PushRequest<'_> {
    pub(in crate::view) fn unavailable_reason(self) -> Option<&'static str> {
        match self {
            Self::Unavailable(reason) => Some(reason),
            Self::Push | Self::SetUpstream { .. } => None,
        }
    }
}

pub(in crate::view) struct BranchActions<'a> {
    repo: &'a RepoState,
    local: Option<&'a Branch>,
    annex: bool,
}

impl<'a> BranchActions<'a> {
    pub fn new(repo: &'a RepoState, settings: &LargeFileSettings) -> Self {
        Self {
            repo,
            local: local_branch(&repo.head_branch, &repo.branches),
            annex: repo.annex_takes_over_pull_push(settings),
        }
    }

    pub fn upstream(&self) -> Option<&'a Upstream> {
        self.local?.upstream.as_ref()
    }

    pub fn configured_upstream(&self) -> Option<&'a Upstream> {
        self.local?.configured_upstream()
    }

    pub fn has_live_upstream(&self) -> bool {
        upstream_is_live(self.repo, self.upstream())
    }

    pub fn default_branch_push_warning(&self) -> Option<gpui::SharedString> {
        let local = self.local?;
        let upstream = local.configured_upstream()?;
        if self.annex
            || !self.repo.warns_on_default_branch_push(
                &local.name,
                &upstream.remote,
                &upstream.branch,
            )
        {
            return None;
        }
        let target = format!("{}/{}", upstream.remote, upstream.branch);
        let message = if local.upstream.is_some() {
            format!(
                "{} tracks {target}, the remote’s default branch.",
                local.name
            )
        } else {
            format!(
                "The upstream for {} is {target}, the remote’s default branch. The local tracking ref is missing.",
                local.name
            )
        };
        Some(format!("{message}\nYou can disable this warning in Repository Settings.").into())
    }

    /// Why a named branch cannot be pulled into the checked-out one now.
    pub fn pull_branch_unavailable(&self) -> Option<&'static str> {
        if self.repo.is_bare() {
            Some(WORKING_TREE_REQUIRED_MESSAGE)
        } else if head_is_detached(self.repo) {
            Some("HEAD is detached — check out a branch first")
        } else if self.repo.head_branch.ready().is_none()
            || self.repo.branches.ready().is_none()
            || self.repo.remote_branches.ready().is_none()
        {
            Some(REPOSITORY_LOADING_REASON)
        } else {
            None
        }
    }

    pub fn pull_unavailable(&self) -> Option<&'static str> {
        if self.annex {
            None
        } else if let Some(reason) = self.pull_branch_unavailable() {
            Some(reason)
        } else if self.upstream().is_none() {
            Some("Set an upstream for this branch first")
        } else if !self.has_live_upstream() {
            Some("Push this branch to its upstream first")
        } else {
            None
        }
    }

    // Checkout records the detached commit before the branch name refreshes.
    fn push_head_is_detached(&self) -> bool {
        self.repo.detached_head_commit.is_some() || head_is_detached(self.repo)
    }

    fn branch_to_push(&self) -> Result<&'a Branch, &'static str> {
        // Git omits the current branch from the list until its first commit.
        self.local.ok_or_else(|| {
            if self.repo.head_branch.ready().is_some() && self.repo.branches.ready().is_some() {
                "Make a commit on this branch first"
            } else {
                REPOSITORY_LOADING_REASON
            }
        })
    }

    pub fn push(&self) -> PushRequest<'a> {
        // Plain push still lets Git diagnose a detached HEAD.
        if self.push_head_is_detached() {
            return PushRequest::Push;
        }
        let branch = match self.branch_to_push() {
            Ok(branch) => branch,
            Err(reason) => return PushRequest::Unavailable(reason),
        };
        // A missing tracking ref is still a valid push destination.
        if branch.upstream.is_some() || self.annex {
            return PushRequest::Push;
        }
        let Some(remotes) = self.repo.remotes.ready() else {
            return PushRequest::Unavailable(REPOSITORY_LOADING_REASON);
        };
        let Some(remote) = remotes
            .iter()
            .find(|remote| remote.name == "origin")
            .or_else(|| remotes.first())
        else {
            return PushRequest::Unavailable("Add a remote to push to first");
        };
        PushRequest::SetUpstream {
            remote: &remote.name,
        }
    }

    /// Tag previews name a remote explicitly. A configured upstream can
    /// outlive the remote itself, or its tracking ref may not exist yet.
    fn tag_destination(&self) -> Result<TagDestination<'a>, &'static str> {
        if self.push_head_is_detached() {
            return Err("HEAD is detached — check out a branch first");
        }
        if self.annex {
            return Err("Push with tags is unavailable while git-annex handles pushes");
        }
        let local = self.branch_to_push()?;
        if let Some(upstream) = &local.upstream {
            require_upstream_remote(self.repo, upstream)?;
            return Ok(TagDestination {
                local,
                remote: &upstream.remote,
                target: &upstream.branch,
                configure: false,
            });
        }
        match self.push() {
            PushRequest::SetUpstream { remote } => Ok(TagDestination {
                local,
                remote,
                target: &local.name,
                configure: true,
            }),
            PushRequest::Unavailable(reason) => Err(reason),
            PushRequest::Push => Err("The current branch cannot be pushed"),
        }
    }

    pub fn tag_push_unavailable(&self) -> Option<&'static str> {
        self.tag_destination().err()
    }

    pub fn matches_tag_request(&self, original: &TagPushRequest) -> bool {
        self.tag_destination().is_ok_and(|destination| {
            // A set-upstream prompt has its own remote and branch fields.
            let matches_target = destination.configure
                || (destination.remote == original.remote
                    && destination.target == original.branch
                    && self.repo.push_destinations.get(destination.remote).copied()
                        == original.expected_destinations);
            matches_target
                && destination.local.name == original.local_branch
                && destination.local.target == original.head
                && destination.configure == original.set_upstream
                && destination.local.configured_upstream() == original.previous_upstream.as_ref()
        })
    }

    pub fn tag_request(&self, mode: TagPushMode) -> Option<TagPushRequest> {
        let destination = self.tag_destination().ok()?;
        Some(TagPushRequest {
            check_default_branch: false,
            previous_upstream: destination.local.configured_upstream().cloned(),
            mode,
            remote: destination.remote.to_owned(),
            expected_destinations: self.repo.push_destinations.get(destination.remote).copied(),
            branch: destination.target.to_owned(),
            local_branch: destination.local.name.clone(),
            head: destination.local.target.clone(),
            set_upstream: destination.configure,
        })
    }
}

struct TagDestination<'a> {
    local: &'a Branch,
    remote: &'a str,
    target: &'a str,
    configure: bool,
}

pub(super) fn require_upstream_remote(
    repo: &RepoState,
    upstream: &Upstream,
) -> Result<(), &'static str> {
    let remotes = repo.remotes.ready().ok_or(REPOSITORY_LOADING_REASON)?;
    if !remotes.iter().any(|remote| remote.name == upstream.remote) {
        return Err("The configured upstream remote is unavailable");
    }
    Ok(())
}

pub(super) fn upstream_is_live(repo: &RepoState, upstream: Option<&Upstream>) -> bool {
    let Some(upstream) = upstream else {
        return false;
    };
    repo.remote_branches.ready().is_some_and(|branches| {
        branches.iter().any(|candidate| {
            candidate.remote == upstream.remote && candidate.name == upstream.branch
        })
    })
}
