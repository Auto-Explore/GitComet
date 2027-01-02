use super::conflict_load::{start_conflict_target_reload, start_current_conflict_target_reload};
use super::git_flow;
use super::util::{
    DiffReloadMode, SelectedConflictTarget, apply_selected_diff_load_plan_state,
    apply_selected_diff_load_plan_state_with_reload_mode, diff_reload_effects,
    format_failure_summary, push_action_log, push_command_log, push_failed_command_log,
    refresh_full_effects, refresh_primary_effects, selected_conflict_target,
    selected_diff_load_plan,
};
use crate::model::{
    AppState, InteractiveCherryPickSetup, InteractiveRebaseSetup, LoadKind, Loadable, RepoId,
    RepoState,
};
use crate::msg::BranchOp;
use crate::msg::{Effect, RepoCommandKind, RepoExternalChange};
use crate::msg::{ReferenceEffect, RepoCommandEffect};
use crate::store::reducer::prepared::ReducerInputs;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::auth::StagedGitAuth;
use gitcomet_core::conflict_session::{ConflictRegionResolution, ConflictResolverStrategy};
use gitcomet_core::domain::{CommitId, DiffTarget, FileConflictKind};
use gitcomet_core::error::Error;
use gitcomet_core::services::{
    CheckoutRemoteBranchMode, CommandOutput, CommitRewrite, GitHooks, InteractiveRebaseEntry,
    PullMode, SafePushAfterCommitTarget,
};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) fn checkout_branch(repo_id: RepoId, name: String) -> Vec<Effect> {
    vec![Effect::CheckoutBranch { repo_id, name }]
}

pub(super) fn checkout_remote_branch(
    repo_id: RepoId,
    remote: String,
    branch: String,
    local_branch: String,
    mode: CheckoutRemoteBranchMode,
) -> Vec<Effect> {
    vec![Effect::CheckoutRemoteBranch {
        repo_id,
        remote,
        branch,
        local_branch,
        mode,
    }]
}

pub(super) fn create_branch_and_checkout(
    repo_id: RepoId,
    name: String,
    target: String,
    force: bool,
) -> Vec<Effect> {
    vec![Effect::CreateBranchAndCheckout {
        repo_id,
        name,
        target,
        force,
    }]
}

pub(super) fn rename_branch(
    repo_id: RepoId,
    old_name: String,
    new_name: String,
    force: bool,
) -> Vec<Effect> {
    vec![Effect::RenameBranch {
        repo_id,
        old_name,
        new_name,
        force,
    }]
}

pub(super) fn delete_branch(repo_id: RepoId, name: String, force: bool) -> Vec<Effect> {
    vec![Effect::DeleteBranch {
        repo_id,
        name,
        force,
    }]
}

pub(super) fn add_submodule(
    repo_id: RepoId,
    url: String,
    path: PathBuf,
    branch: Option<String>,
    name: Option<String>,
    force: bool,
    approved_sources: Vec<gitcomet_core::services::SubmoduleTrustTarget>,
    remote_url_policy: gitcomet_core::remote_url::RemoteUrlPolicy,
) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::AddSubmodule {
        repo_id,
        url,
        path,
        branch,
        name,
        force,
        approved_sources,
        remote_url_policy,
        auth: None,
    })]
}

pub(super) fn update_submodules(
    repo_id: RepoId,
    approved_sources: Vec<gitcomet_core::services::SubmoduleTrustTarget>,
    remote_url_policy: gitcomet_core::remote_url::RemoteUrlPolicy,
) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::UpdateSubmodules {
        repo_id,
        approved_sources,
        remote_url_policy,
        auth: None,
    })]
}

pub(super) fn load_submodule(
    repo_id: RepoId,
    path: PathBuf,
    approved_sources: Vec<gitcomet_core::services::SubmoduleTrustTarget>,
    remote_url_policy: gitcomet_core::remote_url::RemoteUrlPolicy,
) -> Vec<Effect> {
    vec![Effect::RepoCommand(RepoCommandEffect::LoadSubmodule {
        repo_id,
        path,
        approved_sources,
        remote_url_policy,
        auth: None,
    })]
}

pub(super) fn safe_push_after_commit(
    state: &mut AppState,
    repo_id: RepoId,
    context: gitcomet_core::services::SafePushAfterCommitContext,
) -> Vec<Effect> {
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo.push_preflights_in_flight = repo.push_preflights_in_flight.saturating_add(1);
    }
    vec![Effect::RepoCommand(
        RepoCommandEffect::SafePushAfterCommit {
            repo_id,
            context,
            auth: None,
        },
    )]
}

enum InFlightKind<'a> {
    /// Fetch and prune: remote refs only.
    Pull,
    /// A pull proper, which also merges into the checkout.
    WorktreePull,
    Push,
    NamedPush(&'a str),
}

fn bump_in_flight(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    kind: InFlightKind<'_>,
) {
    if !repos.has_repository(&repo_id) {
        return;
    }
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        match kind {
            InFlightKind::Pull => {
                repo_state.pull_in_flight = repo_state.pull_in_flight.saturating_add(1);
            }
            InFlightKind::WorktreePull => {
                repo_state.pull_in_flight = repo_state.pull_in_flight.saturating_add(1);
                repo_state.worktree_pull_in_flight =
                    repo_state.worktree_pull_in_flight.saturating_add(1);
            }
            InFlightKind::Push | InFlightKind::NamedPush(_) => {
                repo_state.push_in_flight = repo_state.push_in_flight.saturating_add(1);
                if let InFlightKind::NamedPush(branch) = kind {
                    repo_state.named_pushes_in_flight.push(branch.into());
                }
            }
        }
        repo_state.bump_ops_rev();
    }
}

pub(super) fn run_large_file_command(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    command: gitcomet_core::large_files::LargeFileCommand,
) -> Vec<Effect> {
    run_large_file_command_with_auth(inputs, repos, state, repo_id, command, None)
}

fn run_large_file_command_with_auth(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    command: gitcomet_core::large_files::LargeFileCommand,
    auth: Option<StagedGitAuth>,
) -> Vec<Effect> {
    if command.repository_requirement().needs_working_tree()
        && super::refuse_bare_worktree_action(state, repo_id)
    {
        return Vec::new();
    }
    let pulls = command.pulls();
    let pushes = command.pushes();
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
        && repo.large_file_command_busy(&command)
    {
        let label = command.label();
        repo.pending
            .large_file_commands
            .push_back(crate::model::PendingLargeFileCommand { command, auth });
        repo.bump_ops_rev();
        super::util::push_notification(
            inputs,
            state,
            crate::model::AppNotificationKind::Info,
            format!("{label} queued until the running pull or push finishes."),
        );
        return Vec::new();
    }
    if pulls {
        bump_in_flight(repos, state, repo_id, InFlightKind::WorktreePull);
    }
    if pushes {
        bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    }
    super::begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(
        RepoCommandEffect::RunLargeFileCommand {
            repo_id,
            command,
            auth,
        },
    )]
}

pub(super) fn start_queued_large_file_commands(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    while let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        let Some(next) = repo.pending.large_file_commands.front() else {
            break;
        };
        if repo.large_file_command_busy(&next.command) {
            break;
        }
        let next = repo
            .pending
            .large_file_commands
            .pop_front()
            .expect("queued command");
        effects.extend(run_large_file_command_with_auth(
            inputs,
            repos,
            state,
            repo_id,
            next.command,
            next.auth,
        ));
    }
    effects
}

pub(super) fn fetch_all(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    let prune = state.remote_settings.prune_deleted_remote_branches_on_fetch;
    bump_in_flight(repos, state, repo_id, InFlightKind::Pull);
    vec![Effect::RepoCommand(RepoCommandEffect::FetchAll {
        repo_id,
        prune,
        auth: None,
    })]
}

pub(super) fn fetch_remote(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
) -> Vec<Effect> {
    let prune = state.remote_settings.prune_deleted_remote_branches_on_fetch;
    bump_in_flight(repos, state, repo_id, InFlightKind::Pull);
    vec![Effect::RepoCommand(RepoCommandEffect::FetchRemote {
        repo_id,
        remote,
        prune,
        auth: None,
    })]
}

pub(super) fn fetch_refspecs(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    refspecs: Vec<String>,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Pull);
    vec![Effect::RepoCommand(RepoCommandEffect::FetchRefspecs {
        repo_id,
        remote,
        refspecs,
        auth: None,
    })]
}

pub(super) fn prune_merged_branches(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Pull);
    vec![Effect::RepoCommand(
        RepoCommandEffect::PruneMergedBranches { repo_id },
    )]
}

pub(super) fn prune_local_tags(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Pull);
    vec![Effect::RepoCommand(RepoCommandEffect::PruneLocalTags {
        repo_id,
    })]
}

pub(super) fn pull(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    mode: PullMode,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::WorktreePull);
    vec![Effect::RepoCommand(RepoCommandEffect::Pull {
        repo_id,
        mode,
        scope: state.remote_settings.pull_fetch_scope,
        auth: None,
    })]
}

pub(super) fn pull_branch(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    branch: String,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::WorktreePull);
    vec![Effect::RepoCommand(RepoCommandEffect::PullBranch {
        repo_id,
        remote,
        branch,
        auth: None,
    })]
}

pub(super) fn push_with_tags(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    push: crate::msg::TagPushCommand,
) -> Vec<Effect> {
    if let Some(effects) = super::annex_adjusted_refusal(inputs, state, repo_id, "Push with tags") {
        return effects;
    }
    let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    if repo.lifetime_id() != push.opening || repo.open.ready().is_none() {
        return Vec::new();
    }
    if !repo.matches_tag_destination(&push.request) {
        repo.feedback_mut().last_error =
            Some("The push destinations changed. Open Push again to confirm them.".into());
        return Vec::new();
    }
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::PushWithTags {
        repo_id,
        push,
        auth: None,
    })]
}

pub(super) fn begin_push(repos: &RepositoryRuntimes, state: &mut AppState, repo_id: RepoId) {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
}

pub(super) fn push(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::Push {
        repo_id,
        auth: None,
    })]
}

pub(super) fn push_after_commit(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    target: SafePushAfterCommitTarget,
    set_upstream: bool,
    hooks: GitHooks,
) -> Vec<Effect> {
    push_after_commit_with_auth(repos, state, repo_id, target, set_upstream, hooks, None)
}

fn push_after_commit_with_auth(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    target: SafePushAfterCommitTarget,
    set_upstream: bool,
    hooks: GitHooks,
    auth: Option<StagedGitAuth>,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::PushAfterCommit {
        repo_id,
        target,
        set_upstream,
        hooks,
        auth,
    })]
}

pub(super) fn force_push(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::ForcePush {
        repo_id,
        auth: None,
    })]
}

pub(super) fn force_push_with_lease(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    lease: gitcomet_core::services::ForcePushLease,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::ForcePushWithLease {
        repo_id,
        lease,
        auth: None,
    })]
}

pub(super) fn push_set_upstream(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    branch: String,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::PushSetUpstream {
        repo_id,
        remote,
        branch,
        auth: None,
    })]
}

pub(super) fn delete_remote_branch(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    branch: String,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::DeleteRemoteBranch {
        repo_id,
        remote,
        branch,
        auth: None,
    })]
}

pub(super) fn delete_remote_branches(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    branches: Vec<String>,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(
        RepoCommandEffect::DeleteRemoteBranches {
            repo_id,
            remote,
            branches,
            auth: None,
        },
    )]
}

pub(super) fn squash_commits(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    oldest: gitcomet_core::domain::CommitId,
    expected_head: gitcomet_core::domain::CommitId,
    message: String,
    count: usize,
) -> Vec<Effect> {
    // Re-validate against the current selection and log: both may have
    // changed between opening the prompt and confirming.
    let plan = state
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .and_then(super::effects::squash_plan_for_repo);
    let still_valid = plan
        .as_ref()
        .is_some_and(|p| p.oldest == oldest && p.head == expected_head);
    if !still_valid || message.trim().is_empty() {
        super::util::push_notification(
            inputs,
            state,
            crate::model::AppNotificationKind::Warning,
            "Squash cancelled: the selected commits are no longer squashable.".to_string(),
        );
        return Vec::new();
    }
    let plan = plan.unwrap();

    // Range ends at HEAD: use the fast commit-tree + update-ref path that
    // does not touch the worktree or index.
    if plan.head == plan.actual_head {
        super::begin_local_action(state, repo_id);
        return vec![Effect::RepoCommand(RepoCommandEffect::SquashCommits {
            repo_id,
            oldest,
            expected_head,
            message,
            count,
        })];
    }

    // Intermediate range: load the full commit list from base..HEAD so we
    // can build a rebase todo that squashes only the selected commits.
    vec![Effect::LoadSquashRebaseSetup {
        repo_id,
        base: plan.oldest_parent,
        actual_head: plan.actual_head,
        selected_ids: Arc::unwrap_or_clone(plan.ordered_ids),
        reword_id: oldest,
        message,
        count,
    }]
}

pub(super) fn rewrite_commit(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: gitcomet_core::domain::CommitId,
    expected_head: gitcomet_core::services::CheckedOutHead,
    rewrite: CommitRewrite,
) -> Vec<Effect> {
    let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
        return Vec::new();
    };
    // The history or the checkout may have changed since the dialog opened.
    let head = repo.head_commit_id();
    let refusal = if head.as_ref() != Some(&expected_head.commit) {
        Some("HEAD has moved since you chose the commit, so nothing was changed.")
    } else if repo.checked_out_head().as_ref() != Some(&expected_head) {
        Some(
            "The branch you chose the commit on is not checked out any more, so nothing was changed.",
        )
    } else {
        let position = repo.find_first_parent_position(&commit_id, head.as_ref());
        repo.commit_rewrite_disabled_reason(&commit_id, rewrite, position)
    };
    if let Some(refusal) = refusal {
        let label = rewrite.label();
        super::util::push_notification(
            inputs,
            state,
            crate::model::AppNotificationKind::Warning,
            format!("{label}: {refusal}"),
        );
        return Vec::new();
    }
    super::begin_local_action(state, repo_id);
    vec![Effect::RepoCommand(RepoCommandEffect::RewriteCommit {
        repo_id,
        commit_id,
        expected_head,
        rewrite,
        auth: None,
    })]
}

pub(super) fn load_interactive_rebase_setup(
    state: &mut AppState,
    repo_id: RepoId,
    base: String,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.interactive_rebase_setup = Some(InteractiveRebaseSetup {
            base: base.clone(),
            entries: Loadable::Loading,
        });
    }
    vec![Effect::LoadInteractiveRebaseSetup { repo_id, base }]
}

pub(super) fn open_interactive_cherry_pick_setup(
    state: &mut AppState,
    repo_id: RepoId,
    entries: Vec<InteractiveRebaseEntry>,
    source_colors: Vec<(String, u8)>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.interactive_rebase_setup = None;
        // The entries arrive seeded with subjects only (the log page carries
        // no bodies); load the full messages so a reword edit doesn't start
        // from — and then silently commit — a body-less seed.
        let ids = entries
            .iter()
            .map(|entry| entry.commit_id.clone())
            .collect();
        repo_state.interactive_cherry_pick_setup = Some(InteractiveCherryPickSetup {
            entries: Arc::new(entries),
            source_colors: Arc::new(source_colors),
            full_messages: Loadable::Loading,
        });
        return vec![Effect::LoadInteractiveCherryPickMessages { repo_id, ids }];
    }
    vec![]
}

pub(super) fn cancel_interactive_rebase_setup(
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.interactive_rebase_setup = None;
    }
    vec![]
}

pub(super) fn cancel_interactive_cherry_pick_setup(
    state: &mut AppState,
    repo_id: RepoId,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo_state.interactive_cherry_pick_setup = None;
    }
    vec![]
}

pub(super) fn push_tag(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    name: String,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::PushTag {
        repo_id,
        remote,
        name,
        auth: None,
    })]
}

pub(super) fn branch_op(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    op: BranchOp,
) -> Vec<Effect> {
    match &op {
        BranchOp::Push(request) => bump_in_flight(
            repos,
            state,
            repo_id,
            InFlightKind::NamedPush(&request.local_branch),
        ),
        BranchOp::FastForward(_) => bump_in_flight(repos, state, repo_id, InFlightKind::Pull),
        BranchOp::SetUpstream { .. } | BranchOp::UnsetUpstream { .. } => {
            super::begin_local_action(state, repo_id)
        }
    }
    vec![Effect::RepoCommand(RepoCommandEffect::BranchOp {
        repo_id,
        op,
        auth: None,
    })]
}

pub(super) fn delete_remote_tag(
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    remote: String,
    name: String,
) -> Vec<Effect> {
    bump_in_flight(repos, state, repo_id, InFlightKind::Push);
    vec![Effect::RepoCommand(RepoCommandEffect::DeleteRemoteTag {
        repo_id,
        remote,
        name,
        auth: None,
    })]
}

/// Drop any loaded blame once the content it describes is known to be stale —
/// after a working-tree mutation (stage/unstage/apply patch/commit), after a
/// reload whose result actually differed (`diff_loaded`/`diff_file_loaded`), or
/// after a git-state event that may have moved HEAD. The blame annotation column
/// is derived from the same content the diff shows; leaving blame `Ready` would
/// make `request_blame_for_current_target` treat the target as already attempted
/// and keep painting stale attribution and staged/unstaged labels. `blame_path`
/// and `blame_source` are intentionally preserved so the view reloads the same
/// target's blame against the new content.
pub(super) fn invalidate_loaded_blame(repo_state: &mut RepoState) {
    if !matches!(repo_state.diff_state.blame, Loadable::NotLoaded) {
        // Keep the outgoing annotations available to the view so the column
        // stays painted across the reload; the target is unchanged, so they
        // still describe the right file.
        repo_state.retain_blame_while_loading();
        repo_state.diff_state.blame = Loadable::NotLoaded;
    }
}

/// Completion handling for `InternalMsg::CommitFinished`.
pub(super) fn commit_finished(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    result: std::result::Result<(), Error>,
    amend: bool,
    handled_by_prompt: bool,
) -> Vec<Effect> {
    let label = if amend { "Amend" } else { "Commit" };
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    repo_state.local_actions_in_flight = repo_state.local_actions_in_flight.saturating_sub(1);
    repo_state.commit_in_flight = repo_state.commit_in_flight.saturating_sub(1);
    repo_state.bump_ops_rev();
    // Hooks can rewrite files.
    repo_state.bump_local_worktree_write_rev();
    match result {
        Ok(()) => {
            repo_state.feedback_mut().last_error = None;
            repo_state.set_recent_commit_messages(Loadable::NotLoaded);
            repo_state.set_diff_target(None);
            repo_state.diff_state.clear_loads();
            repo_state.diff_state.inline_submodule_diff = None;
            repo_state.bump_diff_state_rev();
            invalidate_loaded_blame(repo_state);
            push_action_log(
                inputs,
                repo_state,
                true,
                label.to_string(),
                format!("{label}: Completed"),
                None,
                false,
            );
        }
        Err(e) => {
            let summary = format_failure_summary(label, &e);
            if !handled_by_prompt {
                repo_state.feedback_mut().last_error = Some(summary.clone());
            }
            push_action_log(
                inputs,
                repo_state,
                false,
                label.to_string(),
                summary,
                Some(&e),
                handled_by_prompt,
            );
        }
    }
    refresh_primary_effects(repo_state)
}

pub(super) fn safe_push_after_commit_finished(
    inputs: &ReducerInputs,
    repos: &RepositoryRuntimes,
    state: &mut AppState,
    repo_id: RepoId,
    hooks: GitHooks,
    auth: Option<StagedGitAuth>,
    result: std::result::Result<gitcomet_core::services::SafePushAfterCommitDecision, Error>,
    handled_by_prompt: bool,
) -> Vec<Effect> {
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        repo.push_preflights_in_flight = repo.push_preflights_in_flight.saturating_sub(1);
    }
    match result {
        Ok(gitcomet_core::services::SafePushAfterCommitDecision::Push { target }) => {
            if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
                repo_state.pending.force_push_lease = None;
            }
            push_after_commit_with_auth(repos, state, repo_id, target, false, hooks, auth)
        }
        Ok(gitcomet_core::services::SafePushAfterCommitDecision::PushSetUpstream { target }) => {
            if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) {
                repo_state.pending.force_push_lease = None;
            }
            push_after_commit_with_auth(repos, state, repo_id, target, true, hooks, auth)
        }
        Ok(gitcomet_core::services::SafePushAfterCommitDecision::Blocked { summary, lease }) => {
            let git_log_settings = state.git_log_settings;
            let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
                return Vec::new();
            };
            let full_summary = format!("Push after commit blocked: {summary}");
            repo_state.pending.force_push_lease = lease;
            repo_state.feedback_mut().last_error = Some(full_summary.clone());
            push_action_log(
                inputs,
                repo_state,
                false,
                "Push after commit".to_string(),
                full_summary,
                None,
                false,
            );
            refresh_full_effects(repo_state, git_log_settings)
        }
        Err(e) => {
            let git_log_settings = state.git_log_settings;
            let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
                return Vec::new();
            };
            repo_state.pending.force_push_lease = None;
            let summary = format_failure_summary("Push after commit", &e);
            if !handled_by_prompt {
                repo_state.feedback_mut().last_error = Some(summary.clone());
            }
            push_action_log(
                inputs,
                repo_state,
                false,
                "Push after commit".to_string(),
                summary,
                Some(&e),
                handled_by_prompt,
            );
            refresh_full_effects(repo_state, git_log_settings)
        }
    }
}

/// Support facts come from config, remotes, `.gitattributes`, HEAD,
/// git-annex's logs and local object stores. A reload reads the index and every attributes file, so
/// commands that change none of those skip it.
fn command_may_change_large_file_support(command: &RepoCommandKind) -> bool {
    match command {
        RepoCommandKind::GitFlow(command) => command.changes_head(),
        RepoCommandKind::BranchOp(_) => false,
        RepoCommandKind::LargeFile { command } => {
            use gitcomet_core::large_files::LargeFileCommand as C;
            match command {
                C::LfsPull { .. } | C::LfsFetchForDiff { .. }
                | C::LfsInstall | C::LfsTrack { .. } | C::LfsFetchAll
                | C::AnnexAdd { .. } | C::AnnexPull { .. } | C::AnnexPush { .. }
                | C::AnnexSync { .. } | C::AnnexInit | C::AnnexAdjust { .. }
                | C::AnnexLeaveAdjusted { .. } | C::AnnexEnableRemote { .. }
                | C::AnnexInitRemote { .. } | C::AnnexTrust { .. }
                | C::AnnexVerifyRemote { .. }
                | C::AnnexDescribe { .. } | C::AnnexNumcopies { .. }
                | C::AnnexWebapp | C::AnnexStopAssistant | C::AnnexRestage => true,
                C::LfsPushAll { .. } | C::LfsPrune
                | C::LfsFsck | C::LfsLock { .. } | C::LfsUnlock { .. }
                | C::AnnexGet { .. } | C::AnnexGetKeys { .. } | C::AnnexDrop { .. }
                | C::AnnexCopy { .. } | C::AnnexMove { .. } | C::AnnexUnlock { .. }
                | C::AnnexLock { .. } | C::AnnexFsck
                | C::AnnexDropUnused { .. } => false,
            }
        }
        // New commits or checked-out files can bring other `.gitattributes`.
        RepoCommandKind::Pull { .. }
        | RepoCommandKind::PullBranch { .. }
        | RepoCommandKind::MergeRef { .. }
        | RepoCommandKind::SquashRef { .. }
        | RepoCommandKind::Reset { .. }
        | RepoCommandKind::SquashCommits { .. }
        | RepoCommandKind::Rebase { .. }
        | RepoCommandKind::RebaseContinue
        | RepoCommandKind::RebaseAbort
        | RepoCommandKind::RewriteCommit { .. }
        | RepoCommandKind::InteractiveRebase { .. }
        | RepoCommandKind::InteractiveCherryPick { .. }
        | RepoCommandKind::CherryPick { .. }
        | RepoCommandKind::Revert { .. }
        | RepoCommandKind::MergeAbort
        | RepoCommandKind::ApplyPatch { .. }
        | RepoCommandKind::ApplyFileChange { .. }
        | RepoCommandKind::SaveWorktreeFile { .. }
        | RepoCommandKind::AppendGitattributesRule { .. }
        // Annex repositories are listed under their remote names.
        | RepoCommandKind::AddRemote { .. }
        | RepoCommandKind::RemoveRemote { .. }
        | RepoCommandKind::SetRemoteUrl { .. } => true,
        RepoCommandKind::FetchAll
        | RepoCommandKind::FetchRemote { .. }
        | RepoCommandKind::FetchRefspecs { .. }
        | RepoCommandKind::PruneMergedBranches
        | RepoCommandKind::PruneLocalTags
        | RepoCommandKind::Push
        | RepoCommandKind::PushWithTags { .. }
        | RepoCommandKind::PushAfterCommit { .. }
        | RepoCommandKind::ForcePush
        | RepoCommandKind::ForcePushWithLease { .. }
        | RepoCommandKind::PushSetUpstream { .. }
        | RepoCommandKind::PushSubmodules { .. }
        | RepoCommandKind::DeleteRemoteBranch { .. }
        | RepoCommandKind::DeleteRemoteBranches { .. }
        | RepoCommandKind::CreateTag { .. }
        | RepoCommandKind::DeleteTag { .. }
        | RepoCommandKind::PushTag { .. }
        | RepoCommandKind::DeleteRemoteTag { .. }
        | RepoCommandKind::CheckoutConflict { .. }
        | RepoCommandKind::AcceptConflictDeletion { .. }
        | RepoCommandKind::CheckoutConflictBase { .. }
        | RepoCommandKind::LaunchMergetool { .. }
        | RepoCommandKind::AppendGitignorePatterns { .. }
        | RepoCommandKind::ExportPatch { .. }
        | RepoCommandKind::AddWorktree { .. }
        | RepoCommandKind::RemoveWorktree { .. }
        | RepoCommandKind::ForceRemoveWorktree { .. }
        | RepoCommandKind::AddSubmodule { .. }
        | RepoCommandKind::UpdateSubmodules { .. }
        | RepoCommandKind::LoadSubmodule { .. }
        | RepoCommandKind::ChangeSubmodulePointer { .. }
        | RepoCommandKind::RemoveSubmodule { .. }
        | RepoCommandKind::StageHunk
        | RepoCommandKind::UnstageHunk
        | RepoCommandKind::ApplyWorktreePatch { .. }
        // Rewording keeps every tree as it was.
        | RepoCommandKind::RewordCommit { .. }
        | RepoCommandKind::RunMaintenance => false,
    }
}

/// Whether the command was counted in `local_actions_in_flight` when it
/// started. Exhaustive, so a new command must be classified here.
fn tracks_local_actions_in_flight(command: &RepoCommandKind) -> bool {
    match command {
        RepoCommandKind::MergeRef { .. }
        | RepoCommandKind::SquashRef { .. }
        | RepoCommandKind::Reset { .. }
        | RepoCommandKind::SquashCommits { .. }
        | RepoCommandKind::RewordCommit { .. }
        | RepoCommandKind::Rebase { .. }
        | RepoCommandKind::RebaseContinue
        | RepoCommandKind::RebaseAbort
        | RepoCommandKind::RewriteCommit { .. }
        | RepoCommandKind::InteractiveRebase { .. }
        | RepoCommandKind::InteractiveCherryPick { .. }
        | RepoCommandKind::CherryPick { .. }
        | RepoCommandKind::Revert { .. }
        | RepoCommandKind::ApplyFileChange { .. }
        | RepoCommandKind::MergeAbort
        | RepoCommandKind::CreateTag { .. }
        | RepoCommandKind::DeleteTag { .. }
        | RepoCommandKind::GitFlow(_)
        | RepoCommandKind::AddRemote { .. }
        | RepoCommandKind::RemoveRemote { .. }
        | RepoCommandKind::SetRemoteUrl { .. }
        | RepoCommandKind::BranchOp(
            BranchOp::SetUpstream { .. } | BranchOp::UnsetUpstream { .. },
        )
        | RepoCommandKind::CheckoutConflict { .. }
        | RepoCommandKind::AcceptConflictDeletion { .. }
        | RepoCommandKind::CheckoutConflictBase { .. }
        | RepoCommandKind::LaunchMergetool { .. }
        | RepoCommandKind::SaveWorktreeFile { .. }
        | RepoCommandKind::AppendGitignorePatterns { .. }
        | RepoCommandKind::AppendGitattributesRule { .. }
        | RepoCommandKind::LargeFile { .. }
        | RepoCommandKind::ExportPatch { .. }
        | RepoCommandKind::ApplyPatch { .. }
        | RepoCommandKind::AddSubmodule { .. }
        | RepoCommandKind::UpdateSubmodules { .. }
        | RepoCommandKind::LoadSubmodule { .. }
        | RepoCommandKind::ChangeSubmodulePointer { .. }
        | RepoCommandKind::RemoveSubmodule { .. }
        | RepoCommandKind::StageHunk
        | RepoCommandKind::UnstageHunk
        | RepoCommandKind::ApplyWorktreePatch { .. } => true,
        // Counted as a pull, a push or a worktree operation, or not at all.
        RepoCommandKind::FetchAll
        | RepoCommandKind::FetchRemote { .. }
        | RepoCommandKind::FetchRefspecs { .. }
        | RepoCommandKind::PruneMergedBranches
        | RepoCommandKind::PruneLocalTags
        | RepoCommandKind::RunMaintenance
        | RepoCommandKind::Pull { .. }
        | RepoCommandKind::PullBranch { .. }
        | RepoCommandKind::Push
        | RepoCommandKind::PushWithTags { .. }
        | RepoCommandKind::PushAfterCommit { .. }
        | RepoCommandKind::ForcePush
        | RepoCommandKind::ForcePushWithLease { .. }
        | RepoCommandKind::PushSetUpstream { .. }
        | RepoCommandKind::PushSubmodules { .. }
        | RepoCommandKind::DeleteRemoteBranch { .. }
        | RepoCommandKind::DeleteRemoteBranches { .. }
        | RepoCommandKind::PushTag { .. }
        | RepoCommandKind::DeleteRemoteTag { .. }
        | RepoCommandKind::AddWorktree { .. }
        | RepoCommandKind::RemoveWorktree { .. }
        | RepoCommandKind::ForceRemoveWorktree { .. }
        | RepoCommandKind::BranchOp(BranchOp::FastForward(_) | BranchOp::Push(_)) => false,
    }
}

/// Mirror of `sequencer_effect_repo`: the commands whose effects are counted
/// while they run. `sequencer_commands_release_their_count` pairs the two.
pub(super) fn command_touches_sequencer_state(command: &RepoCommandKind) -> bool {
    matches!(
        command,
        RepoCommandKind::MergeRef { .. }
            | RepoCommandKind::SquashRef { .. }
            | RepoCommandKind::SquashCommits { .. }
            | RepoCommandKind::RewordCommit { .. }
            | RepoCommandKind::Reset { .. }
            | RepoCommandKind::Rebase { .. }
            | RepoCommandKind::RebaseContinue
            | RepoCommandKind::RebaseAbort
            | RepoCommandKind::RewriteCommit { .. }
            | RepoCommandKind::InteractiveRebase { .. }
            | RepoCommandKind::InteractiveCherryPick { .. }
            | RepoCommandKind::CherryPick { .. }
            | RepoCommandKind::Revert { .. }
            | RepoCommandKind::ApplyFileChange { commit: true, .. }
            | RepoCommandKind::MergeAbort
    )
}

fn command_clears_pending_force_push_lease(command: &RepoCommandKind) -> bool {
    matches!(
        command,
        RepoCommandKind::Pull { .. }
            | RepoCommandKind::PullBranch { .. }
            | RepoCommandKind::MergeRef { .. }
            | RepoCommandKind::SquashRef { .. }
            | RepoCommandKind::PushWithTags { .. }
            | RepoCommandKind::Push
            | RepoCommandKind::PushAfterCommit { .. }
            | RepoCommandKind::ForcePush
            | RepoCommandKind::ForcePushWithLease { .. }
            | RepoCommandKind::PushSetUpstream { .. }
            | RepoCommandKind::Reset { .. }
            | RepoCommandKind::RewordCommit { .. }
            | RepoCommandKind::Rebase { .. }
            | RepoCommandKind::RebaseContinue
            | RepoCommandKind::RebaseAbort
            | RepoCommandKind::RewriteCommit { .. }
            | RepoCommandKind::InteractiveRebase { .. }
            | RepoCommandKind::InteractiveCherryPick { .. }
            | RepoCommandKind::CherryPick { .. }
            | RepoCommandKind::Revert { .. }
            | RepoCommandKind::ApplyFileChange { commit: true, .. }
            | RepoCommandKind::MergeAbort
    )
}

pub(super) fn command_clears_diff_selection(command: &RepoCommandKind) -> bool {
    matches!(
        command,
        RepoCommandKind::Reset { .. }
            | RepoCommandKind::SquashCommits { .. }
            | RepoCommandKind::RewordCommit { .. }
            | RepoCommandKind::Rebase { .. }
            | RepoCommandKind::RebaseContinue
            | RepoCommandKind::RebaseAbort
            | RepoCommandKind::RewriteCommit { .. }
            | RepoCommandKind::InteractiveRebase { .. }
            | RepoCommandKind::InteractiveCherryPick { .. }
            | RepoCommandKind::CherryPick { .. }
            | RepoCommandKind::Revert { .. }
            | RepoCommandKind::MergeAbort
    )
}

fn changed_submodule_path(command: &RepoCommandKind) -> Option<&std::path::Path> {
    match command {
        RepoCommandKind::LoadSubmodule { path, .. }
        | RepoCommandKind::ChangeSubmodulePointer { path, .. } => Some(path.as_path()),
        _ => None,
    }
}

pub(super) fn command_changes_selected_submodule(
    target: &DiffTarget,
    command: &RepoCommandKind,
) -> bool {
    let DiffTarget::WorkingTree { path, .. } = target else {
        return false;
    };
    if let Some(changed_path) = changed_submodule_path(command) {
        if path.as_path() != changed_path {
            return false;
        }
    } else if !matches!(command, RepoCommandKind::UpdateSubmodules { .. }) {
        return false;
    }

    true
}

fn selected_submodule_target_changed_by_command(
    inputs: &ReducerInputs,
    repo_state: &RepoState,
    command: &RepoCommandKind,
) -> Option<DiffTarget> {
    let target = repo_state.diff_state.diff_target.as_ref()?;
    if !command_changes_selected_submodule(target, command) {
        return None;
    }

    let summary_is_active = !matches!(repo_state.diff_state.submodule_summary, Loadable::NotLoaded);
    (summary_is_active
        || selected_diff_load_plan(inputs, repo_state, target).load_submodule_summary)
        .then(|| target.clone())
}

fn reload_after_partial_patch(
    inputs: &ReducerInputs,
    repo_state: &mut RepoState,
    command: &RepoCommandKind,
    extra_effects: &mut Vec<Effect>,
) {
    let change = match command {
        RepoCommandKind::StageHunk | RepoCommandKind::UnstageHunk => RepoExternalChange::Index,
        RepoCommandKind::ApplyWorktreePatch { .. } => RepoExternalChange::Worktree,
        _ => return,
    };
    // Completion carries no path, and the user may have moved on. Refresh
    // every session that reads the changed side, even without a watcher.
    // Worktree writes already advance local_worktree_write_rev.
    if change.index {
        repo_state.record_external_diff_change(&change);
    }
    extra_effects.extend(super::diff_session::reload_worktree_sessions(
        repo_state, &change, None,
    ));
    if repo_state.diff_state.stream_scope.is_some() {
        return;
    }
    let Some(target) = repo_state.diff_state.diff_target.clone() else {
        return;
    };
    let repo_id = repo_state.id;
    // The annotation column is recomputed from the same content the diff
    // shows, so staging/unstaging/patching must invalidate blame too.
    invalidate_loaded_blame(repo_state);
    if let Some(conflict_target) = selected_conflict_target(repo_state, &target) {
        // Blanked, so there is nothing stale left to guard against.
        repo_state.diff_state.diff_reload_in_flight = false;
        repo_state.diff_state.clear_loads();
        repo_state.diff_state.inline_submodule_diff = None;
        repo_state.bump_diff_state_rev();
        match conflict_target {
            SelectedConflictTarget::Current => {
                extra_effects.extend(start_current_conflict_target_reload(repo_state));
            }
            SelectedConflictTarget::Path(path) => {
                extra_effects.extend(start_conflict_target_reload(repo_state, path));
            }
        }
    } else {
        let load_plan = selected_diff_load_plan(inputs, repo_state, &target);
        // The diff target did not change — only its contents did — so the
        // reload keeps showing what is already there. Blanking it would make
        // the pane flash "Loading" on every staged hunk or line.
        apply_selected_diff_load_plan_state_with_reload_mode(
            repo_state,
            load_plan,
            DiffReloadMode::KeepLoaded,
        );
        repo_state.bump_diff_state_rev();
        extra_effects.extend(diff_reload_effects(inputs, repo_state, repo_id, target));
    }
}

fn finish_push(repo: &mut RepoState, command: &RepoCommandKind) {
    repo.push_in_flight = repo.push_in_flight.saturating_sub(1);
    if let RepoCommandKind::BranchOp(BranchOp::Push(request)) = command
        && let Some(index) = repo
            .named_pushes_in_flight
            .iter()
            .position(|name| name.as_ref() == request.local_branch)
    {
        repo.named_pushes_in_flight.swap_remove(index);
    }
}

pub(super) fn repo_command_finished(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    command: RepoCommandKind,
    result: std::result::Result<CommandOutput, Error>,
    handled_by_prompt: bool,
) -> Vec<Effect> {
    let refresh_submodules = matches!(
        &command,
        RepoCommandKind::AddSubmodule { .. }
            | RepoCommandKind::UpdateSubmodules { .. }
            | RepoCommandKind::LoadSubmodule { .. }
            | RepoCommandKind::ChangeSubmodulePointer { .. }
            | RepoCommandKind::RemoveSubmodule { .. }
    ) && result.is_ok();
    let command_succeeded = result.is_ok();
    let fetch_like_command = command.fetches_objects();
    let refresh_remote_branches = fetch_like_command
        || matches!(
            &command,
            RepoCommandKind::DeleteRemoteBranch { .. }
                | RepoCommandKind::DeleteRemoteBranches { .. }
                | RepoCommandKind::RemoveRemote { .. }
        );
    // Branch fast-forwards explicitly disable tag following, pruning and refmaps.
    let fetches_tags = fetch_like_command && !matches!(command, RepoCommandKind::BranchOp(_));
    let refresh_synced_tag_metadata = command_succeeded && fetches_tags;
    let refresh_remote_tag_metadata = refresh_synced_tag_metadata
        || command_succeeded
            && matches!(
                &command,
                RepoCommandKind::PushTag { .. } | RepoCommandKind::DeleteRemoteTag { .. }
            );
    let refresh_tags = command_succeeded
        && matches!(
            &command,
            RepoCommandKind::CreateTag { .. }
                | RepoCommandKind::DeleteTag { .. }
                | RepoCommandKind::PruneLocalTags
        );

    let mut extra_effects =
        refresh_worktrees_after_command(state, repo_id, &command, command_succeeded);
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return extra_effects;
    };
    if command.writes_worktree() {
        repo_state.bump_local_worktree_write_rev();
    }

    let mut reselect = None;
    if let RepoCommandKind::LargeFile { command } = &command {
        if command.pulls() {
            repo_state.pull_in_flight = repo_state.pull_in_flight.saturating_sub(1);
            repo_state.worktree_pull_in_flight =
                repo_state.worktree_pull_in_flight.saturating_sub(1);
        }
        if command.pushes() {
            repo_state.push_in_flight = repo_state.push_in_flight.saturating_sub(1);
        }
    }
    if refresh_remote_branches && !matches!(repo_state.remote_branches, Loadable::Ready(_)) {
        // A fetch may have updated or pruned refs even when a later phase failed.
        // Keep a successful pre-command snapshot visible while it is revalidated;
        // only repositories without usable data need a loading placeholder.
        repo_state.set_remote_branches(Loadable::Loading);
    }
    match &command {
        RepoCommandKind::FetchAll
        | RepoCommandKind::FetchRemote { .. }
        | RepoCommandKind::FetchRefspecs { .. }
        | RepoCommandKind::PruneMergedBranches
        | RepoCommandKind::PruneLocalTags
        | RepoCommandKind::BranchOp(BranchOp::FastForward(_)) => {
            repo_state.pull_in_flight = repo_state.pull_in_flight.saturating_sub(1);
            repo_state.bump_ops_rev();
        }
        RepoCommandKind::Pull { .. } | RepoCommandKind::PullBranch { .. } => {
            repo_state.pull_in_flight = repo_state.pull_in_flight.saturating_sub(1);
            repo_state.worktree_pull_in_flight =
                repo_state.worktree_pull_in_flight.saturating_sub(1);
            repo_state.bump_ops_rev();
        }
        RepoCommandKind::PushWithTags { .. }
        | RepoCommandKind::Push
        | RepoCommandKind::PushAfterCommit { .. }
        | RepoCommandKind::ForcePush
        | RepoCommandKind::ForcePushWithLease { .. }
        | RepoCommandKind::PushSetUpstream { .. }
        | RepoCommandKind::PushSubmodules { .. }
        | RepoCommandKind::DeleteRemoteBranch { .. }
        | RepoCommandKind::DeleteRemoteBranches { .. }
        | RepoCommandKind::PushTag { .. }
        | RepoCommandKind::DeleteRemoteTag { .. }
        | RepoCommandKind::BranchOp(BranchOp::Push(_)) => {
            finish_push(repo_state, &command);
            repo_state.bump_ops_rev();
        }
        RepoCommandKind::AddWorktree { .. }
        | RepoCommandKind::RemoveWorktree { .. }
        | RepoCommandKind::ForceRemoveWorktree { .. } => {
            repo_state.worktrees_in_flight = repo_state.worktrees_in_flight.saturating_sub(1);
        }
        _ if tracks_local_actions_in_flight(&command) => {
            repo_state.local_actions_in_flight =
                repo_state.local_actions_in_flight.saturating_sub(1);
            repo_state.bump_ops_rev();
        }
        _ => {}
    }
    if command_touches_sequencer_state(&command) {
        repo_state.sequencer_actions_in_flight =
            repo_state.sequencer_actions_in_flight.saturating_sub(1);
        repo_state.bump_ops_rev();
    }
    if command_succeeded && matches!(command, RepoCommandKind::RebaseAbort) {
        repo_state.reword.clear_continuation();
    }

    if matches!(&command, RepoCommandKind::AddSubmodule { .. }) {
        repo_state.submodule_add_in_flight = None;
    }

    match result {
        Ok(output) => {
            repo_state.feedback_mut().last_error = None;
            if command_clears_pending_force_push_lease(&command) {
                repo_state.pending.force_push_lease = None;
            }
            repo_state.set_recent_commit_messages(Loadable::NotLoaded);
            if command_clears_diff_selection(&command) {
                repo_state.set_diff_target(None);
                repo_state.diff_state.clear_loads();
                repo_state.diff_state.inline_submodule_diff = None;
                repo_state.bump_diff_state_rev();
            }
            if matches!(
                &command,
                RepoCommandKind::SquashCommits { .. }
                    | RepoCommandKind::RewriteCommit { .. }
                    | RepoCommandKind::InteractiveRebase { .. }
                    | RepoCommandKind::InteractiveCherryPick { .. }
            ) {
                // The squashed/rebased commits may no longer exist; clear the
                // selection and the prompt's preview.
                repo_state.set_selected_commit(None);
                repo_state.set_commit_details(Loadable::NotLoaded);
                repo_state.history_state.squash_preview_pending = None;
                repo_state.set_squash_preview(Loadable::NotLoaded);
            }
            if let RepoCommandKind::RewordCommit {
                commit_id,
                rewritten_id,
                ..
            } = &command
            {
                // A refresh started while signing was paused may still return
                // the old history. Supersede it before selecting the rewritten
                // id, or that stale page can prune the new selection.
                repo_state.loads_in_flight.invalidate_log();
                // Index builds also use the old snapshot until the fresh log
                // arrives; they must not reconcile against rewritten selection.
                repo_state.history_state.log_snapshot = None;
                // The reworded commit and its descendants have new ids. Follow
                // the reworded commit when it is the one being shown; another
                // selection is left to the log reload, which prunes it if
                // the rewrite took it away.
                if repo_state.history_state.selected_commit.as_ref() == Some(commit_id) {
                    repo_state.set_selected_commit(None);
                    repo_state.set_commit_details(Loadable::NotLoaded);
                    reselect = rewritten_id.clone();
                }
            }
            push_command_log(inputs, repo_state, true, &command, &output, None, false);
        }
        Err(e) => {
            push_failed_command_log(inputs, repo_state, &command, &e, handled_by_prompt);
            if !handled_by_prompt {
                repo_state.feedback_mut().last_error = repo_state
                    .feedback
                    .command_log
                    .last()
                    .map(|entry| entry.summary.clone());
            }
        }
    }
    if command_succeeded && sync_conflict_session_after_resolution_command(repo_state, &command) {
        repo_state.bump_conflict_rev();
    }

    if command_succeeded
        && let Some(target) =
            selected_submodule_target_changed_by_command(inputs, repo_state, &command)
    {
        let load_plan = selected_diff_load_plan(inputs, repo_state, &target);
        apply_selected_diff_load_plan_state(repo_state, load_plan);
        repo_state.diff_state.inline_submodule_diff = None;
        repo_state.bump_diff_state_rev();
        extra_effects.extend(diff_reload_effects(inputs, repo_state, repo_id, target));
    }
    let flow = git_flow::after_command(repo_state, &command, command_succeeded, handled_by_prompt);
    extra_effects.extend(flow);
    extra_effects.extend(large_file_reload_effects(
        inputs,
        repo_state,
        &command,
        command_succeeded,
    ));
    if command_succeeded && matches!(command, RepoCommandKind::AppendGitattributesRule { .. }) {
        // A root rule can be shadowed by deeper attributes or info/attributes.
        // Keep the user's choice for this open file; Auto-detect or selecting
        // another file ends it. The refreshed attributes decide any reload.
        extra_effects.extend(super::util::reload_selected_text_attributes(repo_state));
    }
    if refresh_submodules {
        repo_state.set_submodules(Loadable::Loading);
        if repo_state.loads_in_flight.request(LoadKind::Submodules) {
            extra_effects.push(Effect::LoadSubmodules { repo_id });
        }
    }
    // The loaded list stays until the reload lands. The sidebar lists these
    // tags, and a reset empties that section and loses its scroll position.
    // A fetch that fails part-way, such as one rejecting a tag that differs
    // locally, still stores the tags it could, so failure reloads them too.
    let reload_tags =
        refresh_tags || (fetches_tags && !matches!(repo_state.tags, Loadable::NotLoaded));
    if reload_tags && repo_state.loads_in_flight.request(LoadKind::Tags) {
        extra_effects.push(Effect::References(ReferenceEffect::LoadTags { repo_id }));
    }
    if refresh_remote_tag_metadata && !matches!(repo_state.remote_tags, Loadable::NotLoaded) {
        repo_state.set_remote_tags(Loadable::Loading);
        if repo_state.loads_in_flight.request(LoadKind::RemoteTags) {
            extra_effects.push(Effect::References(ReferenceEffect::LoadRemoteTags {
                repo_id,
            }));
        }
    }
    reload_after_partial_patch(inputs, repo_state, &command, &mut extra_effects);
    let mut effects = if matches!(command, RepoCommandKind::BranchOp(_)) {
        super::util::refresh_branch_effects(repo_state)
    } else {
        refresh_full_effects(repo_state, state.git_log_settings)
    };
    effects.extend(extra_effects);
    if let Some(commit_id) = reselect {
        effects.extend(reselect_rewritten_commit(inputs, state, repo_id, commit_id));
    }
    effects
}

fn refresh_worktrees_after_command(
    state: &mut AppState,
    repo_id: RepoId,
    command: &RepoCommandKind,
    succeeded: bool,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let refresh_worktrees = matches!(
        command,
        RepoCommandKind::AddWorktree { .. }
            | RepoCommandKind::RemoveWorktree { .. }
            | RepoCommandKind::ForceRemoveWorktree { .. }
    ) && succeeded;
    let linked = command.fast_forward_worktree();
    if (refresh_worktrees || linked.is_some())
        && let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id)
    {
        effects.extend(super::effects::request_worktrees_effect(repo));
        if let Some(path) = linked {
            effects.extend(super::effects::request_worktree_dirty_path_effect(
                repo,
                path.clone(),
            ));
        }
    }
    // The target may still be open even if the initiating tab closed during
    // fetch. A merge that fails can already have written its index and files.
    if let Some(path) = linked
        && let Some(target) = state.repos.iter_mut().find(|tab| {
            tab.id != repo_id
                && tab.spec.workdir == *path
                && !tab.backend_parked
                && matches!(tab.open, Loadable::Ready(()))
        })
    {
        target.bump_local_worktree_write_rev();
        target.clear_head_dependent_cached_state();
        effects.extend(refresh_full_effects(target, state.git_log_settings));
    }
    effects
}

fn reselect_rewritten_commit(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    let effects = super::effects::select_commit(inputs, state, repo_id, commit_id);
    if let Some(repo) = state.repos.iter_mut().find(|repo| repo.id == repo_id) {
        // A rewritten commit has no row in the old history. Drop its row hints
        // before the detail load captures the selection revision.
        let mut selection = repo.history_state.multi_selection.clone();
        selection.anchor_index = None;
        selection.anchor_log_rev = None;
        repo.set_commit_multi_selection(selection);
    }
    effects
}

/// Reloads of large-file state a finished command may have changed.
fn large_file_reload_effects(
    inputs: &ReducerInputs,
    repo_state: &mut RepoState,
    command: &RepoCommandKind,
    command_succeeded: bool,
) -> Vec<Effect> {
    let repo_id = repo_state.id;
    let mut effects = Vec::new();
    if command_succeeded
        && command_may_change_large_file_support(command)
        && let Some(effect) = super::effects::request_large_file_support_effect(repo_state)
    {
        effects.push(effect);
    }
    if command_succeeded
        && let RepoCommandKind::LargeFile { command } = command
        && command.is_annex()
        && (command.changes_object_store()
            || matches!(
                command,
                gitcomet_core::large_files::LargeFileCommand::AnnexTrust { .. }
                    | gitcomet_core::large_files::LargeFileCommand::AnnexDescribe { .. }
            ))
    {
        for key in repo_state.annex_whereis.keys().cloned().collect::<Vec<_>>() {
            repo_state.set_annex_whereis(key.clone(), Loadable::Loading);
            effects.push(Effect::LoadAnnexWhereis { repo_id, key });
        }
    }
    // A listing that was shown is stale once content moved.
    if matches!(command, RepoCommandKind::LargeFile { command } if command.is_annex() && command.changes_object_store())
        && !matches!(repo_state.annex_unused, Loadable::NotLoaded)
    {
        effects.extend(super::effects::request_annex_unused_effect(repo_state));
    }
    // Lock and unlock change server state the rows show.
    if matches!(command, RepoCommandKind::LargeFile { command } if command.changes_locks())
        && let Some(effect) = super::effects::request_lfs_locks_effect(repo_state)
    {
        effects.push(effect);
    }
    // Object-store changes do not modify Git history, but do change the
    // contents and presence metadata of an already selected historical diff.
    // A batch can fetch some keys and still fail overall.
    if matches!(
        command,
        RepoCommandKind::LargeFile { command } if command.changes_object_store()
    ) {
        if let Some(target) = repo_state.diff_state.diff_target.clone() {
            let load_plan = selected_diff_load_plan(inputs, repo_state, &target);
            apply_selected_diff_load_plan_state_with_reload_mode(
                repo_state,
                load_plan,
                DiffReloadMode::KeepLoaded,
            );
            repo_state.bump_diff_state_rev();
            effects.extend(diff_reload_effects(inputs, repo_state, repo_id, target));
        }
        if let Some(commit_id) = repo_state.history_state.selected_commit.clone() {
            effects.push(Effect::LoadCommitDetails { repo_id, commit_id });
        }
    }
    effects
}

fn sync_conflict_session_after_resolution_command(
    repo_state: &mut RepoState,
    command: &RepoCommandKind,
) -> bool {
    let Some(path) = resolution_command_path(command) else {
        return false;
    };

    let tracked_path_matches = repo_state
        .conflict_state
        .conflict_file_path
        .as_ref()
        .is_some_and(|tracked| tracked.as_path() == path.as_path());
    if !tracked_path_matches {
        return false;
    }

    if matches!(command, RepoCommandKind::LaunchMergetool { .. }) {
        clear_conflict_context(repo_state);
        return true;
    }

    let Some(session_view) = repo_state.conflict_state.conflict_session.as_ref() else {
        return false;
    };
    if session_view.path.as_path() != path.as_path() {
        return false;
    }

    if session_view.strategy == ConflictResolverStrategy::BinarySidePick
        && session_view.regions.is_empty()
    {
        clear_conflict_context(repo_state);
        return true;
    }

    let resolution = match command {
        RepoCommandKind::CheckoutConflict { side, .. } => match side {
            gitcomet_core::services::ConflictSide::Ours => ConflictRegionResolution::PickOurs,
            gitcomet_core::services::ConflictSide::Theirs => ConflictRegionResolution::PickTheirs,
        },
        RepoCommandKind::CheckoutConflictBase { .. } => ConflictRegionResolution::PickBase,
        RepoCommandKind::AcceptConflictDeletion { .. } => {
            deletion_resolution_for_kind(session_view.conflict_kind)
        }
        _ => return false,
    };

    let Some(session) = repo_state.conflict_state.conflict_session.as_mut() else {
        return false;
    };

    apply_resolution_to_all_regions(session, &resolution) > 0
}

fn resolution_command_path(command: &RepoCommandKind) -> Option<&std::path::PathBuf> {
    match command {
        RepoCommandKind::CheckoutConflict { path, .. }
        | RepoCommandKind::CheckoutConflictBase { path }
        | RepoCommandKind::AcceptConflictDeletion { path } => Some(path),
        RepoCommandKind::LaunchMergetool { merge } => Some(&merge.path),
        _ => None,
    }
}

fn clear_conflict_context(repo_state: &mut RepoState) {
    repo_state.conflict_state.conflict_file_path = None;
    repo_state.conflict_state.conflict_file_load_mode =
        crate::model::ConflictFileLoadMode::CurrentOnly;
    repo_state.conflict_state.conflict_file = Loadable::NotLoaded;
    repo_state.conflict_state.session_pending_restore = None;
    repo_state.conflict_state.conflict_session = None;
    repo_state.conflict_state.conflict_hide_resolved = false;
}

fn deletion_resolution_for_kind(conflict_kind: FileConflictKind) -> ConflictRegionResolution {
    match conflict_kind {
        FileConflictKind::DeletedByUs
        | FileConflictKind::AddedByThem
        | FileConflictKind::BothDeleted => ConflictRegionResolution::PickOurs,
        FileConflictKind::DeletedByThem | FileConflictKind::AddedByUs => {
            ConflictRegionResolution::PickTheirs
        }
        FileConflictKind::BothAdded | FileConflictKind::BothModified => {
            ConflictRegionResolution::PickOurs
        }
    }
}

fn apply_resolution_to_all_regions(
    session: &mut gitcomet_core::conflict_session::ConflictSession,
    resolution: &ConflictRegionResolution,
) -> usize {
    let mut changed = 0usize;
    for region in &mut session.regions {
        if matches!(resolution, ConflictRegionResolution::PickBase) && region.base.is_none() {
            continue;
        }
        if &region.resolution != resolution {
            region.resolution = resolution.clone();
            changed += 1;
        }
    }
    changed
}
