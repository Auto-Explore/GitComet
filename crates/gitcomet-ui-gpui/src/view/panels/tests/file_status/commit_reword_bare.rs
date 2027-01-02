//! Editing a commit's message in a bare repository. Others fetch its branches
//! as they are, with no push in between, so the editor names what the update
//! rewrites and takes a second submit.

use super::*;
use gitcomet_core::domain::{CommitId, RepositoryMode};
use gitcomet_core::squash::FirstParentPosition;
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::Msg;
use std::time::{Duration, Instant};

const REPO_ID: RepoId = RepoId(72);

/// `rewordable_repo` as a bare repository whose Git edits messages in place,
/// showing `selected`. Its HEAD is detached, as in `rewordable_repo`.
fn bare_repo(selected: &str) -> RepoState {
    let mut repo = rewordable_repo(REPO_ID, selected, "Subject", false);
    repo.repository_mode = Some(RepositoryMode::Bare);
    repo.head_commit = Some(reword_commit_id(REWORD_HEAD_SHA));
    repo.head_branch = Loadable::Ready("HEAD".into());
    repo.reword.in_place = true;
    repo.prepare_commit_reword_position_for_test();
    repo
}

/// [`bare_repo`] with HEAD on `branch`, which has no upstream.
fn bare_repo_on(branch: &str, selected: &str) -> RepoState {
    let mut repo = bare_repo(selected);
    repo.detached_head_commit = None;
    repo.head_branch = Loadable::Ready(branch.into());
    repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: branch.into(),
        target: reword_commit_id(REWORD_HEAD_SHA),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.prepare_commit_reword_position_for_test();
    repo
}

fn availability(repo: &RepoState) -> crate::view::panels::CommitRewordAvailability {
    let Loadable::Ready(details) = &repo.history_state.commit_details else {
        unreachable!()
    };
    crate::view::panels::commit_reword_availability(repo, details)
}

#[test]
fn a_bare_repository_names_what_a_message_edit_rewrites() {
    // No upstream has the commit, and the branch is still rewritten for
    // everyone who fetches it.
    let on_main = availability(&bare_repo_on("main", REWORD_OLDER_SHA));
    assert_eq!(on_main.blocker, None);
    assert_eq!(on_main.published_on, None);
    assert_eq!(on_main.rewrites_in_bare.as_deref(), Some("main"));
    assert!(on_main.asks_to_confirm());
    assert!(
        crate::view::panels::bare_rewrite_warning("main").contains("rewrites main here"),
        "the warning names the branch"
    );

    // HEAD's own commit is no exception: nothing is amended without a
    // working tree.
    let head = availability(&bare_repo_on("main", REWORD_HEAD_SHA));
    assert_eq!(head.rewrites_in_bare.as_deref(), Some("main"));

    // Detached, HEAD itself is what moves.
    let detached = availability(&bare_repo(REWORD_OLDER_SHA));
    assert_eq!(detached.rewrites_in_bare.as_deref(), Some("HEAD"));

    // An upstream that has the commit adds its own warning.
    let mut tracking = bare_repo_on("main", REWORD_OLDER_SHA);
    tracking.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: "main".into(),
        target: reword_commit_id(REWORD_HEAD_SHA),
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        divergence: Some(gitcomet_core::domain::UpstreamDivergence {
            ahead: 0,
            behind: 0,
        }),
        publication: Default::default(),
        committed_at: None,
    }]));
    let tracking = availability(&tracking);
    assert_eq!(tracking.published_on.as_deref(), Some("origin/main"));
    assert_eq!(tracking.rewrites_in_bare.as_deref(), Some("main"));

    // Where the edit is refused there is nothing to confirm.
    let mut refused = bare_repo_on("main", REWORD_OLDER_SHA);
    refused.reword.in_place = false;
    let refused = availability(&refused);
    assert!(refused.blocker.is_some());
    assert!(!refused.asks_to_confirm());

    // With a working tree the branch changes for nobody else until a push.
    let mut working_tree = bare_repo_on("main", REWORD_OLDER_SHA);
    working_tree.repository_mode = Some(RepositoryMode::WorkingTree);
    let working_tree = availability(&working_tree);
    assert_eq!(working_tree.blocker, None);
    assert!(!working_tree.asks_to_confirm());
}

/// What the draft's pending confirmation says it rewrites in the bare
/// repository, if a first submit asked.
fn asked_to_rewrite(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> Option<String> {
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_reword
            .as_ref()
            .and_then(|draft| draft.confirming.as_ref())
            .and_then(|asked| asked.rewrites_in_bare.clone())
    })
}

fn submitting(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
) -> bool {
    cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        pane.commit_reword
            .as_ref()
            .is_some_and(|draft| draft.submitting.is_some())
    })
}

fn type_message(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<crate::view::GitCometView>,
    message: &str,
) {
    cx.update(|window, app| {
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.commit_reword_message_editor
                .update(cx, |input, cx| input.set_text(message, cx));
        });
        let _ = window.draw(app);
    });
}

#[gpui::test]
fn a_bare_branch_without_an_upstream_asks_before_it_is_rewritten(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = crate::view::GitCometView::open_test_window(cx, store, events);
    show_rewordable_commit(cx, &view, bare_repo_on("main", REWORD_OLDER_SHA));
    open_commit_reword_from_menu(cx);
    assert!(
        cx.debug_bounds("commit_reword_bare_warning").is_some(),
        "the editor says that the bare repository's branch is rewritten"
    );
    assert!(
        cx.debug_bounds("commit_reword_published_warning").is_none(),
        "a branch without an upstream is not published"
    );
    type_message(cx, &view, "Better subject");

    // One click only asks, and names the branch.
    let ops_rev_before = crate::view::test_support::repo_ops_rev(&view, cx, REPO_ID);
    click_selector(cx, "commit_reword_update");
    assert!(!submitting(cx, &view));
    assert_eq!(asked_to_rewrite(cx, &view).as_deref(), Some("main"));
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(
        crate::view::test_support::repo_ops_rev(&view, cx, REPO_ID),
        ops_rev_before,
        "a bare repository's branch must not be rewritten without confirmation"
    );
    assert_eq!(reword_failures_logged(cx, &view, REPO_ID), 0);

    // HEAD goes to another branch meanwhile. What was confirmed named `main`,
    // so the next click asks again, for `other`.
    show_rewordable_commit(cx, &view, bare_repo_on("other", REWORD_OLDER_SHA));
    click_selector(cx, "commit_reword_update");
    assert!(!submitting(cx, &view));
    assert_eq!(asked_to_rewrite(cx, &view).as_deref(), Some("other"));

    // Asked and confirmed for the same branch: one dispatch. The test
    // backend opens no repository, so the command fails at once.
    click_selector(cx, "commit_reword_update");
    assert!(submitting(cx, &view));
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(reword_failures_logged(cx, &view, REPO_ID), 1);
}

fn wait_until(description: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What `git` prints for `args` in `root`, without the surrounding whitespace.
fn git_text(root: &Path, args: &[&str]) -> String {
    String::from_utf8(crate::test_support::git(root, args))
        .expect("git prints text")
        .trim()
        .to_owned()
}

/// A repository like the one a team fetches from: bare, with `main` three
/// commits long and no remote, so no branch has an upstream.
fn shared_bare_repository(parent: &Path) -> std::path::PathBuf {
    crate::test_support::git(
        parent,
        &["init", "-q", "--bare", "-b", "main", "shared.git"],
    );
    let root = parent.join("shared.git");
    for (name, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        crate::test_support::git(&root, &["config", name, value]);
    }
    let empty_tree = git_text(&root, &["mktree"]);
    let mut head = String::new();
    for subject in ["First", "Second", "Third"] {
        let mut commit = vec!["commit-tree", empty_tree.as_str(), "-m", subject];
        if !head.is_empty() {
            commit.extend(["-p", head.as_str()]);
        }
        head = git_text(&root, &commit);
    }
    crate::test_support::git(&root, &["update-ref", "refs/heads/main", &head]);
    root
}

/// Selects `commit` as a click in the history does, and waits for its
/// details.
fn show_commit(store: &AppStore, repo_id: RepoId, commit: &CommitId) {
    store.dispatch(Msg::SelectCommit {
        request_id: None,
        repo_id,
        commit_id: commit.clone(),
    });
    wait_until("the selected commit's details", || {
        let state = store.snapshot();
        let history = &state.repos[0].history_state;
        history.selected_commit.as_ref() == Some(commit)
            && matches!(&history.commit_details, Loadable::Ready(details) if details.id == *commit)
    });
}

/// A few rounds of the store reducing what was dispatched and the window
/// taking its state and drawing, which can dispatch again.
fn settle(view: &gpui::Entity<crate::view::GitCometView>, cx: &mut gpui::VisualTestContext) {
    for _ in 0..3 {
        crate::view::test_support::drain_store_worker(view, cx);
        crate::view::test_support::redraw_from_store(view, cx);
    }
}

/// The whole way down to Git, in a real bare repository: the first click
/// starts no command and leaves the branch where it was, and only the second
/// rewrites it.
#[gpui::test]
fn the_first_submit_leaves_a_real_bare_branch_untouched(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::process::GitVersion;
    let git = gitcomet_core::process::refresh_git_runtime().version();
    if git.is_none_or(|version| version < GitVersion::HISTORY_REWORD) {
        eprintln!("skipping: git older than {}", GitVersion::HISTORY_REWORD);
        return;
    }
    let directory = crate::test_support::canonical_tempdir();
    let root = shared_bare_repository(directory.path());
    let newest = CommitId(git_text(&root, &["rev-parse", "main"]).into());
    let older = CommitId(git_text(&root, &["rev-parse", "main~1"]).into());

    let (store, events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    store.disable_repo_monitors_for_test();
    store.dispatch(Msg::OpenRepo(root.clone()));
    wait_until("the bare repository to open on main", || {
        let state = store.snapshot();
        state.repos.first().is_some_and(|repo| {
            repo.is_bare()
                && matches!(repo.open, Loadable::Ready(()))
                && matches!(&repo.head_branch, Loadable::Ready(branch) if branch == "main")
                && matches!(repo.branches, Loadable::Ready(_))
        })
    });
    let repo_id = store.snapshot().active_repo.expect("the open repository");
    {
        let state = store.snapshot();
        let Loadable::Ready(branches) = &state.repos[0].branches else {
            unreachable!()
        };
        assert!(
            branches.iter().all(|branch| branch.upstream.is_none()),
            "the branch under test has no upstream"
        );
    }

    // A window that opens on a bare repository goes to its newest commit.
    // With that one shown already it has nowhere to go, and the older commit
    // is then picked as a click in the history picks it.
    show_commit(&store, repo_id, &newest);
    let store_for_view = store.clone();
    let (view, cx) = cx.add_window_view(|window, cx| {
        crate::view::GitCometView::new(store_for_view, events, None, window, cx)
    });
    settle(&view, cx);
    show_commit(&store, repo_id, &older);
    wait_until("the older commit to be editable", || {
        let state = store.snapshot();
        let repo = &state.repos[0];
        repo.reword.in_place
            && repo.first_parent_position_from_head(&older)
                == FirstParentPosition::Linear { distance: 1 }
    });
    settle(&view, cx);
    assert_eq!(
        store.snapshot().repos[0].history_state.selected_commit,
        Some(older.clone()),
        "the window leaves the picked commit selected"
    );

    cx.update(|window, app| {
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.begin_commit_reword(repo_id, &older, window, cx);
        });
        let _ = window.draw(app);
    });
    assert_eq!(reword_draft_text(cx, &view).as_deref(), Some("Second"));
    type_message(cx, &view, "Second, edited");
    assert!(
        cx.debug_bounds("commit_reword_bare_warning").is_some(),
        "the editor says that the bare repository's branch is rewritten"
    );
    assert!(
        cx.debug_bounds("commit_reword_published_warning").is_none(),
        "a branch without an upstream is not published"
    );

    let main_before = git_text(&root, &["rev-parse", "refs/heads/main"]);
    assert_eq!(main_before, newest.0.as_ref());
    click_selector(cx, "commit_reword_update");
    assert!(!submitting(cx, &view));
    assert_eq!(asked_to_rewrite(cx, &view).as_deref(), Some("main"));
    // Whatever that click started has run by now.
    settle(&view, cx);
    assert!(
        store.snapshot().repos[0].reword.requests.is_empty(),
        "the first submit must not start the edit"
    );
    assert_eq!(
        git_text(&root, &["rev-parse", "refs/heads/main"]),
        main_before,
        "the first submit must leave the branch untouched"
    );
    assert_eq!(
        git_text(&root, &["log", "--format=%s", "main"]),
        "Third\nSecond\nFirst"
    );

    // The same message, confirmed for the same branch.
    assert_eq!(asked_to_rewrite(cx, &view).as_deref(), Some("main"));
    click_selector(cx, "commit_reword_update");
    wait_until("the confirmed edit to finish", || {
        let state = store.snapshot();
        let requests = &state.repos[0].reword.requests;
        !requests.is_empty()
            && requests
                .values()
                .all(|request| !request.status.is_pending())
    });
    assert_eq!(
        git_text(&root, &["log", "--format=%s", "main"]),
        "Third\nSecond, edited\nFirst"
    );
    assert_ne!(
        git_text(&root, &["rev-parse", "refs/heads/main"]),
        main_before
    );

    // The editor closes on the commit as it was rewritten.
    let rewritten = CommitId(git_text(&root, &["rev-parse", "main~1"]).into());
    assert_ne!(rewritten, older);
    wait_until("the rewritten commit to be shown", || {
        store.snapshot().repos[0]
            .history_state
            .selected_commit
            .as_ref()
            == Some(&rewritten)
    });
    settle(&view, cx);
    assert_eq!(reword_draft_text(cx, &view), None);
}
