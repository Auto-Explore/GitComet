use super::*;
use crate::test_support::git;
use crate::view::default_branch_push::{CommitSubmission, DefaultBranchPushPrompt};
use crate::view::panels::tests::shortcuts::{apply_state, wait_until};
use crate::view::test_support::{drain_store_worker, popover_kind, redraw, repo_ops_rev};
use gitcomet_core::domain::{Branch, CommitId, Remote, Upstream};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_state::model::{
    Loadable, RepoId, RepoState, RepositoryPreferencesSnapshot, SharedRepositoryPreferences,
};

const REPO: RepoId = RepoId(90);

fn with_upstream(repo: &mut RepoState, local: &str, target: &str) {
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready(local.into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: local.into(),
        target: CommitId("1".repeat(40).into()),
        upstream: Some(Upstream {
            remote: "fork".into(),
            branch: target.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "fork".into(),
        url: None,
        default_branch: Some(target.into()),
    }]));
}

fn shortcut(view: &CommitView, cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.details_pane.update(cx, |pane, cx| {
                let focus = pane.commit_message_editor.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
                assert!(pane.handle_commit_submit_shortcut(true, window, cx));
            });
        });
    });
    cx.run_until_parked();
    redraw(cx);
}

fn prompt(view: &CommitView, cx: &mut gpui::VisualTestContext) -> CommitSubmission {
    cx.run_until_parked();
    redraw(cx);
    let kind = cx.update(|_, app| popover_kind(view.read(app), app));
    let Some(PopoverKind::DefaultBranchPushConfirm { prompt, .. }) = &kind else {
        panic!("expected push confirmation, got {kind:?}")
    };
    let DefaultBranchPushPrompt::Commit(submission) = prompt.as_ref() else {
        panic!("expected Commit & Push")
    };
    submission.clone()
}

#[gpui::test]
fn cancel_precedes_shelving_and_leaves_the_message_and_staging_alone(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = new_commit_view(cx);
    let mut repo = staged_repo_with_dirty_submodule(REPO.0);
    with_upstream(&mut repo, "feat/login", "stable");
    apply_state(cx, &view, app_state_with_repo(repo, REPO));
    set_commit_box_text(cx, &view, "ship this\n\nbody");
    let before = repo_ops_rev(&view, cx, REPO);
    shortcut(&view, cx);
    let question = leave_behind_prompt(cx, &view).unwrap();
    assert!(question.push_after_commit);
    click_leave_behind_answer(cx, "submodule_leave_behind_shelve");
    let submission = prompt(&view, cx);
    assert_eq!(submission.shelve.unwrap().paths, question.submodules);
    click_leave_behind_answer(cx, "default_branch_push_cancel");
    drain_store_worker(&view, cx);
    assert_eq!(repo_ops_rev(&view, cx, REPO), before);
    assert_eq!(commit_box_text_of(cx, &view), "ship this\n\nbody");
}

#[gpui::test]
fn linked_commit_lists_both_destinations_and_cancels_both_commits(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (mut parent, mut child) = linked_repos();
    with_upstream(&mut child, "fix/lib", "next");
    with_upstream(&mut parent, "fix/app", "release/app");
    apply_state(cx, &view, two_repo_state(parent, child, LINKED_CHILD));
    set_commit_box_text(cx, &view, "Fix it");
    set_parent_message(cx, &view, "Update the library");
    let before = [LINKED_CHILD, LINKED_PARENT].map(|id| repo_ops_rev(&view, cx, id));
    shortcut(&view, cx);
    let submission = prompt(&view, cx);
    let plan = submission.request.push_plan.unwrap();
    let warnings: Vec<_> = plan
        .warnings()
        .map(|(id, push)| (id, push.destination.branch.as_str()))
        .collect();
    assert_eq!(
        warnings,
        [(LINKED_CHILD, "next"), (LINKED_PARENT, "release/app")]
    );
    click_leave_behind_answer(cx, "default_branch_push_cancel");
    drain_store_worker(&view, cx);
    assert_eq!(
        [LINKED_CHILD, LINKED_PARENT].map(|id| repo_ops_rev(&view, cx, id)),
        before
    );
    assert_eq!(commit_box_text_of(cx, &view), "Fix it");
    assert_eq!(parent_message_input_of(cx, &view).0, "Update the library");

    click_leave_behind_answer(cx, "record_in_parent_toggle");
    shortcut(&view, cx);
    let direct = prompt(&view, cx);
    assert!(direct.parent_message.is_none());
    let plan = direct.request.push_plan.unwrap();
    assert!(plan.parent.is_none());
    assert_eq!(plan.warnings().next().unwrap().0, LINKED_CHILD);
    click_leave_behind_answer(cx, "default_branch_push_cancel");
}

#[gpui::test]
fn disabling_the_child_warning_keeps_the_parent_confirmation(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (mut parent, mut child) = linked_repos();
    with_upstream(&mut child, "fix/lib", "next");
    with_upstream(&mut parent, "fix/app", "release/app");
    child.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: child.repository_key(),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            warn_on_default_branch_push: false,
            ..Default::default()
        }),
    });
    apply_state(cx, &view, two_repo_state(parent, child, LINKED_CHILD));
    set_commit_box_text(cx, &view, "Fix it");
    shortcut(&view, cx);
    assert!(cx.debug_bounds("default_branch_push_warning").is_none());
    let plan = prompt(&view, cx).request.push_plan.unwrap();
    assert_eq!(
        plan.warnings().map(|(id, _)| id).collect::<Vec<_>>(),
        [LINKED_PARENT]
    );
    click_leave_behind_answer(cx, "default_branch_push_cancel");
    assert_eq!(commit_box_text_of(cx, &view), "Fix it");
}

#[gpui::test]
fn approval_cannot_commit_a_subsequently_edited_draft(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let mut repo = staged_repo(REPO.0);
    with_upstream(&mut repo, "feat/login", "stable");
    apply_state(cx, &view, app_state_with_repo(repo, REPO));
    set_commit_box_text(cx, &view, "original");
    let before = repo_ops_rev(&view, cx, REPO);
    shortcut(&view, cx);
    let submission = prompt(&view, cx);
    assert_eq!(submission.request.message, "original");
    set_commit_box_text(cx, &view, "edited");
    click_leave_behind_answer(cx, "default_branch_push_go");
    drain_store_worker(&view, cx);
    assert_eq!(repo_ops_rev(&view, cx, REPO), before);
    assert_eq!(commit_box_text_of(cx, &view), "edited");
}

#[gpui::test]
fn cancel_then_confirm_commit_and_push_against_a_local_remote(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("checkout");
    let remote = dir.path().join("remote.git");
    git(dir.path(), &["init", "--bare", "-b", "trunk", "remote.git"]);
    git(dir.path(), &["init", "-b", "trunk", "checkout"]);
    gitcomet_core::test_support::git_fixture::append_config(
        &work,
        &[
            ("user.name", "Test"),
            ("user.email", "user@example.test"),
            ("commit.gpgsign", "false"),
        ],
    );
    git(&work, &["commit", "--allow-empty", "-m", "seed"]);
    git(&work, &["remote", "add", "team", remote.to_str().unwrap()]);
    git(&work, &["push", "team", "trunk"]);
    git(&work, &["remote", "set-head", "team", "trunk"]);
    git(
        &work,
        &["switch", "-c", "feat/one", "--track", "team/trunk"],
    );
    std::fs::write(work.join("file"), "first change").unwrap();
    git(&work, &["add", "file"]);
    let head = |path: &Path| git(path, &["rev-parse", "HEAD"]);
    let original = head(&work);
    let index = || git(&work, &["diff", "--cached", "--name-only"]);
    let staged = index();
    let backend = gitcomet_git_gix::GixBackend.open(&work).unwrap();
    let token = CancellationToken::new();
    let mut repo = opening_repo_state(REPO, &work);
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready(backend.current_branch(&token).unwrap());
    repo.branches = Loadable::Ready(Arc::new(backend.list_branches(&token).unwrap()));
    let listing = backend.list_remotes_with_push_destinations(&token).unwrap();
    repo.remotes = Loadable::Ready(Arc::new(listing.remotes));
    repo.push_destinations = Arc::new(listing.push_destinations);
    let status = backend.status(&token).unwrap();
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (view, cx) = new_commit_view(cx);
    let store = cx.update(|_, app| view.read(app).store.clone());
    store.disable_repo_monitors_for_test();
    apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    set_commit_box_text(cx, &view, "Login change");
    redraw(cx);
    click_leave_behind_answer(cx, "commit_and_push_button");
    let submission = prompt(&view, cx);
    let plan = submission.request.push_plan.unwrap();
    assert_eq!(
        plan.warnings().next().unwrap().1.destination.branch,
        "trunk"
    );
    click_leave_behind_answer(cx, "default_branch_push_cancel");
    drain_store_worker(&view, cx);
    assert_eq!(head(&work), original);
    assert_eq!(head(&remote), original);
    assert!(!staged.is_empty());
    assert_eq!(index(), staged);
    assert_eq!(commit_box_text_of(cx, &view), "Login change");

    shortcut(&view, cx);
    prompt(&view, cx);
    click_leave_behind_answer(cx, "default_branch_push_go");
    wait_until(cx, "the push after commit", |_| {
        let snapshot = store.snapshot();
        let feedback = &snapshot.repos[0].feedback;
        assert!(feedback.last_error.is_none(), "{:?}", feedback.last_error);
        feedback
            .command_log
            .iter()
            .any(|entry| entry.summary.starts_with("Push after commit"))
    });
    assert_ne!(head(&work), original);
    assert_eq!(head(&work), head(&remote));
    assert_eq!(git(&work, &["rev-parse", "HEAD^"]), original);
    assert!(index().is_empty());
}
