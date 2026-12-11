//! Git Flow's entries in the branch menus.

use super::super::git_flow::availability::{NO_COMMITS, flow_config, has_commits};
use crate::view::panels::{ContextMenuAction, ContextMenuItem};
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_state::model::{RepoId, RepoState};
use gpui::SharedString;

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
