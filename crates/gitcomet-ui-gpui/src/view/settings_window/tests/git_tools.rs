//! The buttons that make Git's tools open this program.

use super::*;
use crate::git_tools::{GitToolSetup, GitToolUse, install};
use std::sync::{Arc, Mutex};

const SET_UP: &str = "settings_window_git_tools_set_up";
const REMOVE: &str = "settings_window_git_tools_remove";

/// A Git that remembers what it was asked.
#[derive(Default)]
struct TestGit {
    tools: Mutex<GitToolUse>,
    calls: Mutex<Vec<&'static str>>,
    error: Mutex<Option<String>>,
}

impl TestGit {
    fn change(&self, call: &'static str, used: bool) -> Result<(), String> {
        self.calls.lock().unwrap().push(call);
        self.error.lock().unwrap().take().map_or(Ok(()), Err)?;
        *self.tools.lock().unwrap() = GitToolUse {
            merge: used,
            diff: used,
        };
        Ok(())
    }

    fn take_calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl GitToolSetup for TestGit {
    fn current(&self) -> Result<GitToolUse, String> {
        self.calls.lock().unwrap().push("read");
        Ok(*self.tools.lock().unwrap())
    }

    fn set_up(&self) -> Result<(), String> {
        self.change("set up", true)
    }

    fn remove(&self) -> Result<(), String> {
        self.change("remove", false)
    }
}

/// Settings of a program that can set up `git`.
fn settings(
    cx: &mut gpui::TestAppContext,
) -> (
    Arc<TestGit>,
    Entity<SettingsWindowView>,
    &mut gpui::VisualTestContext,
) {
    let git = Arc::new(TestGit::default());
    let setup = Arc::clone(&git);
    cx.update(|cx| install(Some(setup), cx));
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(900.0), px(700.0)));
    (git, settings, cx)
}

fn open_page(settings: &Entity<SettingsWindowView>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        settings.update(app, |settings, cx| {
            settings.select_category(SettingsCategory::General, cx);
            settings.select_category(SettingsCategory::Diff, cx);
        });
    });
    cx.run_until_parked();
}

fn click(
    selector: &'static str,
    settings: &Entity<SettingsWindowView>,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|window, app| {
        settings.read(app).settings_window_scroll.scroll_to_bottom();
        let _ = window.draw(app);
        let _ = window.draw(app);
    });
    let button = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
}

fn about(settings: &Entity<SettingsWindowView>, cx: &mut gpui::VisualTestContext) -> String {
    cx.update(|_, app| settings.read(app).runtime_info.git_tools.about("GitComet"))
}

#[gpui::test]
fn the_buttons_set_up_gits_tools_and_take_that_back(cx: &mut gpui::TestAppContext) {
    let (git, settings, cx) = settings(cx);
    assert!(git.take_calls().is_empty(), "another page is open");
    open_page(&settings, cx);
    assert_eq!(git.take_calls(), ["read"]);
    assert!(about(&settings, cx).starts_with("Set up makes both open GitComet"));
    click(REMOVE, &settings, cx);
    assert!(git.take_calls().is_empty(), "there is nothing to remove");

    click(SET_UP, &settings, cx);
    assert_eq!(git.take_calls(), ["set up", "read"]);
    assert!(about(&settings, cx).starts_with("Both open GitComet"));
    click(SET_UP, &settings, cx);
    assert!(git.take_calls().is_empty(), "it is done already");

    click(REMOVE, &settings, cx);
    assert_eq!(git.take_calls(), ["remove", "read"]);
    assert!(about(&settings, cx).starts_with("Set up makes both open GitComet"));
}

#[gpui::test]
fn a_tool_that_was_changed_in_the_terminal_can_be_set_up_again(cx: &mut gpui::TestAppContext) {
    let (git, settings, cx) = settings(cx);
    for (merge, diff, expected) in [
        (
            true,
            false,
            "git mergetool opens GitComet, and git difftool",
        ),
        (
            false,
            true,
            "git difftool opens GitComet, and git mergetool",
        ),
    ] {
        *git.tools.lock().unwrap() = GitToolUse { merge, diff };
        open_page(&settings, cx);
        assert!(about(&settings, cx).starts_with(expected));
        git.take_calls();
        click(SET_UP, &settings, cx);
        assert_eq!(git.take_calls(), ["set up", "read"]);
        *git.tools.lock().unwrap() = GitToolUse { merge, diff };
        open_page(&settings, cx);
        git.take_calls();
        click(REMOVE, &settings, cx);
        assert_eq!(git.take_calls(), ["remove", "read"]);
    }
}

#[gpui::test]
fn an_error_of_git_is_shown_until_the_next_try(cx: &mut gpui::TestAppContext) {
    let (git, settings, cx) = settings(cx);
    open_page(&settings, cx);
    *git.error.lock().unwrap() = Some("could not lock config file".into());
    click(SET_UP, &settings, cx);
    assert_eq!(about(&settings, cx), "could not lock config file");
    click(SET_UP, &settings, cx);
    assert!(about(&settings, cx).starts_with("Both open GitComet"));
}

#[gpui::test]
fn a_search_for_the_tools_asks_git_too(cx: &mut gpui::TestAppContext) {
    let (git, settings, cx) = settings(cx);
    cx.update(|_, app| {
        settings.update(app, |settings, cx| {
            settings.set_search_query("git mergetool".into(), cx);
            assert_eq!(settings.selected_category, SettingsCategory::Diff);
        });
    });
    cx.run_until_parked();
    assert_eq!(git.take_calls(), ["read"]);
}

#[gpui::test]
fn a_program_without_the_commands_has_no_buttons(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    open_page(&settings, cx);
    cx.update(|window, app| {
        settings.read(app).settings_window_scroll.scroll_to_bottom();
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("settings_window_git_tools").is_none());
}
