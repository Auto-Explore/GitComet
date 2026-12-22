use super::{AppState, Msg, RepoId, RepoState};
use gitcomet_core::branch_ops::{PushBranchTo, PushHead};
use gitcomet_core::domain::{Upstream, short_commit_id};
use gitcomet_state::model::RepoLifetime;
use gitcomet_state::msg::{BranchOp, TagPushCommand};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PushConfirmation {
    opening: RepoLifetime,
    action: PushAction,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PushAction {
    Head(PushHead),
    Branch(PushBranchTo),
    WithTags(TagPushCommand),
}

impl PushConfirmation {
    pub(super) fn for_push(repo: &RepoState, message: &Msg) -> Option<Self> {
        let action = match message {
            Msg::Push { .. } | Msg::PushSetUpstream { .. } => {
                let local = repo.current_local_branch()?;
                let (destination, set_upstream) = match message {
                    Msg::PushSetUpstream { remote, branch, .. } => (
                        Upstream {
                            remote: remote.clone(),
                            branch: branch.clone(),
                        },
                        true,
                    ),
                    _ => (local.upstream.clone()?, false),
                };
                if set_upstream && local.upstream.is_some() {
                    return None;
                }
                PushAction::Head(repo.push_head_target(
                    local,
                    Some(local.target.clone()),
                    destination,
                    set_upstream,
                ))
            }
            Msg::PushWithTags { push, .. } => PushAction::WithTags(push.clone()),
            Msg::BranchOp {
                op: BranchOp::Push(request),
                ..
            } => PushAction::Branch(request.clone()),
            _ => return None,
        };
        Some(Self {
            opening: repo.lifetime_id(),
            action,
        })
    }

    pub(super) fn needs_confirmation(&self, repo: &RepoState) -> bool {
        let (local, remote, branch) = self.target();
        repo.warns_on_default_branch_push(local, remote, branch)
    }

    fn target(&self) -> (&str, &str, &str) {
        match &self.action {
            PushAction::Head(push) => (
                &push.local_branch,
                &push.destination.remote,
                &push.destination.branch,
            ),
            PushAction::Branch(push) => (&push.local_branch, &push.remote, &push.remote_branch),
            PushAction::WithTags(push) => (
                &push.request.local_branch,
                &push.request.remote,
                &push.request.branch,
            ),
        }
    }

    pub(super) fn branch(&self) -> &str {
        self.target().2
    }

    pub(super) fn description(&self) -> String {
        let (local, remote, branch) = self.target();
        let changes = match &self.action {
            PushAction::Branch(push) if push.partial() => format!(
                "changes through {} on ‘{local}’",
                short_commit_id(push.new_tip.as_ref())
            ),
            PushAction::WithTags(push) => match push.request.mode {
                gitcomet_core::tag_push::TagPushMode::FollowAnnotated => {
                    format!("changes from ‘{local}’ and reachable annotated tags")
                }
                gitcomet_core::tag_push::TagPushMode::All => {
                    format!("changes from ‘{local}’ and all local tags")
                }
            },
            _ => format!("changes from ‘{local}’"),
        };
        format!(
            "You are about to push {changes} to ‘{remote}/{branch}’, the default branch of ‘{remote}’."
        )
    }

    pub(super) fn confirmed_message(&self, state: &AppState, repo_id: RepoId) -> Option<Msg> {
        let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
        let (local, remote, branch) = self.target();
        if state.active_repo != Some(repo_id)
            || repo.lifetime_id() != self.opening
            || repo.open.ready().is_none()
            || !repo.warns_on_default_branch_push(local, remote, branch)
        {
            return None;
        }
        let source = repo.local_branch(local)?;
        let (head, set_upstream, expected) = match &self.action {
            PushAction::Head(push) => (
                push.local_head.as_ref(),
                push.set_upstream,
                push.expected_destinations,
            ),
            PushAction::Branch(push) => (
                Some(&push.local_tip),
                push.set_upstream,
                push.expected_destinations,
            ),
            PushAction::WithTags(push) => (
                Some(&push.request.head),
                push.request.set_upstream,
                push.request.expected_destinations,
            ),
        };
        if Some(&source.target) != head || expected != repo.push_destinations.get(remote).copied() {
            return None;
        }
        if !matches!(&self.action, PushAction::Branch(_))
            && (repo.head_branch.ready()?.as_str() != local
                || repo.annex_takes_over_pull_push(&state.large_file_settings))
        {
            return None;
        }
        match source.upstream.as_ref() {
            Some(upstream)
                if !set_upstream && upstream.remote == remote && upstream.branch == branch => {}
            None if set_upstream => {}
            _ => return None,
        }
        Some(self.clone().message(repo_id, true))
    }

    pub(super) fn message(self, repo_id: RepoId, confirmed: bool) -> Msg {
        let (local, _, branch) = self.target();
        let check_default_branch = !confirmed && local != branch;
        let op = match self.action {
            PushAction::Head(mut request) => {
                request.check_default_branch = check_default_branch;
                // Only a confirmed push names the tip the user approved. The
                // branch list can trail a commit made a moment ago.
                if !confirmed {
                    request.local_head = None;
                }
                BranchOp::PushHead(request)
            }
            PushAction::Branch(mut request) => {
                request.check_default_branch = check_default_branch;
                BranchOp::Push(request)
            }
            PushAction::WithTags(mut push) => {
                push.request.check_default_branch = check_default_branch;
                return Msg::PushWithTags { repo_id, push };
            }
        };
        Msg::BranchOp { repo_id, op }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommitSubmission {
    pub repo_id: RepoId,
    pub request: gitcomet_state::model::CommitRequest,
    pub parent_message: Option<String>,
    pub shelve: Option<gitcomet_state::model::SubmoduleShelve>,
}

impl CommitSubmission {
    pub(super) fn into_message(self) -> Msg {
        let Self {
            repo_id,
            request,
            parent_message,
            shelve,
        } = self;
        if let Some(parent_message) = parent_message {
            return Msg::CommitLinked {
                child: repo_id,
                request,
                parent_message,
                shelve,
            };
        }
        match shelve {
            Some(shelve) => Msg::CommitShelvingSubmodules {
                repo_id,
                request,
                shelve,
            },
            None => Msg::Commit { repo_id, request },
        }
    }

    pub(super) fn needs_confirmation(&self) -> bool {
        self.request
            .push_plan
            .as_ref()
            .is_some_and(|plan| plan.warnings().next().is_some())
    }

    pub(super) fn matches_repository(&self, state: &AppState) -> bool {
        let Some(plan) = self.request.push_plan.as_deref() else {
            return true;
        };
        state.active_repo == Some(self.repo_id)
            && (self.parent_message.is_none() || state.linked_commit.is_none())
            && gitcomet_state::model::CommitPushPlan::capture(
                state,
                self.repo_id,
                self.parent_message.is_some(),
            )
            .as_ref()
                == Some(plan)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DefaultBranchPushPrompt {
    Push(PushConfirmation),
    Commit(CommitSubmission),
}
