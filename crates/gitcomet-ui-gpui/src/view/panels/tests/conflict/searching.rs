//! The search of the pane, in a merge.

use super::*;
use crate::view::panes::diff::merge::Pane;

fn needles() -> Conflicted {
    Conflicted::long(
        "a.txt",
        400,
        &[
            (20, ("base", "needle on the left", "remote")),
            (200, ("needle in all", "needle in all", "needle in all")),
            (390, ("base", "local", "needle on the right")),
        ],
    )
}

impl Opened<'_> {
    /// Type `query` into the search and wait until something is found.
    fn search(&mut self, query: &str, count: usize) {
        focus_diff_panel(self.cx, &self.view);
        self.keys("secondary-f");
        self.cx.simulate_input(query);
        self.wait_for_matches(count);
    }

    fn wait_for_matches(&mut self, count: usize) {
        let renderer = self.renderer.clone();
        shortcuts::wait_until(self.cx, "the matches in the merge", |cx| {
            cx.update(|_, app| renderer.read(app).merge_matches().len() == count)
        });
        self.draw();
    }

    /// The text that is selected in each pane.
    fn selected(&mut self) -> Vec<(Pane, String)> {
        self.read(|pane, cx| {
            let merge = pane.merge_view().unwrap().read(cx);
            let text = |pane: &Pane| Some((*pane, merge.selected_text(*pane, cx)?));
            [Pane::Local, Pane::Result, Pane::Remote]
                .iter()
                .filter_map(text)
                .collect()
        })
    }

    /// Which match the search is at.
    fn at(&mut self) -> Option<usize> {
        self.read(|pane, _| pane.diff_search_match_ix)
    }
}

#[gpui::test]
fn the_search_goes_through_the_result_and_the_sides(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &needles());
    opened.search("needle", 3);
    let needle = |pane| vec![(pane, "needle".to_string())];
    assert_eq!(opened.at(), Some(0));
    assert_eq!(opened.selected(), needle(Pane::Local));
    opened.keys("f3");
    assert_eq!(opened.selected(), needle(Pane::Result));
    opened.keys("f3");
    assert_eq!(opened.selected(), needle(Pane::Remote));
    // From the last one it goes on with the first one.
    opened.keys("f3");
    assert_eq!(
        (opened.at(), opened.selected()),
        (Some(0), needle(Pane::Local))
    );
    opened.keys("f2");
    assert_eq!(
        (opened.at(), opened.selected()),
        (Some(2), needle(Pane::Remote))
    );
}

/// A side that is taken into the result has its text there, so that is where
/// it is found.
#[gpui::test]
fn the_search_follows_what_is_decided_and_typed(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &needles());
    opened.search("needle", 3);
    opened.keys("f3");
    opened.pick(1, MergeAction::TakeOnly(MergeSide::Remote));
    opened.wait_for_matches(3);
    assert_eq!(opened.at(), Some(1), "it stays at its match");
    opened.keys("f3");
    assert_eq!(opened.selected(), [(Pane::Result, "needle".to_string())]);

    opened.write("one more needle\n");
    opened.wait_for_matches(4);
    assert_eq!(opened.at(), Some(2));

    // Without a search nothing is marked.
    opened.keys("escape");
    opened.draw();
    assert!(!opened.read(|pane, _| pane.diff_search_active));
    assert!(opened.read(|pane, _| pane.merge_matches().is_empty()));
}

/// Drawing the merge again must not look for everything again: the matcher of
/// the search is made once.
#[gpui::test]
fn drawing_again_keeps_the_matcher_of_the_search(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &needles());
    opened.search("needle", 3);
    let matcher = |opened: &mut Opened<'_>| {
        let renderer = opened.renderer.clone();
        renderer.update(opened.cx, |pane, _| {
            pane.diff_search_query_matcher_shared().unwrap()
        })
    };
    let before = matcher(&mut opened);
    opened.renderer.update(opened.cx, |_, cx| cx.notify());
    opened.draw();
    assert!(Arc::ptr_eq(&before, &matcher(&mut opened)));
}

#[gpui::test]
fn another_layout_is_searched_anew(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &needles());
    opened.resize(3000.0);
    opened.pick(0, MergeAction::TakeOnly(MergeSide::Remote));
    opened.search("needle", 3);
    // In one column nobody sees the side that is left out.
    opened.resize(1000.0);
    opened.wait_for_matches(2);
    opened.resize(3000.0);
    opened.wait_for_matches(3);
}
