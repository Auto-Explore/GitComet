//! Clicking what the user hid from the history: its branch and its worktree.
use super::host_reveal::resolve;
use super::refresh::{draw_first_frame_of_tab, indexed_fixture, mount};
use super::*;
use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet, Worktree};
use gitcomet_core::hidden_branches::HiddenBranch;
use gitcomet_state::model::HiddenFromHistory;

const OUTSIDE_LOG: &str = "ffff000000000000000000000000000000000000";

fn hidden() -> HiddenFromHistory {
    HiddenFromHistory {
        remotes: ["fork".to_string()].into(),
        branches: [
            HiddenBranch::branch(None, "wip"),
            HiddenBranch::folder(None, "bots"),
        ]
        .into_iter()
        .collect(),
    }
}

enum Click {
    Branch(BranchMenuTarget),
    Worktree(&'static str),
}

fn hidden_clicks_warn_and_change_nothing(
    cx: &mut gpui::TestAppContext,
    indexed: bool,
    focus: HistoryFocusSet,
) {
    let (index, commits) = indexed_fixture(8);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits.clone(), None)));
    if indexed {
        install_index(&mut state, index);
    }
    let repo = &mut state.repos[0];
    repo.last_active_at = Some(std::time::SystemTime::now());
    repo.history_state.history_scope = LogScope::FirstParent;
    repo.history_state.history_focus = focus.clone();
    repo.head_branch = Loadable::Ready("main".into());
    repo.head_branch_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main", commits[0].id.as_ref()),
        branch("wip", commits[1].id.as_ref()),
        branch("bots/a", OUTSIDE_LOG),
        branch("shown", OUTSIDE_LOG),
    ]));
    repo.branches_rev += 1;
    repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
        path: "/tmp/history-hidden-worktree".into(),
        head: Some(CommitId(OUTSIDE_LOG.into())),
        branch: Some("wip".into()),
        bare: false,
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    repo.worktrees_rev += 1;
    crate::view::test_support::hide_in_history(repo, hidden());
    let repo_id = repo.id;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    set_history_view_state_for_tests(cx, &view, Arc::new(state));
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    wait_until(cx, "the log without the hidden branches", |cx| {
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
            let history = history.read(app);
            if indexed {
                history.indexed.window.as_ref().is_some_and(|window| {
                    let labels = window.cache.decorations.row_vms.iter();
                    let labels: Vec<_> = labels.map(|row| row.branches_text.as_ref()).collect();
                    labels.len() == 8
                        && labels[0].contains("main")
                        && labels[1..].iter().all(|label| label.is_empty())
                })
            } else {
                history
                    .history_cache
                    .as_ref()
                    .is_some_and(|cache| cache.decorations.request.branches.hidden == hidden())
            }
        })
    });
    let drain_store = || {
        store
            .barrier_for_test()
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
    };
    let click = |cx: &mut gpui::VisualTestContext, click: Click, commit: &CommitId| {
        let shows_details = matches!(click, Click::Branch(_));
        cx.update(|_, app| {
            view.read(app).main_pane.clone().update(app, |pane, cx| {
                let commit = commit.clone();
                match click {
                    Click::Branch(target) => pane.reveal_history_branch_commit(
                        repo_id,
                        target,
                        commit,
                        Some(LogScope::AllBranches),
                        cx,
                    ),
                    Click::Worktree(path) => {
                        pane.reveal_history_worktree(repo_id, path.into(), false, Some(commit), cx)
                    }
                }
            })
        });
        cx.run_until_parked();
        drain_store();
        if shows_details {
            resolve(&store, commit.as_ref(), commit);
        }
        wait_until(cx, "the reveal to end", |cx| {
            sync_view_with_store(cx, &view);
            cx.update(|_, app| history.read(app).pending_history_reveal.is_none())
        });
        drain_store();
        sync_view_with_store(cx, &view);
        let toasts = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
        let shown = store.snapshot();
        let shown = &shown.repos[0].history_state;
        assert_eq!(shown.reveal_target, None);
        if shows_details {
            assert_eq!(shown.selected_commit.as_ref(), Some(commit));
        }
        assert_eq!(shown.history_scope, LogScope::FirstParent);
        assert_eq!(shown.history_focus, focus);
        toasts
    };

    let in_log = click(
        cx,
        Click::Branch(BranchMenuTarget::local("wip")),
        &commits[1].id,
    );
    assert!(
        in_log.is_empty(),
        "the shown log has its commit: {in_log:?}"
    );

    let outside = CommitId(OUTSIDE_LOG.into());
    for (target, named) in [
        (Click::Branch(BranchMenuTarget::local("wip")), "wip"),
        (Click::Branch(BranchMenuTarget::local("bots/a")), "bots/"),
        (
            Click::Branch(BranchMenuTarget::remote("fork", "topic")),
            "fork",
        ),
        (Click::Worktree("/tmp/history-hidden-worktree"), "wip"),
    ] {
        let toasts = click(cx, target, &outside);
        assert_eq!(
            toasts.last(),
            Some(&(
                components::ToastKind::Warning,
                format!(
                    "{named} is hidden from the history graph. \
                     To show it, right-click it and choose Show in history graph."
                )
            ))
        );
    }

    cx.update(|_, app| {
        view.read(app).main_pane.clone().update(app, |pane, cx| {
            pane.reveal_history_branch_commit(
                repo_id,
                BranchMenuTarget::local("shown"),
                outside.clone(),
                Some(LogScope::AllBranches),
                cx,
            )
        })
    });
    drain_store();
    resolve(&store, outside.as_ref(), &outside);
    wait_for_store(cx, &view, "a shown branch is still looked for", || {
        let shown = store.snapshot();
        let shown = &shown.repos[0].history_state;
        shown.history_scope == LogScope::AllBranches || shown.history_focus != focus
    });
}

/// The tag is on `bots/a`, so it must not be said to be on no branch at all.
#[gpui::test]
fn a_tag_only_a_hidden_branch_reaches_is_on_no_shown_branch(cx: &mut gpui::TestAppContext) {
    let (_, commits) = indexed_fixture(8);
    let (view, cx, mut state, store) = mount(cx, Arc::new(log_page(commits, None)));
    let repo = &mut state.repos[0];
    repo.last_active_at = Some(std::time::SystemTime::now());
    repo.history_state.history_scope = LogScope::AllBranches;
    repo.branches = Loadable::Ready(Arc::new(vec![branch("bots/a", OUTSIDE_LOG)]));
    repo.branches_rev += 1;
    crate::view::test_support::hide_in_history(repo, hidden());
    let repo_id = repo.id;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    draw_first_frame_of_tab(cx, &view, &state);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    history.update(cx, |history, cx| {
        history.request_reveal_tag(repo_id, CommitId(OUTSIDE_LOG.into()), "v1".into(), cx);
    });
    cx.run_until_parked();
    let toasts = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert_eq!(
        toasts.last().map(|(_, text)| text.as_str()),
        Some(
            "Tag v1 is on no branch shown in the history graph. \
             Focus the tag to see its history."
        )
    );
}

#[gpui::test]
fn clicking_what_is_hidden_from_the_paged_log_warns(cx: &mut gpui::TestAppContext) {
    hidden_clicks_warn_and_change_nothing(cx, false, Default::default());
}

#[gpui::test]
fn clicking_what_is_hidden_from_the_indexed_log_warns(cx: &mut gpui::TestAppContext) {
    hidden_clicks_warn_and_change_nothing(cx, true, Default::default());
}

#[gpui::test]
fn clicking_what_is_hidden_keeps_the_focus_of_the_paged_log(cx: &mut gpui::TestAppContext) {
    let focus = HistoryFocusSet::from_iter([HistoryFocus::local_branch("main")]);
    hidden_clicks_warn_and_change_nothing(cx, false, focus);
}

#[gpui::test]
fn clicking_what_is_hidden_keeps_the_focus_of_the_indexed_log(cx: &mut gpui::TestAppContext) {
    let focus = HistoryFocusSet::from_iter([HistoryFocus::local_branch("main")]);
    hidden_clicks_warn_and_change_nothing(cx, true, focus);
}

/// The graph keeps its labels while this key stands, so it must end with
/// everything that decides which hidden branches are still labelled.
#[test]
fn the_labels_key_ends_with_whatever_shows_or_hides_a_branch() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/history-hidden-key".into(),
        },
    );
    repo.head_branch = Loadable::Ready("main".into());
    crate::view::test_support::hide_in_history(&mut repo, hidden());
    let key = HistoryBranchesKey::of(&repo);
    assert!(key.is_of(&repo));
    let changes: [fn(&mut RepoState); 5] = [
        |repo| repo.branches_rev += 1,
        |repo| repo.remote_branches_rev += 1,
        |repo| crate::view::test_support::hide_in_history(repo, Default::default()),
        |repo| repo.head_branch = Loadable::Ready("wip".into()),
        |repo| {
            repo.history_state.history_focus =
                [HistoryFocus::local_branch("wip")].into_iter().collect()
        },
    ];
    for (ix, change) in changes.into_iter().enumerate() {
        let mut changed = repo.clone();
        change(&mut changed);
        assert!(!key.is_of(&changed), "change {ix}");
        assert_ne!(key, HistoryBranchesKey::of(&changed), "change {ix}");
    }
}
