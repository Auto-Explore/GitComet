use super::export::{Fixture, REPO};
use super::file_actions::context_menu_action_for;
use super::*;
use crate::test_support::git;
use gitcomet_core::domain::HistoryMode;
use gitcomet_core::history_index::HistoryIndex;
use gitcomet_core::services::{CancellationToken, HistorySnapshot};
use gitcomet_git_gix::GixBackend;

fn commit(fixture: &Fixture, message: &str) -> CommitId {
    let root = fixture.dir.path();
    git(root, &["commit", "-q", "--allow-empty", "-m", message]);
    head(fixture)
}

fn head(fixture: &Fixture) -> CommitId {
    let id = git(fixture.dir.path(), &["rev-parse", "HEAD"]);
    CommitId(String::from_utf8(id).unwrap().trim().into())
}

/// Lists the repository's newest `rows` commits as history and selects `selected`.
fn select(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    rows: usize,
    selected: &[&CommitId],
) {
    let page = GixBackend
        .open(fixture.dir.path())
        .unwrap()
        .log_head_page(rows, None, &CancellationToken::new())
        .unwrap();
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            let mut state = (*view.state).clone();
            let history = &mut state.repos[0].history_state;
            history.log = Loadable::Ready(page);
            history.multi_selection.commits =
                Arc::new(selected.iter().map(|id| (*id).clone()).collect());
            crate::view::panels::tests::push_test_state(view, Arc::new(state), cx);
        });
    });
    cx.run_until_parked();
}

/// Replaces the listed history with an index of the whole, linear history.
fn index_history(fixture: &Fixture, cx: &mut gpui::VisualTestContext) {
    let ids = String::from_utf8(git(fixture.dir.path(), &["rev-list", "HEAD"])).unwrap();
    let ids: Vec<&str> = ids.lines().collect();
    let last = ids.len() as u32 - 1;
    let index = HistoryIndex::from_rows(
        HistorySnapshot("indexed".into()),
        HistoryMode::FullReachable,
        20,
        gitcomet_core::hex::decode(&ids.concat()).unwrap(),
        (0..=last).chain([last]).collect(),
        (1..=last).collect(),
        Vec::new(),
        &CancellationToken::default(),
    )
    .unwrap();
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            let mut state = (*view.state).clone();
            let history = &mut state.repos[0].history_state;
            history.log = Loadable::NotLoaded;
            history.indexed.range_index = Some(index);
            crate::view::panels::tests::push_test_state(view, Arc::new(state), cx);
        });
    });
    cx.run_until_parked();
}

fn menu(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    clicked: &CommitId,
) -> ContextMenuModel {
    let kind = PopoverKind::CommitMenu {
        repo_id: REPO,
        commit_id: clicked.clone(),
        refs: CommitMenuRefs::All,
    };
    cx.update(|_, app| {
        let host = fixture.view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.context_menu_model(&kind, cx).unwrap())
    })
}

fn copy(fixture: &Fixture, cx: &mut gpui::VisualTestContext, clicked: &CommitId, label: &str) {
    start_copy(fixture, cx, clicked, label);
    cx.run_until_parked();
}

fn start_copy(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    clicked: &CommitId,
    label: &str,
) {
    let model = menu(fixture, cx, clicked);
    let labels = model.entry_labels();
    let entries: Vec<_> = labels
        .iter()
        .filter(|entry| entry.contains("commit message"))
        .collect();
    assert_eq!(entries, [&label]);
    let action = context_menu_action_for(&model, label);
    cx.update(|window, app| {
        let host = fixture.view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.context_menu_activate_action(action, window, cx);
        });
    });
}

fn clipboard(cx: &mut gpui::VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn selected_commit_messages_copy_whole_and_oldest_first(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let oldest = commit(&fixture, "Oldest\n\nWhy it changed.\n\n- a point\n");
    commit(&fixture, "Not selected");
    let middle = commit(&fixture, "Middle");
    let newest = commit(&fixture, "Newest\n\nIts body.");
    // Neither oldest first nor newest first, as Ctrl-clicks can leave it.
    select(&fixture, cx, 10, &[&middle, &oldest, &newest]);

    copy(&fixture, cx, &newest, "Copy 3 commit messages");

    assert_eq!(
        clipboard(cx).as_deref(),
        Some("Oldest\n\nWhy it changed.\n\n- a point\n\nMiddle\n\nNewest\n\nIts body.")
    );
    assert_eq!(
        fixture.toasts(cx),
        [(
            components::ToastKind::Success,
            "Commit messages copied to clipboard".to_owned()
        )]
    );

    let copied = clipboard(cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("other".to_owned()));
    index_history(&fixture, cx);
    copy(&fixture, cx, &oldest, "Copy 3 commit messages");
    assert_eq!(clipboard(cx), copied);
}

/// A changed filter reloads history while the pane keeps its earlier rows.
#[gpui::test]
fn selected_commit_messages_copy_while_history_reloads(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let older = commit(&fixture, "Older");
    let newer = commit(&fixture, "Newer");
    select(&fixture, cx, 10, &[&newer, &older]);
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            let mut state = (*view.state).clone();
            let history = &mut state.repos[0].history_state;
            let shown = std::mem::replace(&mut history.log, Loadable::Loading);
            history.retained_log_while_loading = shown.ready().cloned();
            crate::view::panels::tests::push_test_state(view, Arc::new(state), cx);
        });
    });
    cx.run_until_parked();

    copy(&fixture, cx, &newer, "Copy 2 commit messages");

    assert_eq!(clipboard(cx).as_deref(), Some("Older\n\nNewer"));
}

#[gpui::test]
fn changes_copied_in_another_window_win_over_an_unfinished_message_copy(
    cx: &mut gpui::TestAppContext,
) {
    let mut other = cx.clone();
    let (first, left) = Fixture::new(cx);
    let (second, right) = Fixture::new(&mut other);
    let [oldest, middle, newest] = &first.ids;
    select(&first, left, 3, &[oldest, middle, newest]);

    start_copy(&first, left, newest, "Copy 3 commit messages");
    second.queue(right, 2, "Copy changes to clipboard");
    right.run_until_parked();

    assert_eq!(
        clipboard(right).as_deref(),
        Some("readme.txt\n@@ -2 +2 @@\n-old\n+new\n")
    );
    assert!(first.toasts(left).is_empty());
    assert_eq!(second.toasts(right).len(), 1);
}

#[gpui::test]
fn a_commit_outside_the_selection_copies_only_its_own_message(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let clicked = commit(&fixture, "Clicked\n\nWith a body.");
    let other = commit(&fixture, "Other");
    // History lists only the newest commit, so `clicked` has no row.
    select(&fixture, cx, 1, &[&fixture.ids[0], &other]);

    copy(&fixture, cx, &clicked, "Copy commit message");

    assert_eq!(clipboard(cx).as_deref(), Some("Clicked\n\nWith a body."));
    assert_eq!(
        fixture.toasts(cx),
        [(
            components::ToastKind::Success,
            "Commit message copied to clipboard".to_owned()
        )]
    );
}

#[gpui::test]
fn a_message_that_cannot_be_copied_leaves_the_clipboard_alone(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let newest = commit(&fixture, "Newest");
    let before = "kept".to_owned();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(before.clone()));

    select(&fixture, cx, 1, &[&newest, &fixture.ids[0]]);
    copy(&fixture, cx, &newest, "Copy 2 commit messages");
    assert_eq!(clipboard(cx), Some(before.clone()));
    let (kind, text) = fixture.toasts(cx).pop().unwrap();
    assert_eq!(kind, components::ToastKind::Error);
    assert!(
        text.contains("Could not copy the commit messages."),
        "{text}"
    );
    assert!(text.contains("no longer in history"), "{text}");

    git(
        fixture.dir.path(),
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--allow-empty-message",
            "-m",
            "",
        ],
    );
    let unnamed = head(&fixture);
    select(&fixture, cx, 1, &[&unnamed]);
    copy(&fixture, cx, &unnamed, "Copy commit message");
    assert_eq!(clipboard(cx), Some(before));
    assert!(
        fixture
            .toasts(cx)
            .iter()
            .any(|(_, text)| text.contains("There is no message to copy."))
    );
}

#[gpui::test]
fn several_commits_are_cherry_picked_only_when_history_lists_them_all(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    let [oldest, middle, newest] = fixture.ids.clone();
    let offered = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        menu(&fixture, cx, &middle)
            .entry_labels()
            .into_iter()
            .filter(|label| label.starts_with("Cherry-pick") && label.ends_with("commits"))
            .map(|label| label.to_string())
            .collect()
    };
    select(&fixture, cx, 3, &[&middle, &oldest, &newest]);
    assert_eq!(offered(cx), ["Cherry-pick 3 commits"]);
    select(&fixture, cx, 2, &[&middle, &oldest, &newest]);
    assert!(offered(cx).is_empty());
}
