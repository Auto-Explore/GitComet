//! The window of `gitcomet mergetool`: which file is on screen, and what comes
//! after it.

use super::icons::svg_spinner;
use super::merge_files::{MergeFileId, MergeFiles, MergeFilesEvent};
use super::{
    FocusedMergetoolBootstrapAction, GitCometView, components, focused_mergetool_bootstrap_action,
};
use crate::MergeOutcome;
use crate::kit::interaction as controls;
use crate::view::components::ControlInteractionExt as _;
use gitcomet_core::domain::DiffArea;
use gitcomet_state::msg::{ChangedPaths, Msg, RepoExternalChange};
use gpui::prelude::*;
use gpui::{AnyElement, Entity, FontWeight, SharedString, Window, div};

impl GitCometView {
    /// The files of the merge window; `None` in every other window.
    pub(crate) fn merge_files(&self) -> Option<Entity<MergeFiles>> {
        self.merge_files.clone()
    }

    pub(super) fn follow_merge_files(
        &mut self,
        files: &Entity<MergeFiles>,
        event: &MergeFilesEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match event {
            MergeFilesEvent::Asked => {
                if files.read(cx).is_waiting() {
                    self.show_next_merge(files, window, cx);
                }
                window.activate();
                cx.activate(true);
            }
            // Unsaved work in the file before it is kept until it is chosen
            // again.
            MergeFilesEvent::Shown => {
                let title = files
                    .read(cx)
                    .open_file()
                    .map(|file| crate::app::focused_mergetool_window_title(Some(file.path())));
                if let Some(title) = title {
                    window.set_window_title(&title);
                }
                self.look_for_loose_merge(files.read(cx));
                self.drive_merge_bootstrap(cx);
                self.focus_open_merge(window, cx);
            }
            MergeFilesEvent::Finished => self.show_next_merge(files, window, cx),
            MergeFilesEvent::Abandoned(file) => self.leave_abandoned_merge(files, *file, cx),
            MergeFilesEvent::NothingCame => cx.quit(),
        }
        cx.notify();
    }

    /// Give the keys of a new window to what it opens with, so that nobody has
    /// to click into it first.
    pub(super) fn focus_first_control(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.is_home_screen_active() {
            let focus = self.home.read(cx).search_focus_handle(cx);
            window.focus(&focus, cx);
        }
        self.focus_open_merge(window, cx);
    }

    /// Nothing has the focus in a window that comes to the front.
    pub(super) fn focus_open_merge_again(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if window.focused(cx).is_none() {
            self.focus_open_merge(window, cx);
        }
    }

    /// Give the keys to the merge that fills this window.
    pub(super) fn focus_open_merge(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.merge_files.is_some() && !self.background_hovers_blocked(cx) {
            let focus = self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
    }

    /// Open the next file that waits, or wait for Git to ask for one, or quit
    /// when nothing more can come.
    fn show_next_merge(
        &mut self,
        files: &Entity<MergeFiles>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(next) = files.read(cx).next_waiting() {
            files.update(cx, |files, cx| files.show(next, cx));
            return;
        }
        if !files.read(cx).may_get_more(self.active_repo()) {
            cx.quit();
            return;
        }
        files.update(cx, |files, cx| files.wait(cx));
        window.set_window_title(&crate::app::focused_mergetool_window_title(None));
        // The finished file leaves the screen, and the store drops it.
        if let Some(repo_id) = self.active_repo_id() {
            self.store.dispatch(Msg::ClearDiffSelection { repo_id });
        }
    }

    /// The store reads which files of a folder conflict when it opens the
    /// folder. In a folder that is in no repository, nothing but a request
    /// tells that there is one more.
    fn look_for_loose_merge(&self, files: &MergeFiles) {
        let Some(file) = files.open_config().filter(|_| files.are_loose()) else {
            return;
        };
        let path = &file.conflicted_file_path;
        let mut repos = self.state.repos.iter();
        let Some(repo) = repos.find(|repo| repo.spec.workdir == file.repo_path) else {
            return;
        };
        if repo
            .status_entry_for_path(DiffArea::Unstaged, path)
            .is_none()
        {
            let mut change = RepoExternalChange::worktree();
            change.paths = ChangedPaths::known(vec![path.clone()]);
            self.store.dispatch(Msg::RepoExternallyChanged {
                repo_id: repo.id,
                change,
            });
        }
    }

    /// The process that asked for `file` is gone, most likely with Git. A merge
    /// with unsaved work stays, because it can still be saved. One that is not
    /// on screen opens in its turn.
    fn leave_abandoned_merge(
        &mut self,
        files: &Entity<MergeFiles>,
        file: MergeFileId,
        cx: &mut gpui::Context<Self>,
    ) {
        let list = files.read(cx);
        let Some(abandoned) = list.abandoned_file(file) else {
            // Somebody asked for it again.
            return;
        };
        let is_open = list.open_id() == Some(file);
        let renderer = self.diff_renderer.clone();
        let pane = renderer.read(cx);
        if is_open && pane.conflict_save_pending() {
            // The save ends this file too.
            return;
        }
        if !pane.has_unsaved_merge(file, cx) {
            if !is_open {
                files.update(cx, |files, cx| files.forget(file, cx));
            } else if list.next_waiting().is_none() {
                cx.quit();
            } else {
                renderer.update(cx, |pane, cx| {
                    pane.finish_merge_file(file, MergeOutcome::Cancelled, cx);
                });
            }
            return;
        }
        let name = abandoned.path().display();
        let caller = if list.are_loose() {
            "The other program"
        } else {
            "Git"
        };
        self.push_toast(
            components::ToastKind::Warning,
            format!("{caller} stopped waiting for {name}. Saving still writes the file."),
            cx,
        );
    }

    pub(super) fn drive_merge_bootstrap(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.state.git_runtime.is_available() {
            return;
        }
        let Some(files) = self.merge_files.clone() else {
            return;
        };
        let Some(action) = files
            .read(cx)
            .bootstrap()
            .and_then(|bootstrap| focused_mergetool_bootstrap_action(&self.state, bootstrap))
        else {
            return;
        };
        match action {
            FocusedMergetoolBootstrapAction::OpenRepo(path) => {
                self.store.dispatch(Msg::OpenRepo(path))
            }
            FocusedMergetoolBootstrapAction::SetActiveRepo(repo_id) => {
                self.store.dispatch(Msg::SetActiveRepo { repo_id });
            }
            FocusedMergetoolBootstrapAction::SelectConflictDiff { repo_id, path } => {
                if files.read(cx).have_several_folders() {
                    // Another one can have become the active one since.
                    self.store.dispatch(Msg::SetActiveRepo { repo_id });
                }
                self.store
                    .dispatch(Msg::SelectConflictDiff { repo_id, path });
                files.update(cx, |files, _| files.note_selected());
            }
            FocusedMergetoolBootstrapAction::LoadConflictFile { repo_id, path } => {
                self.store.dispatch(Msg::LoadConflictFile {
                    repo_id,
                    path,
                    mode: gitcomet_state::model::ConflictFileLoadMode::CurrentOnly,
                });
            }
            FocusedMergetoolBootstrapAction::Complete => {
                files.update(cx, |files, _| files.finish_bootstrap());
            }
        }
    }

    /// What the merge window shows between two files.
    pub(super) fn waiting_for_merge(&mut self, cx: &mut gpui::Context<Self>) -> Option<AnyElement> {
        let files = self.merge_files.as_ref()?.read(cx);
        if !files.is_waiting() {
            return None;
        }
        let left = files.to_come(self.active_repo()).count();
        let left = match left {
            0 => None,
            1 => Some(SharedString::from("1 conflicted file is left.")),
            left => Some(format!("{left} conflicted files are left.").into()),
        };
        let theme = self.theme;
        let scale = crate::ui_scale::UiScale::from_percent(self.ui_scale_percent);
        let line = |text: SharedString| {
            div()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
        };
        let content = div()
            .id("merge_window_waiting")
            .debug_selector(|| "merge_window_waiting".to_string())
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(svg_spinner(
                ("merge_window_waiting_spinner", 0u64),
                theme.colors.accent.foreground,
                scale.px(24.0),
            ))
            .child(
                div()
                    .text_size(theme.ui_text(18.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Waiting for Git to open the next file"),
            )
            .children(left.map(&line))
            .child(line(
                "The window closes by itself when no other file comes.".into(),
            ))
            .child(
                components::interstitial_cta_button(
                    "merge_window_close",
                    "Close",
                    "icons/generic_close.svg",
                    false,
                    theme,
                    scale,
                )
                .debug_selector(|| "merge_window_close".to_string())
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|_, _event, window, cx| {
                        crate::app::close_window_or_warn(window, cx);
                    }),
                ),
            );
        Some(self.interstitial_shell("merge_window_waiting_screen", content, theme))
    }
}
