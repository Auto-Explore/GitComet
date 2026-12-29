use crate::git_cli::{git_stdout, run_git, run_git_with_env};
use gitcomet_core::commit_search::CommitSearchQuery;
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;
use std::sync::Arc;

const DAY: i64 = 24 * 60 * 60;
const BASE: i64 = 1_700_000_000;

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).expect("create repo directory");
    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[("user.email", "you@example.com"), ("user.name", "You")],
    );
}

/// Commits `name` at `BASE + days` with `message`; returns the hash.
fn commit_at(repo: &Path, name: &str, message: &str, days: i64) -> String {
    fs::write(repo.join(name), message).expect("write file");
    run_git(repo, &["add", "."]);
    let date = format!("@{} +0000", BASE + days * DAY);
    run_git_with_env(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", message],
        &[
            ("GIT_AUTHOR_DATE", date.as_str()),
            ("GIT_COMMITTER_DATE", date.as_str()),
        ],
    );
    git_stdout(repo, &["rev-parse", "HEAD"])
}

fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).expect("open repository")
}

fn search(repo: &Arc<dyn GitRepository>, query: CommitSearchQuery) -> Vec<String> {
    repo.search_commits(&query, &CancellationToken::new())
        .expect("search")
        .hits
        .into_iter()
        .map(|hit| hit.summary)
        .collect()
}

fn fixture() -> (tempfile::TempDir, Arc<dyn GitRepository>, Vec<String>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("repo");
    init_repo(&path);
    let hashes = vec![
        commit_at(&path, "a.txt", "Add parser", 0),
        commit_at(
            &path,
            "b.txt",
            "Fix CRASH in parser\n\nThe body mentions tokenizer.",
            1,
        ),
        commit_at(&path, "c.txt", "Update docs", 2),
    ];
    run_git(&path, &["checkout", "-q", "-b", "side", &hashes[0]]);
    commit_at(&path, "d.txt", "Side branch crash fix", 3);
    run_git(&path, &["checkout", "-q", "main"]);
    let repo = open(&path);
    (dir, repo, hashes)
}

#[test]
fn messages_match_ignoring_case_on_every_branch_newest_first() {
    let (_dir, repo, _) = fixture();
    assert_eq!(
        search(&repo, CommitSearchQuery::new("crash")),
        ["Side branch crash fix", "Fix CRASH in parser"]
    );
    assert_eq!(
        search(&repo, CommitSearchQuery::new("TOKENIZER")),
        ["Fix CRASH in parser"]
    );
    assert!(search(&repo, CommitSearchQuery::new("nothing like this")).is_empty());
}

#[test]
fn multi_line_bodies_stay_whole() {
    let (_dir, repo, _) = fixture();
    let page = repo
        .search_commits(
            &CommitSearchQuery::new("tokenizer"),
            &CancellationToken::new(),
        )
        .expect("search");
    assert_eq!(
        page.hits[0].message,
        "Fix CRASH in parser\n\nThe body mentions tokenizer."
    );
    assert_eq!(page.hits[0].author, "You");
    assert_eq!(page.hits[0].time, BASE + DAY);
}

#[test]
fn hash_prefixes_match() {
    let (_dir, repo, hashes) = fixture();
    let prefix = &hashes[2][..8];
    let page = repo
        .search_commits(&CommitSearchQuery::new(prefix), &CancellationToken::new())
        .expect("search");
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].id.0.as_ref(), hashes[2]);
}

#[test]
fn date_bounds_include_the_start_and_exclude_the_end() {
    let (_dir, repo, _) = fixture();
    let mut query = CommitSearchQuery::new("parser");
    query.since = Some(BASE + DAY);
    assert_eq!(search(&repo, query.clone()), ["Fix CRASH in parser"]);
    query.since = None;
    query.until = Some(BASE + DAY);
    assert_eq!(search(&repo, query), ["Add parser"]);
}

#[test]
fn one_extra_commit_says_more_matched() {
    let (_dir, repo, _) = fixture();
    let mut query = CommitSearchQuery::new("a");
    query.limit = 2;
    let page = repo
        .search_commits(&query, &CancellationToken::new())
        .expect("search");
    assert_eq!(page.hits.len(), 2);
    assert!(page.more);
    query.limit = 10;
    assert!(
        !repo
            .search_commits(&query, &CancellationToken::new())
            .expect("search")
            .more
    );
}

#[test]
fn a_cancelled_search_reports_cancellation() {
    let (_dir, repo, _) = fixture();
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    assert!(
        repo.search_commits(&CommitSearchQuery::new("parser"), &cancellation)
            .is_err()
    );
}

#[test]
fn previews_list_files_and_show_one_patch() {
    let (_dir, repo, hashes) = fixture();
    let id = CommitId(hashes[1].clone().into());
    let files = repo
        .commit_search_files(&id, &CancellationToken::new())
        .expect("files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 'A');
    assert_eq!(files[0].path, "b.txt");
    let patch = repo
        .commit_search_file_patch(&id, Path::new("b.txt"), &CancellationToken::new())
        .expect("patch");
    assert!(patch.contains("+Fix CRASH in parser"), "{patch}");
    assert!(
        repo.commit_search_files(&CommitId("--all".into()), &CancellationToken::new())
            .is_err()
    );
}

/// Git reads `[a].txt` as a pattern, which also names `a.txt`.
#[test]
fn a_patch_shows_only_the_file_with_that_exact_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("repo");
    init_repo(&path);
    fs::write(path.join("a.txt"), "plain\n").expect("write file");
    let id = CommitId(commit_at(&path, "[a].txt", "bracketed", 0).into());
    let repo = open(&path);
    let patch = |name: &str| {
        repo.commit_search_file_patch(&id, Path::new(name), &CancellationToken::new())
            .expect("patch")
    };
    let bracketed = patch("[a].txt");
    assert!(bracketed.contains("+bracketed"), "{bracketed}");
    assert!(!bracketed.contains("+plain"), "{bracketed}");
    let plain = patch("a.txt");
    assert!(plain.contains("+plain"), "{plain}");
    assert!(!plain.contains("+bracketed"), "{plain}");
}
