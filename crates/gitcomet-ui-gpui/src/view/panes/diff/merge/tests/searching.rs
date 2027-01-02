use super::layout::sixty;
use super::*;
use crate::view::panes::diff::diff_search::{DiffSearchMatcher, DiffSearchOptions};

impl Merging<'_> {
    fn found(&mut self, query: &str) -> Vec<(Pane, String, usize)> {
        let matcher = DiffSearchMatcher::new(query, DiffSearchOptions::default());
        self.read(|view, cx| {
            let found = view.texts(cx).unwrap().matches(&matcher, 1_000);
            let told = found.into_iter().map(|found| {
                let text = view.input(found.pane).read(cx).text();
                let line = text[..found.bytes.start].matches('\n').count();
                let own = text.lines().nth(line).unwrap().to_string();
                (found.pane, own, found.row())
            });
            told.collect()
        })
    }

    /// Search for `query` and go to match `at`.
    pub(super) fn go_to(&mut self, query: &str, at: usize) -> MergeMatch {
        let matcher = Arc::new(DiffSearchMatcher::new(query, DiffSearchOptions::default()));
        let view = self.view.clone();
        let found = self.cx.update(|window, app| {
            view.update(app, |view, cx| {
                let found = view.texts(cx).unwrap().matches(&matcher, 1_000).remove(at);
                view.show_search(Some(matcher), Some(found.clone()), cx);
                view.go_to_match(&found, window, cx);
                found
            })
        });
        // The way to a match takes a frame for each direction.
        self.draw();
        self.draw();
        found
    }

    fn selected_text(&mut self, pane: Pane) -> Option<String> {
        self.read(|view, cx| view.input(pane).read(cx).selected_text())
    }
}

fn told(found: &[(Pane, &str, usize)]) -> Vec<(Pane, String, usize)> {
    let own = |(pane, line, row): &(Pane, &str, usize)| (*pane, line.to_string(), *row);
    found.iter().map(own).collect()
}

#[gpui::test]
fn matches_come_in_the_order_of_the_file_and_only_once(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "a word\none\ntwo\nthree\nold word\nfour\nlast word\n",
        "a word\none\nlocal word\ntwo\nthree\nleft word\nfour\nlast word\n",
        "a word\none\ntwo\nthree\nright word\nanother word\nfour\nlast word\n",
    );
    // The new line of Local is in the result already.
    let before = told(&[
        (Pane::Result, "a word", 0),
        (Pane::Result, "local word", 2),
        (Pane::Local, "left word", 5),
        (Pane::Result, "old word", 5),
        (Pane::Remote, "right word", 5),
        (Pane::Remote, "another word", 5),
        (Pane::Result, "last word", 7),
    ]);
    assert_eq!(merging.found("word"), before);

    // What a decision leaves out can still be found.
    merging.update(|view, cx| view.pick(1, MergeAction::TakeOnly(LOCAL), cx));
    let after = told(&[
        (Pane::Result, "a word", 0),
        (Pane::Result, "local word", 2),
        (Pane::Result, "left word", 5),
        (Pane::Remote, "right word", 5),
        (Pane::Remote, "another word", 5),
        (Pane::Result, "last word", 7),
    ]);
    assert_eq!(merging.found("word"), after);
}

#[gpui::test]
fn a_match_in_a_change_without_a_result_comes_before_the_next_line(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "one\ntwo word\n",
        "one\nleft word\ntwo word\n",
        "one\nright word\ntwo word\n",
    );
    let expected = told(&[
        (Pane::Local, "left word", 1),
        (Pane::Remote, "right word", 1),
        (Pane::Result, "two word", 1),
    ]);
    assert_eq!(merging.found("word"), expected);
}

#[gpui::test]
fn a_match_is_selected_and_brought_into_view(cx: &mut TestAppContext) {
    let text = |name: &str, extra: usize| {
        numbered(300, |at| {
            (at % 100 == 40).then(|| format!("{name} {at}\n").repeat(extra + 1))
        })
    };
    let mut merging = Merging::open(cx, &text("base", 0), &text("local", 30), &text("remote", 0));
    for (query, pane, line) in [
        ("remote 240", Pane::Remote, 240),
        ("line 3", Pane::Result, 3),
        ("local 140", Pane::Local, 170),
        ("line 299", Pane::Result, 299),
    ] {
        merging.go_to(query, 0);
        assert_eq!(merging.selected_text(pane).as_deref(), Some(query));
        let shown = merging.find(pane.id());
        let at = merging.line(pane, line).y;
        assert!(
            shown.top() < at && at < shown.bottom(),
            "{query}: {at:?} in {shown:?}"
        );
        // The other panes went along.
        let local = merging.line(Pane::Local, 299 + 90).y;
        let result = merging.line(Pane::Result, 299).y;
        let gap = (local - result).abs();
        assert!(
            line != 299 || gap < px(2.0),
            "{query}: {local:?} {result:?}"
        );
    }
}

#[gpui::test]
fn a_match_beyond_the_edge_is_scrolled_to_sideways(cx: &mut TestAppContext) {
    let long = format!("{}needle\n", "0123456789 ".repeat(60));
    let mut merging = Merging::open(cx, "one\ntwo\n", &format!("one\n{long}"), "one\nthree\n");
    merging.go_to("needle", 0);
    let offset = |merging: &mut Merging<'_>, pane: Pane| {
        merging.read(|view, _| -view.panes[pane.index()].scroll.offset().x)
    };
    let right = offset(&mut merging, Pane::Local);
    assert!(right > px(1000.0), "Local is scrolled by {right:?}");
    // And back again for one at the start of its line.
    merging.go_to("three", 0);
    assert_eq!(
        merging.selected_text(Pane::Remote).as_deref(),
        Some("three")
    );
    assert_eq!(merging.selected_text(Pane::Local), None);
}

#[gpui::test]
fn every_match_is_marked_but_the_one_that_is_selected(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "a word\nold word\n",
        "a word\nleft word\n",
        "a word\nright word\n",
    );
    let marked = |merging: &mut Merging<'_>, pane: Pane| {
        merging.read(|view, cx| {
            let text = view.input(pane).read(cx).text_snapshot().rope();
            let all = 0..text.len();
            let marks = view.match_marks(pane, &text)?;
            let plain = vec![(all.clone(), gpui::HighlightStyle::default())];
            let painted = marks.paint(plain, all).into_iter();
            let own = painted.filter(|(_, style)| style.background_color.is_some());
            Some(own.map(|(range, _)| range).collect::<Vec<_>>())
        })
    };
    assert_eq!(marked(&mut merging, Pane::Local), None);
    let found = merging.go_to("word", 1);
    assert_eq!(found.pane, Pane::Local);
    let all = |starts: &[usize]| Some(starts.iter().map(|&start| start..start + 4).collect());
    assert_eq!(marked(&mut merging, Pane::Local), all(&[2]));
    assert_eq!(marked(&mut merging, Pane::Remote), all(&[2, 13]));
    assert_eq!(marked(&mut merging, Pane::Result), all(&[2, 11]));

    merging.update(|view, cx| view.show_search(None, None, cx));
    assert_eq!(marked(&mut merging, Pane::Remote), None);
}

#[gpui::test]
fn a_match_of_several_lines_is_marked_in_the_part_that_is_in_view(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "one\ntwo\nthree\n", "one\ntwo\nthree\n", "x\n");
    let matcher = Arc::new(DiffSearchMatcher::new(
        "ne\ntwo\nth",
        DiffSearchOptions::default(),
    ));
    merging.update(|view, cx| view.show_search(Some(matcher), None, cx));
    let marks = merging.read(|view, cx| {
        let text = view.input(Pane::Local).read(cx).text_snapshot().rope();
        let plain = vec![(4..8, gpui::HighlightStyle::default())];
        view.match_marks(Pane::Local, &text)
            .unwrap()
            .paint(plain, 4..8)
    });
    assert_eq!(marks.len(), 1);
    assert!(marks[0].1.background_color.is_some());
}

#[gpui::test]
fn a_search_finds_what_can_be_seen_on_the_cards(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "a word\none\nold word\nthree\nfour\nfive word\n",
        "a word\none\nleft word\nthree\nfour\nmy word\n",
        "a word\none\nright word\nthree\nfour\nfive word\n",
    )
    .narrow();
    let open = told(&[
        (Pane::Result, "a word", 0),
        (Pane::Local, "left word", 2),
        (Pane::Result, "old word", 2),
        (Pane::Remote, "right word", 2),
        (Pane::Result, "my word", 5),
    ]);
    assert_eq!(merging.found("word"), open);
    merging.update(|view, cx| view.pick(0, MergeAction::TakeOnly(LOCAL), cx));
    let decided = told(&[
        (Pane::Result, "a word", 0),
        (Pane::Result, "left word", 2),
        (Pane::Result, "my word", 5),
    ]);
    assert_eq!(merging.found("word"), decided);
    merging.arrange(COLUMNS);
    let right = (Pane::Remote, "right word".to_string(), 2);
    assert!(merging.found("word").contains(&right));
}

#[gpui::test]
fn a_match_on_a_card_is_selected_there(cx: &mut TestAppContext) {
    let long = format!("{}needle", "0123456789 ".repeat(60));
    let text = |name: &str, last: &str| {
        numbered(300, |at| match at {
            240 => Some(
                (0..40)
                    .map(|own| match own {
                        39 => format!("{name} {last}\n"),
                        _ => format!("{name} {own}\n"),
                    })
                    .collect(),
            ),
            _ => None,
        })
    };
    let (base, local, remote) = (
        text("base", "39"),
        text("local", &long),
        text("remote", "39"),
    );
    let mut merging = Merging::open(cx, &base, &local, &remote).narrow();
    let place = |merging: &mut Merging<'_>, input: MergeInput| {
        merging.read(|view, cx| {
            let excerpt = view.excerpts.get(&(0, input)).expect("the text of a card");
            let selected = excerpt.input.read(cx).selected_text();
            (selected, -excerpt.scroll.offset())
        })
    };
    for (query, input, line) in [
        ("local 3", MergeInput::Local, 3),
        ("remote 30", MergeInput::Remote, 30),
        ("needle", MergeInput::Local, 39),
        ("local 3", MergeInput::Local, 3),
    ] {
        merging.go_to_top();
        merging.go_to(query, 0);
        merging.draw();
        let (selected, scrolled) = place(&mut merging, input);
        assert_eq!(selected.as_deref(), Some(query));
        let line = px(line as f32 * 22.0);
        assert!(scrolled.y <= line && line < scrolled.y + px(12.0 * 22.0));
        assert_eq!(scrolled.x > px(1000.0), query == "needle", "{query}");
        let (card, area) = (
            merging.find("merge_card_0"),
            merging.text_area(Pane::Result),
        );
        assert!(area.top() <= card.top() && card.bottom() <= area.bottom());
        assert_eq!(merging.selected_text(Pane::Result), None);
    }

    // The result has the base behind the card.
    assert_eq!(merging.bounds("merge_card_base_0"), None);
    let found = merging.go_to("base 30", 0);
    assert_eq!(found.pane, Pane::Result);
    merging.draw();
    let (selected, scrolled) = place(&mut merging, MergeInput::Base);
    assert_eq!(selected.as_deref(), Some("base 30"));
    assert!(scrolled.y > px(0.0));
    assert!(merging.bounds("merge_card_base_0").is_some());
    assert_eq!(merging.selected_text(Pane::Result), None);
    let current = merging.read(|view, _| view.search.current_in(Pane::Base));
    let text = merging.text(Pane::Base);
    assert_eq!(&text[current.unwrap()], "base 30");
}

#[gpui::test]
fn a_match_of_the_side_in_use_is_selected_on_its_card(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.click("merge_take_remote_0");
    let mut merging = merging.narrow();
    // The result has it already, so it counts once.
    let found = merging.go_to("remote 5", 0);
    assert_eq!(found.pane, Pane::Result);
    assert_eq!(merging.found("remote 5").len(), 1);
    let selected = merging.read(|view, cx| {
        let excerpt = &view.excerpts[&(0, MergeInput::Remote)];
        excerpt.input.read(cx).selected_text()
    });
    assert_eq!(selected.as_deref(), Some("remote 5"));
}
