pub(super) use super::*;
pub(super) use gitcomet_core::error::{Error, ErrorKind};
pub(super) use gitcomet_core::services::{GitBackend, GitRepository, Result};
pub(super) use std::path::Path;
pub(super) use std::sync::Arc;
pub(super) use std::time::SystemTime;

fn drain_and_sync_store(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    crate::view::test_support::drain_store_worker(view, cx);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            crate::view::test_support::sync_store_snapshot(view, cx)
        })
    });
    cx.run_until_parked();
}

pub(super) fn assert_window_focus(
    window: &gpui::Window,
    app: &gpui::App,
    expected: FocusHandle,
    message: &str,
) {
    assert_eq!(window.focused(app), Some(expected), "{message}");
}

pub(super) fn simulate_key_press(cx: &mut gpui::VisualTestContext, key: &str) {
    let keystroke = gpui::Keystroke::parse(key)
        .unwrap_or_else(|err| panic!("failed to parse test keystroke `{key}`: {err}"))
        .with_simulated_ime();

    cx.update(|window, app| {
        let _ = window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            app,
        );
        let _ = window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
            app,
        );
    });
    cx.run_until_parked();
}

pub(super) use crate::view::test_support::TestBackend;

mod add_repo_menu;
mod app_menu;
mod author_filter;
mod bare_mode;
mod branch;
mod browse_history;
mod cherry_pick;
mod clone;
mod commit;
mod context_shortcuts;
mod dialog;
mod external_diff;
mod file_actions;
mod file_history_file_picker;
mod focus;
mod git_flow;
mod git_flow_finish;
mod git_flow_shared;
mod git_flow_undo;
mod git_flow_update;
mod interaction;
mod layout;
mod menu_models;
mod menu_placement;
mod mergetool_settings;
mod navigation;
mod picker;
mod refs;
mod repository_switcher;
mod section_menus;
mod sidebar_details;
mod stash;
mod status;
mod submodule;
mod upstream;
mod worktree;
mod worktree_badge;

mod appearance_and_refs;
