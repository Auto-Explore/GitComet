use super::super::context_menu::context_menu_shortcut_target;
use super::super::fingerprint::notify_fingerprint;
use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, set_test_file_status};
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{
    Branch, Commit, DiffArea, LogPage, RepoStatus, Upstream, UpstreamDivergence,
};
use gitcomet_core::services::{CheckedOutHead, CommitRewrite};
use gitcomet_state::model::CommitMultiSelection;

const REPO: RepoId = RepoId(1);
const FOLD: &str = "Fold into previous commit";
const DROP: &str = "Drop commit";

fn id(value: u8) -> CommitId {
    CommitId(format!("{value:02x}").repeat(20).into())
}

/// 3 (HEAD) - 2 - 1 - 0 on `main`, clean, with one commit selected as a
/// right-click does.
fn repo(selected: u8, ahead: usize) -> RepoState {
    let mut repo = opening_repo_state(REPO, Path::new("/tmp/repo-commit-rewrite"));
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "main".into(),
        target: id(3),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        divergence: Some(UpstreamDivergence { ahead, behind: 0 }),
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
    repo.rebase_in_progress = Loadable::Ready(false);
    repo.sequencer_state = Loadable::Ready(gitcomet_core::services::SequencerState::None);
    repo.merge_commit_message = Loadable::Ready(None);
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: (0..=3)
            .rev()
            .map(|value| Commit {
                id: id(value),
                parent_ids: value.checked_sub(1).map(id).into_iter().collect(),
                author: "Alice".into(),
                summary: format!("Subject {value}").into(),
                time: SystemTime::UNIX_EPOCH,
            })
            .collect(),
        next_cursor: None,
    }));
    repo.history_state.selected_commit = Some(id(selected));
    repo.prepare_commit_reword_position_for_test();
    repo
}

fn show(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, repo: RepoState) {
    let state = app_state_with_repo(repo, REPO);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(Arc::clone(&state));
            push_test_state(view, state, cx);
        });
    });
    redraw(cx);
}

fn open_view(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    show(&view, cx, repo);
    (view, cx)
}

fn confirm(commit: u8, rewrite: CommitRewrite) -> PopoverKind {
    PopoverKind::CommitRewriteConfirm {
        repo_id: REPO,
        commit_id: id(commit),
        expected_head: CheckedOutHead {
            commit: id(3),
            branch: Some("main".into()),
        },
        rewrite,
    }
}

fn open_popover(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    kind: PopoverKind,
) {
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.open_popover_centered(kind, window, cx);
        });
    });
    redraw(cx);
}

fn menu(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    kind: PopoverKind,
) -> ContextMenuModel {
    cx.update(|_, app| {
        view.read(app)
            .popover_host
            .clone()
            .update(app, |host, cx| host.context_menu_model(&kind, cx))
            .expect("a commit menu")
    })
}

fn commit_menu(commit: u8) -> PopoverKind {
    PopoverKind::CommitMenu {
        repo_id: REPO,
        commit_id: id(commit),
        refs: CommitMenuRefs::All,
    }
}

/// The labels of the Rebase submenu, each with its reason when disabled.
fn rebase_rows(model: &ContextMenuModel) -> Vec<(String, Option<String>)> {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Submenu { label, menu, .. } if label.as_ref() == "Rebase" => {
                Some(menu)
            }
            _ => None,
        })
        .into_iter()
        .flat_map(|menu| &menu.items)
        .filter_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } => Some((
                label.to_string(),
                disabled_reason.as_ref().map(ToString::to_string),
            )),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn the_rebase_submenu_offers_fold_and_drop_for_one_commit(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx, repo(3, 4));
    let head = menu(&view, cx, commit_menu(3));
    assert_eq!(
        rebase_rows(&head),
        [(FOLD.into(), None), (DROP.into(), None)],
        "HEAD has nothing to rebase onto"
    );

    show(&view, cx, repo(2, 4));
    let middle = menu(&view, cx, commit_menu(2));
    let rows = rebase_rows(&middle);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[2..], [(FOLD.into(), None), (DROP.into(), None)]);
    for (key, rewrite) in [("f", CommitRewrite::Fold), ("x", CommitRewrite::Drop)] {
        let (menu, ix) = context_menu_shortcut_target(&middle, key).expect("a key from the top");
        let ContextMenuItem::Entry { action, .. } = &menu.items[ix] else {
            unreachable!()
        };
        let ContextMenuAction::OpenPopover { kind } = &**action else {
            panic!("{key} opens a dialog")
        };
        assert_eq!(*kind, confirm(2, rewrite));
    }

    show(&view, cx, repo(0, 4));
    let root = "The first commit cannot be folded or dropped.";
    assert_eq!(
        rebase_rows(&menu(&view, cx, commit_menu(0)))[2..],
        [
            (FOLD.into(), Some(root.into())),
            (DROP.into(), Some(root.into()))
        ]
    );

    show(&view, cx, with_changes(repo(2, 4)));
    let reason = "Commit or stash your changes first.";
    assert_eq!(
        rebase_rows(&menu(&view, cx, commit_menu(2)))[2..],
        [
            (FOLD.into(), Some(reason.into())),
            (DROP.into(), Some(reason.into()))
        ]
    );
}

/// The list of refs that opens over a row's badges is the one way to this menu
/// that starts from a commit that is not selected.
#[gpui::test]
fn a_menu_from_the_ref_list_selects_its_commit(cx: &mut gpui::TestAppContext) {
    use crate::view::{HistoryRefListItem, HistoryRefListItemKind, HistoryTextVm};

    let (view, cx) = open_view(cx, repo(3, 4));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let bounds = gpui::Bounds::new(point(px(300.), px(220.)), size(px(200.), px(28.)));
            let topic = HistoryRefListItem {
                text: HistoryTextVm::new("topic".into()),
                kind: HistoryRefListItemKind::LocalBranch {
                    name: "topic".into(),
                },
                status: None,
            };
            view.show_history_refs_hover(
                REPO,
                id(2),
                bounds,
                vec![topic].into(),
                bounds.center(),
                cx,
            );
        });
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    redraw(cx);
    let item = cx
        .debug_bounds("history_refs_hover_item_local_branch_topic")
        .expect("the ref list")
        .center();
    cx.simulate_mouse_move(item, None, gpui::Modifiers::default());
    cx.simulate_click(item, gpui::Modifiers::default());
    redraw(cx);
    crate::view::test_support::drain_store_worker(&view, cx);
    let selected = cx.update(|_, app| {
        let state = view.read(app).store.snapshot();
        state.repos[0].history_state.selected_commit.clone()
    });
    assert_eq!(selected, Some(id(2)));
    // The menu stays open when the new selection reaches the history.
    let mut selection = repo(2, 4);
    selection.history_state.selected_commit_rev += 1;
    show(&view, cx, selection);

    let kind = cx
        .update(|_, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        })
        .expect("the commit menu");
    let rows = rebase_rows(&menu(&view, cx, kind));
    assert_eq!(rows[2..], [(FOLD.into(), None), (DROP.into(), None)]);
}

#[gpui::test]
fn several_commits_and_the_file_history_get_neither_row(cx: &mut gpui::TestAppContext) {
    let mut selection = repo(2, 4);
    selection.history_state.multi_selection = CommitMultiSelection {
        commits: Arc::new(vec![id(3), id(2)]),
        ..Default::default()
    };
    let (view, cx) = open_view(cx, selection);
    for kind in [
        commit_menu(2),
        PopoverKind::FileHistoryCommitMenu {
            repo_id: REPO,
            commit_id: id(1),
            path: "file.txt".into(),
        },
    ] {
        let rows = rebase_rows(&menu(&view, cx, kind.clone()));
        assert!(!rows.is_empty(), "{kind:?} still offers a rebase");
        assert!(
            rows.iter().all(|(label, _)| label != FOLD && label != DROP),
            "{kind:?}: {rows:?}"
        );
    }
    // A commit outside the selection is one commit.
    let rows = rebase_rows(&menu(&view, cx, commit_menu(1)));
    assert!(rows.iter().any(|(label, _)| label == DROP), "{rows:?}");
}

fn with_changes(mut repo: RepoState) -> RepoState {
    let changed = gitcomet_core::domain::FileStatusKind::Modified;
    set_test_file_status(&mut repo, "file.txt", changed, DiffArea::Unstaged);
    repo
}

#[gpui::test]
fn the_dialog_warns_only_when_a_replaced_commit_is_published(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx, repo(3, 1));
    // Only the commit before HEAD is on the upstream; a fold replaces it.
    for (rewrite, warns) in [(CommitRewrite::Fold, true), (CommitRewrite::Drop, false)] {
        open_popover(&view, cx, confirm(3, rewrite));
        assert!(cx.debug_bounds("commit_rewrite_go").is_some());
        assert_eq!(
            cx.debug_bounds("commit_rewrite_published_warning")
                .is_some(),
            warns,
            "{rewrite:?}"
        );
    }
}

/// What the store told the user, once it handled everything sent.
fn notifications(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<String> {
    crate::view::test_support::drain_store_worker(view, cx);
    cx.update(|_, app| {
        view.read(app)
            .store
            .snapshot()
            .notifications
            .iter()
            .map(|notification| notification.message.to_string())
            .collect()
    })
}

#[gpui::test]
fn enter_confirms_a_fold_with_the_head_the_dialog_was_opened_for(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx, repo(2, 4));
    // A drop takes a click.
    open_popover(&view, cx, confirm(2, CommitRewrite::Drop));
    simulate_key_press(cx, "enter");
    assert!(cx.debug_bounds("commit_rewrite_go").is_some());

    open_popover(&view, cx, confirm(2, CommitRewrite::Fold));
    // Someone resets the branch in a terminal while the dialog is open. The
    // commit could still be folded, but that is not what was confirmed.
    let mut moved = repo(2, 4);
    let Loadable::Ready(branches) = &mut moved.branches else {
        unreachable!()
    };
    Arc::make_mut(branches)[0].target = id(2);
    moved.prepare_commit_reword_position_for_test();
    show(&view, cx, moved);

    simulate_key_press(cx, "enter");
    assert!(cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
            .is_none()
    }));
    let told = notifications(&view, cx);
    assert!(
        told.iter()
            .any(|message| message.contains("HEAD has moved")),
        "{told:?}"
    );
}

#[gpui::test]
fn the_button_stops_working_in_place_when_the_checkout_changes(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx, repo(2, 1));
    open_popover(&view, cx, confirm(2, CommitRewrite::Fold));
    let before = cx.debug_bounds("commit_rewrite_go");
    show(&view, cx, with_changes(repo(2, 1)));

    assert!(
        cx.debug_bounds("commit_rewrite_published_warning")
            .is_some(),
        "the dialog still says what it would do"
    );
    let button = cx.debug_bounds("commit_rewrite_go");
    assert_eq!(button, before, "it does not move from under the pointer");
    let button = button.expect("the dialog stays open").center();
    cx.simulate_click(button, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()),
        Some(confirm(2, CommitRewrite::Fold))
    );
    assert!(notifications(&view, cx).is_empty());
}

#[test]
fn the_dialog_repaints_for_everything_that_decides_the_action() {
    let popover = confirm(2, CommitRewrite::Fold);
    let fingerprint =
        |repo: RepoState| notify_fingerprint(&app_state_with_repo(repo, REPO), &popover, None);
    let before = fingerprint(repo(2, 4));
    assert_eq!(before, fingerprint(repo(2, 4)));
    type Change = fn(&mut RepoState);
    let changes: [(&str, Change); 9] = [
        ("busy", |repo| repo.local_actions_in_flight = 1),
        ("log", |repo| repo.history_state.log_rev += 1),
        ("index", |repo| repo.history_state.indexed.rev += 1),
        ("selection", |repo| {
            repo.history_state.selected_commit_rev += 1
        }),
        ("branch", |repo| repo.head_branch_rev += 1),
        ("detached HEAD", |repo| {
            repo.detached_head_commit = Some(id(2))
        }),
        ("branches", |repo| repo.branches_rev += 1),
        ("divergence", |repo| repo.upstream_divergence_rev += 1),
        ("status", |repo| *repo = with_changes(repo.clone())),
    ];
    for (name, change) in changes {
        let mut repo = repo(2, 4);
        change(&mut repo);
        assert_ne!(before, fingerprint(repo), "{name}");
    }
}
