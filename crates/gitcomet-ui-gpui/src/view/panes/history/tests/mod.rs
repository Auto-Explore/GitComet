use super::*;
use gitcomet_core::domain::{CommitId, LogCursor, LogPage, RepoSpec};
use gitcomet_core::services::{GitBackend, GitRepository, Result};
use gitcomet_state::model::AppState;
use gitcomet_state::store::AppStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[gpui::test]
fn selected_log_rows_use_the_same_solid_fill_as_the_sidebar(cx: &mut gpui::TestAppContext) {
    use crate::test_support::painted_control_quads;
    use gitcomet_core::domain::{FileStatus, FileStatusKind, WorktreeDirtySummary};

    let commits = vec![commit("tip", &["base"], "tip"), commit("base", &[], "base")];
    let (view, cx, mut state, store) = refresh::mount(cx, Arc::new(log_page(commits, None)));
    let linked = PathBuf::from("/tmp/linked");
    let repo = &mut state.repos[0];
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "modified.txt".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]));
    repo.worktree_status_rev += 1;
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: linked.clone(),
        head: Some(CommitId("base".into())),
        modified: 1,
        ..Default::default()
    }]));
    repo.worktree_dirty_rev += 1;

    let fill = cx.update(|_, app| crate::view::selected_row_bg(AppTheme::current(app)));
    assert_eq!(fill.alpha, 1.0);
    for (selector, commit, worktree) in [
        ("history_worktree_row_2", None, Some(linked)),
        ("history_row_1", Some(CommitId("tip".into())), None),
        ("history_working_tree_summary_row", None, None),
    ] {
        let history = &mut state.repos[0].history_state;
        history.selected_commit = commit;
        history.selected_commit_rev += 1;
        history.worktree_selection = worktree;
        history.worktree_selection_rev += 1;
        let snapshot = Arc::new(state.clone());
        store.replace_snapshot_for_test(snapshot.clone());
        ensure_history_cache_for_tests(cx, &view, snapshot);
        let quads = painted_control_quads(cx, selector);
        assert!(
            quads.iter().any(|(bg, _)| *bg == fill.into()),
            "{selector}: {quads:?}"
        );
    }
}

#[gpui::test]
fn bare_history_omits_stale_root_changes_and_preserves_dirty_linked_rows(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind, RepositoryMode, WorktreeDirtySummary};
    let commits = vec![commit("c1", &["c0"], "new"), commit("c0", &[], "old")];
    let (view, cx, mut state, store) = refresh::mount(cx, Arc::new(log_page(commits, None)));
    let root = tempfile::tempdir().unwrap();
    let linked = tempfile::tempdir().unwrap();
    let repo = &mut state.repos[0];
    repo.spec.workdir = root.path().to_path_buf();
    repo.repository_mode = Some(RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(Arc::new(vec![FileStatus {
        path: "stale.txt".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]));
    repo.worktree_status_rev += 1;
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: linked.path().to_path_buf(),
        head: Some(CommitId("c0".into())),
        branch: Some("topic".into()),
        detached: false,
        added: 1,
        modified: 0,
        deleted: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        line_stats: Default::default(),
    }]));
    repo.worktree_dirty_rev += 1;
    let normal_fingerprint = HistoryView::notify_fingerprint_for(&state, false);
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    ensure_history_cache_for_tests(cx, &view, Arc::new(state.clone()));
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    cx.update(|_, app| {
        history.update(app, |history, _| {
            assert!(history.ensure_history_worktree_summary_cache().0)
        })
    });
    state.repos[0].repository_mode = Some(RepositoryMode::Bare);
    assert_ne!(
        normal_fingerprint,
        HistoryView::notify_fingerprint_for(&state, false)
    );
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    ensure_history_cache_for_tests(cx, &view, Arc::new(state));
    cx.update(|_, app| {
        history.update(app, |history, _| {
            assert!(!history.ensure_history_worktree_summary_cache().0);
            let plan = history.ensure_history_list_plan();
            assert!(!plan.show_working_tree_summary_row());
            assert_eq!(plan.worktree_row_count(), 1);
        })
    });
}

/// The linked-worktree rows live in this table, so the two revs behind them
/// have to move the fingerprint. Without them a finished scan -- or a row
/// being selected -- changed nothing the pane hashed, and the rows sat stale
/// until some unrelated rev happened to move. Most visual tests use uncached
/// mounts because GPUI does not replay debug bounds during cache reuse; focused
/// invalidation tests can opt into the production cache path.
#[test]
fn the_history_fingerprint_tracks_the_worktree_revs() {
    let mut state = AppState::test_default();
    state
        .repos
        .push(gitcomet_state::model::RepoState::new_opening(
            gitcomet_state::model::RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
        ));
    state.active_repo = Some(gitcomet_state::model::RepoId(1));

    let fingerprint = |state: &AppState| HistoryView::notify_fingerprint_for(state, false);
    let before = fingerprint(&state);

    // The revs stand in for the writes that bump them: those setters are
    // `pub(crate)` to `gitcomet-state`, and what is being asserted here is
    // that the fingerprint reads them at all.
    state.repos[0].worktree_dirty_rev += 1;
    let after_scan = fingerprint(&state);
    assert_ne!(
        before, after_scan,
        "a finished worktree scan must repaint the rows it feeds"
    );

    state.repos[0].history_state.worktree_selection_rev += 1;
    let after_selection = fingerprint(&state);
    assert_ne!(
        after_scan, after_selection,
        "selecting a worktree row must repaint the row that shows it"
    );

    state.repos[0].worktrees_rev += 1;
    assert_ne!(
        after_selection,
        fingerprint(&state),
        "a new worktree list must repaint the clean worktrees' chips"
    );
}

/// Sidebar file search and folder expansion move `file_browser_rev` on every
/// keystroke; history only marks the browsed commit, which follows the
/// browser's `source`.
#[test]
fn the_history_fingerprint_ignores_file_browser_search() {
    let mut state = AppState::test_default();
    state
        .repos
        .push(gitcomet_state::model::RepoState::new_opening(
            gitcomet_state::model::RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
        ));
    state.active_repo = Some(gitcomet_state::model::RepoId(1));
    let fingerprint = |state: &AppState| HistoryView::notify_fingerprint_for(state, false);
    let before = fingerprint(&state);

    let browser = &mut state.repos[0].file_browser;
    browser.search_query = "src".into();
    browser.expanded_dirs.insert(Arc::new(PathBuf::from("src")));
    browser.bump_rev();
    assert_eq!(before, fingerprint(&state));

    let browser = &mut state.repos[0].file_browser;
    browser.source = gitcomet_core::domain::FileSource::Commit(CommitId("c1".into()));
    browser.bump_rev();
    assert_ne!(before, fingerprint(&state), "the browsed commit is marked");
}

struct BlockingBackend;

impl GitBackend for BlockingBackend {
    fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        loop {
            std::thread::park();
        }
    }
}

fn wait_until(
    cx: &mut gpui::VisualTestContext,
    description: &str,
    ready: impl Fn(&mut gpui::VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for {description}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The test runtime has no live store poller, so the view only sees what the
/// reducer did once a test pulls the store's snapshot into it.
fn sync_view_with_store(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx);
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

/// Waits for `ready` to hold in the store, then syncs the view. Syncing
/// first could hand the view the snapshot from just before `ready` held.
fn wait_for_store(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    description: &str,
    ready: impl Fn() -> bool,
) {
    wait_until(cx, description, |cx| {
        let ready = ready();
        sync_view_with_store(cx, view);
        ready
    });
}

fn set_history_view_state_for_tests(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    state: Arc<AppState>,
) {
    cx.update(|window, app| {
        // Cache replacements become visible during render. Mount the fixture
        // in the application too, so drawing the window actually draws history.
        let ui_model = view.read(app).ui_model.clone();
        ui_model.update(app, |model, cx| model.set_state(Arc::clone(&state), cx));
        let history_view = view.read(app).main_pane.read(app).history_view.clone();
        history_view.update(app, |history, cx| {
            history.notify_fingerprint =
                HistoryView::notify_fingerprint_for(&state, history.history_show_tags);
            history.state = Arc::clone(&state);
            cx.notify();
        });
        window.refresh();
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn ensure_history_cache_for_tests(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    state: Arc<AppState>,
) {
    set_history_view_state_for_tests(cx, view, state);
    cx.update(|window, app| {
        let main_pane = view.read(app).main_pane.clone();
        let history_view = main_pane.read(app).history_view.clone();
        history_view.update(app, |history, cx| history.ensure_history_cache(cx));
        window.refresh();
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn commit(id: &str, parents: &[&str], summary: &str) -> Commit {
    Commit {
        id: CommitId(id.into()),
        parent_ids: parents.iter().map(|p| CommitId((*p).into())).collect(),
        summary: summary.into(),
        author: "a".into(),
        time: SystemTime::UNIX_EPOCH,
    }
}

/// Anchor placement is the part of the plan that depends on repo data: a
/// dirty worktree earns a row only when its HEAD is a commit currently on
/// screen.
fn worktree_anchors_for(
    commits: &[Commit],
    worktrees: &[(&str, &str)],
    dirty_paths: &[&str],
) -> Vec<usize> {
    let visible = HistoryVisibleIndices::all(commits.len());
    let mut visible_ix_by_commit: FxHashMap<&str, usize> = FxHashMap::default();
    for (visible_ix, commit_ix) in visible.iter().enumerate() {
        visible_ix_by_commit
            .entry(commits[commit_ix].id.as_ref())
            .or_insert(visible_ix);
    }
    dirty_paths
        .iter()
        .filter_map(|path| {
            let head = worktrees.iter().find(|(p, _)| p == path)?.1;
            visible_ix_by_commit.get(head).copied()
        })
        .collect()
}

fn all_columns_visible_drag_layout() -> HistoryColumnDragLayout {
    HistoryColumnDragLayout {
        show_graph: true,
        show_author: true,
        show_date: true,
        show_sha: true,
        branch_w: px(HISTORY_COL_BRANCH_PX),
        graph_w: px(HISTORY_COL_GRAPH_PX),
        author_w: px(HISTORY_COL_AUTHOR_PX),
        date_w: px(HISTORY_COL_DATE_PX),
        sha_w: px(HISTORY_COL_SHA_PX),
    }
}

fn branch(name: &str, target: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId(target.into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn remote_branch(remote: &str, name: &str, target: &str) -> RemoteBranch {
    RemoteBranch {
        remote: remote.into(),
        name: name.into(),
        target: CommitId(target.into()),
    }
}

fn log_page(commits: Vec<Commit>, next_cursor: Option<&str>) -> LogPage {
    LogPage {
        commits,
        next_cursor: next_cursor.map(|last_seen| LogCursor {
            last_seen: CommitId(last_seen.into()),
            resume_from: None,
            resume_token: None,
        }),
    }
}

/// Branch attributed to each visible row, in row order.
fn lane_branch_labels(
    commits: Vec<Commit>,
    branches: &[Branch],
    remote_branches: &[RemoteBranch],
    head_branch: Option<&str>,
) -> Vec<Option<String>> {
    let page = log_page(commits, None);
    let base_request = HistoryBaseCacheRequest {
        repo_id: RepoId(1),
        history_scope: LogScope::AllBranches,
        log_source: 0,
        history_author_filter: None,
        history_focus: Default::default(),
        head_branch_rev: 0,
        detached_head_commit: None,
        head_branch_target: None,
        branches_rev: 0,
        remote_branches: Default::default(),
        stashes_rev: 0,
        graph_style: Default::default(),
    };
    let base = build_history_base_cache(
        base_request.clone(),
        &page,
        AppTheme::gitcomet_dark(),
        head_branch,
        branches,
        remote_branches,
        &[],
    );
    let decorations = build_history_decoration_cache(
        HistoryDecorationCacheRequest {
            branch_colors: Default::default(),
            base_request,
            head_branch_rev: 0,
            detached_head_commit: None,
            branches_rev: 0,
            remote_branches: Default::default(),
            tags_rev: 0,
        },
        &page,
        &base,
        head_branch,
        branches,
        remote_branches,
        &[],
    );

    decorations
        .row_vms
        .iter()
        .map(|row| {
            row.lane_branch
                .and_then(|ix| decorations.branch_names.get(usize::from(ix)))
                .map(|name| name.to_string())
        })
        .collect()
}

/// Hands the first repository a finished history index, the way a completed
/// index build does, so the view switches the list to its indexed mode.
pub(super) fn install_index(
    state: &mut AppState,
    index: gitcomet_core::history_index::HistoryIndexHandle,
) {
    let history = &mut state.repos[0].history_state;
    history.log_snapshot = Some(index.snapshot.clone());
    history.indexed.requested = Some(index.snapshot.clone());
    history.indexed.index = Some(index);
    history.indexed.rev += 1;
}

mod base_cache;
mod branch_names;
mod columns;
mod comparison_mark;
mod find;
mod graph_gradient;
mod host_reveal;
mod interaction;
mod lane_attribution;
mod mark_menu;
mod navigation;
pub(super) mod refresh;
mod reveal;
mod row_tooltips;
mod selection;
mod working_tree_pairs;
mod worktree_anchors;
mod worktree_chips;
