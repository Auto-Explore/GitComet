//! Who wrote the lines of the sides.

use super::layout::sixty;
use super::*;
use crate::theme::{blame_heat_color, blame_local_change_color};
use gitcomet_core::services::BlameLine;
use gitcomet_state::model::Loadable;
use gpui::Rgba;

const UNCOMMITTED: &str = "0000000000000000000000000000000000000000";

/// The time of a commit, `days` ago.
fn days_ago(days: i64) -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.unwrap().as_secs() as i64 - days * 24 * 60 * 60
}

fn commit(id: &str, author: &str, days: i64) -> BlameLine {
    BlameLine {
        commit_id: id.into(),
        author: author.into(),
        author_time_unix: Some(days_ago(days)),
        summary: format!("What {author} did").into(),
        body: None,
        line: String::new(),
        prior_exists: true,
        source_path: None,
        prior_commit: None,
    }
}

fn ada() -> BlameLine {
    commit("ada4567890", "Ada Lovelace", 400)
}

fn grace() -> BlameLine {
    BlameLine {
        body: Some("Because of this.\n\nAnd of that.\n".into()),
        ..commit("grace67890", "Grace Hopper", 2)
    }
}

fn nobody() -> BlameLine {
    BlameLine {
        author_time_unix: None,
        ..commit(UNCOMMITTED, "Not Committed Yet", 0)
    }
}

/// So many lines of each commit, below each other.
fn blamed(runs: &[(usize, BlameLine)]) -> Vec<BlameLine> {
    let lines = runs.iter();
    let lines = lines.flat_map(|(count, line)| std::iter::repeat_n(line.clone(), *count));
    lines.collect()
}

impl Merging<'_> {
    fn know(&mut self, side: MergeSide, lines: Vec<BlameLine>) {
        let lines = Loadable::Ready(Arc::new(lines));
        self.update(|view, cx| view.set_blame(side, lines, cx));
    }

    fn show_blame(&mut self, is_on: bool) {
        self.show_as(|display| display.blame = is_on);
    }

    /// How much is at the left of a pane's text.
    fn margin(&mut self, pane: Pane) -> Pixels {
        self.text_area(pane).left() - self.find(pane.id()).left()
    }

    /// The first line of every part of the column that is on screen.
    fn labels(&mut self, side: &str) -> Vec<usize> {
        let labels = (0..60).filter(|line| {
            let label = self.bounds(&format!("merge_blame_{side}_{line}"));
            label.is_some()
        });
        labels.collect()
    }

    fn top_of(&mut self, pane: Pane, line: usize) -> Pixels {
        self.read(|view, _| {
            let lines = view.placement.lines(pane).unwrap();
            view.window_y(pane, lines.line_top(line))
        })
    }

    /// The bars beside a side with their colours, from the top.
    fn bars(&mut self, side: MergeSide) -> Vec<(Bounds<Pixels>, Rgba)> {
        self.read(|view, _| {
            let pane = Pane::of_side(side);
            let left = view.panes[pane.index()].scroll.bounds().left();
            view.blame_bars(pane, left)
        })
    }
}

#[gpui::test]
fn both_sides_have_a_column_and_nothing_else_moves(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.resize(1600.0);
    merging.show_base_pane(true);
    for layout in [COLUMNS, STACKED] {
        merging.show_blame(false);
        merging.arrange(layout);
        let without = Pane::ALL.map(|pane| merging.margin(pane));
        merging.show_blame(true);
        for (pane, without) in Pane::ALL.into_iter().zip(without) {
            let has_column = matches!(pane, Pane::Local | Pane::Remote);
            let expected = without + if has_column { px(128.0) } else { px(0.0) };
            assert_eq!(merging.margin(pane), expected, "{pane:?} of {layout:?}");
        }
        // Every title is above its pane.
        for (title, pane) in [
            ("merge_title_local", Pane::Local),
            ("merge_title_base", Pane::Base),
            ("merge_title_result", Pane::Result),
        ] {
            let (title, pane) = (merging.find(title), merging.find(pane.id()));
            let into_pane = title.left() - pane.left();
            assert!(px(0.0) < into_pane && into_pane < px(40.0), "{into_pane:?}");
        }
        assert_eq!(merging.labels("local"), [0], "says that it is loading");
    }

    // What joins the panes ends where the column starts.
    merging.arrange(COLUMNS);
    let (result, gutter, remote) = (
        merging.find("merge_result"),
        merging.find("merge_gutter_remote"),
        merging.find("merge_remote"),
    );
    assert_eq!(gutter.left(), result.right());
    assert_eq!(gutter.right(), remote.left());
    let border = merging.find("merge_border_texts_1");
    assert_eq!(
        (border.left(), border.right()),
        (gutter.left(), gutter.right())
    );
    for button in ["merge_take_remote_0", "merge_ignore_remote_0"] {
        let button = merging.find(button);
        assert!(gutter.left() <= button.left() && button.right() <= gutter.right());
    }
    let button = merging.find("merge_take_local_0");
    let gutter = merging.find("merge_gutter_local");
    assert!(gutter.left() <= button.left() && button.right() <= gutter.right());

    // One column has none of the sides.
    merging.arrange(CARDS);
    assert!(merging.labels("local").is_empty());
}

#[gpui::test]
fn a_narrow_window_only_says_who_it_was(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.arrange(None);
    let mut seen = Vec::new();
    for width in (400..=2000).rev().step_by(20) {
        merging.resize(width as f32);
        let layout = merging.read(|view, _| view.layout());
        merging.show_blame(true);
        let now = merging.read(|view, _| (view.layout(), view.blame_column));
        assert_eq!(now.0, layout, "the panes stay where they are");
        let column = match now.1 {
            BlameColumn::Hidden => px(0.0),
            BlameColumn::Initials => px(40.0),
            BlameColumn::Dates => px(128.0),
        };
        let numbers = merging.margin(Pane::Result);
        if layout != MergeLayout::Cards {
            assert_eq!(merging.margin(Pane::Local), numbers + column);
            let label = merging.find("merge_blame_remote_0");
            assert_eq!(label.size.width, column - px(6.0));
        }
        if seen.last() != Some(&now) {
            seen.push(now);
        }
        merging.show_blame(false);
    }
    assert_eq!(
        seen,
        [
            (MergeLayout::Columns, BlameColumn::Dates),
            (MergeLayout::Columns, BlameColumn::Initials),
            (MergeLayout::Stacked, BlameColumn::Dates),
            (MergeLayout::Stacked, BlameColumn::Initials),
            (MergeLayout::Cards, BlameColumn::Hidden),
        ]
    );
}

#[gpui::test]
fn every_run_of_lines_says_once_where_it_came_from(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.resize(1600.0);
    merging.show_blame(true);
    merging.know(LOCAL, blamed(&[(10, ada()), (9, grace()), (41, ada())]));
    merging.know(REMOTE, blamed(&[(60, grace())]));
    assert_eq!(merging.labels("local"), [0, 10, 19]);
    assert_eq!(merging.labels("remote"), [0]);
    for line in [0, 10, 19] {
        let label = merging.find(&format!("merge_blame_local_{line}"));
        assert_eq!(label.top(), merging.top_of(Pane::Local, line));
        // All of the lines are there to point at.
        let next = [(0, 10), (10, 19)]
            .into_iter()
            .find(|(first, _)| *first == line);
        if let Some((_, next)) = next {
            assert_eq!(label.bottom(), merging.top_of(Pane::Local, next));
        }
    }
    let area = merging.text_area(Pane::Local);
    assert_eq!(merging.find("merge_blame_local_19").bottom(), area.bottom());
    let commit = merging.tooltip("merge_blame_local_10");
    assert_eq!(
        commit,
        "What Grace Hopper did\nGrace Hopper, 2 days ago · grace67\n \nBecause of this.\n \nAnd of that."
    );

    // It stays in view with the lines, and leaves with the last one.
    let at = area.center();
    merging.wheel(at, 5.0);
    let first = merging.labels("local")[0];
    assert!(0 < first && first < 9);
    let label = merging.find(&format!("merge_blame_local_{first}"));
    assert_eq!(label.top(), area.top());
    let below = merging.top_of(Pane::Local, 10);
    assert_eq!(label.bottom(), below);
    merging.wheel(at, f32::from(below - area.top() - px(10.0)) / 20.0);
    let label = merging.find("merge_blame_local_9");
    assert_eq!(label.bottom(), merging.top_of(Pane::Local, 10));
    assert_eq!(label.size.height, px(22.0));
    assert!(label.top() < area.top());

    // Hidden lines are not beside those that are shown.
    merging.go_to_top();
    merging.show_as(|display| display.collapse_unchanged = true);
    let labels = merging.labels("remote");
    assert!(labels.len() > 1, "{labels:?}");
    for &line in &labels[1..] {
        let above = merging.read(|view, _| {
            let folds = view.folds.iter();
            let document = view.document().unwrap();
            let mut folds = folds.map(|fold| fold.lines(document, Some(MergeInput::Remote)));
            folds.any(|hidden| hidden.end == line)
        });
        assert!(above, "a fold is above line {line}");
    }
}

#[gpui::test]
fn the_bars_show_how_old_the_lines_are(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let between = commit("between890", "Alan Turing", 201);
    let lines = blamed(&[
        (2, ada()),
        (3, between),
        (4, grace()),
        (1, nobody()),
        (50, ada()),
    ]);
    merging.know(LOCAL, lines);
    assert_eq!(merging.bars(LOCAL), [], "nobody asked for them");
    merging.show_blame(true);
    let is_dark = merging.read(|view, _| view.theme.is_dark);
    let bars = merging.bars(LOCAL);
    let colors: Vec<_> = bars.iter().map(|(_, color)| *color).collect();
    assert_eq!(colors[0], blame_heat_color(is_dark, 0.0));
    assert_eq!(colors[2], blame_heat_color(is_dark, 1.0));
    assert_eq!(colors[3], blame_local_change_color(is_dark));
    assert_eq!(colors[4], colors[0]);
    let between = blame_heat_color(is_dark, 0.5);
    assert!((colors[1].red - between.red).abs() < 0.01);
    assert!((colors[1].blue - between.blue).abs() < 0.01);
    for (at, line) in [0, 2, 5, 9, 10].into_iter().enumerate() {
        assert_eq!(bars[at].0.top(), merging.top_of(Pane::Local, line));
        assert_eq!(bars[at].0.size.width, px(3.0));
    }
    // They have no space between them.
    assert!(
        bars.windows(2)
            .all(|bars| bars[0].0.bottom() == bars[1].0.top())
    );
    assert_eq!(merging.bars(REMOTE), [], "nothing is known yet");
}

#[gpui::test]
fn the_column_says_what_is_missing(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    merging.show_blame(true);
    assert_eq!(merging.tooltip("merge_blame_local_0"), "Loading blame…");
    let area = merging.text_area(Pane::Local);
    merging.wheel(area.center(), 6.0);
    let label = merging.find("merge_blame_local_0");
    assert_eq!(label.top(), area.top(), "it stays in view");

    merging.update(|view, cx| view.set_blame(LOCAL, Loadable::Error("no such commit".into()), cx));
    assert_eq!(
        merging.tooltip("merge_blame_local_0"),
        "Blame failed: no such commit\nToggle off and on to retry"
    );
    merging.know(LOCAL, blamed(&[(60, nobody())]));
    merging.go_to_top();
    assert_eq!(
        merging.tooltip("merge_blame_local_0"),
        "No commit has these lines"
    );

    // Fewer lines than the text has are no reason to fail.
    merging.know(LOCAL, blamed(&[(7, ada())]));
    assert_eq!(merging.labels("local"), [0]);
    let label = merging.find("merge_blame_local_0");
    assert_eq!(label.bottom(), merging.top_of(Pane::Local, 7));
}

#[gpui::test]
fn a_click_asks_for_the_commit(cx: &mut TestAppContext) {
    let mut merging = sixty(cx);
    let asked = merging.asked_for();
    merging.show_blame(true);
    merging.know(LOCAL, blamed(&[(10, ada()), (10, nobody()), (40, grace())]));
    merging.click("merge_blame_local_0");
    assert_eq!(*asked.borrow(), [Asked::Commit("ada4567890".into())]);
    merging.click("merge_blame_local_10");
    merging.click("merge_blame_remote_0");
    assert_eq!(asked.borrow().len(), 1, "there is no commit");
    merging.show_as(|display| display.has_history = false);
    merging.click("merge_blame_local_0");
    assert_eq!(asked.borrow().len(), 1, "there is no history to show it in");
}

#[gpui::test]
fn a_wheel_over_the_column_scrolls_the_text_beside_it(cx: &mut TestAppContext) {
    let base = numbered(90, |_| None);
    // Remote is shorter than the texts beside it.
    let local = numbered(90, |at| (at == 2).then(|| "new\n".repeat(30)));
    let mut merging = Merging::open(cx, &base, &local, &base);
    merging.show_blame(true);
    for (side, pane) in [("local", Pane::Local), ("remote", Pane::Remote)] {
        merging.go_to_top();
        let label = merging.find(&format!("merge_blame_{side}_0")).center();
        merging.wheel(label, 30.0);
        assert_eq!(merging.scroll_top(pane), 600.0);
        assert!(merging.scroll_top(Pane::Result) > 0.0);
    }
}

#[gpui::test]
fn a_card_says_who_wrote_its_texts(cx: &mut TestAppContext) {
    let base: String = numbered(20, |_| None);
    let text = |name: &str| {
        numbered(20, |at| {
            (5..9).contains(&at).then(|| format!("{name} {at}\n"))
        })
    };
    let gone = numbered(20, |at| (5..9).contains(&at).then(String::new));
    let mut merging = Merging::open(cx, &base, &text("local"), &text("remote")).narrow();
    let asked = merging.asked_for();
    assert_eq!(merging.bounds("merge_card_blame_local_0"), None);
    merging.show_blame(true);
    assert!(merging.bounds("merge_card_blame_local_0").is_some());

    merging.know(LOCAL, blamed(&[(5, grace()), (4, ada()), (11, grace())]));
    let later = commit("later67890", "Alan Turing", 1);
    let remote = blamed(&[(6, ada()), (1, later.clone()), (2, ada()), (11, grace())]);
    merging.know(REMOTE, remote);
    assert_eq!(
        merging.tooltip("merge_card_blame_local_0"),
        "What Ada Lovelace did\nAda Lovelace, 1 year ago · ada4567"
    );
    // The newest one is first, and each is there once.
    assert_eq!(
        merging.tooltip("merge_card_blame_remote_0"),
        "What Alan Turing did  Alan Turing, 1 day ago\nWhat Ada Lovelace did  Ada Lovelace, 1 year ago"
    );
    merging.click("merge_card_blame_local_0");
    merging.click("merge_card_blame_remote_0");
    assert_eq!(*asked.borrow(), [Asked::Commit("ada4567890".into())]);

    // Another blame is about the same lines.
    merging.know(REMOTE, blamed(&[(20, later)]));
    assert_eq!(
        merging.tooltip("merge_card_blame_remote_0"),
        "What Alan Turing did\nAlan Turing, 1 day ago · later67"
    );

    // The buttons stay beside a long name.
    let long = commit("long567890", &"Somebody ".repeat(30), 1);
    merging.know(LOCAL, blamed(&[(20, long)]));
    let (note, button, card) = (
        merging.find("merge_card_blame_local_0"),
        merging.find("merge_take_local_0"),
        merging.find("merge_card_0"),
    );
    assert!(note.right() <= button.left() && button.right() < card.right());

    // A side without lines has nobody to name.
    let (document, result) = merge(Some(&base), &gone, &text("remote"));
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("merge.rs"), cx));
    merging.know(LOCAL, blamed(&[(16, ada())]));
    assert!(merging.bounds("merge_card_0").is_some());
    assert_eq!(merging.bounds("merge_card_blame_local_0"), None);
}

/// Neither side is the one to ask then.
#[gpui::test]
fn lines_that_both_sides_wrote_name_nobody(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "a\nb\nc\n", "a\nB\nc\n", "a\nB\nc\n").narrow();
    merging.show_blame(true);
    merging.know(LOCAL, blamed(&[(3, ada())]));
    merging.click("merge_undo_0");
    assert!(merging.bounds("merge_card_0").is_some());
    assert_eq!(merging.bounds("merge_card_blame_local_0"), None);
}

#[test]
fn commits_are_named_once_and_the_newest_first() {
    let lines = blamed(&[(2, ada()), (1, nobody()), (2, grace()), (3, ada())]);
    let commits_of = |lines_of: Range<usize>| super::super::blame::commits_of(&lines, &lines_of);
    assert_eq!(commits_of(0..8), [3, 0, 2]);
    assert_eq!(commits_of(1..5), [3, 1, 2]);
    assert_eq!(commits_of(5..8), [5]);
    assert_eq!(commits_of(4..4), [0_usize; 0]);
    // The text may have more lines than there are entries.
    assert_eq!(commits_of(6..20), [6]);
    assert_eq!(commits_of(9..20), [0_usize; 0]);
}
