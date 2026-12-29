//! The commit dates a rebase leaves, on commits whose author dates are years
//! old and in several time zones.

use crate::git_cli::{git_stdout, run_git, run_git_with_env};
use gitcomet_core::services::{
    CancellationToken, CommitterDate, GitBackend, GitRepository, InteractiveRebaseAction,
    InteractiveRebaseEntry,
};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ONE: &str = "1500000000 +0530";
const TWO: &str = "1500000100 -0800";
const THREE: &str = "1500000200 +0000";

struct Fixture {
    _dir: tempfile::TempDir,
    workdir: PathBuf,
    base: String,
    repo: Arc<dyn GitRepository>,
}

impl Fixture {
    /// Three commits by another author on `topic`, each changing a file of
    /// its own.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workdir = dir.path().join("repo");
        fs::create_dir_all(&workdir).unwrap();
        run_git(&workdir, &["init", "-b", "main"]);
        append_config(
            &workdir,
            &[
                ("user.email", "rebaser@example.com"),
                ("user.name", "Rebaser"),
                ("commit.gpgsign", "false"),
            ],
        );
        commit(&workdir, "base", "base", "1400000000 +0000");
        let base = git_stdout(&workdir, &["rev-parse", "HEAD"]);
        run_git(&workdir, &["checkout", "-b", "topic"]);
        for (name, date) in [("one", ONE), ("two", TWO), ("three", THREE)] {
            commit(&workdir, name, name, date);
        }
        let repo = GixBackend.open(&workdir).unwrap();
        Self {
            _dir: dir,
            workdir,
            base,
            repo,
        }
    }

    /// Moves `main` ahead, so rebasing `topic` onto it replays every commit.
    fn advance_main(&self, file: &str, content: &str) {
        run_git(&self.workdir, &["checkout", "main"]);
        commit(&self.workdir, file, content, "1450000000 +0000");
        run_git(&self.workdir, &["checkout", "topic"]);
    }

    fn plan(&self) -> Vec<InteractiveRebaseEntry> {
        self.repo
            .list_commits_for_interactive_rebase(&self.base)
            .unwrap()
    }

    fn rebase_plan(&self, plan: &[InteractiveRebaseEntry], date: CommitterDate) {
        self.repo
            .interactive_rebase_with_output(&self.base, plan, date)
            .unwrap();
    }

    fn resolve_and_continue(&self, file: &str) {
        assert!(self.paused(), "the rebase stops at the conflict");
        fs::write(self.workdir.join(file), "resolved\n").unwrap();
        run_git(&self.workdir, &["add", "."]);
        self.repo.rebase_continue_with_output().unwrap();
        assert!(!self.paused());
    }

    fn paused(&self) -> bool {
        self.repo
            .rebase_in_progress(&CancellationToken::new())
            .unwrap()
    }

    /// Each commit above `main`'s fork point, oldest first.
    fn commits(&self, upstream: &str) -> Vec<Commit> {
        let range = format!("{upstream}..HEAD");
        let format = "--format=%s|%ad|%cd|%an|%cn";
        git_stdout(
            &self.workdir,
            &["log", "--reverse", "--date=raw", format, &range],
        )
        .lines()
        .map(|line| {
            let mut fields = line.split('|').map(str::to_string);
            let mut next = || fields.next().unwrap();
            Commit {
                subject: next(),
                author_date: next(),
                commit_date: next(),
                author: next(),
                committer: next(),
            }
        })
        .collect()
    }
}

#[derive(Debug)]
struct Commit {
    subject: String,
    author_date: String,
    commit_date: String,
    author: String,
    committer: String,
}

/// Commits `content` to `file`, dated now but authored at `author_date`.
fn commit(workdir: &Path, file: &str, content: &str, author_date: &str) {
    fs::write(workdir.join(file), format!("{content}\n")).unwrap();
    run_git(workdir, &["add", "."]);
    run_git_with_env(
        workdir,
        &["commit", "-m", content],
        &[
            ("GIT_AUTHOR_NAME", "Author"),
            ("GIT_AUTHOR_EMAIL", "author@example.com"),
            ("GIT_AUTHOR_DATE", author_date),
        ],
    );
}

#[track_caller]
fn assert_dates(commits: &[Commit], expected: &[(&str, &str, &str)]) {
    let dates: Vec<_> = commits
        .iter()
        .map(|c| {
            (
                c.subject.as_str(),
                c.author_date.as_str(),
                c.commit_date.as_str(),
            )
        })
        .collect();
    assert_eq!(dates, expected);
    for commit in commits {
        assert_eq!(
            (commit.author.as_str(), commit.committer.as_str()),
            ("Author", "Rebaser")
        );
    }
}

#[track_caller]
fn assert_dated_now(commits: &[Commit]) {
    assert_eq!(commits.len(), 3);
    for commit in commits {
        let seconds: u64 = commit
            .commit_date
            .split_once(' ')
            .unwrap()
            .0
            .parse()
            .unwrap();
        assert!(seconds > 1_600_000_000, "{commit:?}");
    }
}

const KEPT: [(&str, &str, &str); 3] = [
    ("one", ONE, ONE),
    ("two", TWO, TWO),
    ("three", THREE, THREE),
];

#[test]
fn a_rebase_dates_commits_as_chosen() {
    let kept = Fixture::new();
    kept.advance_main("main", "main");
    let output = kept
        .repo
        .rebase_with_output("main", CommitterDate::FromAuthor)
        .unwrap();
    assert_eq!(
        output.command,
        "git rebase --merge --committer-date-is-author-date main"
    );
    assert_dates(&kept.commits("main"), &KEPT);

    let now = Fixture::new();
    now.advance_main("main", "main");
    let output = now
        .repo
        .rebase_with_output("main", CommitterDate::Now)
        .unwrap();
    assert_eq!(output.command, "git rebase main");
    assert_dated_now(&now.commits("main"));
}

#[test]
fn author_dates_rewrite_commits_already_in_place() {
    let fixture = Fixture::new();
    let tip = git_stdout(&fixture.workdir, &["rev-parse", "HEAD"]);

    fixture
        .repo
        .rebase_with_output("main", CommitterDate::Now)
        .unwrap();
    assert_eq!(git_stdout(&fixture.workdir, &["rev-parse", "HEAD"]), tip);

    fixture
        .repo
        .rebase_with_output("main", CommitterDate::FromAuthor)
        .unwrap();
    assert_dates(&fixture.commits("main"), &KEPT);
}

#[test]
fn author_dates_survive_a_conflict_whatever_backend_is_configured() {
    for backend in ["merge", "apply"] {
        let fixture = Fixture::new();
        run_git(&fixture.workdir, &["config", "rebase.backend", backend]);
        fixture.advance_main("one", "main's own");
        assert!(
            fixture
                .repo
                .rebase_with_output("main", CommitterDate::FromAuthor)
                .is_err(),
            "{backend}"
        );
        fixture.resolve_and_continue("one");
        assert_dates(&fixture.commits("main"), &KEPT);
    }
}

#[test]
fn an_interactive_rebase_dates_commits_as_chosen() {
    let kept = Fixture::new();
    let mut plan = kept.plan();
    plan[1].action = InteractiveRebaseAction::Reword;
    plan[1].new_message = Some("two reworded".into());
    let output = kept
        .repo
        .interactive_rebase_with_output(&kept.base, &plan, CommitterDate::FromAuthor)
        .unwrap();
    assert_eq!(
        output.command,
        format!(
            "git rebase -i --committer-date-is-author-date {}",
            kept.base
        )
    );
    assert_dates(
        &kept.commits("main"),
        &[
            ("one", ONE, ONE),
            ("two reworded", TWO, TWO),
            ("three", THREE, THREE),
        ],
    );

    let now = Fixture::new();
    let mut plan = now.plan();
    plan[0].action = InteractiveRebaseAction::Reword;
    plan[0].new_message = Some("one reworded".into());
    now.rebase_plan(&plan, CommitterDate::Now);
    assert_dated_now(&now.commits("main"));
}

#[test]
fn author_dates_follow_commits_that_are_reordered_or_dropped() {
    let reordered = Fixture::new();
    let mut plan = reordered.plan();
    plan.swap(0, 2);
    reordered.rebase_plan(&plan, CommitterDate::FromAuthor);
    assert_dates(
        &reordered.commits("main"),
        &[
            ("three", THREE, THREE),
            ("two", TWO, TWO),
            ("one", ONE, ONE),
        ],
    );

    let dropped = Fixture::new();
    let mut plan = dropped.plan();
    plan[0].action = InteractiveRebaseAction::Drop;
    dropped.rebase_plan(&plan, CommitterDate::FromAuthor);
    assert_dates(
        &dropped.commits("main"),
        &[("two", TWO, TWO), ("three", THREE, THREE)],
    );
}

#[test]
fn an_interactive_rebase_keeps_author_dates_through_a_conflict() {
    let fixture = Fixture::new();
    commit(&fixture.workdir, "one", "one again", "1500000300 +0100");
    let mut plan = fixture.plan();
    plan[0].action = InteractiveRebaseAction::Drop;
    fixture.rebase_plan(&plan, CommitterDate::FromAuthor);
    fixture.resolve_and_continue("one");
    assert_dates(
        &fixture.commits("main"),
        &[
            ("two", TWO, TWO),
            ("three", THREE, THREE),
            ("one again", "1500000300 +0100", "1500000300 +0100"),
        ],
    );
}

/// Git's own result, which the docs describe: the first commit's author date
/// with a commit date that depends on the kind of fold.
#[test]
fn folded_commits_keep_the_first_author_date() {
    for (action, commit_date) in [
        (InteractiveRebaseAction::Squash, THREE),
        (InteractiveRebaseAction::Fixup, ONE),
    ] {
        let fixture = Fixture::new();
        let mut plan = fixture.plan();
        plan[0].action = InteractiveRebaseAction::Reword;
        plan[0].new_message = Some("folded".into());
        plan[1].action = action;
        plan[2].action = action;
        fixture.rebase_plan(&plan, CommitterDate::FromAuthor);
        assert_dates(&fixture.commits("main"), &[("folded", ONE, commit_date)]);
    }
}

#[test]
fn a_fixup_that_stopped_at_a_conflict_gives_its_own_commit_date() {
    let fixture = Fixture::new();
    commit(&fixture.workdir, "two", "two again", "1500000300 +0100");
    let mut plan = fixture.plan();
    plan[1].action = InteractiveRebaseAction::Drop;
    plan[2].action = InteractiveRebaseAction::Drop;
    plan[3].action = InteractiveRebaseAction::Fixup;
    fixture.rebase_plan(&plan, CommitterDate::FromAuthor);
    fixture.resolve_and_continue("two");
    assert_dates(
        &fixture.commits("main"),
        &[("one", ONE, "1500000300 +0100")],
    );
}
