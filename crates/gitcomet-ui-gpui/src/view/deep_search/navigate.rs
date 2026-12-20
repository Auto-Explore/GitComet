//! The root view's side of Deep search: opening and closing the dialog, and
//! taking the reader to a hit.

use super::DeepSearchOpen;
use crate::view::GitCometView;
use crate::view::panes::diff::SearchLanding;
use crate::view::shell_policy::ShellAction;
use gitcomet_core::deep_search::{DeepSearchChangeSide, DeepSearchSource};
use gitcomet_core::domain::{DiffTarget, FileSource};
use gitcomet_extension_api::DiffLineSide;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::Msg;
use gpui::Window;

impl GitCometView {
    /// Closes the scrim-backed modals: two scrims never stack.
    pub(in crate::view) fn close_scrim_modals(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.command_palette_open {
            self.close_command_palette(window, cx);
        }
        if self.reveal_commit_open {
            self.close_reveal_commit(window, cx);
        }
        if self.deep_search_open(cx) {
            self.close_deep_search(window, cx);
        }
    }

    /// The dialog is the one record of whether it is open.
    pub(in crate::view) fn deep_search_open(&self, cx: &gpui::App) -> bool {
        self.deep_search_dialog.read(cx).is_open()
    }

    pub(crate) fn toggle_deep_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.deep_search_open(cx) {
            self.close_deep_search(window, cx);
            return;
        }
        self.open_deep_search(window, cx);
    }

    /// Opens the dialog on the tab's search, or an empty one.
    pub(in crate::view) fn open_deep_search(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Nothing to search outside a normal window, or without a repository.
        if self.deep_search_open(cx)
            || !crate::view::command_palette_available(self.view_mode)
            || !self.shell_action_allowed(ShellAction::Repository)
            || self.window_gated
        {
            return;
        }
        self.close_scrim_modals(window, cx);
        self.dismiss_hover_popovers(cx);
        let restore_focus = window
            .focused(cx)
            .or_else(|| self.pre_palette_focus.clone());
        let fallback_focus = self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
        self.deep_search_dialog.update(cx, |dialog, cx| {
            dialog.open(restore_focus, fallback_focus, window, cx);
        });
        self.notify_bottom_status_bar(cx);
    }

    pub(in crate::view) fn close_deep_search(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.deep_search_dialog
            .update(cx, |dialog, cx| dialog.close(window, cx));
        self.notify_bottom_status_bar(cx);
    }

    pub(in crate::view) fn deep_search_did_close(
        &mut self,
        open: Option<Box<DeepSearchOpen>>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.notify_bottom_status_bar(cx);
        if let (Some(repo_id), Some(open)) = (self.active_repo_id(), open) {
            self.open_deep_search_hit(repo_id, *open, cx);
        }
    }

    /// Shows what a hit points at: a file at its line, a commit in the
    /// history, or a commit's change to a file at the changed line.
    fn open_deep_search_hit(
        &mut self,
        repo_id: RepoId,
        open: DeepSearchOpen,
        cx: &mut gpui::Context<Self>,
    ) {
        match open.source {
            DeepSearchSource::Path | DeepSearchSource::Content => {
                let Some(path) = open.path.clone() else {
                    return;
                };
                if open.line > 0 {
                    self.land_deep_search_hit(&open, DiffLineSide::New, cx);
                }
                self.open_worktree_file(repo_id, open.worktree, path, cx);
            }
            DeepSearchSource::Message => {
                let Some(commit) = open.commit else {
                    return;
                };
                let tab = self.tab_for_history_hit(repo_id, &open.worktree);
                self.show_repository_canvas(cx);
                self.reveal_commit_in_history(tab, commit, cx);
            }
            DeepSearchSource::Change => {
                let (Some(commit), Some(path)) = (open.commit.clone(), open.path.clone()) else {
                    return;
                };
                let side = match open.side {
                    Some(DeepSearchChangeSide::Removed) => DiffLineSide::Old,
                    _ => DiffLineSide::New,
                };
                // The commit's change opens in the tab that read that
                // history: the searching tab, or in a workspace search the
                // tab of the repository the commit belongs to.
                let tab = self.tab_for_history_hit(repo_id, &open.worktree);
                let mut landing = open.clone();
                if let Some(repo) = self.state.repos.iter().find(|repo| repo.id == tab) {
                    landing.worktree = repo.spec.workdir.clone();
                }
                self.land_deep_search_hit(&landing, side, cx);
                self.show_repository_canvas(cx);
                self.reveal_commit_in_history(tab, commit.clone(), cx);
                self.store.dispatch(Msg::SelectDiff {
                    repo_id: tab,
                    target: DiffTarget::commit(commit, path),
                });
            }
        }
    }

    /// The tab to show a commit hit in: the tab whose checkout read it,
    /// brought to the front, or this tab when that one is gone.
    fn tab_for_history_hit(&self, repo_id: RepoId, worktree: &std::path::Path) -> RepoId {
        let Some(tab) = self
            .state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == worktree)
            .map(|repo| repo.id)
        else {
            return repo_id;
        };
        if tab != repo_id {
            self.store.dispatch(Msg::SetActiveRepo { repo_id: tab });
        }
        tab
    }

    /// Opens `path` from the worktree at `worktree`: in this tab when it is
    /// this tab's checkout, else in that worktree's own tab, opened if needed.
    fn open_worktree_file(
        &mut self,
        repo_id: RepoId,
        worktree: std::path::PathBuf,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        let open_tab = self
            .state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == worktree)
            .map(|repo| repo.id);
        let Some(tab) = open_tab else {
            let absolute = worktree.join(&path);
            self.queue_repository_document(worktree, absolute, true, cx);
            return;
        };
        self.show_repository_canvas(cx);
        if tab != repo_id {
            self.store.dispatch(Msg::SetActiveRepo { repo_id: tab });
        }
        self.store.dispatch(Msg::OpenFileContent {
            repo_id: tab,
            source: FileSource::WorkingDirectory,
            path,
        });
    }

    fn land_deep_search_hit(
        &mut self,
        open: &DeepSearchOpen,
        side: DiffLineSide,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(path) = open.path.clone() else {
            return;
        };
        let landing = SearchLanding {
            workdir: open.worktree.clone(),
            path,
            commit: match open.source {
                DeepSearchSource::Change => open.commit.clone(),
                _ => None,
            },
            side,
            line: open.line,
            query: open.query.clone(),
            options: open.options,
        };
        self.diff_renderer
            .update(cx, |pane, cx| pane.land_search_hit(landing, cx));
    }
}
