//! Git Flow's entries in the branch menus, and the badge's menu.

use super::super::PopoverHost;
use super::super::git_flow::availability::{
    GitFlowPause, NO_COMMITS, checked_out_branch, finishable_topic, flow_config, git_flow_pause,
    git_flow_paused, has_commits,
};
use crate::view::panels::{ContextMenuAction, ContextMenuItem, ContextMenuModel, GitFlowResume};
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE;
use gitcomet_core::git_flow::config::TopicType;
use gitcomet_core::git_flow::next_action::{FlowAction, next_actions, type_label};
use gitcomet_state::model::{RepoId, RepoState};
use gpui::SharedString;
use rustc_hash::FxHashMap;

/// "Set up Git Flow…", or "Git Flow settings…" once it is set up, with the
/// reason when it is off.
pub(super) fn section_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
) -> (ContextMenuItem, Option<SharedString>) {
    let configured = repo.and_then(flow_config).is_some();
    let (label, icon, kind) = if configured {
        (
            "Git Flow settings…",
            "icons/cog.svg",
            GitFlowPopoverKind::Settings,
        )
    } else {
        (
            "Set up Git Flow…",
            "icons/git_merge.svg",
            GitFlowPopoverKind::Setup,
        )
    };
    let disabled = !configured && repo.is_some_and(|repo| !has_commits(repo));
    let entry = ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(repo_id, kind),
        }),
    };
    (entry, disabled.then(|| NO_COMMITS.into()))
}

/// Heads what the badge suggests doing next.
const RECOMMENDED: &str = "Recommended";

/// "Start <type>…", opening the Start dialog on the type's start point with
/// `name` typed, and why it is off in a bare repository.
pub(super) fn start_entry(
    repo_id: RepoId,
    repo: &RepoState,
    topic: &TopicType,
    name: String,
) -> (ContextMenuItem, Option<SharedString>) {
    let disabled = repo.is_bare();
    let entry = ContextMenuItem::Entry {
        label: format!("Start {}…", type_label(&topic.id).to_lowercase()).into(),
        icon: Some("icons/git_branch.svg".into()),
        shortcut: None,
        disabled,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(repo_id, GitFlowPopoverKind::start(topic, name)),
        }),
    };
    (
        entry,
        disabled.then(|| WORKING_TREE_REQUIRED_MESSAGE.into()),
    )
}

/// "Finish <type> “<name>”…" for a branch Git Flow finishes; `None` for
/// any other branch, and while a finish is paused here.
pub(super) fn finish_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    branch: &str,
) -> Option<ContextMenuItem> {
    let repo = repo.filter(|repo| !git_flow_paused(repo))?;
    let (topic, short_name) = finishable_topic(flow_config(repo)?, branch)?;
    Some(ContextMenuItem::Entry {
        label: format!(
            "Finish {} \u{201c}{short_name}\u{201d}…",
            type_label(&topic.id).to_lowercase()
        )
        .into(),
        icon: Some("icons/git_merge.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(
                repo_id,
                GitFlowPopoverKind::Finish {
                    branch: branch.to_owned(),
                },
            ),
        }),
    })
}

/// Continue, or Retry push after a finish whose push alone failed; `None`
/// when the record can't be read and only Abort can clear it.
fn continue_entry(repo_id: RepoId, pause: GitFlowPause<'_>) -> Option<ContextMenuItem> {
    let GitFlowPause::Paused { resume, .. } = pause else {
        return None;
    };
    let label = match resume {
        GitFlowResume::RetryPush => "Retry push",
        GitFlowResume::Continue => "Continue finish",
    };
    Some(ContextMenuItem::Entry {
        label: label.into(),
        icon: Some("icons/check.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::GitFlow { repo_id, resume }),
    })
}

/// "Abort finish…", or the discard of a record that can't be read.
fn abort_entry(repo_id: RepoId, pause: GitFlowPause<'_>) -> ContextMenuItem {
    let label = match pause {
        GitFlowPause::Paused { .. } => "Abort finish…",
        GitFlowPause::Unreadable(_) => "Discard the Git Flow record…",
    };
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some("icons/generic_close.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(repo_id, GitFlowPopoverKind::AbortConfirm),
        }),
    }
}

/// The badge's menu: the recommended actions, then the others, then the
/// settings, each off entry with its reason. Update is left out until it
/// runs.
pub(super) fn next_action_menu(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return ContextMenuModel::new(Vec::new());
    };
    let Some(config) = flow_config(repo) else {
        return ContextMenuModel::new(Vec::new());
    };
    let actions = next_actions(config, checked_out_branch(repo), git_flow_paused(repo));
    let pause = git_flow_pause(repo);
    let entries = |actions: &[FlowAction]| -> Vec<(ContextMenuItem, Option<SharedString>)> {
        actions
            .iter()
            .filter_map(|action| match action {
                FlowAction::Start { type_id } => config
                    .topics
                    .iter()
                    .find(|topic| topic.id == *type_id)
                    .map(|topic| start_entry(repo_id, repo, topic, String::new())),
                FlowAction::Finish { branch } => {
                    finish_entry(repo_id, Some(repo), branch).map(|entry| (entry, None))
                }
                FlowAction::Continue => pause
                    .and_then(|pause| continue_entry(repo_id, pause))
                    .map(|entry| (entry, None)),
                FlowAction::Abort => pause.map(|pause| (abort_entry(repo_id, pause), None)),
                FlowAction::UpdateFromParent { .. } => None,
            })
            .collect()
    };
    let mut items = Vec::new();
    let mut tooltips = FxHashMap::default();
    let mut push = |(entry, reason): (ContextMenuItem, Option<SharedString>)| {
        if let Some(reason) = reason {
            tooltips.insert(items.len(), reason);
        }
        items.push(entry);
    };
    let recommended = entries(&actions.recommended);
    if !recommended.is_empty() {
        push((ContextMenuItem::Header(RECOMMENDED.into()), None));
        recommended.into_iter().for_each(&mut push);
        push((ContextMenuItem::Separator, None));
    }
    let others = entries(&actions.others);
    if !others.is_empty() {
        others.into_iter().for_each(&mut push);
        push((ContextMenuItem::Separator, None));
    }
    push(section_entry(repo_id, Some(repo)));
    ContextMenuModel::new(items).with_entry_tooltips(tooltips)
}

/// "Start <type>…" in the folder of a branch type's prefix, `feature/`.
pub(super) fn folder_start_entry(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &str,
) -> Option<(ContextMenuItem, Option<SharedString>)> {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id)?;
    let prefix = format!("{path}/");
    let topic = flow_config(repo)?
        .topics
        .iter()
        .find(|topic| topic.prefix == prefix)?;
    Some(start_entry(repo_id, repo, topic, String::new()))
}
