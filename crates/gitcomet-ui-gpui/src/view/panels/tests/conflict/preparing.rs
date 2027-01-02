//! The merge of a long file takes a while. The pane goes on with what it has
//! until that is ready.

use super::*;
use crate::view::test_support::drain_store_worker;
use gitcomet_core::services::ConflictSide;

const LOCAL: MergeSide = MergeSide::Local;
const REMOTE: MergeSide = MergeSide::Remote;

const COMPARING: &str = "merge_comparing_sides";
const CONFLICTS_ONLY: &str = "merge_conflicts_only";
const APPLIED: &str = "merge_changes_applied";

/// A file that is too long to be merged at once, also without its sides. It has
/// two conflicts, and a line between them that only Local changed.
fn long(path: &str) -> Conflicted {
    let filler = "x".repeat(1_000);
    let names: Vec<String> = (0..1_200).map(|at| format!("line {at} {filler}")).collect();
    let lines = names.iter().enumerate().map(|(at, name)| match at {
        10 => ("base one", "local one", "remote one"),
        600 => (&name[..], "local alone", &name[..]),
        1_100 => ("base two", "local two", "remote two"),
        _ => (&name[..], &name[..], &name[..]),
    });
    Conflicted::from_lines(path, lines)
}

/// Select `file` in the list of changes.
fn select(repo: &mut RepoState, file: &Conflicted) {
    set_test_conflict_status(repo, &file.path, DiffArea::Unstaged);
}

impl Opened<'_> {
    /// Let the store have something else, before any other thread does its work
    /// for that.
    fn push(&mut self, load: impl FnOnce(&mut RepoState)) {
        self.store
            .update_snapshot_for_test(|state| load(&mut state.repos[0]));
        let state = self.store.snapshot();
        self.cx.update(|_, app| {
            self.view
                .update(app, |view, cx| push_test_state(view, state, cx));
        });
    }

    /// Do something in the pane, before any other thread does its work for that.
    fn act(&mut self, act: impl FnOnce(&mut DiffRenderer, &mut gpui::Context<DiffRenderer>)) {
        let renderer = self.renderer.clone();
        self.cx.update(|_, app| renderer.update(app, act));
    }

    /// Draw what the pane has now.
    fn frame(&mut self) {
        self.cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }

    /// The lines of the result that are not the same in every version. `None`
    /// while there is no merge on screen.
    fn told(&mut self) -> Option<Vec<String>> {
        self.read(|pane, cx| {
            pane.merge_view()?;
            let result = result_text(pane, cx);
            let short = result.lines().filter(|line| line.len() < 1_000);
            Some(short.map(String::from).collect())
        })
    }

    /// The revision of the store that a merge is made ready of.
    fn preparing(&mut self) -> Option<u64> {
        self.read(|pane, _| pane.prepared_revision())
    }
}

fn lines<const COUNT: usize>(lines: [&str; COUNT]) -> Option<Vec<String>> {
    Some(lines.map(String::from).to_vec())
}

#[gpui::test]
fn the_conflicts_of_a_long_file_come_before_its_sides(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("short.txt"));
    opened.resize(2000.0);
    opened.focus_result();
    let file = long("long.txt");
    opened.push(|repo| {
        select(repo, &file);
        file.load_file_into(repo);
    });
    assert_eq!(opened.told(), None, "not the file before it either");
    // The store reads the sides meanwhile, and has nothing until then.
    opened.push(|repo| {
        let conflict = &repo.conflict_state;
        assert_eq!(conflict.conflict_file_load_mode, ConflictFileLoadMode::Full);
        assert!(conflict.conflict_file.is_loading());
    });
    opened.frame();
    assert_eq!(opened.told(), None);
    opened.draw();
    assert_eq!(opened.told(), lines(["local alone"]));
    assert_eq!(opened.progress().open, [0, 1]);
    assert!(opened.is_shown(COMPARING) && !opened.is_shown(APPLIED));

    opened.push(|repo| file.load_into(repo));
    assert_eq!(opened.told(), lines(["local alone"]));
    opened.draw();
    assert_eq!(
        opened.told(),
        lines(["base one", "local alone", "base two"])
    );
    assert_eq!(opened.progress().open, [0, 1]);
    assert!(!opened.is_modified());
    assert!(!opened.is_shown(COMPARING) && opened.is_shown(APPLIED));
    assert_eq!(opened.preparing(), None);
    // The keyboard was in the text of the merge before it.
    opened.keys("down b");
    assert_eq!(opened.told().unwrap()[2], "local two");
}

/// A short file does not flicker.
#[gpui::test]
fn a_short_file_is_merged_at_once(cx: &mut TestAppContext) {
    let (short, long) = (Conflicted::twice("short.txt"), long("long.txt"));
    let mut opened = Opened::new(cx, &long);
    opened.resize(2000.0);
    opened.push(|repo| {
        select(repo, &short);
        short.load_file_into(repo);
    });
    assert_eq!(opened.told(), lines(["middle"]));
    opened.push(|repo| assert!(repo.conflict_state.conflict_file.is_loading()));
    opened.draw();
    assert!(!opened.is_shown(COMPARING));
    opened.push(|repo| short.load_into(repo));
    assert_eq!(opened.told(), lines(["base one", "middle", "base two"]));

    // Nor does it wait for the long one.
    opened.push(|repo| {
        select(repo, &long);
        long.load_into(repo);
    });
    assert!(opened.preparing().is_some());
    opened.push(|repo| {
        select(repo, &short);
        repo.conflict_state.conflict_file_path = Some(short.path.clone());
        repo.conflict_state.conflict_file = Loadable::Loading;
    });
    assert_eq!((opened.told(), opened.preparing()), (None, None));
    opened.push(|repo| short.load_into(repo));
    assert_eq!(opened.progress().conflicts, 2);
    opened.draw();
    assert_eq!(opened.told(), lines(["base one", "middle", "base two"]));
}

/// What is on disk can be short after somebody replaced it.
#[gpui::test]
fn long_sides_are_merged_in_the_background(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("short.txt"));
    let mut file = long("long.txt");
    file.on_disk = "by hand\n".into();
    opened.push(|repo| {
        select(repo, &file);
        file.load_into(repo);
    });
    assert!(opened.preparing().is_some());
    opened.draw();
    assert_eq!(opened.told(), lines(["by hand"]));
}

/// Somebody saves files all the time, and the store reads the open one again.
#[gpui::test]
fn a_file_that_is_read_again_is_not_merged_again(cx: &mut TestAppContext) {
    let mut file = long("long.txt");
    let mut opened = Opened::new(cx, &file);
    file.base = file.base.replace("base one", "older one");
    // Nothing can be compared before the kind of the conflict is known.
    opened.push(|repo| {
        file.load_into(repo);
        repo.conflict_state.conflict_session = None;
    });
    let of_markers = opened.preparing();
    assert!(of_markers.is_some());
    opened.push(|repo| file.load_into(repo));
    let revision = opened.preparing();
    assert!(revision > of_markers);
    opened.push(|repo| {
        repo.conflict_state.conflict_file = Loadable::Loading;
        repo.conflict_state.conflict_session = None;
        repo.conflict_state.conflict_rev += 1;
    });
    opened.push(|repo| file.load_into(repo));
    assert_eq!(opened.preparing(), revision);

    // Now its base says something else, and then the file itself.
    file.base = file.base.replace("older one", "oldest one");
    opened.push(|repo| file.load_into(repo));
    let newer = opened.preparing();
    assert!(newer > revision);
    file.on_disk = file.on_disk.replace("local alone", "somebody else");
    opened.push(|repo| file.load_into(repo));
    assert!(opened.preparing() > newer);
    assert_eq!(opened.told().unwrap()[0], "base one");
    opened.draw();
    let read_last = lines(["oldest one", "somebody else", "base two"]);
    assert_eq!(opened.told(), read_last);
    assert_eq!(opened.preparing(), None);
}

/// What somebody does with the conflicts goes along, whenever it was done.
#[gpui::test]
fn work_done_before_the_sides_are_compared_stays(cx: &mut TestAppContext) {
    let file = long("long.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.push(|repo| file.load_into(repo));
    opened.act(|pane, cx| {
        pick_conflict(pane, 1, MergeAction::TakeOnly(REMOTE), cx);
        type_at_end(pane, "typed\n", cx);
    });
    let done = lines(["local one", "local alone", "remote two", "typed"]);
    assert_eq!(opened.told(), done);
    opened.draw();
    assert_eq!(opened.told(), done);
    let progress = opened.progress();
    assert_eq!((progress.conflicts, progress.open), (2, vec![]));
    assert!(opened.is_modified());
    assert_eq!(opened.preparing(), None);
}

/// Markers only say that a conflict is open, and not that somebody has begun to
/// decide it.
#[gpui::test]
fn a_decision_about_one_side_stays_once_the_sides_are_compared(cx: &mut TestAppContext) {
    let file = long("long.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.pick(0, MergeAction::Take(LOCAL));
    assert_eq!(opened.told(), lines(["local one", "local alone"]));
    opened.push(|repo| file.load_into(repo));
    opened.act(|pane, cx| {
        pick_conflict(pane, 1, MergeAction::Ignore(LOCAL), cx);
        type_at_end(pane, "typed\n", cx);
    });
    opened.draw();
    let begun = lines(["local one", "local alone", "base two", "typed"]);
    assert_eq!(opened.told(), begun);
    assert_eq!(opened.progress().open, [0, 1]);
    assert!(opened.is_modified());

    opened.pick(0, MergeAction::Ignore(REMOTE));
    opened.pick(1, MergeAction::Take(REMOTE));
    let done = lines(["local one", "local alone", "remote two", "typed"]);
    assert_eq!(opened.told(), done);
    assert_eq!(opened.progress().open, [0; 0]);
}

/// The changes have other numbers in the merge that takes the place of the one
/// on screen.
#[gpui::test]
fn the_menu_of_a_conflict_closes_once_the_sides_are_compared(cx: &mut TestAppContext) {
    const USE_REMOTE: &str = "context_menu_use_remote";
    let file = long("long.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.resize(1000.0);
    focus_diff_panel(opened.cx, &opened.view);
    opened.keys("down");
    let title = opened.cx.debug_bounds("merge_card_title_1").unwrap();
    opened.right_click(title.center());
    opened.push(|repo| file.load_into(repo));
    opened.frame();
    assert!(opened.is_shown(USE_REMOTE), "nothing has changed so far");
    opened.draw();
    let compared = ["base one", "local alone", "base two"];
    assert_eq!(opened.told(), lines(compared));
    assert!(!opened.is_shown(USE_REMOTE));
    // The keyboard is back where it was.
    opened.keys("c");
    let decided = ["base one", "local alone", "remote two"];
    assert_eq!(opened.told(), lines(decided));
}

/// It is somebody else who wrote the file. The merge stays until the new one is
/// ready, or for as long as there is work in it.
#[gpui::test]
fn a_changed_file_does_not_replace_what_is_typed_meanwhile(cx: &mut TestAppContext) {
    let mut file = long("long.txt");
    let mut opened = Opened::new(cx, &file);
    let before = opened.told();
    file.on_disk = file.on_disk.replace("local alone", "somebody else");
    opened.push(|repo| file.load_into(repo));
    assert_eq!(opened.told(), before);
    opened.draw();
    let theirs = lines(["base one", "somebody else", "base two"]);
    assert_eq!(opened.told(), theirs);

    file.on_disk = file.on_disk.replace("somebody else", "and again");
    opened.push(|repo| file.load_into(repo));
    opened.act(|pane, cx| type_at_end(pane, "typed\n", cx));
    opened.draw();
    let typed = lines(["base one", "somebody else", "base two", "typed"]);
    assert_eq!(opened.told(), typed);
    assert!(opened.read(|pane, _| pane.conflict_resolver.refresh_deferred));
    assert_eq!(opened.preparing(), None);
}

/// Nobody can say who wrote what the markers do not show.
#[gpui::test]
fn the_sides_are_blamed_once_they_are_on_screen(cx: &mut TestAppContext) {
    let file = long("long.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.resize(3000.0);
    opened.keys("alt-b");
    opened.push(|repo| file.load_into(repo));
    opened.act(|pane, cx| pane.request_blame_for_current_target(true, cx));
    // The store knows both sides already.
    opened.push(|repo| assert_eq!(repo.conflict_state.blame.rev(), 0));
    opened.draw();
    drain_store_worker(&opened.view, opened.cx);
    let blame = &opened.store.snapshot().repos[0].conflict_state.blame;
    for side in [ConflictSide::Ours, ConflictSide::Theirs] {
        assert!(blame.lines(side).is_loading());
    }
}

/// Nobody waits for something that does not come.
#[gpui::test]
fn sides_that_cannot_be_read_are_not_on_their_way(cx: &mut TestAppContext) {
    let file = long("long.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    opened.resize(2000.0);
    opened.push(|repo| assert!(repo.conflict_state.conflict_file.is_loading()));
    opened.draw();
    assert!(opened.is_shown(COMPARING));
    opened.load(|repo| repo.conflict_state.conflict_file = Loadable::Error("gone".into()));
    assert!(!opened.is_shown(COMPARING));
    assert_eq!(opened.told(), lines(["local alone"]));
}

#[gpui::test]
fn a_file_that_is_too_long_to_compare_says_so(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| {
        file.load_into(repo);
        let session = repo.conflict_state.conflict_session.as_mut().unwrap();
        Arc::make_mut(session).merge_plan = None;
    });
    opened.resize(2000.0);
    assert!(opened.is_shown(CONFLICTS_ONLY));
    assert_eq!(opened.told(), lines(["middle"]));
    // Also while it is read again.
    opened.load(|repo| repo.conflict_state.conflict_file = Loadable::Loading);
    assert!(opened.is_shown(CONFLICTS_ONLY));
}
