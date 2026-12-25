//! The window of `gitcomet mergetool`: which file is on screen, and what comes
//! after it.

use super::icons::svg_spinner;
use super::merge_files::{MergeFiles, MergeFilesEvent};
use super::{
    FocusedMergetoolBootstrapAction, GitCometView, components, focused_mergetool_bootstrap_action,
};
use crate::MergeOutcome;
use crate::kit::interaction as controls;
use crate::view::components::ControlInteractionExt as _;
use gitcomet_state::msg::Msg;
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
                self.drive_merge_bootstrap(cx);
            }
            MergeFilesEvent::Finished => self.show_next_merge(files, window, cx),
            MergeFilesEvent::Abandoned => self.leave_abandoned_merge(files, cx),
            MergeFilesEvent::NothingCame => cx.quit(),
        }
        cx.notify();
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

    /// The process that asked for the file on screen is gone, most likely with
    /// Git. A merge with unsaved work stays, because it can still be saved.
    fn leave_abandoned_merge(&mut self, files: &Entity<MergeFiles>, cx: &mut gpui::Context<Self>) {
        let renderer = self.diff_renderer.clone();
        let pane = renderer.read(cx);
        if pane.conflict_save_pending() {
            // The save ends this file too.
            return;
        }
        if !pane.conflict_resolved_output_is_modified() {
            if files.read(cx).next_waiting().is_none() {
                cx.quit();
                return;
            }
            renderer.update(cx, |pane, cx| {
                pane.finish_merge_file(MergeOutcome::Cancelled, cx);
            });
            return;
        }
        let name = files
            .read(cx)
            .open_file()
            .map(|file| file.path().display().to_string())
            .unwrap_or_default();
        self.push_toast(
            components::ToastKind::Warning,
            format!("Git stopped waiting for {name}. Saving still writes the file."),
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
                self.store
                    .dispatch(Msg::SelectConflictDiff { repo_id, path });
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
