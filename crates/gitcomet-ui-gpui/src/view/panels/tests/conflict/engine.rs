//! Which engine marks the changed words of a merge, and what the window says
//! when it cannot.

use super::*;
use crate::view::panels::ContextMenuItem;
use crate::view::{PopoverKind, RenderedPreviewKind};
use gitcomet_core::diff_engine::DiffEngine;

const REMOTE: MergeSide = MergeSide::Remote;
const ENGINES: &str = "context_menu_diff_engine";
const UNSUPPORTED: &str = "Line by line · Language is not supported by Difftastic";
const SIMPLER: &str = "Simpler syntax highlighting · File is longer than 8 MiB";

impl Opened<'_> {
    /// Choose an engine in the settings of the merge.
    fn mark_with(&mut self, entry: &'static str) {
        self.click("mergetool_settings_menu");
        self.click(ENGINES);
        self.click(entry);
        assert!(!self.is_shown(ENGINES), "the menu closes");
    }

    /// The engines in the settings, and which one has the tick.
    fn engines(&mut self) -> Vec<(bool, String)> {
        let model = self.cx.update(|_, app| {
            let host = self.view.read(app).popover_host.clone();
            let menu = PopoverKind::MergetoolSettingsMenu;
            host.update(app, |host, cx| host.context_menu_model(&menu, cx))
        });
        let engines = model.expect("the menu").items.into_iter().find_map(|item| {
            let is_wanted = |label: &str| label == "Diff engine";
            match item {
                ContextMenuItem::Submenu { label, menu, .. } => is_wanted(&label).then_some(menu),
                _ => None,
            }
        });
        let engines = engines.expect("the engines in the menu");
        let entries = engines.items.iter().filter_map(|item| match item {
            ContextMenuItem::Entry { label, icon, .. } => Some((icon.is_some(), label.to_string())),
            _ => None,
        });
        entries.collect()
    }

    /// What the window says above the merge.
    fn notice(&mut self) -> Option<String> {
        let notice = self.read(|pane, cx| pane.merge_notice(cx));
        assert_eq!(self.is_shown("diff_engine_notice"), notice.is_some());
        notice.map(Into::into)
    }
}

fn engines(engines: &[(bool, &str)]) -> Vec<(bool, String)> {
    let engine = |&(is_used, label): &(bool, &str)| (is_used, label.to_string());
    engines.iter().map(engine).collect()
}

#[gpui::test]
fn the_engine_is_chosen_in_the_settings_of_the_merge(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    let by_default = engines(&[
        (true, "Use default (Line by line)"),
        (false, "Line by line"),
        (false, "Difftastic"),
    ]);
    assert_eq!(opened.engines(), by_default);
    assert_eq!(opened.notice(), None);

    opened.mark_with("context_menu_difftastic");
    assert_eq!(opened.notice().as_deref(), Some(UNSUPPORTED));
    let chosen = engines(&[
        (false, "Use default (Line by line)"),
        (false, "Line by line"),
        (true, "Difftastic"),
    ]);
    assert_eq!(opened.engines(), chosen);
    // Merging goes on as before.
    opened.pick(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(opened.progress().open, [1]);

    opened.mark_with("context_menu_use_default_line_by_line");
    assert_eq!(opened.engines(), by_default);
    assert_eq!(opened.notice(), None);
}

#[gpui::test]
fn the_default_of_the_settings_holds_for_every_merge(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.renderer.update(opened.cx, |pane, cx| {
        pane.set_diff_engine_default(DiffEngine::Difftastic, cx)
    });
    opened.draw();
    assert_eq!(opened.notice().as_deref(), Some(UNSUPPORTED));
    let load = |opened: &mut Opened, next: Conflicted| {
        opened.load(|repo| {
            set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
            next.load_into(repo);
        });
    };
    // It knows this language, so there is nothing to say about it.
    let lines = [("one();", "two();", "three();")];
    load(&mut opened, Conflicted::from_lines("b.rs", lines));
    assert_eq!(opened.notice(), None);
    load(&mut opened, Conflicted::twice("c.txt"));
    assert_eq!(opened.notice().as_deref(), Some(UNSUPPORTED));

    opened.mark_with("context_menu_line_by_line");
    assert_eq!(opened.notice(), None);
    let chosen = engines(&[
        (false, "Use default (Difftastic)"),
        (true, "Line by line"),
        (false, "Difftastic"),
    ]);
    assert_eq!(opened.engines(), chosen);
}

#[gpui::test]
fn a_preview_has_no_words_to_mark(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.md"));
    opened.mark_with("context_menu_difftastic");
    assert_eq!(opened.notice().as_deref(), Some(UNSUPPORTED));
    let kind = RenderedPreviewKind::Markdown;
    opened.click(kind.rendered_button_id());
    assert_eq!(opened.notice(), None);
    opened.click(kind.source_button_id());
    assert_eq!(opened.notice().as_deref(), Some(UNSUPPORTED));
}

#[gpui::test]
fn a_very_long_text_says_that_its_highlighting_is_simpler(cx: &mut TestAppContext) {
    let line = format!("let long = \"{}\";\n", "x".repeat(1_000));
    let long = line.repeat((8 << 20) / line.len() + 1);
    let file = |path: &str, added: &str| {
        let lines = [
            ("one();", "two();", "three();"),
            ("four();", added, "four();"),
        ];
        Conflicted::from_lines(path, lines)
    };
    let mut opened = Opened::new(cx, &file("a.rs", &long));
    assert_eq!(opened.notice().as_deref(), Some(SIMPLER));
    opened.mark_with("context_menu_difftastic");
    let both = "Line by line in Local · File exceeds Difftastic's size limit\n".to_string();
    assert_eq!(opened.notice(), Some(both + SIMPLER));

    opened.mark_with("context_menu_use_default_line_by_line");
    // Nothing knows this format any better in a short file.
    for next in [file("a.conf", &long), file("b.rs", &line)] {
        opened.load(|repo| {
            set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
            next.load_into(repo);
        });
        assert_eq!(opened.notice(), None, "{:?}", next.path);
    }
}
