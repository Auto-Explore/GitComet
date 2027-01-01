//! Git Flow's entries in the branch menus, and the badge's menu.

use super::super::PopoverHost;
use super::super::git_flow::availability::{
    GitFlowPause, NO_COMMITS, checked_out_branch, continue_unavailable, finishable_topic,
    flow_config, git_flow_pause, git_flow_paused, has_commits, topic_target, updatable_topic,
};
use crate::view::panels::{ContextMenuAction, ContextMenuItem, ContextMenuModel, GitFlowResume};
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE;
use gitcomet_core::git_flow::config::TopicType;
use gitcomet_core::git_flow::integrate::integrate_parent;
use gitcomet_core::git_flow::next_action::{FlowAction, next_actions, type_label};
use gitcomet_state::model::{RepoId, RepoState};

/// "Set up Git Flow", or "Git Flow settings" once it is set up, with the
/// reason when it is off.
pub(super) fn section_entry(repo: &RepoState) -> ContextMenuItem {
    let configured = flow_config(repo).is_some();
    let (label, icon) = if configured {
        ("Git Flow settings", "icons/cog.svg")
    } else {
        ("Set up Git Flow", "icons/git_merge.svg")
    };
    let reason = if repo.is_bare() {
        Some(WORKING_TREE_REQUIRED_MESSAGE)
    } else if !configured && !has_commits(repo) {
        Some(NO_COMMITS)
    } else {
        None
    };
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled_reason: reason.map(Into::into),
        action: Box::new(ContextMenuAction::OpenSettings(
            crate::view::settings_window::SettingsDestination::GitFlow(repo.spec.workdir.clone()),
        )),
    }
}

/// Heads what the badge suggests doing next.
const RECOMMENDED: &str = "Recommended";

/// "Start <type>", opening the Start dialog on the type's start point with
/// `name` typed, and why it is off in a bare repository.
pub(super) fn start_entry(
    repo_id: RepoId,
    repo: &RepoState,
    topic: &TopicType,
    name: String,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: format!("Start {}", type_label(&topic.id).to_lowercase()).into(),
        icon: Some("icons/git_branch.svg".into()),
        shortcut: None,
        disabled_reason: repo.is_bare().then(|| WORKING_TREE_REQUIRED_MESSAGE.into()),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(repo_id, GitFlowPopoverKind::start(topic, name)),
        }),
    }
}

/// "Finish <type> “<name>”" for a branch Git Flow finishes; `None` for
/// any other branch, and while a finish is paused here.
fn finish_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    branch: &str,
) -> Option<ContextMenuItem> {
    let repo = repo.filter(|repo| !git_flow_paused(repo))?;
    let (topic, short_name) = finishable_topic(flow_config(repo)?, branch)?;
    Some(ContextMenuItem::Entry {
        label: format!(
            "Finish {} \u{201c}{short_name}\u{201d}",
            type_label(&topic.id).to_lowercase()
        )
        .into(),
        icon: Some("icons/git_merge.svg".into()),
        shortcut: None,
        disabled_reason: None,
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

/// "Update from <parent>" for a branch Git Flow finishes; `None` for any
/// other branch, and while a command is paused here.
fn update_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    branch: &str,
) -> Option<ContextMenuItem> {
    let repo = repo.filter(|repo| !git_flow_paused(repo))?;
    let topic = updatable_topic(flow_config(repo)?, branch)?;
    Some(ContextMenuItem::Entry {
        label: format!("Update from {}", topic_target(repo, topic, branch)).into(),
        icon: Some("icons/arrow_down.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(
                repo_id,
                GitFlowPopoverKind::Update {
                    branch: branch.to_owned(),
                },
            ),
        }),
    })
}

/// "Integrate into <parent>" for a base branch with a parent; `None` for
/// any other branch, and while a command is paused here.
fn integrate_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    branch: &str,
) -> Option<ContextMenuItem> {
    let repo = repo.filter(|repo| !git_flow_paused(repo))?;
    let parent = integrate_parent(flow_config(repo)?, branch)?;
    Some(ContextMenuItem::Entry {
        label: format!("Integrate into {}", parent.name).into(),
        icon: Some("icons/arrow_up.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(
                repo_id,
                GitFlowPopoverKind::Integrate {
                    branch: branch.to_owned(),
                },
            ),
        }),
    })
}

/// Git Flow's entries in a local branch's menu: Finish and Update for a
/// branch Git Flow finishes, Integrate for a base branch with a parent.
pub(super) fn branch_entries(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    branch: &str,
) -> impl Iterator<Item = ContextMenuItem> {
    finish_entry(repo_id, repo, branch)
        .into_iter()
        .chain(update_entry(repo_id, repo, branch))
        .chain(integrate_entry(repo_id, repo, branch))
}

/// Continue, or Retry push after a command whose push alone failed, off with
/// its reason while conflicts are left; `None` when the record can't be read
/// or an Abort stopped part-way, and only Abort can go on.
fn continue_entry(
    repo_id: RepoId,
    repo: &RepoState,
    pause: GitFlowPause<'_>,
) -> Option<ContextMenuItem> {
    let GitFlowPause::Paused {
        resume: Some(resume),
        command,
        ..
    } = pause
    else {
        return None;
    };
    let label = match resume {
        GitFlowResume::RetryPush => "Retry push".to_owned(),
        GitFlowResume::Continue => format!("Continue {}", command.noun()),
    };
    Some(ContextMenuItem::Entry {
        label: label.into(),
        icon: Some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: continue_unavailable(repo).map(Into::into),
        action: Box::new(ContextMenuAction::GitFlow { repo_id, resume }),
    })
}

/// "Abort finish" and the like, or the discard of a record that can't be read.
fn abort_entry(repo_id: RepoId, pause: GitFlowPause<'_>) -> ContextMenuItem {
    let label = match pause {
        GitFlowPause::Paused { command, .. } => format!("Abort {}", command.noun()),
        GitFlowPause::Unreadable(_) => "Discard the Git Flow record".to_owned(),
    };
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some("icons/generic_close.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::git_flow(repo_id, GitFlowPopoverKind::AbortConfirm),
        }),
    }
}

/// The badge's menu: the recommended actions, then the others, then the
/// settings, each off entry with its reason.
pub(super) fn next_action_menu(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return ContextMenuModel::new(Vec::new());
    };
    let Some(config) = flow_config(repo) else {
        return ContextMenuModel::new(Vec::new());
    };
    let actions = next_actions(config, checked_out_branch(repo), git_flow_paused(repo));
    let pause = git_flow_pause(repo);
    let entries = |actions: &[FlowAction]| -> Vec<ContextMenuItem> {
        actions
            .iter()
            .filter_map(|action| match action {
                FlowAction::Start { type_id } => config
                    .topics
                    .iter()
                    .find(|topic| topic.id == *type_id)
                    .map(|topic| start_entry(repo_id, repo, topic, String::new())),
                FlowAction::Finish { branch } => finish_entry(repo_id, Some(repo), branch),
                FlowAction::Continue => {
                    pause.and_then(|pause| continue_entry(repo_id, repo, pause))
                }
                FlowAction::Abort => pause.map(|pause| abort_entry(repo_id, pause)),
                FlowAction::UpdateFromParent { branch } => {
                    update_entry(repo_id, Some(repo), branch)
                }
            })
            .collect()
    };
    let mut items = Vec::new();
    let recommended = entries(&actions.recommended);
    if !recommended.is_empty() {
        items.push(ContextMenuItem::Header(RECOMMENDED.into()));
        items.extend(recommended);
        items.push(ContextMenuItem::Separator);
    }
    let others = entries(&actions.others);
    if !others.is_empty() {
        items.extend(others);
        items.push(ContextMenuItem::Separator);
    }
    items.push(section_entry(repo));
    ContextMenuModel::new(items)
}

/// "Start <type>" in the folder of a branch type's prefix, `feature/`.
pub(super) fn folder_start_entry(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &str,
) -> Option<ContextMenuItem> {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id)?;
    let prefix = format!("{path}/");
    let topic = flow_config(repo)?
        .topics
        .iter()
        .find(|topic| topic.prefix == prefix)?;
    Some(start_entry(repo_id, repo, topic, String::new()))
}
