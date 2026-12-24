use super::*;

fn opened(id: u64, workdir: &str) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(id),
        RepoSpec {
            workdir: PathBuf::from(workdir),
        },
    );
    repo.set_open(Loadable::Ready(()));
    repo
}

fn found(mut repo: RepoState, nested: &[&str]) -> RepoState {
    use gitcomet_core::nested_repos::{NestedRepo, NestedScan};
    let repos = nested
        .iter()
        .map(|relative| NestedRepo {
            root: repo.spec.workdir.join(relative),
            relative_path: (*relative).to_owned(),
        })
        .collect();
    repo.nested_repos = Loadable::Ready(Arc::new(NestedScan {
        repos,
        truncated: false,
    }));
    repo
}

#[test]
fn tabs_inside_another_tabs_folder_group_under_it() {
    let mut state = AppState::test_default();
    state.repos = vec![
        found(opened(1, "/work/suite"), &["services/api", "web"]),
        opened(2, "/work/other"),
        found(opened(3, "/work/suite/services/api"), &["plugin"]),
        opened(4, "/work/suite/web"),
        opened(5, "/work/suite/services/api/plugin"),
    ];
    assert_eq!(state.repo_tab_order(), [1, 3, 5, 4, 2].map(RepoId));
    assert_eq!(state.nested_tab_count(RepoId(1)), 2);
    assert_eq!(state.nested_tab_count(RepoId(3)), 1);
    assert_eq!(state.nested_tab_count(RepoId(2)), 0);

    state.repo_tab_mode = crate::model::RepoTabMode::Flat;
    assert_eq!(state.repo_tab_order(), [1, 2, 3, 4, 5].map(RepoId));
    assert_eq!(state.nested_tab_count(RepoId(1)), 0);
}

#[test]
fn opening_and_linked_worktree_tabs_do_not_group_by_path() {
    let mut state = AppState::test_default();
    let mut loading = opened(3, "/work/suite/loading");
    loading.open = Loadable::Loading;
    let mut linked = opened(4, "/work/suite/.worktrees/feature");
    linked.common_dir = Some(Arc::from(std::path::Path::new("/work/suite/.git")));
    let mut main = found(opened(1, "/work/suite"), &["loading", ".worktrees/feature"]);
    main.common_dir = Some(Arc::from(std::path::Path::new("/work/suite/.git")));
    state.repos = vec![main, opened(2, "/work/other"), loading, linked];
    assert_eq!(state.nested_tab_count(RepoId(1)), 0);
    assert_eq!(state.repo_tab_order(), [1, 4, 2, 3].map(RepoId));
}

#[test]
fn tabs_the_scan_did_not_find_stay_apart() {
    let mut state = AppState::test_default();
    state.repos = vec![
        opened(1, "/work/suite"),
        opened(2, "/work/suite/web"),
        found(opened(3, "/work/tools"), &["lint"]),
        opened(4, "/work/tools/other"),
    ];
    assert_eq!(state.nested_tab_count(RepoId(1)), 0);
    assert_eq!(state.nested_tab_count(RepoId(3)), 0);
    assert_eq!(state.repo_tab_order(), [1, 2, 3, 4].map(RepoId));
}
