//! How the texts of a merge are arranged: what fits the window, and what
//! people choose in the header.

use super::*;
use crate::view::panes::diff::merge::MergeLayout;
use gitcomet_state::session::UiSettings;

impl Opened<'_> {
    fn layout(&mut self) -> MergeLayout {
        self.read(|pane, cx| pane.merge_view().unwrap().read(cx).layout())
    }

    fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(size(px(width), px(900.0)));
        self.draw();
    }

    /// The layouts that were remembered since the last call.
    fn remembered(&mut self) -> Vec<String> {
        let queued = self
            .cx
            .update(|_, app| crate::view::preferences::patch::take_queued(app));
        let layout = |settings: UiSettings| settings.mergetool_layout;
        queued.into_iter().filter_map(layout).collect()
    }
}

#[gpui::test]
fn the_window_decides_until_people_choose(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    assert_eq!(opened.layout(), MergeLayout::Columns);
    opened.resize(1500.0);
    assert_eq!(opened.layout(), MergeLayout::Stacked);

    let entry = "context_menu_three_columns";
    opened.click("merge_layout");
    opened.click(entry);
    assert_eq!(opened.layout(), MergeLayout::Columns);
    assert_eq!(opened.remembered(), ["columns"]);
    assert_eq!(opened.cx.debug_bounds(entry), None, "the menu closes");

    // The next file is shown the same way.
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
    });
    assert_eq!(opened.layout(), MergeLayout::Columns);

    opened.click("merge_layout");
    opened.click("context_menu_fit_to_window");
    assert_eq!(opened.layout(), MergeLayout::Stacked);
    assert_eq!(opened.remembered(), ["fit"]);
}

#[gpui::test]
fn whoever_types_in_the_result_goes_on_after_the_choice(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    opened.focus_result();
    opened.click("merge_layout");
    opened.click("context_menu_result_below");
    assert_eq!(opened.layout(), MergeLayout::Stacked);
    opened.keys("x");
    assert!(opened.is_modified(), "the key went into the result");
}
