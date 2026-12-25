//! Git Flow Finish: its dialog, the menus that open it, the paused-finish
//! controls in the action bar, and its palette rows.

use super::git_flow::{
    REPO, classic_snapshot, click, complete_preflight, is_open, menu_labels, open, open_kind,
    repo_with, window_with,
};
use super::*;
use crate::view::command_palette::{COMMANDS, Needs, PaletteContext, unavailable_reason};
use crate::view::commands::Command;
use crate::view::panels::popover::git_flow::finish::FinishBox;
use gitcomet_core::domain::{CommitId, RepoSpec, UpstreamDivergence};
use gitcomet_core::git_flow::config::FlowProblem;
use gitcomet_core::git_flow::facts::{FlowFacts, LocalBranch, NamedTip, TopicFacts, WorktreeFacts};
use gitcomet_core::git_flow::finish::{FinishOptions, MergeMethod};
use gitcomet_core::git_flow::plan::{FlowCommand, FlowOptions};
use gitcomet_core::git_flow::preflight::FlowPrediction;
use gitcomet_core::git_flow::record::{FlowPause, PausedOperation};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_state::model::{
    FlowFetchState, GitFlowFacts, Loadable, RepoState, RepositoryKey,
    RepositoryPreferencesSnapshot, SharedRepositoryPreferences,
};
use gitcomet_ui_kit::test_support::VisualTestContext;

pub(super) const FEATURE: &str = "feature/login";

pub(super) fn tip(fill: char) -> CommitId {
    CommitId(Arc::from(fill.to_string().repeat(40)))
}

pub(super) fn local(name: &str, fill: char) -> LocalBranch {
    LocalBranch {
        name: name.to_owned(),
        tip: tip(fill),
        remote: None,
    }
}

/// `feature/login` two commits ahead of `develop`, published on origin
/// when `published`, in a worktree that is clean when `clean`.
pub(super) fn facts(published: bool, clean: bool) -> FlowFacts {
    FlowFacts {
        head: Some(FEATURE.to_owned()),
        branches: vec![
            local("main", 'a'),
            local("develop", 'b'),
            local(FEATURE, 'c'),
        ],
        remote_branches: Some(
            published
                .then(|| NamedTip {
                    name: FEATURE.to_owned(),
                    tip: tip('c'),
                })
                .into_iter()
                .collect(),
        ),
        tags: Vec::new(),
        worktrees: Vec::new(),
        main_worktree: "/repo".into(),
        home: None,
        revisions: Vec::new(),
        topic: Some(TopicFacts {
            branch: FEATURE.to_owned(),
            base: Some("develop".to_owned()),
            against: vec![(
                "develop".to_owned(),
                UpstreamDivergence {
                    ahead: 2,
                    behind: 0,
                },
            )],
            worktree: None,
        }),
        worktree: Some(WorktreeFacts {
            clean,
            operation: None,
        }),
        defaults: None,
    }
}

pub(super) fn feature_repo(
    workdir: std::path::PathBuf,
    facts: FlowFacts,
    remembered: Option<bool>,
) -> RepoState {
    let mut repo = repo_with(workdir, &["main", "develop", FEATURE]);
    repo.head_branch = Loadable::Ready(FEATURE.to_owned());
    repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
        name: "origin".to_owned(),
        url: None,
        default_branch: None,
    }]));
    repo.git_flow = classic_snapshot();
    repo.git_flow_facts = Some(GitFlowFacts {
        request: FinishOptions::dialog_facts_request("feature", FEATURE),
        fetch: FlowFetchState::Succeeded,
        facts: Loadable::Ready(Arc::new(facts)),
    });
    repo.shared_preferences = remembered.map(|delete| RepositoryPreferencesSnapshot {
        key: RepositoryKey::Worktree(repo.spec.workdir.clone()),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            flow_delete_remote: [("feature".to_owned(), delete)].into(),
            ..SharedRepositoryPreferences::default()
        }),
    });
    repo
}

fn finish_kind() -> GitFlowPopoverKind {
    GitFlowPopoverKind::Finish {
        branch: FEATURE.to_owned(),
    }
}

fn options(view: &gpui::Entity<GitCometView>, cx: &mut VisualTestContext) -> FinishOptions {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow
            .finish
            .as_ref()
            .expect("a Finish form")
            .current_options(app)
            .expect("options from the facts")
    })
}

fn open_finish(
    remembered: Option<bool>,
    facts: FlowFacts,
    cx: &mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &mut VisualTestContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts, remembered);
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    open(&view, finish_kind(), cx);
    repo.git_flow_facts_rev += 1;
    super::git_flow::apply_repo(&view, repo, cx);
    (temp, view, cx)
}

#[gpui::test]
fn a_new_finish_uses_fresh_candidates_for_the_same_hotfix(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let branch = "hotfix/fix";
    let hotfix = |revision, releases: &[&str]| {
        let mut current = facts(false, true);
        current.head = Some(branch.into());
        current.branches[2] = local(branch, 'c');
        current
            .branches
            .extend(releases.iter().map(|name| local(name, 'd')));
        let topic = current.topic.as_mut().unwrap();
        topic.branch = branch.into();
        topic.base = Some("main".into());
        topic.against[0].0 = "main".into();
        let mut repo = feature_repo(temp.path().into(), current, None);
        repo.git_flow_facts.as_mut().unwrap().request =
            FinishOptions::dialog_facts_request("hotfix", branch);
        repo.git_flow_facts_rev = revision;
        repo
    };
    let (view, cx) = window_with(cx, hotfix(1, &[]), tracking);
    open(
        &view,
        GitFlowPopoverKind::Finish {
            branch: branch.into(),
        },
        cx,
    );
    assert!(cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .git_flow
            .finish
            .as_ref()
            .unwrap()
            .current_options(app)
            .is_none()
    }));
    super::git_flow::apply_repo(&view, hotfix(2, &["release/1"]), cx);
    assert!(options(&view, cx).update.contains(&"release/1".to_owned()));
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, _| {
            let options = host
                .git_flow
                .finish
                .as_mut()
                .unwrap()
                .options
                .as_mut()
                .unwrap();
            options.update.clear();
            options.push = true;
        });
    });
    super::git_flow::apply_repo(&view, hotfix(3, &["release/1", "release/2"]), cx);
    let revised = options(&view, cx);
    assert_eq!(revised.update, ["release/2"]);
    assert!(revised.push);
}

#[gpui::test]
fn the_remote_delete_box_starts_off_then_follows_the_remembered_choice(
    cx: &mut gpui::TestAppContext,
) {
    let (_temp, view, cx) = open_finish(None, facts(true, true), cx);
    let first = options(&view, cx);
    assert!(!first.delete_remote, "off until a choice is remembered");
    assert!(first.delete_branch);
    cx.debug_bounds("git_flow_finish_delete_remote")
        .expect("the box shows for a published branch");
    drop((view, _temp));

    let mut app = cx.app_context();
    let (_temp, view, cx) = open_finish(Some(true), facts(true, true), &mut app);
    assert!(options(&view, cx).delete_remote, "the remembered choice");
}

#[gpui::test]
fn finish_offers_independent_worktree_and_branch_cleanup(cx: &mut gpui::TestAppContext) {
    let mut input = facts(false, true);
    input.head = Some("develop".to_owned());
    input.worktrees = vec![
        ("develop".to_owned(), "/repo".into()),
        (FEATURE.to_owned(), "/topic".into()),
    ];
    input.topic.as_mut().unwrap().worktree = Some(gitcomet_core::git_flow::facts::BranchWorktree {
        path: "/topic".into(),
        managed: true,
        state: WorktreeFacts {
            clean: true,
            operation: None,
        },
        untracked: false,
    });
    let (_temp, view, cx) = open_finish(None, input, cx);
    assert!(cx.debug_bounds("git_flow_finish_remove_worktree").is_some());
    assert!(options(&view, cx).remove_worktree);
    click(cx, "git_flow_finish_delete");
    assert!(!options(&view, cx).delete_branch);
    assert!(options(&view, cx).remove_worktree);
    click(cx, "git_flow_finish_remove_worktree");
    assert!(!options(&view, cx).delete_branch);
    assert!(!options(&view, cx).remove_worktree);
}

#[gpui::test]
fn expanded_finish_keeps_its_actions_in_a_short_window(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(true, true), cx);
    click(cx, "git_flow_finish_more");
    let height = gpui::px(480.0);
    cx.simulate_resize(gpui::size(gpui::px(960.0), height));
    crate::view::test_support::redraw(cx);
    let dialog = cx.debug_bounds("app_popover").expect("Finish dialog");
    let submit = cx
        .debug_bounds("git_flow_finish_submit")
        .expect("Finish button");
    assert!(dialog.bottom() <= height, "{dialog:?}");
    assert!(submit.bottom() <= height, "{submit:?}");
    let scroll = cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow.finish.as_ref().unwrap().scroll.clone()
    });
    assert!(
        scroll.bounds().bottom() <= submit.top(),
        "{:?} {submit:?}",
        scroll.bounds()
    );
    assert!(scroll.max_offset().y > gpui::px(0.0));
    scroll.scroll_to_bottom();
    crate::view::test_support::redraw(cx);
    let steps = cx.debug_bounds("git_flow_finish_steps").unwrap();
    assert!(steps.bottom() <= submit.top(), "{steps:?} {submit:?}");
    assert_eq!(cx.debug_bounds("git_flow_finish_submit").unwrap(), submit);
}

#[gpui::test]
fn an_unpublished_branch_has_no_remote_delete_box(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(Some(true), facts(false, true), cx);
    assert!(!options(&view, cx).delete_remote);
    assert!(cx.debug_bounds("git_flow_finish_delete_remote").is_none());
    assert!(cx.debug_bounds("git_flow_finish_remove_worktree").is_none());
    assert!(cx.debug_bounds("git_flow_finish_steps").is_some());
}

#[gpui::test]
fn the_steps_line_up_with_the_dialogs_other_rows(cx: &mut gpui::TestAppContext) {
    let (_temp, _view, cx) = open_finish(None, facts(true, true), cx);
    let steps = cx.debug_bounds("git_flow_finish_steps").unwrap();
    let label = cx.debug_bounds("git_flow_finish_steps_label").unwrap();
    assert_eq!(label.left(), steps.left());
}

/// Where Finish's fetch slot and steps sit with its fetch in `fetch`, and
/// whether Finish then runs.
fn finish_layout(
    fetch: FlowFetchState,
    cx: &mut gpui::TestAppContext,
) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>, bool) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow_facts.as_mut().expect("facts").fetch = fetch;
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    open(&view, finish_kind(), cx);
    repo.git_flow_facts_rev += 1;
    super::git_flow::apply_repo(&view, repo, cx);
    complete_preflight(
        &view,
        FlowOptions::Finish(options(&view, cx)),
        FlowPrediction::Clean,
        cx,
    );
    let slot = cx
        .debug_bounds("git_flow_fetch_slot")
        .expect("the fetch slot");
    let steps = cx.debug_bounds("git_flow_finish_steps").expect("the steps");
    click(cx, "git_flow_finish_submit");
    (slot, steps, !is_open(&view, cx))
}

#[gpui::test]
fn finish_keeps_its_steps_in_place_and_waits_while_its_fetch_runs(cx: &mut gpui::TestAppContext) {
    let (slot, steps, finished) = finish_layout(FlowFetchState::Succeeded, cx);
    assert!(finished);
    assert!(
        slot.bottom() <= steps.top(),
        "the fetch slot sits above the steps"
    );
    let (fetching_slot, fetching_steps, finished) =
        finish_layout(FlowFetchState::Running(super::git_flow::fetch_origin()), cx);
    assert!(!finished, "nothing runs while the dialog's fetch runs");
    assert_eq!(fetching_slot.top(), slot.top());
    assert_eq!(fetching_steps.top(), steps.top());
}

#[gpui::test]
fn a_blocked_finish_says_why_and_does_not_run(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(true, false), cx);
    assert!(cx.debug_bounds("git_flow_finish_steps").is_none());

    click(cx, "git_flow_finish_submit");

    assert!(is_open(&view, cx), "a blocked finish keeps the dialog open");
}

#[gpui::test]
fn finishing_runs_the_previewed_plan_and_closes(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(true, true), cx);
    complete_preflight(
        &view,
        FlowOptions::Finish(options(&view, cx)),
        FlowPrediction::Clean,
        cx,
    );
    click(cx, "git_flow_finish_delete");
    assert!(
        !options(&view, cx).delete_branch,
        "the box edits the options"
    );

    click(cx, "git_flow_finish_submit");

    assert!(!is_open(&view, cx));
}

#[gpui::test]
fn finish_waits_for_the_selected_method_then_offers_to_cancel_a_conflict(
    cx: &mut gpui::TestAppContext,
) {
    let (_temp, view, cx) = open_finish(None, facts(false, true), cx);
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(960.0)));
    crate::view::test_support::redraw(cx);
    complete_preflight(
        &view,
        FlowOptions::Finish(options(&view, cx)),
        FlowPrediction::Clean,
        cx,
    );
    click(cx, "git_flow_finish_method_ff");
    assert_eq!(options(&view, cx).method, MergeMethod::FastForward);
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.submit_git_flow_finish(window, cx));
        let _ = window.draw(app);
    });
    assert!(
        is_open(&view, cx),
        "the previous method's result cannot be reused"
    );
    complete_preflight(
        &view,
        FlowOptions::Finish(options(&view, cx)),
        FlowPrediction::Conflicts {
            paths: vec!["src/main.rs".into()],
            commit: None,
        },
        cx,
    );
    assert!(cx.debug_bounds("git_flow_preflight_warning").is_some());
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.submit_git_flow_finish(window, cx));
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    assert!(is_open(&view, cx), "Enter must review a predicted conflict");
    assert!(cx.debug_bounds("git_flow_preflight_proceed").is_some());
    click(cx, "git_flow_preflight_cancel");
    assert!(!is_open(&view, cx));
    open(&view, GitFlowPopoverKind::NextActionMenu, cx);
    assert!(cx.debug_bounds("git_flow_preflight_proceed").is_none());
}

#[gpui::test]
fn closing_finish_cancels_the_requested_check_before_the_next_ui_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let mut tracking = super::branch::TrackingRepo::new(temp.path().into());
    tracking.wait_for_flow_cancellation = true;
    let tracking = Arc::new(tracking);
    let mut repo = feature_repo(temp.path().into(), facts(false, true), None);
    repo.remotes = Loadable::Ready(Arc::new(vec![]));
    let (view, cx) = window_with(cx, repo.clone(), tracking.clone());
    open(&view, finish_kind(), cx);
    // The dialog's own facts would cancel the check if they loaded after it
    // started.
    crate::view::test_support::drain_store_worker(&view, cx);
    let store = cx.update(|_window, app| view.read(app).store.clone());
    super::branch::wait_until("the facts requested by the dialog", || {
        store.snapshot().repos[0]
            .git_flow_facts
            .as_ref()
            .is_some_and(|asked| !matches!(asked.facts, Loadable::Loading))
    });
    repo.git_flow_facts_rev += 1;
    super::git_flow::apply_repo(&view, repo, cx);
    super::branch::wait_until("the check requested by Finish", || {
        tracking.actions() == ["check:1"]
    });
    click(cx, "git_flow_finish_cancel");
    super::branch::wait_until("cancellation without running Finish", || {
        tracking.actions() == ["check:1", "cancelled"]
    });
    assert!(!is_open(&view, cx));
}

#[gpui::test]
fn finish_reviews_a_rebase_of_a_published_branch(cx: &mut gpui::TestAppContext) {
    let mut published = facts(true, true);
    published.topic.as_mut().unwrap().against[0].1.behind = 1;
    let (_temp, view, cx) = open_finish(None, published, cx);
    click(cx, "git_flow_finish_delete");
    click(cx, "git_flow_finish_rebase");
    let selected = options(&view, cx);
    assert!(selected.rebase_first && !selected.delete_branch);
    complete_preflight(
        &view,
        FlowOptions::Finish(selected),
        FlowPrediction::Clean,
        cx,
    );
    assert!(cx.debug_bounds("git_flow_preflight_warning").is_some());
    click(cx, "git_flow_finish_submit");
    assert!(cx.debug_bounds("git_flow_preflight_proceed").is_some());
}

#[gpui::test]
fn a_failed_check_needs_explicit_confirmation_to_finish(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(false, true), cx);
    complete_preflight(
        &view,
        FlowOptions::Finish(options(&view, cx)),
        FlowPrediction::Unavailable("Shallow history".to_owned()),
        cx,
    );
    click(cx, "git_flow_finish_submit");
    assert!(is_open(&view, cx));
    click(cx, "git_flow_preflight_proceed");
    assert!(!is_open(&view, cx));
}

#[gpui::test]
fn a_squash_takes_its_message_from_the_squash_field(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(true, true), cx);
    let input = cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, _| {
            let form = host.git_flow.finish.as_mut().unwrap();
            form.options.as_mut().unwrap().method = MergeMethod::Squash;
            form.squash_message.clone()
        })
    });
    assert!(
        options(&view, cx).squash_message.is_none(),
        "Git's squash message while the field is empty"
    );

    cx.update(|_window, app| {
        input.update(app, |input, cx| input.set_text("Add the login form", cx));
    });

    let options = options(&view, cx);
    assert_eq!(options.method, MergeMethod::Squash);
    assert_eq!(
        options.squash_message.as_deref(),
        Some("Add the login form")
    );
    assert_eq!(options.merge_message, None);
}

#[gpui::test]
fn tab_walks_the_boxes_in_order(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_finish(None, facts(true, true), cx);
    let focus = |which, cx: &mut VisualTestContext| {
        cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            host.git_flow
                .finish
                .as_ref()
                .unwrap()
                .focus_of(which)
                .clone()
        })
    };
    let rebase = focus(FinishBox::RebaseFirst, cx);
    cx.update(|window, app| window.focus(&rebase, app));
    for next in [
        FinishBox::DeleteBranch,
        FinishBox::DeleteRemote,
        FinishBox::Push,
    ] {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let expected = focus(next, cx);
        cx.update(|window, app| {
            assert_window_focus(window, app, expected, &format!("Tab to {next:?}"));
        });
    }
}

pub(super) fn paused(pause: Option<FlowPause>) -> Loadable<Arc<GitFlowSnapshot>> {
    let Loadable::Ready(snapshot) = classic_snapshot() else {
        unreachable!("classic_snapshot is loaded")
    };
    Loadable::Ready(Arc::new(GitFlowSnapshot {
        paused: Some(PausedOperation::Own {
            command: FlowCommand::Finish {
                type_id: "feature".to_owned(),
                branch: FEATURE.to_owned(),
                worktree: None,
            },
            pause,
            moved: Vec::new(),
            tag: None,
        }),
        ..(*snapshot).clone()
    }))
}

fn aborting() -> Loadable<Arc<GitFlowSnapshot>> {
    let Loadable::Ready(snapshot) = classic_snapshot() else {
        unreachable!("classic_snapshot is loaded")
    };
    Loadable::Ready(Arc::new(GitFlowSnapshot {
        paused: Some(PausedOperation::Aborting {
            command: FlowCommand::Finish {
                type_id: "feature".to_owned(),
                branch: FEATURE.to_owned(),
                worktree: None,
            },
        }),
        ..(*snapshot).clone()
    }))
}

fn unreadable() -> Loadable<Arc<GitFlowSnapshot>> {
    let Loadable::Ready(snapshot) = classic_snapshot() else {
        unreachable!("classic_snapshot is loaded")
    };
    Loadable::Ready(Arc::new(GitFlowSnapshot {
        problems: vec![FlowProblem::StateFileUnreadable {
            message: "bad json".to_owned(),
        }],
        ..(*snapshot).clone()
    }))
}

fn menu_for(
    git_flow: Loadable<Arc<GitFlowSnapshot>>,
    cx: &mut gpui::TestAppContext,
) -> Vec<String> {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = git_flow;
    let (view, cx) = window_with(cx, repo, tracking);
    menu_labels(
        &view,
        PopoverKind::git_flow(REPO, GitFlowPopoverKind::NextActionMenu),
        cx,
    )
}

#[gpui::test]
fn the_next_action_menu_recommends_finish_then_continue_and_abort(cx: &mut gpui::TestAppContext) {
    let starts = [
        "Start bugfix",
        "Start release",
        "Start hotfix",
        "Start support",
    ];
    let with = |first: &[&str]| -> Vec<String> {
        first
            .iter()
            .chain(starts.iter())
            .chain(["Git Flow settings"].iter())
            .map(|label| (*label).to_owned())
            .collect()
    };
    assert_eq!(
        menu_for(classic_snapshot(), cx)[..3],
        [
            "Finish feature \u{201c}login\u{201d}",
            "Update from develop",
            "Start feature"
        ]
    );
    assert_eq!(
        menu_for(paused(Some(FlowPause::Merge)), cx),
        with(&["Continue finish", "Abort finish", "Start feature"])
    );
    assert_eq!(
        menu_for(paused(Some(FlowPause::Push)), cx)[..2],
        ["Retry push", "Abort finish"]
    );
    assert_eq!(
        menu_for(aborting(), cx)[..2],
        ["Abort finish", "Start feature"]
    );
    assert_eq!(
        menu_for(unreadable(), cx)[..1],
        ["Discard the Git Flow record"]
    );
}

#[gpui::test]
fn continue_is_off_in_the_bar_menu_and_palette_while_conflicts_are_left(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = paused(Some(FlowPause::Merge));
    repo.has_unstaged_conflicts = true;
    let reason = "Resolve all conflicts before continuing";
    assert_eq!(
        crate::view::panels::popover::git_flow::availability::continue_unavailable(&repo),
        Some(reason)
    );
    let (view, cx) = window_with(cx, repo, tracking);
    let menu = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(
                    &PopoverKind::git_flow(REPO, GitFlowPopoverKind::NextActionMenu),
                    cx,
                )
                .expect("a menu")
            })
        })
    });
    let continue_ix = menu
        .items
        .iter()
        .position(|item| {
            matches!(item, ContextMenuItem::Entry { label, .. } if label.as_ref() == "Continue finish")
        })
        .expect("Continue is listed");
    assert!(!menu.is_selectable(continue_ix));
    assert_eq!(
        menu.tooltip(continue_ix).map(|text| text.as_ref()),
        Some(reason)
    );
    assert!(cx.debug_bounds("git_flow_continue").is_some());
}

#[gpui::test]
fn the_branch_menu_offers_finish_only_for_a_finishable_branch(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let repo = feature_repo(temp.path().into(), facts(true, true), None);
    let (view, cx) = window_with(cx, repo, tracking);
    let menu = |name: &str| PopoverKind::BranchMenu {
        repo_id: REPO,
        target: BranchMenuTarget::local(name.to_owned()),
    };

    let labels = menu_labels(&view, menu(FEATURE), cx);
    assert!(
        labels.contains(&"Finish feature \u{201c}login\u{201d}".to_owned()),
        "{labels:?}"
    );
    let labels = menu_labels(&view, menu("develop"), cx);
    assert!(
        !labels.iter().any(|label| label.starts_with("Finish")),
        "{labels:?}"
    );
}

fn bar_with(
    git_flow: Loadable<Arc<GitFlowSnapshot>>,
    merging: bool,
    cx: &mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &mut VisualTestContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = git_flow;
    if merging {
        repo.merge_commit_message = Loadable::Ready(Some("Merge".to_owned()));
    }
    let (view, cx) = window_with(cx, repo, tracking);
    (temp, view, cx)
}

#[gpui::test]
fn a_paused_finish_takes_the_operation_controls_from_the_merge(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = bar_with(paused(Some(FlowPause::Merge)), true, cx);
    cx.debug_bounds("git_flow_pause_controls")
        .expect("the finish names itself");
    assert!(cx.debug_bounds("git_flow_continue").is_some());
    assert!(cx.debug_bounds("merge_controls").is_none());

    click(cx, "git_flow_abort");
    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::git_flow(
            REPO,
            GitFlowPopoverKind::AbortConfirm
        ))
    );
}

#[gpui::test]
fn a_failed_push_offers_retry_push(cx: &mut gpui::TestAppContext) {
    let (_temp, _view, cx) = bar_with(paused(Some(FlowPause::Push)), false, cx);
    assert!(cx.debug_bounds("git_flow_retry_push").is_some());
    assert!(cx.debug_bounds("git_flow_continue").is_none());
}

#[gpui::test]
fn an_abort_that_stopped_part_way_offers_only_abort(cx: &mut gpui::TestAppContext) {
    let (_temp, _view, cx) = bar_with(aborting(), false, cx);
    assert!(cx.debug_bounds("git_flow_abort").is_some());
    assert!(cx.debug_bounds("git_flow_continue").is_none());
    assert!(cx.debug_bounds("git_flow_retry_push").is_none());
}

#[gpui::test]
fn a_merge_beside_a_failed_push_or_an_unreadable_record_keeps_its_controls(
    cx: &mut gpui::TestAppContext,
) {
    for git_flow in [paused(Some(FlowPause::Push)), unreadable()] {
        let (_temp, _view, cx) = bar_with(git_flow, true, cx);
        assert!(cx.debug_bounds("git_flow_pause_controls").is_some());
        assert!(cx.debug_bounds("merge_controls").is_some());
    }
}

#[gpui::test]
fn a_plain_merge_keeps_its_own_controls(cx: &mut gpui::TestAppContext) {
    let (_temp, _view, cx) = bar_with(classic_snapshot(), true, cx);
    assert!(cx.debug_bounds("merge_controls").is_some());
    assert!(cx.debug_bounds("git_flow_pause_controls").is_none());
}

#[gpui::test]
fn an_unreadable_record_offers_its_discard(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = unreadable();
    let (view, cx) = window_with(cx, repo, tracking);
    assert!(cx.debug_bounds("git_flow_continue").is_none());
    open(&view, GitFlowPopoverKind::AbortConfirm, cx);
    assert!(cx.debug_bounds("git_flow_discard_go").is_some());
    assert!(cx.debug_bounds("git_flow_abort_go").is_none());
}

#[test]
fn the_palette_rows_follow_the_paused_finish() {
    let entry = |command: Command| {
        COMMANDS
            .iter()
            .find(|entry| entry.id == command.id())
            .unwrap()
    };
    assert_eq!(
        entry(Command::FinishGitFlowBranch).needs,
        Needs::GitFlowFinish
    );
    assert_eq!(
        entry(Command::ContinueGitFlow).needs,
        Needs::GitFlowContinue
    );
    assert_eq!(entry(Command::AbortGitFlow).needs, Needs::GitFlowAbort);
    let workdir = std::path::PathBuf::from("/tmp/repo");
    let mut repo = feature_repo(workdir.clone(), facts(true, true), None);
    let context = |repo: &RepoState| PaletteContext {
        has_active_repo: true,
        git_flow_finish_unavailable:
            crate::view::panels::popover::git_flow::availability::finish_unavailable(repo),
        git_flow_continue_unavailable:
            crate::view::panels::popover::git_flow::availability::continue_unavailable(repo),
        git_flow_abort_unavailable:
            crate::view::panels::popover::git_flow::availability::abort_unavailable(repo),
        ..PaletteContext::default()
    };
    let ready = context(&repo);
    assert_eq!(unavailable_reason(Needs::GitFlowFinish, &ready), None);
    assert!(unavailable_reason(Needs::GitFlowContinue, &ready).is_some());
    assert!(unavailable_reason(Needs::GitFlowAbort, &ready).is_some());

    repo.git_flow = paused(Some(FlowPause::Merge));
    let paused_context = context(&repo);
    assert_eq!(
        unavailable_reason(Needs::GitFlowFinish, &paused_context),
        Some("Continue or abort the paused Git Flow command first.")
    );
    assert_eq!(
        unavailable_reason(Needs::GitFlowContinue, &paused_context),
        None
    );
    assert_eq!(
        unavailable_reason(Needs::GitFlowAbort, &paused_context),
        None
    );

    repo.git_flow = aborting();
    let aborting_context = context(&repo);
    assert_eq!(
        unavailable_reason(Needs::GitFlowContinue, &aborting_context),
        Some("An abort stopped part-way. Choose Abort again to finish it.")
    );
    assert_eq!(
        unavailable_reason(Needs::GitFlowAbort, &aborting_context),
        None
    );

    repo.git_flow = unreadable();
    let unreadable_context = context(&repo);
    assert!(unavailable_reason(Needs::GitFlowContinue, &unreadable_context).is_some());
    assert_eq!(
        unavailable_reason(Needs::GitFlowAbort, &unreadable_context),
        None
    );

    let mut develop = RepoState::new_opening(REPO, RepoSpec { workdir });
    develop.head_branch = Loadable::Ready("develop".to_owned());
    develop.git_flow = classic_snapshot();
    assert_eq!(
        unavailable_reason(Needs::GitFlowFinish, &context(&develop)),
        Some("Check out a branch Git Flow finishes first.")
    );
}

#[test]
fn a_failed_push_error_offers_retry_push() {
    let entry = gitcomet_state::model::CommandLogEntry {
        source: gitcomet_state::model::CommandSource::User,
        time: SystemTime::UNIX_EPOCH,
        ok: false,
        kind: gitcomet_state::model::CommandLogKind::GitFlowPushFailed,
        command: "git flow".to_owned(),
        summary: "Git Flow: Finished locally, but the push failed".to_owned(),
        stdout: Arc::from(""),
        stderr: Arc::from(""),
        announce_success: true,
        handled_by_prompt: false,
        failure_id: None,
        hook_operation_id: None,
    };
    let report = ErrorReport::command_failure(REPO, &entry);
    assert_eq!(
        report.actions,
        [ErrorAction::RetryGitFlowPush { repo_id: REPO }]
    );
}

#[gpui::test]
fn no_new_finish_runs_or_opens_while_one_is_paused(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = paused(Some(FlowPause::Merge));
    let (view, cx) = window_with(cx, repo, tracking);
    let labels = menu_labels(
        &view,
        PopoverKind::BranchMenu {
            repo_id: REPO,
            target: BranchMenuTarget::local(FEATURE),
        },
        cx,
    );
    assert!(
        !labels.iter().any(|label| label.starts_with("Finish")),
        "{labels:?}"
    );
    open(&view, finish_kind(), cx);

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.submit_git_flow_finish(window, cx));
        });
    });

    assert!(is_open(&view, cx), "Enter must not run a second finish");
}
