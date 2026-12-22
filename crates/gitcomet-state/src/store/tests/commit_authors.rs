//! End-to-end: who a commit will be from, through the real gix backend.
use super::worktree_redirect::{open_repo_and_wait, wait_until};
use super::*;
use crate::model::CommitRequest;
use gitcomet_core::services::GitHooks;

/// The author the form would show for a new commit and for an amend.
fn shown(store: &AppStore, repo_id: RepoId) -> Option<(String, String)> {
    let state = store.snapshot();
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    let authors = repo.commit_authors.as_ref()?;
    let name = |amend| authors.for_commit(amend).map(|c| c.author.name.clone());
    Some((name(false).ok()?, name(true).ok()?))
}

#[test]
fn the_author_follows_commits_configuration_and_the_resolver() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = canonicalize_or_original(dir.path().to_path_buf());
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.name", "First"]);
    run_git(&repo, &["config", "user.email", "me@example.invalid"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("file"), "one\n").expect("write");
    run_git(&repo, &["add", "file"]);
    run_git(&repo, &["commit", "-qm", "one"]);

    let (store, _events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let id = open_repo_and_wait(&store, &repo);
    let pair = |new: &str, amend: &str| Some((new.to_string(), amend.to_string()));
    wait_until("the first author", || {
        shown(&store, id) == pair("First", "First")
    });

    run_git(&repo, &["config", "user.name", "Second"]);
    store.dispatch(Msg::RepoExternallyChanged {
        repo_id: id,
        change: crate::msg::RepoExternalChange::all(),
    });
    wait_until("the changed configuration", || {
        shown(&store, id) == pair("Second", "First")
    });

    fs::write(repo.join("file"), "two\n").expect("write");
    run_git(&repo, &["add", "file"]);
    store.dispatch(Msg::Commit {
        repo_id: id,
        request: CommitRequest {
            push_plan: None,
            message: "two".into(),
            amend: false,
            push_after_commit: false,
            hooks: GitHooks::Run,
        },
    });
    wait_until("the new commit's author", || {
        shown(&store, id) == pair("Second", "Second")
    });

    store.set_commit_identity_resolver(Some(Arc::new(|_: &Path| None)));
    wait_until("the resolver to take over", || shown(&store, id).is_none());
    store.set_commit_identity_resolver(None);
    wait_until("Git's answer to return", || {
        shown(&store, id) == pair("Second", "Second")
    });
}
