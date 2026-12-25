use super::find::{find_fixture_repo, mount_find_fixture};
use super::*;
use crate::view::test_support::{click_with, ctrl, shift};
use gitcomet_core::domain::{FileStatus, FileStatusKind};
use gitcomet_state::model::{ComparisonSource, SelectedWorkingTree};
use gitcomet_ui_kit::test_support::VisualTestContext;

const WORKING_TREE_ROW: &str = "history_working_tree_summary_row";
const HEAD_ROW: &str = "history_row_1";
const PARENT_ROW: &str = "history_row_2";
const OLDEST_ROW: &str = "history_row_3";

fn dirty_repo() -> RepoState {
    let mut repo = find_fixture_repo(vec![
        commit("aaaa0000", &["bbbb1111"], "Head"),
        commit("bbbb1111", &["cccc2222"], "Parent"),
        commit("cccc2222", &["dddd3333"], "Oldest loaded"),
    ]);
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "a.txt".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]));
    repo.worktree_status_rev += 1;
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo
}

fn repo(store: &AppStore) -> RepoState {
    store.snapshot().repos[0].clone()
}

fn wait_for_selection(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    store: &AppStore,
    description: &str,
    ready: impl Fn(&RepoState) -> bool,
) {
    wait_for_store(cx, view, description, || ready(&repo(store)));
}

fn compares_with_working_tree(repo: &RepoState, from: &str) -> bool {
    repo.history_state
        .range_selection
        .as_ref()
        .is_some_and(|range| range.from.as_ref() == from && range.to.is_none())
}

#[gpui::test]
fn ctrl_clicking_a_commit_pairs_it_with_the_uncommitted_changes(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = mount_find_fixture(cx, dirty_repo());
    assert!(cx.debug_bounds(WORKING_TREE_ROW).is_some());

    click_with(cx, PARENT_ROW, ctrl());

    wait_for_selection(cx, &view, &store, "the pair", |repo| {
        compares_with_working_tree(repo, "bbbb1111")
    });
    let repo = repo(&store);
    assert_eq!(
        repo.history_state.multi_selection.working_tree,
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(
        repo.history_state.range_selection.map(|range| range.source),
        Some(ComparisonSource::SelectedPair)
    );
    assert!(
        cx.debug_bounds("comparison_working_tree_card").is_some(),
        "the details pane lists the working tree beside the commit"
    );
}

#[gpui::test]
fn ctrl_clicking_the_uncommitted_changes_row_toggles_it_beside_a_commit(
    cx: &mut gpui::TestAppContext,
) {
    let (view, store, cx) = mount_find_fixture(cx, dirty_repo());
    click_with(cx, HEAD_ROW, gpui::Modifiers::default());
    wait_for_selection(cx, &view, &store, "the head commit", |repo| {
        repo.history_state.selected_commit == Some(CommitId("aaaa0000".into()))
    });

    click_with(cx, WORKING_TREE_ROW, ctrl());
    wait_for_selection(cx, &view, &store, "the merged diff to HEAD", |repo| {
        compares_with_working_tree(repo, "bbbb1111")
    });
    assert_eq!(
        repo(&store)
            .history_state
            .range_selection
            .map(|range| range.source),
        Some(ComparisonSource::MergedSelection)
    );

    click_with(cx, WORKING_TREE_ROW, ctrl());
    wait_for_selection(cx, &view, &store, "the commit alone", |repo| {
        repo.history_state.range_selection.is_none()
    });
    let repo = repo(&store);
    assert_eq!(repo.history_state.multi_selection.working_tree, None);
    assert_eq!(
        repo.history_state.selected_commit,
        Some(CommitId("aaaa0000".into()))
    );
    assert!(cx.debug_bounds("comparison_working_tree_card").is_none());
}

#[gpui::test]
fn a_shift_click_keeps_its_commit_range_and_drops_the_uncommitted_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (view, store, cx) = mount_find_fixture(cx, dirty_repo());
    click_with(cx, HEAD_ROW, ctrl());
    wait_for_selection(cx, &view, &store, "the pair", |repo| {
        compares_with_working_tree(repo, "bbbb1111")
    });

    click_with(cx, OLDEST_ROW, shift());

    wait_for_selection(cx, &view, &store, "the commit range", |repo| {
        repo.history_state.multi_selection.commits.len() == 3
    });
    let repo = repo(&store);
    assert_eq!(repo.history_state.multi_selection.working_tree, None);
    assert!(
        repo.history_state
            .range_selection
            .is_some_and(|range| range.to == Some(CommitId("aaaa0000".into())))
    );
}

#[gpui::test]
fn two_ctrl_clicks_from_the_default_view_keep_the_working_tree(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = mount_find_fixture(cx, dirty_repo());

    click_with(cx, PARENT_ROW, ctrl());
    click_with(cx, OLDEST_ROW, ctrl());

    wait_for_selection(cx, &view, &store, "three rows", |repo| {
        repo.history_state.multi_selection.row_count() == 3
    });
    let repo = repo(&store);
    assert_eq!(
        repo.history_state.multi_selection.working_tree,
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(
        repo.history_state.range_selection, None,
        "a chain that stops short of HEAD has a gap before the working tree"
    );
}
