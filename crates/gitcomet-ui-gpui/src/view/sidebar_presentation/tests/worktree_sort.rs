use super::{
    AppState, Arc, BTreeMap, BranchSidebarRow, Loadable, Rc, RepoId, SidebarPreferences,
    SidebarPresentation, SidebarPresentationCache, build_sidebar_presentation_scoped, repo_state,
};
use crate::view::branch_sidebar::SidebarSection;
use crate::view::branch_sidebar::worktree_sort::WorktreeSort;
use gitcomet_core::domain::Worktree;
use std::time::{Duration, UNIX_EPOCH};

const MAIN: &str = "/main/zeta";
const LINKED: &str = "/b/Beta";
const DETACHED: &str = "/a/Beta";
const MISSING: &str = "/z/apple";

fn fixture() -> AppState {
    let mut repo = repo_state(RepoId(1), MAIN);
    let tree = |path: &str, branch: Option<&str>, seconds: Option<u64>| Worktree {
        bare: false,
        path: path.into(),
        head: None,
        branch: branch.map(str::to_owned),
        detached: branch.is_none(),
        last_activity: seconds.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
        missing: path == MISSING,
        locked: None,
    };
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        tree(MAIN, Some("topic/alpha"), Some(10)),
        tree(LINKED, Some("topic/Z"), None),
        tree(DETACHED, None, Some(20)),
        tree(MISSING, Some("Zoo"), Some(20)),
    ]));
    AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    }
}

fn present(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    worktree_sort: WorktreeSort,
    query: &str,
    scope: Option<&str>,
) -> SidebarPresentation {
    build_sidebar_presentation_scoped(
        cache,
        state,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &SidebarPreferences {
            worktree_sort,
            ..Default::default()
        },
        query,
        Default::default(),
        scope,
        None,
    )
    .unwrap()
}

fn paths(list: &SidebarPresentation) -> Vec<&str> {
    list.rows
        .iter()
        .filter_map(|row| match row {
            BranchSidebarRow::WorktreeItem {
                path, is_active, ..
            } => {
                let path = path.to_str().unwrap();
                assert_eq!(*is_active, path == MAIN);
                Some(path)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn all_orders_include_the_current_checkout_and_break_ties_by_full_path() {
    let state = fixture();
    let mut cache = SidebarPresentationCache::default();
    for (sort, expected) in [
        (
            WorktreeSort::ActivityNewest,
            [DETACHED, MISSING, MAIN, LINKED],
        ),
        (
            WorktreeSort::ActivityOldest,
            [MAIN, DETACHED, MISSING, LINKED],
        ),
        (
            WorktreeSort::BranchAscending,
            [DETACHED, MAIN, LINKED, MISSING],
        ),
        (
            WorktreeSort::BranchDescending,
            [MISSING, LINKED, MAIN, DETACHED],
        ),
        (
            WorktreeSort::FolderAscending,
            [MISSING, DETACHED, LINKED, MAIN],
        ),
        (
            WorktreeSort::FolderDescending,
            [MAIN, DETACHED, LINKED, MISSING],
        ),
        (WorktreeSort::GitOrder, [MAIN, LINKED, DETACHED, MISSING]),
    ] {
        let list = present(&mut cache, &state, sort, "", None);
        assert_eq!(paths(&list), expected, "{sort:?}");
        let again = present(&mut cache, &state, sort, "", None);
        assert!(Rc::ptr_eq(&again.rows, &list.rows));
    }
}

#[test]
fn a_new_activity_time_alone_reorders_worktrees() {
    let mut state = fixture();
    let mut cache = SidebarPresentationCache::default();
    let newest = WorktreeSort::ActivityNewest;
    let first = present(&mut cache, &state, newest, "", None);
    assert_eq!(paths(&first), [DETACHED, MISSING, MAIN, LINKED]);
    let repo = &mut state.repos[0];
    let Loadable::Ready(trees) = &mut repo.worktrees else {
        unreachable!()
    };
    Arc::make_mut(trees)[1].last_activity = Some(UNIX_EPOCH + Duration::from_secs(30));
    repo.worktrees_rev += 1;
    repo.branch_sidebar_rev += 1;
    let next = present(&mut cache, &state, newest, "", None);
    assert_eq!(paths(&next), [LINKED, DETACHED, MISSING, MAIN]);
}

#[test]
fn activity_refresh_keeps_the_rows_when_there_is_nothing_to_reorder() {
    let mut state = fixture();
    let mut cache = SidebarPresentationCache::default();
    let newest = WorktreeSort::ActivityNewest;
    for (query, scope) in [
        ("topic/alpha", None),
        ("", Some(SidebarSection::Local.storage_key())),
    ] {
        let first = present(&mut cache, &state, newest, query, scope);
        assert!(paths(&first).len() < 2);
        let repo = &mut state.repos[0];
        let Loadable::Ready(trees) = &mut repo.worktrees else {
            unreachable!()
        };
        repo.worktrees_rev += 1;
        repo.branch_sidebar_rev += 1;
        Arc::make_mut(trees)[0].last_activity =
            Some(UNIX_EPOCH + Duration::from_secs(repo.worktrees_rev));
        let next = present(&mut cache, &state, newest, query, scope);
        assert!(Rc::ptr_eq(&first.rows, &next.rows));
    }
}

#[test]
fn a_live_branch_switch_reorders_the_same_search_matches_in_the_flyout() {
    let mut state = fixture();
    let mut cache = SidebarPresentationCache::default();
    let scope = Some(SidebarSection::Worktrees.storage_key());
    let mut linked = repo_state(RepoId(2), LINKED);
    linked.head_branch = Loadable::Ready("topic/Z".into());
    state.repos.push(linked);
    let by_branch = WorktreeSort::BranchAscending;
    let first = present(&mut cache, &state, by_branch, "topic/", scope);
    assert_eq!(paths(&first), [MAIN, LINKED]);
    state.repos[1].head_branch = Loadable::Ready("topic/001".into());
    let next = present(&mut cache, &state, by_branch, "topic/", scope);
    assert_eq!(paths(&next), [LINKED, MAIN]);
    assert_eq!(next.match_count, 2);
}
