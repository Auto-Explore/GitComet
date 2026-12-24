//! The commit card's "Contained in" row.
use super::commit_details::{
    CHIP_COMMIT_SHA, CHIP_PARENT_SHA, commit_card_chip_fixture, wait_for_store_selected_commit,
};
use super::*;
use crate::view::test_support::drain_store_worker;
use gitcomet_core::domain::{Branch, CommitId, RemoteBranch, Tag};
use gitcomet_state::containing_refs::ContainingRefsState;
use std::time::{Duration, SystemTime};

const TOGGLE: &str = "commit_containing_toggle";
const NOTE: &str = "commit_containing_note";
const LIST: &str = "commit_containing_refs_scroll";
const MAIN: &str = "commit_containing_ref_badge_local:main";
const TOPIC: &str = "commit_containing_ref_badge_local:topic";

fn tip() -> CommitId {
    CommitId(CHIP_COMMIT_SHA.into())
}

fn branch(name: &str) -> Branch {
    Branch {
        name: name.into(),
        target: tip(),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

type Card<'a> = (
    gpui::Entity<crate::view::GitCometView>,
    &'a mut gpui::VisualTestContext,
);

/// `main` and `topic` on the commit, with every list loaded.
fn card(cx: &mut gpui::TestAppContext) -> Card<'_> {
    let (view, cx) = commit_card_chip_fixture(cx);
    change(&view, cx, |repo| {
        repo.branches = Loadable::Ready(Arc::new(vec![branch("topic"), branch("main")]));
        repo.remote_branches = Loadable::Ready(Arc::new(Vec::<RemoteBranch>::new()));
        repo.tags = Loadable::Ready(Arc::new(Vec::<Tag>::new()));
    });
    (view, cx)
}

/// Changes the repository in the store and in the view.
fn change(
    view: &gpui::Entity<crate::view::GitCometView>,
    cx: &mut gpui::VisualTestContext,
    edit: impl FnOnce(&mut gitcomet_state::model::RepoState),
) {
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            let mut state = (*this.state).clone();
            edit(&mut state.repos[0]);
            let state = Arc::new(state);
            this.store.replace_snapshot_for_test(Arc::clone(&state));
            push_test_state(this, state, cx);
        });
    });
    draw_and_drain_test_window(cx);
}

fn answer(repo: &mut gitcomet_state::model::RepoState) {
    repo.history_state.containing_refs =
        ContainingRefsState::answered_for_test(repo, tip(), [tip()]);
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).expect(selector).center();
    simulate_counted_click(cx, at, 1);
    draw_and_drain_test_window(cx);
}

/// The store once it has worked off everything sent to it.
fn settled(
    view: &gpui::Entity<crate::view::GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Arc<gitcomet_state::model::AppState> {
    drain_store_worker(view, cx);
    cx.update(|_, app| view.read(app).store.snapshot())
}

/// How often the store's state for the row moved: nothing was asked at 0.
fn asked(view: &gpui::Entity<crate::view::GitCometView>, cx: &mut gpui::VisualTestContext) -> u64 {
    settled(view, cx).repos[0].history_state.containing_refs.rev
}

#[gpui::test]
fn opening_the_row_is_what_asks_git(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    assert!(cx.debug_bounds(NOTE).is_none());
    assert_eq!(asked(&view, cx), 0);

    // This store has no repository to ask, so the query fails.
    click(cx, TOGGLE);
    assert!(cx.debug_bounds(NOTE).is_some(), "Looking…");
    assert!(cx.debug_bounds("commit_containing_retry").is_none());
    assert_ne!(asked(&view, cx), 0);
    let show = |cx: &mut gpui::VisualTestContext| {
        let state = settled(&view, cx);
        cx.update(|_, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
        draw_and_drain_test_window(cx);
    };
    show(cx);
    let failed = asked(&view, cx);
    show(cx);
    assert_eq!(asked(&view, cx), failed, "a failure waits for Retry");
    click(cx, "commit_containing_retry");
    assert_ne!(asked(&view, cx), failed);
}

#[gpui::test]
fn the_row_lists_each_ref_once_and_folds_with_its_commit(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, answer);
    assert!(cx.debug_bounds(LIST).is_none());
    click(cx, TOGGLE);

    // The badges on the commit itself stay, with ids of their own.
    assert!(
        cx.debug_bounds("commit_card_ref_badge_local:main")
            .is_some()
    );
    let bounds = |cx: &mut gpui::VisualTestContext, id| cx.debug_bounds(id).expect(id);
    let (list, main, topic) = (bounds(cx, LIST), bounds(cx, MAIN), bounds(cx, TOPIC));
    assert!(main.top() < topic.top(), "the current branch leads");
    assert!(
        list.size.height < main.size.height * 3.0,
        "no taller than its two rows: {list:?}"
    );
    change(&view, cx, |repo| {
        repo.head_branch = Loadable::Ready("topic".into());
        repo.head_branch_rev += 1;
    });
    assert!(bounds(cx, TOPIC).top() < bounds(cx, MAIN).top());

    click(cx, "commit_containing_ref_menu_local:topic");
    let kind = cx.update(|_, app| crate::view::test_support::popover_kind(view.read(app), app));
    assert!(matches!(kind, Some(PopoverKind::BranchMenu { .. })));
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });

    let select = |sha: &'static str| {
        move |repo: &mut gitcomet_state::model::RepoState| {
            repo.history_state.selected_commit = Some(CommitId(sha.into()));
            repo.history_state.selected_commit_rev += 1;
        }
    };
    change(&view, cx, select(CHIP_PARENT_SHA));
    change(&view, cx, select(CHIP_COMMIT_SHA));
    assert!(cx.debug_bounds(TOGGLE).is_some());
    assert!(cx.debug_bounds(LIST).is_none(), "it stays folded");
}

#[gpui::test]
fn a_missing_tag_list_is_loaded_and_a_failed_one_is_named(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, |repo| {
        repo.tags = Loadable::NotLoaded;
        repo.tags_rev += 1;
    });
    click(cx, TOGGLE);
    let store = settled(&view, cx);
    assert!(!matches!(store.repos[0].tags, Loadable::NotLoaded));
    assert!(cx.debug_bounds(LIST).is_none(), "no count without the tags");
    let looking = cx.debug_bounds(TOGGLE);

    change(&view, cx, |repo| {
        repo.tags = Loadable::Error("tags".into());
        repo.tags_rev += 1;
    });
    assert!(cx.debug_bounds("commit_containing_retry").is_some());
    assert_eq!(cx.debug_bounds(TOGGLE), looking, "Retry moves nothing");
}

/// Its query may still run, and the one worker it holds is shared.
#[gpui::test]
fn another_repository_folds_the_row_and_drops_its_answer(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, |repo| {
        answer(repo);
        // The store releases what a long unused repository holds by itself.
        repo.last_active_at = Some(SystemTime::now());
    });
    click(cx, TOGGLE);
    let held = |cx: &mut gpui::VisualTestContext| {
        let state = settled(&view, cx);
        state.repos[0]
            .history_state
            .containing_refs
            .answer
            .is_some()
    };
    assert!(held(cx));
    let activate = |ix: usize, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                let mut state = (*this.state).clone();
                if state.repos.len() == 1 {
                    let mut sibling = state.repos[0].clone();
                    sibling.id = gitcomet_state::model::RepoId(42);
                    sibling.spec.workdir = "/tmp/repo-other-contained-in".into();
                    state.repos.push(sibling);
                }
                state.active_repo = Some(state.repos[ix].id);
                let state = Arc::new(state);
                this.store.replace_snapshot_for_test(Arc::clone(&state));
                push_test_state(this, state, cx);
            });
        });
        draw_and_drain_test_window(cx);
    };
    activate(1, cx);
    assert!(!held(cx));
    activate(0, cx);
    assert!(cx.debug_bounds(LIST).is_none(), "it stays folded");
}

#[gpui::test]
fn a_long_list_is_cut_between_two_rows(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, |repo| {
        let branches = (0..20).map(|ix| branch(&format!("b{ix:02}")));
        repo.branches = Loadable::Ready(Arc::new(branches.collect()));
        repo.branches_rev += 1;
        answer(repo);
    });
    click(cx, TOGGLE);
    let top = |cx: &mut gpui::VisualTestContext, id| cx.debug_bounds(id).expect(id).top();
    let row = top(cx, "commit_containing_ref_badge_local:b01")
        - top(cx, "commit_containing_ref_badge_local:b00");
    let list = cx.debug_bounds(LIST).expect(LIST).size.height;
    let rows = list / row;
    assert!(rows > 1.0 && rows < 20.0, "{rows}");
    assert_eq!(rows, rows.round());
}

#[gpui::test]
fn a_name_goes_to_the_tip(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, |repo| {
        let moved = CommitId(CHIP_PARENT_SHA.into());
        let tag = |name: &str, seconds| Tag {
            name: name.into(),
            target: moved.clone(),
            created: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
        };
        repo.tags = Loadable::Ready(Arc::new(vec![tag("v2", 2), tag("v1", 1)]));
        let commits = [tip(), moved.clone()].map(|id| gitcomet_core::domain::Commit {
            id,
            parent_ids: Default::default(),
            summary: "Subject".into(),
            author: "Alice".into(),
            time: SystemTime::UNIX_EPOCH,
        });
        repo.history_state.log = Loadable::Ready(Arc::new(gitcomet_core::domain::LogPage {
            commits: commits.into(),
            next_cursor: None,
        }));
        repo.history_state.log_rev += 1;
        repo.history_state.containing_refs =
            ContainingRefsState::answered_for_test(repo, tip(), [moved.clone()]);
    });
    click(cx, TOGGLE);
    let [v1, v2] = ["v1", "v2"].map(|tag| {
        let id: &'static str = Box::leak(format!("commit_containing_ref_tag:{tag}").into());
        (id, cx.debug_bounds(id).expect(id))
    });
    assert!(v1.1.top() < v2.1.top(), "the first release leads");
    assert!(
        cx.debug_bounds(MAIN).is_none(),
        "main's tip is not in the answer"
    );
    click(cx, v1.0);
    let repo_id = gitcomet_state::model::RepoId(41);
    wait_for_store_selected_commit(cx, &view, repo_id, CHIP_PARENT_SHA);
}

#[gpui::test]
fn the_open_row_follows_the_annex_setting(cx: &mut gpui::TestAppContext) {
    const ANNEX: &str = "commit_containing_ref_badge_local:git-annex";
    let (view, cx) = card(cx);
    change(&view, cx, |repo| {
        repo.branches = Loadable::Ready(Arc::new(vec![branch("main"), branch("git-annex")]));
        repo.branches_rev += 1;
        answer(repo);
    });
    click(cx, TOGGLE);
    assert!(cx.debug_bounds(ANNEX).is_some());
    for hidden in [true, false] {
        // Read from the frame the change itself drew: a draw asked for here
        // would repaint the pane whether or not it noticed.
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                let mut state = (*this.state).clone();
                state.repos[0].annex_refs_hidden = hidden;
                push_test_state(this, Arc::new(state), cx);
            });
        });
        assert_eq!(cx.debug_bounds(ANNEX).is_none(), hidden);
    }
}

#[gpui::test]
fn a_stash_has_no_row(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    assert!(cx.debug_bounds(TOGGLE).is_some());
    change(&view, cx, |repo| {
        repo.stashes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::StashEntry {
            index: 0,
            id: tip(),
            message: "WIP".into(),
            created_at: None,
        }]));
        repo.stashes_rev += 1;
    });
    assert!(cx.debug_bounds(TOGGLE).is_none(), "listed");

    change(&view, cx, |repo| {
        repo.stashes = Loadable::NotLoaded;
        repo.stashes_rev += 1;
        let Loadable::Ready(details) = &mut repo.history_state.commit_details else {
            panic!("the card has its commit");
        };
        let details = Arc::make_mut(details);
        details.message = "WIP on main: 1234567 Subject".into();
        details.parent_ids = vec![CommitId(CHIP_PARENT_SHA.into()); 2];
        repo.history_state.commit_details_rev += 1;
    });
    assert!(
        cx.debug_bounds(TOGGLE).is_none(),
        "shaped like one before the list loads"
    );
}

/// The row is a tab stop that Enter and Space open and fold.
#[gpui::test]
fn the_keyboard_opens_the_row(cx: &mut gpui::TestAppContext) {
    let (view, cx) = card(cx);
    change(&view, cx, answer);
    // A press focuses the row; the second one folds it again.
    click(cx, TOGGLE);
    click(cx, TOGGLE);
    for (key, open) in [("enter", true), ("space", false)] {
        change(&view, cx, answer);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        draw_and_drain_test_window(cx);
        assert_eq!(cx.debug_bounds(LIST).is_some(), open, "{key}");
    }
}
