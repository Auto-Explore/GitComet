use super::branch::{TrackingRepo, click_debug_selector as click, wait_until};
use super::*;
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{Branch, CommitId, Remote, RemoteBranch, RepoSpec, Upstream};
use gitcomet_state::model::{
    AppState, Loadable, RepoState, RepositoryPreferencesSnapshot, SharedRepositoryPreferences,
};
use gitcomet_state::msg::BranchOp;

const REPO: RepoId = RepoId(1);
const CONFIRM: &str = "default_branch_push_go";
const CANCEL: &str = "default_branch_push_cancel";
const LOCAL: &str = "feat/login";
const TARGET: &str = "release/stable";
const REMOTE: &str = "team";

fn oid(digit: char) -> CommitId {
    CommitId(Arc::from(digit.to_string().repeat(40)))
}

fn tracked_branch(name: &str) -> Branch {
    Branch {
        name: name.into(),
        target: oid('2'),
        upstream: Some(Upstream {
            remote: REMOTE.into(),
            branch: TARGET.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn state() -> AppState {
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/example".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready(LOCAL.into());
    repo.branches = Loadable::Ready(Arc::new(vec![
        tracked_branch(LOCAL),
        tracked_branch("other"),
    ]));
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: REMOTE.into(),
        url: Some("example".into()),
        default_branch: Some(TARGET.into()),
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: REMOTE.into(),
        name: TARGET.into(),
        target: oid('1'),
    }]));
    AppState {
        repos: vec![repo],
        active_repo: Some(REPO),
        ..AppState::test_default()
    }
}

fn disabled(repo: &mut RepoState) {
    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: repo.repository_key(),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            warn_on_default_branch_push: false,
            ..Default::default()
        }),
    });
}

struct Fixture {
    view: gpui::Entity<GitCometView>,
    tracking: Arc<TrackingRepo>,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(
        cx: &mut gpui::TestAppContext,
        mut state: AppState,
    ) -> (Self, &mut gpui::VisualTestContext) {
        let temp = tempfile::tempdir().unwrap();
        let workdir = temp.path().to_path_buf();
        state.repos[0].spec.workdir = workdir.clone();
        let tracking = Arc::new(TrackingRepo::new(workdir));
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            view.update(app, |view, cx| {
                let state = Arc::new(state);
                view.store.replace_snapshot_for_test(state.clone());
                view.store.insert_repo_for_test(REPO, tracking.clone());
                push_test_state(view, state, cx);
            });
            let _ = window.draw(app);
        });
        redraw(cx);
        (
            Self {
                view,
                tracking,
                _temp: temp,
            },
            cx,
        )
    }

    fn command(&self, cx: &mut gpui::VisualTestContext, id: &str) {
        cx.update(|window, app| {
            self.view
                .update(app, |view, cx| view.execute_command(id, Some(window), cx));
        });
        redraw(cx);
    }

    fn menu(&self, cx: &mut gpui::VisualTestContext, action: ContextMenuAction) {
        cx.update(|window, app| {
            self.view
                .read(app)
                .popover_host
                .clone()
                .update(app, |host, cx| {
                    host.context_menu_activate_action(action, window, cx);
                });
        });
        redraw(cx);
    }

    fn expect_prompt(&self, cx: &mut gpui::VisualTestContext, local: &str) -> String {
        redraw(cx);
        assert!(cx.debug_bounds(CONFIRM).is_some());
        assert!(self.tracking.actions().is_empty());
        cx.update(|_, app| {
            let host = self.view.read(app).popover_host.read(app);
            let Some(PopoverKind::DefaultBranchPushConfirm {
                repo_id: REPO,
                prompt,
            }) = &host.popover
            else {
                panic!("expected confirmation")
            };
            let crate::view::default_branch_push::DefaultBranchPushPrompt::Push(prompt) =
                prompt.as_ref()
            else {
                panic!("expected a direct push")
            };
            assert_eq!(prompt.branch(), TARGET);
            let text = prompt.description();
            assert!(
                text.contains(local)
                    && text.contains("team/release/stable")
                    && text.contains("default branch"),
                "{text}"
            );
            text
        })
    }

    fn expect_one(&self, action: String) {
        wait_until("exactly one push to run", || {
            !self.tracking.actions().is_empty()
        });
        assert_eq!(self.tracking.actions(), [action]);
    }
}

#[gpui::test]
fn toolbar_cancel_menu_escape_then_palette_confirm(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, state());
    click(cx, "default_branch_push_warning");
    fixture.expect_prompt(cx, LOCAL);
    click(cx, CANCEL);
    redraw(cx);
    assert!(cx.debug_bounds(CONFIRM).is_none());
    fixture.menu(cx, ContextMenuAction::Push { repo_id: REPO });
    fixture.expect_prompt(cx, LOCAL);
    simulate_key_press(cx, "escape");
    redraw(cx);
    assert!(cx.debug_bounds(CONFIRM).is_none());
    fixture.command(cx, "push");
    fixture.expect_prompt(cx, LOCAL);
    click(cx, CONFIRM);
    fixture.expect_one(format!(
        "push-head:{LOCAL}:{REMOTE}/{TARGET}:{}:set=false:check-default=false",
        oid('2')
    ));
}

#[gpui::test]
fn confirmed_tag_push_preserves_the_mode(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, state());
    fixture.command(cx, "push-with-all-tags");
    assert!(fixture.expect_prompt(cx, LOCAL).contains("all local tags"));
    click(cx, CANCEL);
    fixture.menu(
        cx,
        ContextMenuAction::PushWithTags {
            repo_id: REPO,
            mode: gitcomet_core::tag_push::TagPushMode::FollowAnnotated,
        },
    );
    assert!(fixture.expect_prompt(cx, LOCAL).contains("annotated tags"));
    click(cx, CONFIRM);
    fixture.expect_one(format!(
        "push-tags:--follow-tags:{REMOTE}/{TARGET}:{}:set=false:check-default=false",
        oid('2')
    ));
}

#[gpui::test]
fn named_push_uses_the_selected_branch_and_partial_push_keeps_its_commit(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = state();
    let mut request = crate::view::branch_ops::push_branch(&state.repos[0], "other").unwrap();
    if let Loadable::Ready(branches) = &mut state.repos[0].branches {
        Arc::make_mut(branches)[0].upstream = None;
    }
    let (fixture, cx) = Fixture::new(cx, state);
    assert!(cx.debug_bounds("default_branch_push_warning").is_none());
    fixture.command(cx, "push-branch");
    cx.update(|window, app| {
        fixture
            .view
            .read(app)
            .popover_host
            .clone()
            .update(app, |host, cx| {
                host.handle_inline_branch_picker_select("other".to_string(), REPO, window, cx);
            });
    });
    fixture.expect_prompt(cx, "other");
    click(cx, CANCEL);
    request.new_tip = oid('a');
    fixture.menu(
        cx,
        ContextMenuAction::BranchOp {
            repo_id: REPO,
            op: Some(BranchOp::Push(request)),
        },
    );
    assert!(fixture.expect_prompt(cx, "other").contains("aaaaaaa"));
    click(cx, CONFIRM);
    fixture.expect_one(format!(
        "push:other:{REMOTE}/{TARGET}:{}:check-default=false",
        oid('a')
    ));
}

#[gpui::test]
fn force_push_uses_one_dialog_with_the_original_lease(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, state());
    fixture.command(cx, "force-push");
    assert!(
        cx.debug_bounds("force_push_default_branch_warning")
            .is_some()
    );
    assert!(cx.debug_bounds(CONFIRM).is_none());
    click(cx, "force_push_go");
    fixture.expect_one(format!(
        "force-push:{REMOTE}/{TARGET}:{}:check-default=false",
        oid('1')
    ));
}

#[gpui::test]
fn a_new_default_requires_a_fresh_force_warning_before_dispatch(cx: &mut gpui::TestAppContext) {
    let mut state = state();
    let repo = &mut state.repos[0];
    let remotes = repo.remotes.clone();
    if let Loadable::Ready(current) = &mut repo.remotes {
        Arc::make_mut(current)[0].default_branch = None;
    }
    let (fixture, cx) = Fixture::new(cx, state);
    fixture.command(cx, "force-push");
    assert!(
        cx.debug_bounds("force_push_default_branch_warning")
            .is_none()
    );
    let store = cx.update(|_, app| fixture.view.read(app).store.clone());
    let mut updated = store.snapshot().as_ref().clone();
    updated.repos[0].remotes = remotes;
    store.replace_snapshot_for_test(Arc::new(updated));
    click(cx, "force_push_go");
    crate::view::test_support::drain_store_worker(&fixture.view, cx);
    assert!(fixture.tracking.actions().is_empty());
}

#[gpui::test]
fn disabling_the_warning_keeps_the_force_lease_and_skips_plain_confirmation(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = state();
    disabled(&mut state.repos[0]);
    let (fixture, cx) = Fixture::new(cx, state);
    fixture.command(cx, "force-push");
    assert!(
        cx.debug_bounds("force_push_default_branch_warning")
            .is_none()
    );
    assert!(cx.debug_bounds("force_push_go").is_some());
    click(cx, "force_push_cancel");
    fixture.command(cx, "push");
    assert!(cx.debug_bounds(CONFIRM).is_none());
    fixture.expect_one("push".into());
}

#[gpui::test]
fn first_push_checks_the_typed_destination_and_keeps_tags(cx: &mut gpui::TestAppContext) {
    let mut state = state();
    if let Loadable::Ready(branches) = &mut state.repos[0].branches {
        Arc::make_mut(branches)[0].upstream = None;
    }
    let (fixture, cx) = Fixture::new(cx, state);
    for command in ["push", "push-with-all-tags"] {
        fixture.command(cx, command);
        cx.update(|_, app| {
            let input = fixture
                .view
                .read(app)
                .popover_host
                .read(app)
                .push_upstream_branch_input
                .clone();
            input.update(app, |input, cx| input.set_text(TARGET, cx));
        });
        redraw(cx);
        click(cx, "push_upstream_go");
        fixture.expect_prompt(cx, LOCAL);
        if command == "push" {
            click(cx, CANCEL);
        }
    }
    click(cx, CONFIRM);
    fixture.expect_one(format!(
        "push-tags:--tags:{REMOTE}/{TARGET}:{}:set=true:check-default=false",
        oid('2')
    ));
}

#[test]
fn approval_is_limited_to_the_opening_source_and_destination() {
    let original = state();
    let prompt = crate::view::default_branch_push::PushConfirmation::for_push(
        &original.repos[0],
        &Msg::Push { repo_id: REPO },
    )
    .unwrap();
    let accepts = |state: &AppState| prompt.confirmed_message(state, REPO).is_some();
    assert!(accepts(&original));
    assert!(!accepts(&state()));
    let mut changed = original.clone();
    changed.active_repo = None;
    assert!(!accepts(&changed));
    let mut changed = original.clone();
    changed.repos[0].head_branch = Loadable::Ready("other".into());
    assert!(!accepts(&changed));
    let mut changed = original.clone();
    if let Loadable::Ready(branches) = &mut changed.repos[0].branches {
        Arc::make_mut(branches)[0].target = oid('3');
    }
    assert!(!accepts(&changed));
    let mut changed = original.clone();
    if let Loadable::Ready(branches) = &mut changed.repos[0].branches {
        Arc::make_mut(branches)[0].upstream.as_mut().unwrap().branch = "stable".into();
    }
    assert!(!accepts(&changed));
    let mut changed = original.clone();
    Arc::make_mut(&mut changed.repos[0].push_destinations).insert(
        REMOTE.into(),
        gitcomet_core::tag_push::PushDestinations::from_urls(["other"]),
    );
    assert!(!accepts(&changed));
    let mut changed = original.clone();
    changed.repos[0].remotes = Loadable::NotLoaded;
    assert!(!accepts(&changed));
}

#[gpui::test]
fn same_name_as_the_remote_default_pushes_immediately(cx: &mut gpui::TestAppContext) {
    let mut state = state();
    let repo = &mut state.repos[0];
    repo.head_branch = Loadable::Ready(TARGET.into());
    repo.branches = Loadable::Ready(Arc::new(vec![tracked_branch(TARGET)]));
    let (fixture, cx) = Fixture::new(cx, state);
    assert!(cx.debug_bounds("default_branch_push_warning").is_none());
    click(cx, "push_main");
    fixture.expect_one(format!(
        "push-head:{TARGET}:{REMOTE}/{TARGET}:current:set=false:check-default=false"
    ));
    assert!(cx.debug_bounds(CONFIRM).is_none());
}

#[gpui::test]
fn no_recorded_default_allows_a_different_name(cx: &mut gpui::TestAppContext) {
    for (command, expected) in [
        (
            "push",
            format!("push-head:{LOCAL}:{REMOTE}/{TARGET}:current:set=false"),
        ),
        (
            "push-with-all-tags",
            format!("push-tags:--tags:{REMOTE}/{TARGET}:{}:set=false", oid('2')),
        ),
        (
            "force-push",
            format!("force-push:{REMOTE}/{TARGET}:{}", oid('1')),
        ),
    ] {
        let mut state = state();
        if let Loadable::Ready(remotes) = &mut state.repos[0].remotes {
            Arc::make_mut(remotes)[0].default_branch = None;
        }
        let (fixture, cx) = Fixture::new(cx, state);
        fixture.command(cx, command);
        assert!(cx.debug_bounds(CONFIRM).is_none());
        if command == "force-push" {
            assert!(
                cx.debug_bounds("force_push_default_branch_warning")
                    .is_none()
            );
            click(cx, "force_push_go");
        }
        fixture.expect_one(format!("{expected}:check-default=true"));
    }
}

#[gpui::test]
fn push_reads_the_latest_recorded_default_and_rechecks_before_approval(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = state();
    state.repos[0].remotes = Loadable::Loading;
    let (fixture, cx) = Fixture::new(cx, state);
    assert!(cx.debug_bounds("default_branch_push_warning").is_none());
    let store = cx.update(|_, app| fixture.view.read(app).store.clone());
    let mut updated = store.snapshot().as_ref().clone();
    updated.repos[0].remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: REMOTE.into(),
        url: Some("example".into()),
        default_branch: Some(TARGET.into()),
    }]));
    store.replace_snapshot_for_test(Arc::new(updated.clone()));
    fixture.command(cx, "push");
    fixture.expect_prompt(cx, LOCAL);
    updated.repos[0].head_branch = Loadable::Ready("other".into());
    store.replace_snapshot_for_test(Arc::new(updated));
    click(cx, CONFIRM);
    crate::view::test_support::drain_store_worker(&fixture.view, cx);
    assert!(fixture.tracking.actions().is_empty());
}

/// The command and the toolbar button both reach the push from inside the
/// root view's own update, so the warning toast must not update the root
/// again before that update ends.
#[gpui::test]
fn a_push_from_the_root_view_warns_when_the_branch_changed_underneath(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = state();
    disabled(&mut state.repos[0]);
    let (fixture, cx) = Fixture::new(cx, state);
    let store = cx.update(|_, app| fixture.view.read(app).store.clone());
    let mut updated = store.snapshot().as_ref().clone();
    updated.repos[0].head_branch = Loadable::Ready("other".into());
    store.replace_snapshot_for_test(Arc::new(updated));
    let warnings = |cx: &mut gpui::VisualTestContext, expected: &str| {
        cx.update(|_, app| {
            let toasts = fixture.view.read(app).toast_host.read(app);
            toasts
                .toasts_for_tests(app)
                .into_iter()
                .filter(|(_, text)| text == expected)
                .count()
        })
    };
    let push = "The branch or destination changed. Open Push again to confirm.";

    fixture.command(cx, "push");
    assert_eq!(warnings(cx, push), 1);
    click(cx, "push_main");
    assert_eq!(warnings(cx, push), 2);
    fixture.command(cx, "push-with-all-tags");
    assert_eq!(
        warnings(
            cx,
            "The branch or destination changed. Reopen Push with tags."
        ),
        1
    );
    crate::view::test_support::drain_store_worker(&fixture.view, cx);
    assert!(fixture.tracking.actions().is_empty());
}
