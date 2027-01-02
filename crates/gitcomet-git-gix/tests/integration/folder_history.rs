//! The history of a folder: every commit that changed something below it.
use crate::git_cli::{configure_test_commits, git_stdout, run_git};
use gitcomet_core::domain::{CommitId, FOLDER_HISTORY_LIMIT, HistoryMode};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::{LinearCommit, git_command, import_linear_history};
use gitcomet_git_gix::GixBackend;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git_stdout(dir.path(), &["init", "-q", "-b", "main"]);
    configure_test_commits(dir.path());
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn commit(root: &Path, summary: &str) {
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "-qm", summary]);
}

fn open(root: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(root).unwrap()
}

/// The folder's commits from `HEAD`, oldest first, read in pages of `limit`.
fn paged(root: &Path, folder: &str, limit: usize) -> Vec<String> {
    paged_from(root, folder, None, limit)
}

fn paged_from(root: &Path, folder: &str, from: Option<&CommitId>, limit: usize) -> Vec<String> {
    let repo = open(root);
    let (mut summaries, mut cursor) = (Vec::new(), None);
    loop {
        let page = repo
            .log_folder_page_cancellable(
                Path::new(folder),
                from,
                limit,
                cursor.as_ref(),
                &CancellationToken::new(),
            )
            .unwrap();
        summaries.extend(page.commits.iter().map(|c| c.summary.to_string()));
        cursor = page.next_cursor.clone();
        if cursor.is_none() {
            break;
        }
    }
    summaries.reverse();
    summaries
}

fn history(root: &Path, folder: &str) -> Vec<String> {
    let whole = paged(root, folder, 100);
    assert_eq!(paged(root, folder, 1), whole, "one commit a page");
    whole
}

#[test]
fn a_folder_lists_what_changed_below_it() {
    let dir = repo();
    let root = dir.path();
    write(root, "src/app/deep/a.rs", "1");
    write(root, "src/application.rs", "1");
    commit(root, "add");
    write(root, "src/application.rs", "2");
    commit(root, "sibling with the same prefix");
    write(root, "src/app/b.rs", "1");
    commit(root, "add another");
    write(root, "src/app/deep/a.rs", "2");
    commit(root, "edit");
    std::fs::remove_file(root.join("src/app/deep/a.rs")).unwrap();
    commit(root, "delete");
    run_git(root, &["mv", "src/app/b.rs", "b.rs"]);
    commit(root, "move out, which empties the folder");
    write(root, "unrelated", "1");
    commit(root, "unrelated");
    // Following a path would list this side too, which the merge dropped.
    run_git(root, &["checkout", "-qb", "side"]);
    write(root, "src/app/dropped", "1");
    commit(root, "dropped by the merge");
    run_git(root, &["checkout", "-q", "main"]);
    write(root, "unrelated", "2");
    commit(root, "unrelated again");
    run_git(root, &["merge", "-q", "-s", "ours", "-m", "merge", "side"]);

    let expected = [
        "add",
        "add another",
        "edit",
        "delete",
        "move out, which empties the folder",
    ];
    assert_eq!(history(root, "src/app"), expected);
    run_git(root, &["config", "log.follow", "true"]);
    assert_eq!(history(root, "src/app"), expected, "log.follow is ignored");
}

#[test]
fn a_folder_browsed_at_another_branch_lists_that_branch() {
    let dir = repo();
    let root = dir.path();
    write(root, "src/a", "1");
    commit(root, "shared");
    run_git(root, &["checkout", "-qb", "feature"]);
    write(root, "only/a", "1");
    write(root, "src/a", "2");
    commit(root, "add on the branch");
    write(root, "only/a", "2");
    commit(root, "edit on the branch");
    let tip = CommitId(git_stdout(root, &["rev-parse", "HEAD"]).into());
    run_git(root, &["checkout", "-q", "main"]);
    write(root, "src/a", "3");
    commit(root, "on main");

    for limit in [100, 1] {
        assert!(paged(root, "only", limit).is_empty());
        assert_eq!(
            paged_from(root, "only", Some(&tip), limit),
            ["add on the branch", "edit on the branch"]
        );
    }
    // One handle keeps what it read from each start.
    let repo = open(root);
    let token = CancellationToken::new();
    let rest = |from: Option<&CommitId>| {
        let folder = Path::new("src");
        let page = |limit, cursor: Option<&_>| {
            repo.log_folder_page_cancellable(folder, from, limit, cursor, &token)
                .unwrap()
        };
        let first = page(1, None);
        let rest = page(usize::MAX, first.next_cursor.as_ref());
        let commits = first.commits.iter().chain(&rest.commits);
        commits.map(|c| c.summary.to_string()).collect::<Vec<_>>()
    };
    for _ in 0..2 {
        assert_eq!(rest(None), ["on main", "shared"]);
        assert_eq!(rest(Some(&tip)), ["add on the branch", "shared"]);
    }

    let gone = CommitId("1".repeat(40).into());
    let missing = repo.log_folder_page_cancellable(Path::new("src"), Some(&gone), 10, None, &token);
    assert!(missing.is_err(), "not the history of HEAD instead");
}

#[test]
fn a_file_with_the_folders_name_is_not_part_of_it() {
    let dir = repo();
    let root = dir.path();
    write(root, "tool", "script");
    commit(root, "a file");
    write(root, "tool", "script 2");
    commit(root, "edit the file");
    std::fs::remove_file(root.join("tool")).unwrap();
    write(root, "tool/main", "1");
    commit(root, "a folder");
    write(root, "tool/main", "2");
    commit(root, "edit in the folder");
    std::fs::remove_dir_all(root.join("tool")).unwrap();
    write(root, "tool", "script");
    commit(root, "a file again");
    write(root, "tool", "script 2");
    commit(root, "edit the file again");

    assert_eq!(
        history(root, "tool"),
        ["a folder", "edit in the folder", "a file again"]
    );
}

#[test]
fn a_renamed_folder_starts_where_it_got_its_name() {
    let dir = repo();
    let root = dir.path();
    write(root, "old/a", "1\n2\n3\n");
    commit(root, "add");
    run_git(root, &["mv", "old", "new"]);
    commit(root, "rename");
    write(root, "new/a", "1\n2\n4\n");
    commit(root, "edit");

    assert_eq!(history(root, "new"), ["rename", "edit"]);
    assert_eq!(history(root, "old"), ["add", "rename"]);
}

#[test]
fn a_folders_name_is_taken_literally() {
    let dir = repo();
    let root = dir.path();
    // Windows has no names with these.
    let names: &[&str] = if cfg!(windows) {
        &["[ab]"]
    } else {
        &["[ab]", ":(top)a", "*"]
    };
    write(root, "a/file", "1");
    commit(root, "a");
    for name in names {
        write(root, &format!("{name}/file"), "1");
        commit(root, name);
    }
    for name in names {
        assert_eq!(history(root, name), [*name]);
    }
}

#[test]
fn a_submodules_folder_lists_its_moves() {
    let dir = repo();
    let root = dir.path();
    write(root, "lib/vendored", "1");
    commit(root, "vendored");
    let first = git_stdout(root, &["rev-parse", "HEAD"]);
    std::fs::remove_dir_all(root.join("lib")).unwrap();
    run_git(root, &["rm", "-rq", "--cached", "lib"]);
    let gitlink = |id: &str| {
        let entry = format!("160000,{},lib", id.trim());
        run_git(root, &["update-index", "--add", "--cacheinfo", &entry]);
    };
    gitlink(&first);
    run_git(root, &["commit", "-qm", "a submodule"]);
    gitlink(&git_stdout(root, &["rev-parse", "HEAD"]));
    run_git(root, &["commit", "-qm", "move it"]);

    assert_eq!(history(root, "lib"), ["vendored", "a submodule", "move it"]);
}

#[test]
fn a_merge_is_listed_when_it_differs_from_every_parent() {
    let dir = repo();
    let root = dir.path();
    write(root, "src/a", "base\n");
    write(root, "other", "1");
    commit(root, "base");
    for (branch, text) in [("clean", None), ("conflicting", Some("theirs\n"))] {
        run_git(root, &["switch", "-qc", branch, "main"]);
        match text {
            Some(text) => write(root, "src/a", text),
            None => write(root, "src/b", "1"),
        }
        commit(root, branch);
    }
    run_git(root, &["switch", "-q", "main"]);
    write(root, "other", "2");
    commit(root, "outside");
    run_git(
        root,
        &["merge", "-q", "--no-ff", "-m", "merge clean", "clean"],
    );
    assert_eq!(history(root, "src"), ["base", "clean"]);

    write(root, "src/a", "ours\n");
    commit(root, "ours");
    let merge = ["merge", "-q", "-s", "ours", "--no-commit", "conflicting"];
    run_git(root, &merge);
    write(root, "src/a", "both\n");
    commit(root, "merge conflicting");
    assert_eq!(
        history(root, "src").last().map(String::as_str),
        Some("merge conflicting")
    );
}

#[test]
fn a_shallow_clone_ends_with_its_oldest_commit() {
    let dir = repo();
    let root = dir.path();
    write(root, "src/a", "1");
    commit(root, "add");
    for text in ["1", "2"] {
        write(root, "outside", text);
        commit(root, text);
    }
    let clones = tempfile::tempdir().unwrap();
    let url = format!("file://{}", root.display());
    run_git(
        clones.path(),
        &["clone", "-q", "--depth=2", &url, "shallow"],
    );

    assert_eq!(history(&clones.path().join("shallow"), "src"), ["1"]);
}

#[test]
fn a_cancelled_or_repeated_read_leaves_the_list_whole() {
    let dir = repo();
    let root = dir.path();
    for text in ["1", "2", "3"] {
        write(root, "src/a", text);
        commit(root, text);
    }
    let repo = open(root);
    let token = CancellationToken::new();
    let folder = Path::new("src");
    let first = repo
        .log_folder_page_cancellable(folder, None, 1, None, &token)
        .unwrap();
    let rest = || {
        let cursor = first.next_cursor.as_ref();
        repo.log_folder_page_cancellable(folder, None, usize::MAX, cursor, &token)
    };
    // The second read comes from the kept walk.
    for _ in 0..2 {
        assert_eq!(rest().unwrap().commits.len(), 2);
    }
    token.cancel();
    assert!(matches!(rest().unwrap_err().kind(), ErrorKind::Cancelled));
}

/// The page after the first reads one commit past the limit, which says that
/// older ones were left out.
#[test]
fn a_long_history_is_read_only_to_its_limit() {
    let dir = repo();
    let texts: Vec<_> = (0..FOLDER_HISTORY_LIMIT + 3)
        .map(|ix| ix.to_string())
        .collect();
    let commits = texts.iter().map(|text| LinearCommit {
        author: "You <you@example.com>",
        timestamp: 1_700_000_000,
        message: text,
        path: "src/a",
        contents: text,
    });
    import_linear_history(git_command().arg("-C").arg(dir.path()), "main", commits);
    let repo = open(dir.path());
    let (folder, token) = (Path::new("src"), CancellationToken::new());
    let first = repo
        .log_folder_page_cancellable(folder, None, 2, None, &token)
        .unwrap();
    let rest = repo
        .log_folder_page_cancellable(folder, None, usize::MAX, first.next_cursor.as_ref(), &token)
        .unwrap();
    assert_eq!(
        first.commits.len() + rest.commits.len(),
        FOLDER_HISTORY_LIMIT + 1
    );
    let room = FOLDER_HISTORY_LIMIT - first.commits.len();
    let listed = repo
        .log_folder_page_cancellable(folder, None, room, first.next_cursor.as_ref(), &token)
        .unwrap();
    assert_eq!(listed.commits.len(), room);
    assert!(listed.next_cursor.is_some());
}

#[test]
fn a_listed_commit_has_a_change_inside_the_folder() {
    let dir = repo();
    let root = dir.path();
    write(root, "tool", "script");
    write(root, "src/a", "1\n2\n3\n");
    commit(root, "files");
    std::fs::remove_file(root.join("tool")).unwrap();
    write(root, "tool/main", "1");
    commit(root, "the file becomes a folder");
    run_git(root, &["mv", "src/a", "a"]);
    commit(root, "move out");
    let repo = open(root);
    let inside = |id: &CommitId, folder: &str| {
        let details = repo.commit_details(id).unwrap();
        let inside =
            |change: &&gitcomet_core::domain::CommitFileChange| change.is_inside(Path::new(folder));
        let paths = details.files.iter().filter(inside).map(|c| c.path.clone());
        paths.collect::<Vec<_>>()
    };
    let page = repo
        .log_history_mode_page(
            HistoryMode::FullReachable,
            10,
            None,
            &CancellationToken::new(),
        )
        .unwrap();
    let ids: Vec<_> = page.commits.iter().map(|c| c.id.clone()).collect();
    assert_eq!(inside(&ids[1], "tool"), [PathBuf::from("tool/main")]);
    assert_eq!(inside(&ids[0], "src"), [PathBuf::from("a")]);
}
