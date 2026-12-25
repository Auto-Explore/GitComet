//! Who wrote the lines of the sides: when the window asks for it, and what a
//! click on it does.

use super::*;
use crate::view::GitCometViewMode;
use crate::view::panes::diff::DiffRenderer;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::test_support::drain_store_worker;
use gitcomet_core::domain::BlameSource;
use gitcomet_core::services::{BlameLine, ConflictSide};
use gitcomet_extension_api::DiffPaneOptions;
use gitcomet_state::msg::{InternalMsg, Msg};

const OURS: &str = "merge_blame_local_0";
const THEIRS: &str = "merge_blame_remote_0";
const ENTRY: &str = "context_menu_blame";

fn lines_of(commit: &str, count: usize) -> Vec<BlameLine> {
    let line = BlameLine {
        commit_id: commit.into(),
        author: "Ada Lovelace".into(),
        author_time_unix: Some(1_600_000_000),
        summary: "Count the lines".into(),
        body: None,
        line: String::new(),
        prior_exists: true,
        source_path: None,
        prior_commit: None,
    };
    vec![line; count]
}

fn commit_id(digit: &str) -> CommitId {
    CommitId(digit.repeat(40).into())
}

impl Opened<'_> {
    /// Show what the store made of everything it was told.
    fn follow_store(&mut self) {
        drain_store_worker(&self.view, self.cx);
        let state = self.store.snapshot();
        self.show(state);
    }

    /// What the store knows about Local and Remote.
    fn blames(&mut self) -> [&'static str; 2] {
        self.follow_store();
        let blame = &self.store.snapshot().repos[0].conflict_state.blame;
        [ConflictSide::Ours, ConflictSide::Theirs].map(|side| match blame.lines(side) {
            Loadable::NotLoaded => "unknown",
            Loadable::Loading => "loading",
            Loadable::Ready(_) => "ready",
            Loadable::Error(_) => "failed",
        })
    }

    /// The pane draws what the store has whenever this changes.
    fn fingerprint(&self) -> u64 {
        DiffRenderer::notify_fingerprint_for(&DiffPaneInput::selected(self.store.snapshot()))
    }

    fn know(&mut self, path: &str, side: ConflictSide, commit: Option<&CommitId>) {
        let failure = || {
            let kind = gitcomet_core::error::ErrorKind::Backend("no such commit".into());
            gitcomet_core::error::Error::new(kind)
        };
        let result = commit
            .map(|commit| lines_of(&commit.0, 3))
            .ok_or_else(failure);
        let before = self.fingerprint();
        self.store.dispatch(Msg::Internal(InternalMsg::BlameLoaded {
            repo_id: REPO,
            path: path.into(),
            source: BlameSource::ConflictSide(side),
            result,
        }));
        self.follow_store();
        assert_ne!(self.fingerprint(), before);
    }

    /// Whether the column is beside Local, and beside Remote.
    fn has_columns(&mut self) -> [bool; 2] {
        [OURS, THEIRS].map(|label| self.is_shown(label))
    }
}

#[gpui::test]
fn both_sides_are_blamed_and_not_the_file_with_the_markers(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    assert_eq!(opened.has_columns(), [false; 2]);
    assert_eq!(opened.blames(), ["unknown"; 2]);

    opened.keys("alt-b");
    assert_eq!(opened.has_columns(), [true; 2]);
    assert_eq!(opened.blames(), ["loading"; 2]);
    let state = opened.store.snapshot();
    let diff = &state.repos[0].diff_state;
    assert!(matches!(diff.blame, Loadable::NotLoaded));
    let setting = |settings: UiSettings| settings.annotate_enabled;
    assert_eq!(opened.remembered(setting), [true]);

    // What failed is only asked for again by whoever switches it off and on.
    opened.know("a.txt", ConflictSide::Ours, Some(&commit_id("1")));
    opened.know("a.txt", ConflictSide::Theirs, None);
    assert_eq!(opened.blames(), ["ready", "failed"]);
    opened.keys("alt-b");
    assert_eq!(opened.has_columns(), [false; 2]);
    assert_eq!(opened.blames(), ["ready", "failed"]);
    opened.keys("alt-b");
    assert_eq!(opened.blames(), ["ready", "loading"]);
    assert_eq!(opened.remembered(setting), [false, true]);

    // A key belongs to the editor while somebody types there.
    opened.focus_result();
    opened.keys("alt-b");
    assert_eq!(opened.has_columns(), [true; 2]);
}

#[gpui::test]
fn the_menu_and_the_other_diffs_have_the_same_setting(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    opened.click("mergetool_settings_menu");
    opened.click(ENTRY);
    assert_eq!(opened.has_columns(), [true; 2]);
    // The menu is still there for another option.
    opened.click(ENTRY);
    assert_eq!(opened.has_columns(), [false; 2]);
    opened.keys("escape");

    // It is on from the start when it is on in other diffs.
    let switch = |opened: &mut Opened, on: bool| {
        let view = opened.view.clone();
        opened
            .cx
            .update(|_, app| view.update(app, |view, cx| view.set_annotate_enabled(on, cx)));
        opened.draw();
    };
    switch(&mut opened, true);
    assert_eq!(opened.has_columns(), [true; 2]);
    opened.know("a.txt", ConflictSide::Ours, Some(&commit_id("1")));
    let next = Conflicted::twice("b.txt");
    opened.load(|repo| {
        set_test_conflict_status(repo, &next.path, DiffArea::Unstaged);
        next.load_into(repo);
        repo.conflict_state.blame = Default::default();
    });
    assert_eq!(opened.has_columns(), [true; 2]);
    assert_eq!(opened.blames(), ["loading"; 2]);
    switch(&mut opened, false);
    assert_eq!(opened.has_columns(), [false; 2]);
}

#[gpui::test]
fn a_click_selects_the_commit_beside_the_merge(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    opened.keys("alt-b");
    opened.follow_store();
    let (ours, theirs) = (commit_id("1"), commit_id("2"));
    opened.know("a.txt", ConflictSide::Ours, Some(&ours));
    opened.know("a.txt", ConflictSide::Theirs, Some(&theirs));
    let selected = |opened: &mut Opened| {
        opened.follow_store();
        let state = opened.store.snapshot();
        state.repos[0].history_state.selected_commit.clone()
    };
    for (label, commit) in [(THEIRS, theirs), (OURS, ours)] {
        opened.click(label);
        assert_eq!(selected(&mut opened), Some(commit));
        assert_eq!(opened.progress().open, [0, 1], "the merge is still there");
    }

    // The window of a git mergetool run has no history.
    opened.renderer.update(opened.cx, |pane, cx| {
        pane.view_mode = GitCometViewMode::FocusedMergetool;
        cx.notify();
    });
    opened.draw();
    let before = selected(&mut opened);
    opened.click(THEIRS);
    assert_eq!(selected(&mut opened), before);
}

/// The sides of a merge that is not planned are what its markers say, and
/// have other lines than Git's.
#[gpui::test]
fn a_merge_without_a_plan_has_no_blame(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| {
        file.load_into(repo);
        let session = repo.conflict_state.conflict_session.as_mut().unwrap();
        Arc::make_mut(session).merge_plan = None;
    });
    opened.resize(3000.0);
    opened.keys("alt-b");
    assert!(opened.is_shown("merge_local"));
    assert_eq!(opened.has_columns(), [false; 2]);
    assert_eq!(opened.blames(), ["unknown"; 2]);
}

/// Which happens whenever somebody saves a file.
#[gpui::test]
fn the_column_stays_while_the_file_is_read_again(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::new(cx, &file);
    opened.resize(3000.0);
    opened.keys("alt-b");
    opened.know("a.txt", ConflictSide::Ours, Some(&commit_id("1")));
    let place = opened.cx.debug_bounds("merge_take_local_0");
    opened.load(|repo| {
        repo.conflict_state.conflict_file = Loadable::Loading;
        repo.conflict_state.conflict_session = None;
        repo.conflict_state.conflict_rev += 1;
    });
    assert_eq!(opened.has_columns(), [true; 2]);
    assert_eq!(opened.cx.debug_bounds("merge_take_local_0"), place);
    opened.load(|repo| file.load_into(repo));
    assert_eq!(opened.has_columns(), [true; 2]);
}

/// Unsaved work is on screen again before the store has read its file.
#[gpui::test]
fn nothing_is_said_about_another_file(cx: &mut TestAppContext) {
    let (file, other) = (Conflicted::twice("a.txt"), Conflicted::twice("b.txt"));
    let mut opened = Opened::new(cx, &file);
    opened.resize(3000.0);
    opened.keys("alt-b");
    opened.pick(0, MergeAction::TakeOnly(MergeSide::Local));
    opened.load(|repo| {
        set_test_conflict_status(repo, &other.path, DiffArea::Unstaged);
        other.load_into(repo);
    });
    opened.know("b.txt", ConflictSide::Ours, Some(&commit_id("1")));
    assert_eq!(opened.has_columns(), [true; 2]);
    opened.load(|repo| set_test_conflict_status(repo, &file.path, DiffArea::Unstaged));
    assert!(opened.is_modified(), "it is the first file");
    assert_eq!(opened.has_columns(), [false; 2]);
}

/// It asks for the blame of its own file alone.
#[gpui::test]
fn the_pane_of_an_extension_does_not_blame_the_sides(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    opened.resize(3000.0);
    opened.renderer.update(opened.cx, |pane, cx| {
        pane.set_hosted_options(1, DiffPaneOptions::default());
        pane.set_annotate_enabled(true, cx);
    });
    opened.draw();
    assert!(opened.is_shown("merge_local"));
    assert_eq!(opened.has_columns(), [false; 2]);
    assert_eq!(opened.blames(), ["unknown"; 2]);
}
