//! Who wrote the lines that the sides of a conflict bring.

use crate::git_cli::{git_cmd, git_stdout, run_git};
use gitcomet_core::domain::is_uncommitted_commit_id;
use gitcomet_core::services::{BlameLine, ConflictSide, GitBackend, GitRepository};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::path::Path;
use std::sync::Arc;

const STORY: &str = "story.txt";

/// The commit of every line that `main` has.
const OF_MAIN: [&str; 4] = ["base", "main", "main", "base"];

/// The file with these lines below one that never changes. By that one Git
/// finds the file again under another name.
fn story(lines: [&str; 3]) -> String {
    let [two, three, four] = lines;
    format!("one line that is the same in every commit\n{two}\n{three}\n{four}\n")
}

/// A repository in which two branches changed the second line of a file, and
/// both changed the third one to the same text. `feature` changed the last too.
struct Conflicting {
    dir: tempfile::TempDir,
    opened: Arc<dyn GitRepository>,
}

impl Conflicting {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        run_git(dir.path(), &["init", "-b", "main"]);
        append_config(
            dir.path(),
            &[
                ("user.email", "you@example.com"),
                ("user.name", "You"),
                ("commit.gpgsign", "false"),
            ],
        );
        let opened = GixBackend.open(dir.path()).unwrap();
        let repo = Self { dir, opened };
        repo.commit("base", STORY, &story(["two", "three", "four"]));
        repo.git(&["checkout", "-q", "-b", "feature"]);
        repo.commit(
            "feature",
            STORY,
            &story(["two of feature", "three of both", "four of it"]),
        );
        repo.git(&["checkout", "-q", "main"]);
        repo.commit(
            "main",
            STORY,
            &story(["two of main", "three of both", "four"]),
        );
        repo
    }

    fn git(&self, args: &[&str]) {
        run_git(self.dir.path(), args);
    }

    /// Start something that ends in a conflict.
    fn conflicting(&self, args: &[&str]) {
        let output = git_cmd(self.dir.path()).args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?} has no conflict");
        let unmerged = git_stdout(self.dir.path(), &["ls-files", "--unmerged"]);
        assert!(!unmerged.is_empty(), "{args:?} has no conflict");
    }

    fn write(&self, path: &str, contents: &str) {
        std::fs::write(self.dir.path().join(path), contents).unwrap();
    }

    fn commit(&self, message: &str, path: &str, contents: &str) {
        self.write(path, contents);
        self.git(&["add", "--all"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn blame(&self, path: &str, side: ConflictSide) -> Vec<BlameLine> {
        let lines = self.opened.blame_conflict_side(Path::new(path), side);
        lines.unwrap_or_else(|error| panic!("{side:?}: {error}"))
    }

    /// The commit of every line that a side brings.
    fn commits(&self, side: ConflictSide) -> Vec<String> {
        let lines = self.blame(STORY, side);
        let commit = |line: &BlameLine| {
            if is_uncommitted_commit_id(&line.commit_id) {
                "not committed".to_string()
            } else {
                line.summary.to_string()
            }
        };
        lines.iter().map(commit).collect()
    }
}

#[test]
fn the_lines_of_both_sides_have_their_commits() {
    let of_feature = ["base", "feature", "feature", "feature"];
    for (branch, how) in [
        ("main", &["merge", "feature"][..]),
        ("main", &["cherry-pick", "feature"]),
        ("feature", &["rebase", "--merge", "main"]),
        ("feature", &["rebase", "--apply", "main"]),
    ] {
        let repo = Conflicting::new();
        repo.git(&["checkout", "-q", branch]);
        repo.conflicting(how);
        assert_eq!(repo.commits(ConflictSide::Ours), OF_MAIN, "{how:?}");
        assert_eq!(repo.commits(ConflictSide::Theirs), of_feature, "{how:?}");
        let lines = repo.blame(STORY, ConflictSide::Theirs);
        let text: String = lines
            .iter()
            .map(|line| format!("{}\n", line.line))
            .collect();
        assert_eq!(
            text,
            story(["two of feature", "three of both", "four of it"])
        );
    }
}

#[test]
fn a_revert_brings_the_lines_from_before_the_commit() {
    let repo = Conflicting::new();
    repo.commit(
        "later",
        STORY,
        &story(["two again", "three of both", "four"]),
    );
    repo.conflicting(&["revert", "--no-edit", "HEAD~1"]);
    let of_later = ["base", "later", "main", "base"];
    assert_eq!(repo.commits(ConflictSide::Ours), of_later);
    assert_eq!(repo.commits(ConflictSide::Theirs), ["base"; 4]);
}

#[test]
fn a_stash_brings_its_own_lines() {
    let repo = Conflicting::new();
    repo.write(STORY, &story(["two of the stash", "three of both", "four"]));
    repo.git(&["stash", "push", "-m", "wanted"]);
    repo.write("other.txt", "other\n");
    repo.git(&["stash", "push", "--include-untracked", "-m", "newer"]);
    repo.commit(
        "later",
        STORY,
        &story(["two again", "three of both", "four"]),
    );
    repo.conflicting(&["stash", "pop", "stash@{1}"]);
    let of_later = ["base", "later", "main", "base"];
    assert_eq!(repo.commits(ConflictSide::Ours), of_later);
    let of_stash = ["base", "On main: wanted", "main", "base"];
    assert_eq!(repo.commits(ConflictSide::Theirs), of_stash);
}

#[test]
fn lines_that_nobody_committed_say_so() {
    let uncommitted = ["base", "not committed", "main", "not committed"];
    for how in ["am", "apply"] {
        let repo = Conflicting::new();
        let patch = git_stdout(
            repo.dir.path(),
            &["format-patch", "-1", "--stdout", "feature"],
        );
        repo.write(".git/a.patch", &format!("{patch}\n"));
        repo.conflicting(&[how, "--3way", ".git/a.patch"]);
        assert_eq!(repo.commits(ConflictSide::Ours), OF_MAIN, "{how}");
        assert_eq!(repo.commits(ConflictSide::Theirs), uncommitted, "{how}");
    }
}

/// As the blame of every other file does.
#[test]
fn both_sides_look_behind_the_revisions_to_ignore() {
    let repo = Conflicting::new();
    let git = |args: &[&str]| git_stdout(repo.dir.path(), args);
    let patch = git(&["format-patch", "-1", "--stdout", "feature"]);
    repo.write(".git/a.patch", &format!("{patch}\n"));
    repo.write(".git/ignored", &git(&["rev-parse", "main"]));
    repo.git(&["config", "blame.ignoreRevsFile", ".git/ignored"]);
    repo.conflicting(&["apply", "--3way", ".git/a.patch"]);
    assert_eq!(repo.commits(ConflictSide::Ours), ["base"; 4]);
    let uncommitted = ["base", "not committed", "base", "not committed"];
    assert_eq!(repo.commits(ConflictSide::Theirs), uncommitted);
}

#[test]
fn a_side_that_has_the_file_under_another_name_is_found() {
    const NEW_NAME: &str = "tale.txt";
    let of_feature = ["base", "feature", "feature", "feature"];
    for renamed_by in ["main", "feature"] {
        let repo = Conflicting::new();
        repo.git(&["checkout", "-q", renamed_by]);
        repo.git(&["mv", STORY, NEW_NAME]);
        repo.git(&["commit", "-q", "-m", "rename"]);
        repo.git(&["checkout", "-q", "main"]);
        repo.conflicting(&["merge", "feature"]);
        for (side, expected) in [
            (ConflictSide::Ours, OF_MAIN),
            (ConflictSide::Theirs, of_feature),
        ] {
            let lines = repo.blame(NEW_NAME, side);
            let commits: Vec<_> = lines.iter().map(|line| &*line.summary).collect();
            assert_eq!(commits, expected, "{side:?}, renamed by {renamed_by}");
            // The commits have the file under its old name.
            for line in &lines {
                assert_eq!(line.source_path.as_deref(), Some(Path::new(STORY)));
            }
        }
    }
}

#[test]
fn a_side_without_the_file_has_no_blame() {
    let repo = Conflicting::new();
    repo.git(&["checkout", "-q", "feature"]);
    repo.git(&["rm", "-q", STORY]);
    repo.git(&["commit", "-q", "-m", "delete"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.conflicting(&["merge", "feature"]);
    let path = Path::new(STORY);
    let error = repo.opened.blame_conflict_side(path, ConflictSide::Theirs);
    let error = error.unwrap_err().to_string();
    assert!(error.contains("no story.txt"), "{error}");
    assert_eq!(repo.commits(ConflictSide::Ours), OF_MAIN);
}
