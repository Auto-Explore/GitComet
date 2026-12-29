//! The commit box starting from `commit.template`.
use super::commit_form::{
    LINKED_CHILD, amendable_repo, commit_box_text_of, commit_box_window, linked_repos,
    new_commit_view, parent_message_input_of, set_commit_box_text, staged_repo, submit_commit_box,
    toggle_amend, two_repo_state, with_command_result,
};
use super::*;
use gitcomet_state::model::{RepoId, RepoState};

const REPO: RepoId = RepoId(90);
const TEMPLATE: &str = "{ticket}: \n\nWhy:\n";
const EXPANDED: &str = "ABC-1: \n\nWhy:\n";

fn on_branch(mut repo: RepoState, branch: Option<&str>) -> RepoState {
    repo.head_branch = match branch {
        Some(branch) => Loadable::Ready(branch.into()),
        None => Loadable::Loading,
    };
    repo.head_branch_rev += 1;
    repo
}

fn with_template(mut repo: RepoState, template: Option<&str>) -> RepoState {
    repo.commit_template = template.map(Into::into);
    repo.commit_template_rev += 1;
    repo
}

fn templated(repo: RepoState) -> RepoState {
    with_template(on_branch(repo, Some("feat/ABC-1")), Some(TEMPLATE))
}

fn push(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>, state: Arc<AppState>) {
    cx.update(|_, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
    cx.run_until_parked();
}

fn show(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>, repo: &RepoState) {
    push(cx, view, app_state_with_repo(repo.clone(), repo.id));
}

fn commit_refusal(cx: &mut gpui::VisualTestContext) -> Option<String> {
    crate::kit::test_support::hover_tooltip(cx, "commit_button").map(|text| text.to_string())
}

#[gpui::test]
fn an_empty_box_starts_with_the_template(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    // The template can be read before the branch is.
    let mut repo = with_template(on_branch(staged_repo(REPO.0), None), Some(TEMPLATE));
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), REPO));
    assert_eq!(commit_box_text_of(cx, &view), "");

    repo = on_branch(repo, Some("feat/ABC-1"));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED);
    let refusal = Some("Edit the commit template first.".to_string());
    assert_eq!(commit_refusal(cx), refusal);
    set_commit_box_text(cx, &view, "\nABC-1: \n\nWhy:\n\n");
    assert_eq!(commit_refusal(cx), refusal, "only whitespace was edited");
    set_commit_box_text(cx, &view, "ABC-1: fix\n\nWhy:\n");
    assert_ne!(commit_refusal(cx), refusal);

    submit_commit_box(cx, &view);
    repo = with_command_result(&repo, "Commit", true);
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED, "after a commit");
}

#[gpui::test]
fn the_box_follows_the_branch_until_the_user_writes(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let mut repo = templated(staged_repo(REPO.0));
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), REPO));

    for (branch, expected) in [
        ("fix/42", "42: \n\nWhy:\n"),
        ("HEAD", "\n\nWhy:\n"),
        ("feat/ABC-1", EXPANDED),
    ] {
        repo = on_branch(repo, Some(branch));
        show(cx, &view, &repo);
        assert_eq!(commit_box_text_of(cx, &view), expected, "on {branch}");
    }
    repo = with_template(on_branch(repo, Some("HEAD")), Some("{branch}: New"));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "New", "HEAD is no branch");
    repo = with_template(on_branch(repo, Some("feat/ABC-1")), Some("New"));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "New");

    // An emptied box stays empty over a reload, which reads the branch again.
    set_commit_box_text(cx, &view, "");
    for branch in [None, Some("feat/ABC-1")] {
        repo = on_branch(repo, branch);
        show(cx, &view, &repo);
        assert_eq!(commit_box_text_of(cx, &view), "");
    }

    set_commit_box_text(cx, &view, "mine");
    repo = with_template(on_branch(repo, Some("fix/42")), Some(TEMPLATE));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "mine");
}

#[gpui::test]
fn an_untouched_template_is_no_draft(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let first = templated(staged_repo(REPO.0));
    let second = with_template(on_branch(staged_repo(91), Some("main")), Some("Second"));
    let state = |active| two_repo_state(first.clone(), second.clone(), active);
    commit_box_window(cx, &view, state(REPO));
    push(cx, &view, state(second.id));
    assert_eq!(commit_box_text_of(cx, &view), "Second");
    let kept = cx.update(|_, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_message_drafts.len()
    });
    assert_eq!(kept, 0);

    set_commit_box_text(cx, &view, "typed");
    push(cx, &view, state(REPO));
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED);
    push(cx, &view, state(second.id));
    assert_eq!(commit_box_text_of(cx, &view), "typed");
}

#[gpui::test]
fn prepared_messages_replace_an_untouched_template(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let mut repo = templated(staged_repo(REPO.0));
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), REPO));
    repo.suggested_commit_message = Some("Revert \"x\"".into());
    repo.suggested_commit_message_rev += 1;
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "Revert \"x\"");

    repo.suggested_commit_message = None;
    repo.suggested_commit_message_rev += 1;
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED);

    repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'x'".into()));
    repo.merge_message_rev += 1;
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "Merge branch 'x'");
}

/// A repository can finish loading before its window is built, and a second
/// window opens on one that has.
#[gpui::test]
fn a_new_window_starts_from_what_is_already_loaded(cx: &mut gpui::TestAppContext) {
    let mut merging = templated(staged_repo(REPO.0));
    merging.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".into()));
    for (repo, expected) in [
        (templated(staged_repo(REPO.0)), EXPANDED),
        (merging, "Merge branch 'topic'"),
    ] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        store.replace_snapshot_for_test(app_state_with_repo(repo.clone(), REPO));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        assert_eq!(commit_box_text_of(cx, &view), expected);
        show(cx, &view, &repo);
        assert_eq!(commit_box_text_of(cx, &view), expected, "after a snapshot");
    }
}

#[gpui::test]
fn entering_a_merging_tab_shows_its_message_unless_a_draft_waits(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let first = staged_repo(REPO.0);
    let mut second = templated(staged_repo(91));
    second.merge_commit_message = Loadable::Ready(Some("Merge branch 'x'".into()));
    let state = |active| two_repo_state(first.clone(), second.clone(), active);
    commit_box_window(cx, &view, state(REPO));
    push(cx, &view, state(second.id));
    assert_eq!(commit_box_text_of(cx, &view), "Merge branch 'x'");

    set_commit_box_text(cx, &view, "typed");
    push(cx, &view, state(REPO));
    push(cx, &view, state(second.id));
    assert_eq!(commit_box_text_of(cx, &view), "typed");
}

#[gpui::test]
fn amend_over_an_untouched_template_starts_over_with_the_current_one(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = new_commit_view(cx);
    let mut repo = templated(amendable_repo(REPO.0));
    let other = staged_repo(91);
    commit_box_window(cx, &view, app_state_with_repo(repo.clone(), REPO));
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED);
    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");

    // HEAD's message is a real one, also where it reads like the template.
    repo = with_template(repo, Some("head subject"));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");
    assert_ne!(
        commit_refusal(cx).as_deref(),
        Some("Edit the commit template first.")
    );

    toggle_amend(cx, &view);
    assert_eq!(commit_box_text_of(cx, &view), "head subject");
    assert_eq!(
        commit_refusal(cx).as_deref(),
        Some("Edit the commit template first.")
    );

    // Leaving with Amend on keeps neither HEAD's message nor the template.
    toggle_amend(cx, &view);
    assert_ne!(
        commit_refusal(cx).as_deref(),
        Some("Edit the commit template first."),
        "HEAD's message replaced the template it equals"
    );
    // Clearing HEAD's message to write another is no request for the template.
    set_commit_box_text(cx, &view, "");
    repo = with_template(repo, Some("New"));
    show(cx, &view, &repo);
    assert_eq!(commit_box_text_of(cx, &view), "");
    push(
        cx,
        &view,
        two_repo_state(repo.clone(), other.clone(), other.id),
    );
    repo = with_template(repo, Some("Newer"));
    push(cx, &view, two_repo_state(repo, other, REPO));
    assert_eq!(commit_box_text_of(cx, &view), "Newer");
}

#[gpui::test]
fn a_submodules_parent_message_ignores_an_untouched_template(cx: &mut gpui::TestAppContext) {
    let (view, cx) = new_commit_view(cx);
    let (parent, child) = linked_repos();
    let state = two_repo_state(parent, templated(child), LINKED_CHILD);
    commit_box_window(cx, &view, state);
    crate::view::test_support::redraw(cx);
    assert_eq!(commit_box_text_of(cx, &view), EXPANDED);
    let (_, unwritten) = parent_message_input_of(cx, &view);
    assert_eq!(unwritten, "Update vendor/lib");

    set_commit_box_text(cx, &view, "ABC-1: tides");
    crate::view::test_support::redraw(cx);
    let (_, written) = parent_message_input_of(cx, &view);
    assert_eq!(written, "Update vendor/lib: ABC-1: tides");
}
