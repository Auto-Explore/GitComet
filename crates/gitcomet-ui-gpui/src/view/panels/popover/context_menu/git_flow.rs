//! Git Flow's entries in the branch menus, and the badge's menu.

use super::super::PopoverHost;
use super::super::git_flow::availability::{
    NO_COMMITS, checked_out_branch, finish_paused, flow_config, has_commits, start_type,
};
use crate::view::panels::{ContextMenuAction, ContextMenuItem, ContextMenuModel};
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

/// The badge's menu: the recommended actions, then the others, then the
/// settings, each off entry with its reason. Finish, Update, Continue and
/// Abort are left out until they run.
pub(super) fn next_action_menu(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return ContextMenuModel::new(Vec::new());
    };
    let Some(config) = flow_config(repo) else {
        return ContextMenuModel::new(Vec::new());
    };
    let actions = next_actions(config, checked_out_branch(repo), finish_paused(repo));
    let entries = |actions: &[FlowAction]| -> Vec<(ContextMenuItem, Option<SharedString>)> {
        actions
            .iter()
            .filter_map(start_type)
            .filter_map(|type_id| config.topics.iter().find(|topic| topic.id == type_id))
            .map(|topic| start_entry(repo_id, repo, topic, String::new()))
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
