//! Which Git Flow popover shows.

use super::super::PopoverHost;
use super::{abort, finish, integrate, start, undo, update};
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_state::model::{RepoId, RepoState};
use gpui::Window;

impl PopoverHost {
    fn git_flow_repo(&self, repo_id: RepoId) -> Option<&RepoState> {
        self.state.repos.iter().find(|repo| repo.id == repo_id)
    }

    pub(in crate::view::panels::popover) fn prepare_git_flow_dialog(
        &mut self,
        repo_id: RepoId,
        kind: GitFlowPopoverKind,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.git_flow.confirmation = None;
        self.git_flow.opened_revision = self
            .git_flow_repo(repo_id)
            .map_or(0, |repo| repo.git_flow_facts_rev);
        match kind {
            GitFlowPopoverKind::Start {
                type_id,
                start_point,
                name,
            } => {
                self.prepare_git_flow_start(repo_id, type_id, start_point, name, window, cx);
            }
            GitFlowPopoverKind::Finish { branch } => {
                self.prepare_git_flow_finish(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::Update { branch } => {
                self.prepare_git_flow_update(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::Integrate { branch } => {
                self.prepare_git_flow_integrate(repo_id, branch, window, cx);
            }
            GitFlowPopoverKind::AbortConfirm | GitFlowPopoverKind::UndoConfirm => {
                window.focus(self.tab_scope.container(), cx);
            }
            GitFlowPopoverKind::NextActionMenu => {}
        }
    }
}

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
