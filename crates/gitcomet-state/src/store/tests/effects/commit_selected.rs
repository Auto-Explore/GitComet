//! The commit effect commits only the ticked changes when it carries a
//! selection, and leaves everything else staged.

use super::repository_operations::apply_effect_with_state_for_test;
use super::*;
use crate::model::CommitRequest;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::services::GitHooks;
use gitcomet_core::stash::{CommitSelection, StashSelection};
use gitcomet_core::test_support::git_fixture;

const REPO: RepoId = RepoId(9541);

fn git_out(repo: &Path, args: &[&str]) -> String {
    let output = git_fixture::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn a_commit_effect_with_a_selection_commits_only_the_ticked_file() {
    let dir = tempfile::tempdir().unwrap();
    let repo = canonicalize_or_original(dir.path().to_path_buf());
    run_git(&repo, &["init", "-q", "-b", "main"]);
    git_fixture::append_config(
        &repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    fs::write(repo.join("seed"), "seed\n").unwrap();
    run_git(&repo, &["add", "seed"]);
    run_git(&repo, &["commit", "-qm", "seed"]);
    fs::write(repo.join("staged"), "stays staged\n").unwrap();
    run_git(&repo, &["add", "staged"]);
    fs::write(repo.join("ticked"), "ticked\n").unwrap();

    let backend: Arc<dyn GitBackend> = Arc::new(gitcomet_git_gix::GixBackend);
    let opened = backend.open(&repo).unwrap();
    let snapshot = opened
        .commit_selection_snapshot(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(REPO, opened.clone());
    let mut state = AppState::test_default();
    let mut repo_state = RepoState::new_opening(REPO, opened.spec().clone());
    repo_state.set_open(Loadable::Ready(()));
    state.repos.push(repo_state);
    state.active_repo = Some(REPO);
    let effect = Effect::Commit {
        repo_id: REPO,
        request: CommitRequest {
            message: "only the ticked file".into(),
            amend: false,
            push_after_commit: false,
            hooks: GitHooks::Run,
            selection: Some(Arc::new(CommitSelection {
                snapshot: Arc::new(snapshot),
                selected: [("ticked".into(), StashSelection::Whole)].into(),
            })),
        },
        identity: None,
        auth: None,
        shelve: None,
    };
    let executor = super::super::executor::TaskExecutor::new(1);
    apply_effect_with_state_for_test(&executor, &backend, &mut repos, &mut state, effect);
    executor.join();

    assert_eq!(
        git_out(&repo, &["show", "--name-only", "--format=%s", "HEAD"]),
        "only the ticked file\n\nticked"
    );
    assert_eq!(
        git_out(&repo, &["diff", "--cached", "--name-only"]),
        "staged"
    );
}
