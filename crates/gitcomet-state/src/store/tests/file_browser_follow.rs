//! The Files tab following the history selection, end to end through `reduce`.

use super::*;
use crate::model::{FileBrowserSettings, SidebarMode};
use crate::msg::ControlEffect;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{FileEntry, FileEntryKind, FileSource};
use rustc_hash::FxHashSet;
use std::sync::atomic::AtomicU64;

type Repos = RepositoryRuntimes;

#[test]
fn explorer_reveal_snapshots_share_until_paths_change() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    state.repos[0].file_browser.revealed_paths = [PathBuf::from("src/file")]
        .into_iter()
        .collect::<FxHashSet<_>>()
        .into();
    let saved = state.clone();
    assert!(std::ptr::eq(
        state.repos[0]
            .file_browser
            .revealed_paths
            .iter()
            .next()
            .unwrap(),
        saved.repos[0]
            .file_browser
            .revealed_paths
            .iter()
            .next()
            .unwrap(),
    ));
    let mut repeated = saved.clone();
    reduce(
        &mut repos,
        &ids,
        &mut repeated,
        Msg::RevealFileBrowserPath {
            repo_id,
            path: "src/file".into(),
        },
    );
    assert!(std::ptr::eq(
        repeated.repos[0]
            .file_browser
            .revealed_paths
            .iter()
            .next()
            .unwrap(),
        saved.repos[0]
            .file_browser
            .revealed_paths
            .iter()
            .next()
            .unwrap(),
    ));
    let root = &saved.repos[0].spec.workdir;
    for (message, expected) in [
        (
            Msg::RevealFileBrowserPath {
                repo_id,
                path: "other/file".into(),
            },
            vec!["src/file", "other/file"],
        ),
        (
            Msg::FilesystemPathsChanged(vec![gitcomet_core::filesystem::PathChange {
                old: Some(root.join("src")),
                new: Some(root.join("renamed")),
            }]),
            vec!["renamed/file"],
        ),
        (
            Msg::FilesystemPathsChanged(vec![gitcomet_core::filesystem::PathChange {
                old: Some(root.join("src")),
                new: None,
            }]),
            vec![],
        ),
    ] {
        let mut next = saved.clone();
        reduce(&mut repos, &ids, &mut next, message);
        assert_eq!(
            next.repos[0]
                .file_browser
                .revealed_paths
                .iter()
                .map(|path| path.as_path())
                .collect::<FxHashSet<_>>(),
            expected.into_iter().map(Path::new).collect(),
        );
        assert_eq!(saved.repos[0].file_browser.revealed_paths.len(), 1);
        assert!(
            saved.repos[0]
                .file_browser
                .revealed_paths
                .contains(Path::new("src/file"))
        );
    }
}

#[test]
fn explorer_expansion_snapshots_share_until_mutated() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    state.repos[0].file_browser.entries =
        Loadable::Ready(Arc::new(vec![dir_entry("src"), dir_entry("src/nested")]));
    let saved = state.clone();
    assert!(std::ptr::eq(
        state.repos[0]
            .file_browser
            .expanded_dirs
            .iter()
            .next()
            .unwrap(),
        saved.repos[0]
            .file_browser
            .expanded_dirs
            .iter()
            .next()
            .unwrap(),
    ));
    let mut refreshed = saved.clone();
    reduce(
        &mut repos,
        &ids,
        &mut refreshed,
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: None,
            repo_id,
            source: FileSource::WorkingDirectory,
            result: Ok(vec![dir_entry("src"), dir_entry("src/nested")]),
        }),
    );
    assert!(Arc::ptr_eq(
        &refreshed.repos[0].file_browser.expanded_dirs,
        &saved.repos[0].file_browser.expanded_dirs,
    ));
    let root = &saved.repos[0].spec.workdir;
    for (message, expected) in [
        (
            Msg::ToggleFileBrowserDir {
                repo_id,
                path: "src".into(),
            },
            vec![],
        ),
        (
            Msg::ToggleFileBrowserDir {
                repo_id,
                path: "other".into(),
            },
            vec!["src", "other"],
        ),
        (
            Msg::RevealFileBrowserPath {
                repo_id,
                path: "other/file".into(),
            },
            vec!["src", "other"],
        ),
        (
            Msg::SetFileBrowserDirExpandedRecursive {
                repo_id,
                path: "src".into(),
                expanded: true,
            },
            vec!["src", "src/nested"],
        ),
        (
            Msg::SetFileBrowserDirExpandedRecursive {
                repo_id,
                path: "src".into(),
                expanded: false,
            },
            vec![],
        ),
        (
            Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
                cancellation: None,
                repo_id,
                source: FileSource::WorkingDirectory,
                result: Ok(vec![dir_entry("src"), dir_entry("src/nested")]),
            }),
            vec!["src", "src/nested"],
        ),
        (
            Msg::FilesystemPathsChanged(vec![gitcomet_core::filesystem::PathChange {
                old: Some(root.join("src")),
                new: Some(root.join("renamed")),
            }]),
            vec!["renamed"],
        ),
    ] {
        let mut next = saved.clone();
        next.repos[0]
            .file_browser
            .pending_recursive_expansions
            .insert("src".into());
        reduce(&mut repos, &ids, &mut next, message);
        assert_eq!(
            next.repos[0]
                .file_browser
                .expanded_dirs
                .iter()
                .map(|path| path.as_path())
                .collect::<FxHashSet<_>>(),
            expected.into_iter().map(Path::new).collect(),
        );
        assert_eq!(saved.repos[0].file_browser.expanded_dirs.len(), 1);
        assert!(
            saved.repos[0]
                .file_browser
                .expanded_dirs
                .contains(&Arc::new(PathBuf::from("src"))),
        );
    }
}

#[test]
fn explorer_selection_snapshots_share_until_mutated() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    let visible: Vec<_> = [".hidden", "src", "other"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::SelectAllExplorerPaths {
            repo_id,
            visible: visible.clone(),
        },
    );
    let saved = state.clone();
    assert!(std::ptr::eq(
        &state.repos[0].file_browser.selection.paths,
        &saved.repos[0].file_browser.selection.paths,
    ));
    let root = &state.repos[0].spec.workdir;
    for message in [
        Msg::SelectExplorerPath {
            repo_id,
            path: "next".into(),
            visible: Vec::new(),
            toggle: false,
            range: false,
            context_menu: false,
        },
        Msg::FocusExplorerPath {
            repo_id,
            path: "next".into(),
        },
        Msg::SelectAllExplorerPaths {
            repo_id,
            visible: vec!["next".into()],
        },
        Msg::RevealFileBrowserPath {
            repo_id,
            path: "next".into(),
        },
        Msg::SetExplorerVisibility {
            repo_id,
            hidden: Some(false),
            ignored: None,
        },
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: None,
            repo_id,
            source: FileSource::WorkingDirectory,
            result: Ok(vec![dir_entry("src")]),
        }),
        Msg::FilesystemPathsChanged(vec![gitcomet_core::filesystem::PathChange {
            old: Some(root.join("src")),
            new: Some(root.join("renamed")),
        }]),
    ] {
        let mut next = saved.clone();
        reduce(&mut repos, &ids, &mut next, message);
        assert_ne!(
            next.repos[0].file_browser.selection,
            saved.repos[0].file_browser.selection,
        );
        assert_eq!(
            saved.repos[0].file_browser.selection.paths,
            visible.iter().cloned().collect(),
        );
        assert_eq!(
            saved.repos[0].file_browser.selection.focused.as_deref(),
            Some(Path::new(".hidden")),
        );
        assert!(saved.repos[0].file_browser.selection.anchor.is_none());
    }
}

#[test]
fn opening_a_background_document_preserves_the_active_repository_and_its_loads() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::OpenDocumentRepository {
            path: PathBuf::from("/tmp/gitcomet-another-document-repo"),
            activate: false,
        },
    );
    assert_eq!(state.active_repo, Some(repo_id));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Control(ControlEffect::CancelRepoLoads { .. })
    )));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
    // Opened workdirs are stored normalized; `/tmp/repo` has no drive on Windows.
    let same = crate::store::reducer::normalize_repo_path(state.repos[0].spec.workdir.clone());
    state.repos[0].spec.workdir = same.clone();
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::OpenDocumentRepository {
            path: same,
            activate: false,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.active_repo, Some(repo_id));
}

#[test]
fn a_superseded_explorer_reply_cannot_replace_current_rows() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    let cancellation = gitcomet_core::services::CancellationToken::new();
    cancellation.cancel();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: Some(cancellation),
            repo_id,
            source: FileSource::WorkingDirectory,
            result: Ok(vec![dir_entry("stale-ignored-subtree")]),
        }),
    );
    let Loadable::Ready(entries) = &state.repos[0].file_browser.entries else {
        panic!("listing changed");
    };
    assert_eq!(entries[0].path.as_path(), Path::new("src"));
}

#[test]
fn focusing_an_explorer_row_preserves_selection_and_range_anchor() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    let paths: Vec<_> = ["a", "b", "c"].into_iter().map(PathBuf::from).collect();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::SelectExplorerPath {
            repo_id,
            path: paths[0].clone(),
            visible: paths.clone(),
            toggle: false,
            range: false,
            context_menu: false,
        },
    );
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::FocusExplorerPath {
            repo_id,
            path: paths[2].clone(),
        },
    );
    let selection = &state.repos[0].file_browser.selection;
    assert_eq!(selection.focused.as_ref(), Some(&paths[2]));
    assert_eq!(selection.anchor.as_ref(), Some(&paths[0]));
    assert_eq!(
        selection.paths.iter().cloned().collect::<Vec<_>>(),
        vec![paths[0].clone()]
    );
}

#[test]
fn hiding_dot_files_drops_them_from_the_selection_unless_revealed() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    let paths: Vec<_> = [".env", ".github/ci.yml", "src"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let file_browser = &mut state.repos[0].file_browser;
    file_browser.show_ignored = true;
    let selection = Arc::make_mut(&mut file_browser.selection);
    selection.paths = paths.iter().cloned().collect();
    selection.focused = Some(paths[0].clone());
    Arc::make_mut(&mut file_browser.revealed_paths).insert(PathBuf::from(".github/ci.yml"));
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::SetExplorerVisibility {
            repo_id,
            hidden: Some(false),
            ignored: None,
        },
    );
    assert!(state.repos[0].file_browser.show_ignored);
    let selection = &state.repos[0].file_browser.selection;
    assert_eq!(
        selection.paths,
        [PathBuf::from(".github/ci.yml"), PathBuf::from("src")]
            .into_iter()
            .collect()
    );
    assert_eq!(selection.focused, None, "focus on a hidden row goes too");
}

#[test]
fn complete_listings_prune_focus_and_anchor_without_selected_paths() {
    for (path, focused, anchored) in [
        ("src", true, false),
        ("gone", true, false),
        ("", true, false),
        ("src", false, true),
        ("gone", false, true),
        ("", false, true),
    ] {
        let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
        let selection = Arc::make_mut(&mut state.repos[0].file_browser.selection);
        selection.focused = focused.then(|| path.into());
        selection.anchor = anchored.then(|| path.into());
        reduce(
            &mut repos,
            &ids,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
                cancellation: None,
                repo_id,
                source: FileSource::WorkingDirectory,
                result: Ok(vec![dir_entry("src")]),
            }),
        );
        let selection = &state.repos[0].file_browser.selection;
        assert!(selection.paths.is_empty());
        assert_eq!(
            selection.focused,
            (focused && path != "gone").then(|| PathBuf::from(path)),
        );
        assert_eq!(
            selection.anchor,
            (anchored && path != "gone").then(|| PathBuf::from(path)),
        );
    }
}

#[test]
fn a_complete_listing_drops_selected_paths_that_are_gone() {
    let (mut repos, ids, mut state, repo_id) = ready_state(SidebarMode::Files);
    Arc::make_mut(&mut state.repos[0].file_browser.selection).paths = ["src", "ignored.log"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: None,
            repo_id,
            source: FileSource::WorkingDirectory,
            result: Ok(vec![dir_entry("src")]),
        }),
    );
    assert_eq!(
        state.repos[0].file_browser.selection.paths,
        [PathBuf::from("src")].into_iter().collect()
    );
}

#[test]
fn file_repository_discovery_retains_path_resolution_error_details() {
    use std::error::Error as _;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct DiscoveryBackend {
        opened: AtomicBool,
    }

    impl GitBackend for DiscoveryBackend {
        fn open(&self, _path: &Path) -> Result<Arc<dyn GitRepository>> {
            self.opened.store(true, Ordering::Relaxed);
            Err(Error::new(ErrorKind::NotARepository))
        }
    }

    let directory = tempfile::tempdir().unwrap();
    fs::create_dir(directory.path().join(".git")).unwrap();
    let missing_parent = directory.path().join("missing-parent");
    #[cfg(unix)]
    let name = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"document-\xff.txt".to_vec())
    };
    #[cfg(not(unix))]
    let name = std::ffi::OsString::from("document.txt");
    let file = missing_parent.join(name);
    let expected = fs::canonicalize(&missing_parent).unwrap_err();
    assert_eq!(expected.kind(), std::io::ErrorKind::NotFound);
    assert!(expected.raw_os_error().is_some());
    let backend = Arc::new(DiscoveryBackend {
        opened: AtomicBool::new(false),
    });
    let (store, _) = AppStore::new_test(backend.clone());

    let error = store.discover_file_repository(&file).unwrap_err();
    store.shutdown_for_test().recv().unwrap();

    assert!(!backend.opened.load(Ordering::Relaxed));
    assert!(matches!(
        error.kind(),
        ErrorKind::Io(std::io::ErrorKind::NotFound)
    ));
    let source = error
        .source()
        .expect("path resolution keeps its original I/O error")
        .downcast_ref::<std::io::Error>()
        .unwrap();
    assert_eq!(source.kind(), expected.kind());
    assert_eq!(source.raw_os_error(), expected.raw_os_error());
    assert_eq!(source.to_string(), expected.to_string());
    let context = error.context().unwrap();
    assert_eq!(
        context.operation(),
        "resolve file path for repository discovery"
    );
    assert_eq!(context.path(), Some(file.as_path()));
    assert!(error.to_string().contains(&expected.to_string()));
}

#[test]
fn file_repository_discovery_honors_nested_repositories_and_linked_worktrees() {
    let directory = tempfile::tempdir().unwrap();
    let outer = directory.path().join("outer");
    let nested = outer.join("nested");
    let linked = directory.path().join("linked");
    fn git(directory: &Path, arguments: &[&std::ffi::OsStr]) {
        let result = gitcomet_core::test_support::git_fixture::git_command()
            .arg("-C")
            .arg(directory)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    std::fs::create_dir_all(&nested).unwrap();
    git(&outer, &["init".as_ref()]);
    git(&nested, &["init".as_ref()]);
    git(
        &outer,
        &[
            "commit".as_ref(),
            "--allow-empty".as_ref(),
            "-m".as_ref(),
            "initial".as_ref(),
        ],
    );
    git(
        &outer,
        &[
            "worktree".as_ref(),
            "add".as_ref(),
            "-b".as_ref(),
            "linked-test".as_ref(),
            linked.as_os_str(),
        ],
    );
    let (store, _) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    for root in [&outer, &nested, &linked] {
        let file = root.join("document.txt");
        std::fs::write(&file, "contents").unwrap();
        assert_eq!(
            store
                .discover_file_repository(&file)
                .unwrap_or_else(|error| panic!("discover {}: {error:?}", file.display())),
            Some(gitcomet_core::path_utils::canonicalize_or_original(
                root.to_path_buf()
            ))
        );
    }
    let standalone = directory.path().join("outside.txt");
    std::fs::write(&standalone, "contents").unwrap();
    assert_eq!(store.discover_file_repository(&standalone).unwrap(), None);
}

fn commit(n: u8) -> CommitId {
    CommitId(format!("{n:0>40}").into())
}

fn dir_entry(path: &str) -> FileEntry {
    FileEntry {
        name: path.to_string(),
        path: Arc::new(PathBuf::from(path)),
        kind: FileEntryKind::Directory,
        depth: 0,
        ignored: false,
    }
}

/// Sources of the file-browser loads in `effects`, in order.
fn file_browser_loads(effects: &[Effect]) -> Vec<FileSource> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::LoadFileBrowser { source, .. } => Some(source.clone()),
            _ => None,
        })
        .collect()
}

/// An open repo with active browsing and a loaded, partly expanded live tree.
fn ready_state(sidebar_mode: SidebarMode) -> (Repos, AtomicU64, AppState, RepoId) {
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(repo_id);
    state.sidebar_mode = sidebar_mode;
    state.repos[0].set_open(Loadable::Ready(()));
    state.repos[0].set_status(Loadable::Ready(Arc::new(RepoStatus::default())));
    state.repos[0].file_browser.active = true;
    state.repos[0].file_browser.entries = Loadable::Ready(Arc::new(vec![dir_entry("src")]));
    Arc::make_mut(&mut state.repos[0].file_browser.expanded_dirs)
        .insert(Arc::new(PathBuf::from("src")));
    (Default::default(), AtomicU64::new(1), state, repo_id)
}

fn select(
    repos: &mut Repos,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    commit_id: CommitId,
) -> Vec<Effect> {
    reduce(
        repos,
        id_alloc,
        state,
        Msg::SelectCommit {
            request_id: None,
            repo_id,
            commit_id,
        },
    )
}

/// Deliver the listing the executor would send back, releasing the lane.
fn deliver_listing(
    repos: &mut Repos,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    repo_id: RepoId,
    source: FileSource,
) -> Vec<Effect> {
    reduce(
        repos,
        id_alloc,
        state,
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: None,
            repo_id,
            source,
            result: Ok(vec![dir_entry("src")]),
        }),
    )
}

#[test]
fn file_browsing_follows_only_after_it_is_started() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    state.repos[0].file_browser = crate::model::FileBrowserState::default();
    assert!(!state.repos[0].file_browser.active);

    let a = commit(1);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::BrowseRepositoryAtCommit {
            repo_id,
            commit_id: a.clone(),
        },
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(a.clone())]
    );
    assert!(state.repos[0].file_browser.active);
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a),
    );

    let b = commit(2);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert_eq!(file_browser_loads(&effects), vec![FileSource::Commit(b)]);
}

#[test]
fn selecting_a_commit_browses_it_when_the_files_tab_shows() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let a = commit(1);

    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());

    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(a.clone())]
    );
    let repo = &state.repos[0];
    assert_eq!(repo.browsing_commit(), Some(&a));
    assert!(
        repo.file_browser
            .expanded_dirs
            .contains(&Arc::new(PathBuf::from("src"))),
        "following must not collapse the tree"
    );
    assert!(
        matches!(repo.file_browser.entries, Loadable::Ready(_)),
        "the rows stay up until the commit's listing lands"
    );
    assert!(
        repo.navigation.browse_history.is_empty(),
        "following is not a manual browse"
    );
    assert_eq!(state.sidebar_mode, SidebarMode::Files);
}

#[test]
fn the_setting_off_leaves_the_browse_point_alone() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    state.file_browser_settings.follow_selected_commit = false;

    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, commit(1));

    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);
}

#[test]
fn a_hidden_files_tab_catches_up_when_shown() {
    // The commit walk is only worth running while someone can see the tree.
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Branches);
    let a = commit(1);
    let b = commit(2);

    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, a);
    assert!(file_browser_loads(&effects).is_empty());
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetSidebarMode {
            mode: SidebarMode::Files,
        },
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(b.clone())],
        "exactly one walk, already for the selected commit"
    );
    assert_eq!(state.repos[0].browsing_commit(), Some(&b));
}

#[test]
fn the_working_tree_row_goes_live() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let a = commit(1);
    select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ClearCommitSelection {
            request_id: None,
            repo_id,
        },
    );

    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::WorkingDirectory]
    );
    assert_eq!(state.repos[0].browsing_commit(), None);
    assert!(state.repos[0].file_browser.active);

    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::WorkingDirectory,
    );
    let b = commit(2);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert_eq!(file_browser_loads(&effects), vec![FileSource::Commit(b)]);
}

#[test]
fn exiting_file_browsing_stays_live_until_explicitly_started_again() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let a = commit(1);
    let b = commit(2);
    select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ResetBrowseToLive { repo_id },
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::WorkingDirectory]
    );
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::WorkingDirectory,
    );

    // Unrelated traffic must not drag the tree back to the selected commit.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ReportError {
            repo_id: None,
            message: "unrelated".to_string(),
        },
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);

    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);
    assert!(!state.repos[0].file_browser.active);

    for mode in [SidebarMode::Branches, SidebarMode::Files] {
        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SetSidebarMode { mode },
        );
        assert!(file_browser_loads(&effects).is_empty());
    }
    for enabled in [false, true] {
        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SetFileBrowserSettings(FileBrowserSettings {
                follow_selected_commit: enabled,
            }),
        );
        assert!(file_browser_loads(&effects).is_empty());
    }
    assert!(!state.repos[0].file_browser.active);

    let other = RepoId(2);
    let mut other_repo = RepoState::new_opening(
        other,
        RepoSpec {
            workdir: PathBuf::from("/tmp/other"),
        },
    );
    other_repo.set_open(Loadable::Ready(()));
    other_repo.file_browser.entries = Loadable::Ready(Arc::new(Vec::new()));
    state.repos.push(other_repo);
    for repo_id in [other, repo_id] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::SetActiveRepo { repo_id },
        );
    }
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert!(file_browser_loads(&effects).is_empty());
    assert!(!state.repos[0].file_browser.active);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::BrowseRepositoryAtCommit {
            repo_id,
            commit_id: b.clone(),
        },
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(b.clone())]
    );
    assert!(state.repos[0].file_browser.active);
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(b),
    );
    let c = commit(3);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, c.clone());
    assert_eq!(file_browser_loads(&effects), vec![FileSource::Commit(c)]);
}

#[test]
fn exiting_file_browsing_while_live_updates_the_mode_without_reloading() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let rev = state.repos[0].file_browser.file_browser_rev;
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ResetBrowseToLive { repo_id },
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert!(!state.repos[0].file_browser.active);
    assert_ne!(state.repos[0].file_browser.file_browser_rev, rev);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, commit(1));
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), None);
}

#[test]
fn a_pending_commit_listing_cannot_resume_file_browsing_after_exit() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let a = commit(1);
    select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    select(&mut repos, &id_alloc, &mut state, repo_id, commit(2));
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ResetBrowseToLive { repo_id },
    );
    assert!(file_browser_loads(&effects).is_empty());
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::LoadFileBrowser {
            repo_id,
            source: FileSource::Commit(a.clone()),
        },
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(
        state.repos[0].file_browser.source,
        FileSource::WorkingDirectory
    );
    select(&mut repos, &id_alloc, &mut state, repo_id, commit(3));
    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a),
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::WorkingDirectory]
    );
    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::WorkingDirectory,
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert!(!state.repos[0].file_browser.active);
    assert_eq!(state.repos[0].browsing_commit(), None);
    assert!(!state.repos[0].file_browser.stale);
}

#[test]
fn a_manual_browse_elsewhere_sticks_until_the_selection_moves() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let a = commit(1);
    let b = commit(2);
    let c = commit(3);
    select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a),
    );

    // A SHA link browses a commit that is not the selected row.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::BrowseRepositoryAtCommit {
            repo_id,
            commit_id: c.clone(),
        },
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(c.clone())]
    );
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(c.clone()),
    );

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ReportError {
            repo_id: None,
            message: "unrelated".to_string(),
        },
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), Some(&c));

    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, b.clone());
    assert_eq!(file_browser_loads(&effects), vec![FileSource::Commit(b)]);
}

#[test]
fn a_manual_browse_from_a_hidden_tab_is_not_undone_by_the_first_sync() {
    // Selecting with the tab hidden records nothing; the SHA-link browse that
    // then shows the tab must win over the selection it never followed.
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Branches);
    let a = commit(1);
    let c = commit(3);
    select(&mut repos, &id_alloc, &mut state, repo_id, a);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::BrowseRepositoryAtCommit {
            repo_id,
            commit_id: c.clone(),
        },
    );

    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(c.clone())]
    );
    assert_eq!(state.sidebar_mode, SidebarMode::Files);
    assert_eq!(state.repos[0].browsing_commit(), Some(&c));
}

#[test]
fn a_burst_of_selections_walks_once_and_queues_the_last() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let commits: Vec<CommitId> = (1..=5).map(commit).collect();

    let mut loads = Vec::new();
    for id in &commits {
        loads.extend(file_browser_loads(&select(
            &mut repos,
            &id_alloc,
            &mut state,
            repo_id,
            id.clone(),
        )));
    }
    assert_eq!(
        loads,
        vec![FileSource::Commit(commits[0].clone())],
        "the lane holds one walk; the rest coalesce into one pending request"
    );
    assert_eq!(state.repos[0].browsing_commit(), Some(&commits[4]));

    // The first walk's reply is for a source nobody wants; it releases the lane
    // and the queued request carries the last selection.
    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(commits[0].clone()),
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(commits[4].clone())]
    );
    assert!(
        state.repos[0].file_browser.stale,
        "the old rows are still the ones on screen"
    );

    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(commits[4].clone()),
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert!(!state.repos[0].file_browser.stale);
}

#[test]
fn turning_the_setting_on_syncs_immediately() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    state.file_browser_settings.follow_selected_commit = false;
    let a = commit(1);
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    assert!(file_browser_loads(&effects).is_empty());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetFileBrowserSettings(FileBrowserSettings {
            follow_selected_commit: true,
        }),
    );

    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(a.clone())]
    );
    assert_eq!(state.repos[0].browsing_commit(), Some(&a));

    // Turning it off keeps whatever is being browsed.
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetFileBrowserSettings(FileBrowserSettings {
            follow_selected_commit: false,
        }),
    );
    assert!(file_browser_loads(&effects).is_empty());
    assert_eq!(state.repos[0].browsing_commit(), Some(&a));
}

#[test]
fn activating_a_repo_tab_enters_it_live_with_one_walk() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let other = RepoId(2);
    state.repos.push(RepoState::new_opening(
        other,
        RepoSpec {
            workdir: PathBuf::from("/tmp/other"),
        },
    ));
    state.repos[1].set_open(Loadable::Ready(()));
    state.repos[1].set_status(Loadable::Ready(Arc::new(RepoStatus::default())));

    let a = commit(1);
    select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(a.clone()),
    );
    assert_eq!(state.repos[0].browsing_commit(), Some(&a));

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::SetActiveRepo { repo_id: other },
    );
    // Coming back clears the selection, so the tab enters at its live tip and
    // the activation's own listing request already names the live tree.
    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    crate::store::tests::fill_set_active_repo_inline(
        &repos,
        &mut state,
        repo_id,
        false,
        &mut effects,
    );

    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::WorkingDirectory]
    );
    assert_eq!(state.repos[0].browsing_commit(), None);

    // Selecting before the activation's walk finishes must share its lane.
    let effects = select(&mut repos, &id_alloc, &mut state, repo_id, a.clone());
    assert!(file_browser_loads(&effects).is_empty());
    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::WorkingDirectory,
    );
    assert_eq!(file_browser_loads(&effects), vec![FileSource::Commit(a)]);
}

#[test]
fn following_reopens_the_file_at_the_latest_selection_and_closes_it_when_missing() {
    let (mut repos, id_alloc, mut state, repo_id) = ready_state(SidebarMode::Files);
    let path = PathBuf::from("src/lib.rs");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::OpenFileContent {
            repo_id,
            source: FileSource::WorkingDirectory,
            path: path.clone(),
        },
    );
    let first = commit(1);
    let latest = commit(2);
    select(&mut repos, &id_alloc, &mut state, repo_id, first.clone());
    select(&mut repos, &id_alloc, &mut state, repo_id, latest.clone());
    let effects = deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(first),
    );
    assert_eq!(
        file_browser_loads(&effects),
        vec![FileSource::Commit(latest.clone())]
    );
    assert!(state.repos[0].file_browser.pending_reopen.is_some());

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::FileBrowserLoaded {
            cancellation: None,
            repo_id,
            source: FileSource::Commit(latest.clone()),
            result: Ok(vec![
                dir_entry("src"),
                FileEntry {
                    name: "lib.rs".to_string(),
                    path: Arc::new(path.clone()),
                    kind: FileEntryKind::File,
                    depth: 1,
                    ignored: false,
                },
            ]),
        }),
    );
    assert_eq!(
        state.repos[0].diff_state.diff_target,
        Some(DiffTarget::commit(latest, path))
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadSelectedDiff { .. }))
    );

    let missing = commit(3);
    select(&mut repos, &id_alloc, &mut state, repo_id, missing.clone());
    deliver_listing(
        &mut repos,
        &id_alloc,
        &mut state,
        repo_id,
        FileSource::Commit(missing),
    );
    assert!(state.repos[0].diff_state.diff_target.is_none());
    assert!(!state.repos[0].diff_state.content_preview);
    assert!(
        state.repos[0]
            .file_browser
            .expanded_dirs
            .contains(&Arc::new(PathBuf::from("src")))
    );
}
