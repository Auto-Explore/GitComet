//! Which Git Flow popover shows.

use super::super::PopoverHost;
use super::{abort, dialog, finish, integrate, start, undo, update};
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_state::model::RepoId;

pub(in crate::view::panels::popover) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    kind: GitFlowPopoverKind,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    if let Some(panel) = super::preflight::confirmation_panel(this, repo_id, cx) {
        return panel;
    }
    match kind {
        GitFlowPopoverKind::Setup | GitFlowPopoverKind::Settings => {
            dialog::panel(this, repo_id, cx)
        }
        GitFlowPopoverKind::Start { .. } => start::panel(this, cx),
        GitFlowPopoverKind::Finish { .. } => finish::panel(this, cx),
        GitFlowPopoverKind::Update { .. } => update::panel(this, cx),
        GitFlowPopoverKind::Integrate { .. } => integrate::panel(this, cx),
        GitFlowPopoverKind::AbortConfirm => abort::panel(this, repo_id, cx),
        GitFlowPopoverKind::UndoConfirm => undo::panel(this, repo_id, cx),
        GitFlowPopoverKind::NextActionMenu => {
            this.context_menu_view(PopoverKind::git_flow(repo_id, kind), cx)
        }
    }
}
