use crate::git_cli::{git_cmd, git_stdout, run_git};
use gitcomet_core::services::GitBackend;
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_core::test_support::git_fixture::{LinearCommit, import_linear_history};
use gitcomet_git_gix::GixBackend;
use std::path::Path;

#[test]
fn blame_file_reports_head_and_explicit_revision() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );

    let mut import = git_cmd(repo);
    import_linear_history(
        &mut import,
        "main",
        [
            LinearCommit {
                author: "You <you@example.com>",
                timestamp: 1_600_000_000,
                message: "base",
                path: "story.txt",
                contents: "one\ntwo\n",
            },
            LinearCommit {
                author: "You <you@example.com>",
                timestamp: 1_600_000_060,
                message: "update",
                path: "story.txt",
                contents: "one\ntwo updated\n",
            },
        ],
    );
    run_git(repo, &["reset", "--hard", "HEAD"]);
    let base_id = git_stdout(repo, &["rev-parse", "HEAD^"]);
    let head_id = git_stdout(repo, &["rev-parse", "HEAD"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let noncanonical = Path::new("story.txt/.");
    let cold_error = opened.blame_file(noncanonical, None).unwrap_err();
    let head_blame = opened.blame_file(Path::new("story.txt"), None).unwrap();
    let warm_error = opened.blame_file(noncanonical, None).unwrap_err();
    assert_eq!(cold_error.to_string(), warm_error.to_string());
    let explicit = opened
        .blame_file(Path::new("story.txt"), Some(head_id.as_str()))
        .unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&head_blame[0].commit_id, &explicit[0].commit_id),
        "HEAD and its resolved revision should reuse the same attribution"
    );
    std::fs::write(repo.join(".git/info/attributes"), "story.txt label-a\n").unwrap();
    let attributed = opened.blame_file(Path::new("story.txt"), None).unwrap();
    std::fs::write(repo.join(".git/info/attributes"), "story.txt label-b\n").unwrap();
    let changed = opened.blame_file(Path::new("story.txt"), None).unwrap();
    assert!(!std::sync::Arc::ptr_eq(
        &attributed[0].commit_id,
        &changed[0].commit_id
    ));
    assert_eq!(attributed, changed);
    assert_eq!(head_blame.len(), 2);
    assert_eq!(
        head_blame
            .iter()
            .map(|line| line.line.as_str())
            .collect::<Vec<_>>(),
        vec!["one", "two updated"]
    );
    assert_eq!(&*head_blame[0].commit_id, base_id);
    assert_eq!(&*head_blame[0].author, "You");
    assert_eq!(&*head_blame[0].summary, "base");
    assert!(head_blame[0].author_time_unix.is_some());
    assert_eq!(&*head_blame[1].commit_id, head_id);
    assert_eq!(&*head_blame[1].author, "You");
    assert_eq!(&*head_blame[1].summary, "update");
    assert!(head_blame[1].author_time_unix.is_some());

    // The base commit introduced story.txt, so its lines have no prior
    // revision; the update commit modified an existing file, so it does.
    assert!(
        !head_blame[0].prior_exists,
        "line from the file-introducing commit must report no prior revision"
    );
    assert!(
        head_blame[1].prior_exists,
        "line from a later modifying commit must report a prior revision"
    );

    let base_blame = opened
        .blame_file(Path::new("story.txt"), Some(base_id.as_str()))
        .unwrap();
    assert_eq!(base_blame.len(), 2);
    assert_eq!(
        base_blame
            .iter()
            .map(|line| line.line.as_str())
            .collect::<Vec<_>>(),
        vec!["one", "two"]
    );
    assert!(
        base_blame
            .iter()
            .all(|line| line.commit_id.as_ref() == base_id)
    );
    assert!(base_blame.iter().all(|line| line.author.as_ref() == "You"));
    assert!(
        base_blame
            .iter()
            .all(|line| line.summary.as_ref() == "base")
    );
    assert!(
        base_blame
            .iter()
            .all(|line| line.author_time_unix.is_some())
    );
}

/// Build a repo where `src/old.txt` is committed, then renamed to `lib/new.txt`
/// in its own commit, then a single line is tweaked in a later commit. The pure
/// rename keeps the file identical, so it is detected and followed (the combined
/// rename+edit-in-one-commit case is one git's own blame does not cross). Returns
/// the temp dir and the base commit id.
fn rename_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );

    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/old.txt"), "alpha\nbeta\ngamma\n").unwrap();
    run_git(repo, &["add", "src/old.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let base_id = git_stdout(repo, &["rev-parse", "HEAD"]);

    // Pure rename across directories (content unchanged).
    std::fs::create_dir_all(repo.join("lib")).unwrap();
    run_git(repo, &["mv", "src/old.txt", "lib/new.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "rename"],
    );

    // Later, tweak a single line under the new name.
    std::fs::write(repo.join("lib/new.txt"), "alpha\nbeta updated\ngamma\n").unwrap();
    run_git(repo, &["add", "lib/new.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "tweak"],
    );

    (dir, base_id)
}

#[test]
fn blame_follows_renames_and_surfaces_historical_path() {
    let (dir, base_id) = rename_repo();
    let repo = dir.path();

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let blame = opened.blame_file(Path::new("lib/new.txt"), None).unwrap();
    assert_eq!(
        blame.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
        vec!["alpha", "beta updated", "gamma"]
    );

    // Lines unchanged since `base` are still attributed to the pre-rename commit,
    // and carry the file's historical name (`src/old.txt`) so navigating to that
    // commit uses a path that actually exists in its tree.
    assert_eq!(&*blame[0].commit_id, base_id);
    assert_eq!(
        blame[0].source_path.as_deref(),
        Some(Path::new("src/old.txt"))
    );
    assert_eq!(&*blame[2].commit_id, base_id);
    assert_eq!(
        blame[2].source_path.as_deref(),
        Some(Path::new("src/old.txt"))
    );

    // The tweaked line originates in the rename commit under the current name, so
    // there is no distinct historical path.
    assert_ne!(&*blame[1].commit_id, base_id);
    assert_eq!(blame[1].source_path, None);

    // The historical path resolves at the base commit, where the current path does
    // not exist yet — this is exactly what the navigation relies on.
    let historical = opened
        .blame_file(Path::new("src/old.txt"), Some(base_id.as_str()))
        .unwrap();
    assert_eq!(
        historical
            .iter()
            .map(|l| l.line.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "beta", "gamma"]
    );
    assert!(
        opened
            .blame_file(Path::new("lib/new.txt"), Some(base_id.as_str()))
            .is_err(),
        "current path must not exist in the pre-rename tree"
    );
}

#[test]
fn blame_disables_rename_following_when_configured() {
    let (dir, base_id) = rename_repo();
    let repo = dir.path();
    // Explicitly turn rename detection off; the blame must then treat the rename
    // commit as introducing the file, attributing every line to it.
    run_git(repo, &["config", "diff.renames", "false"]);

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    let blame = opened.blame_file(Path::new("lib/new.txt"), None).unwrap();
    assert!(
        blame.iter().all(|l| l.commit_id.as_ref() != base_id),
        "with renames disabled no line should reach the pre-rename commit"
    );
    assert!(
        blame.iter().all(|l| l.source_path.is_none()),
        "with renames disabled there is no historical path to surface"
    );
}

#[test]
fn blame_worktree_synthesizes_local_blame_for_newly_added_file() {
    use gitcomet_core::domain::DiffArea;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );

    std::fs::write(repo.join("seed.txt"), "seed\n").unwrap();
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // A brand-new untracked file is absent from HEAD, so `git blame` would fail
    // with "no such path ... in HEAD". Every line must come back as a local
    // ("Not Committed Yet") entry rather than erroring.
    std::fs::write(repo.join("gaps.md"), "alpha\nbeta\n").unwrap();
    let untracked = opened
        .blame_worktree_file(Path::new("gaps.md"), DiffArea::Unstaged)
        .unwrap();
    assert_eq!(
        untracked
            .iter()
            .map(|l| l.line.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "beta"]
    );
    for line in &untracked {
        assert_eq!(
            &*line.commit_id,
            "0".repeat(git_stdout(repo, &["rev-parse", "HEAD"]).len())
        );
        assert!(!line.prior_exists);
        assert_eq!(line.prior_commit, None);
    }

    // Staging the new file still leaves it absent from HEAD; blaming the staged
    // area synthesizes from the staged blob.
    run_git(repo, &["add", "gaps.md"]);
    let staged = opened
        .blame_worktree_file(Path::new("gaps.md"), DiffArea::Staged)
        .unwrap();
    assert_eq!(
        staged.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
        vec!["alpha", "beta"]
    );
    assert_eq!(
        &*staged[0].commit_id,
        "0".repeat(git_stdout(repo, &["rev-parse", "HEAD"]).len())
    );
}

#[test]
fn blame_worktree_surfaces_historical_path_after_rename() {
    use gitcomet_core::domain::DiffArea;

    let (dir, base_id) = rename_repo();
    let repo = dir.path();

    let backend = GixBackend;
    let opened = backend.open(repo).unwrap();

    // Working-tree blame of the clean file: lines unchanged since `base` are
    // attributed to the pre-rename commit and now carry the file's historical
    // name (`src/old.txt`), mirroring the committed-revision blame path so
    // "view file at this commit" navigates to a name that exists in that tree.
    let blame = opened
        .blame_worktree_file(Path::new("lib/new.txt"), DiffArea::Unstaged)
        .unwrap();
    assert_eq!(
        blame.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
        vec!["alpha", "beta updated", "gamma"]
    );
    assert_eq!(&*blame[0].commit_id, base_id);
    assert_eq!(
        blame[0].source_path.as_deref(),
        Some(Path::new("src/old.txt"))
    );
    assert_eq!(
        blame[2].source_path.as_deref(),
        Some(Path::new("src/old.txt"))
    );
    // The tweaked line originates under the current name post-rename.
    assert_eq!(blame[1].source_path, None);

    // An uncommitted edit has no committed history, so it carries no historical
    // path (exercises the uncommitted branch of the porcelain parser).
    std::fs::write(
        repo.join("lib/new.txt"),
        "alpha\nbeta updated\ngamma\nnew tail\n",
    )
    .unwrap();
    let dirty = opened
        .blame_worktree_file(Path::new("lib/new.txt"), DiffArea::Unstaged)
        .unwrap();
    assert_eq!(dirty.len(), 4);
    assert_eq!(dirty[3].line, "new tail");
    assert_eq!(dirty[3].source_path, None);
    assert_eq!(
        dirty[0].source_path.as_deref(),
        Some(Path::new("src/old.txt"))
    );
}

#[test]
fn resolve_file_path_at_commit_follows_renames_both_directions() {
    use gitcomet_core::domain::CommitId;
    use std::sync::Arc;

    let (dir, base_id) = rename_repo();
    let repo = dir.path();
    let rename_id = git_stdout(repo, &["rev-parse", "HEAD~1"]); // the pure-rename commit
    let head_id = git_stdout(repo, &["rev-parse", "HEAD"]); // tweak, file is lib/new.txt

    let opened = GixBackend.open(repo).unwrap();
    let cid = |s: &str| CommitId(Arc::from(s));

    // Fast path: the current name exists in the target commit's tree.
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new("lib/new.txt"), &cid(&head_id))
            .unwrap(),
        Some(Path::new("lib/new.txt").to_path_buf())
    );

    // Backwards: the current name resolves to the pre-rename name at an older commit.
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new("lib/new.txt"), &cid(&base_id))
            .unwrap(),
        Some(Path::new("src/old.txt").to_path_buf())
    );

    // Forwards across the rename boundary: viewing the old name, navigating to the
    // commit that renamed it must resolve to the new name (which exists there).
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new("src/old.txt"), &cid(&rename_id))
            .unwrap(),
        Some(Path::new("lib/new.txt").to_path_buf())
    );

    // Unrelated path with no mapping resolves to nothing (caller falls back).
    assert_eq!(
        opened
            .resolve_file_path_at_commit(Path::new("does/not/exist.txt"), &cid(&head_id))
            .unwrap(),
        None
    );
}

#[test]
fn blame_worktree_staged_succeeds_for_conflicted_file() {
    use gitcomet_core::domain::DiffArea;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );

    std::fs::write(repo.join("file.txt"), "line1\nline2\nline3\n").unwrap();
    run_git(repo, &["add", "file.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    // Two divergent edits to the same line conflict on merge, leaving the file
    // unmerged with stages 1/2/3 and no stage-0 entry.
    run_git(repo, &["checkout", "-b", "theirs"]);
    std::fs::write(repo.join("file.txt"), "line1\ntheirs\nline3\n").unwrap();
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "theirs edit"],
    );
    run_git(repo, &["checkout", "main"]);
    std::fs::write(repo.join("file.txt"), "line1\nours\nline3\n").unwrap();
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "ours edit"],
    );

    // The merge conflicts; do not assert success.
    let _ = git_cmd(repo)
        .args(["merge", "theirs"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .status()
        .expect("git merge to run");

    let opened = GixBackend.open(repo).unwrap();
    // Regression: the staged side has no stage-0 entry for a conflicted file, so
    // blame must fall back to the "ours" stage rather than erroring with
    // "no staged content".
    let staged = opened
        .blame_worktree_file(Path::new("file.txt"), DiffArea::Staged)
        .expect("staged blame on a conflicted file must not error");
    assert_eq!(
        staged.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
        vec!["line1", "ours", "line3"],
        "staged blame falls back to the 'ours' stage content"
    );
}

#[test]
fn blame_file_folds_multiline_subject_and_preserves_body() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    append_config(
        repo,
        &[
            ("user.email", "you@example.com"),
            ("user.name", "You"),
            ("commit.gpgsign", "false"),
        ],
    );

    // A commit whose subject paragraph spans two physical lines before the blank
    // separator, plus a body. Committed verbatim so the message is stored exactly.
    std::fs::write(repo.join("a.txt"), "content\n").unwrap();
    run_git(repo, &["add", "a.txt"]);
    let lf_msg = repo.join("LF_MSG");
    std::fs::write(
        &lf_msg,
        "subject one\nsubject two\n\nbody line A\nbody line B\n",
    )
    .unwrap();
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--cleanup=verbatim",
            "-F",
            lf_msg.to_str().unwrap(),
        ],
    );

    // A commit using CRLF paragraph separators — the old hand-rolled `\n\n` scan
    // never matched `\r\n\r\n` and dropped the body entirely.
    std::fs::write(repo.join("b.txt"), "x\n").unwrap();
    run_git(repo, &["add", "b.txt"]);
    let crlf_msg = repo.join("CRLF_MSG");
    std::fs::write(&crlf_msg, "subject crlf\r\n\r\nbody crlf line\r\n").unwrap();
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--cleanup=verbatim",
            "-F",
            crlf_msg.to_str().unwrap(),
        ],
    );

    let opened = GixBackend.open(repo).unwrap();

    // git folds a multi-line subject into one summary line; the middle line must
    // survive (the old split lost it), and the body is the text after the blank.
    let blame_a = opened.blame_file(Path::new("a.txt"), None).unwrap();
    assert_eq!(blame_a.len(), 1);
    assert_eq!(blame_a[0].summary.as_ref(), "subject one subject two");
    assert_eq!(blame_a[0].body.as_deref(), Some("body line A\nbody line B"));

    // CRLF separators are recognized, so the body is preserved rather than lost.
    let blame_b = opened.blame_file(Path::new("b.txt"), None).unwrap();
    assert_eq!(blame_b.len(), 1);
    assert_eq!(blame_b[0].summary.as_ref(), "subject crlf");
    assert_eq!(blame_b[0].body.as_deref(), Some("body crlf line"));
}

/// Names the commit of each line, as `git blame` does.
fn blamed_subjects(repo: &Path, path: &str) -> Vec<String> {
    let opened = GixBackend.open(repo).unwrap();
    let lines = opened.blame_file(Path::new(path), None).unwrap();
    let subjects = lines.iter().map(|line| line.summary.to_string());
    subjects.collect()
}

fn init_and_import(repo: &Path, stream: &str) {
    use std::io::Write as _;
    run_git(repo, &["init", "-q", "-b", "main"]);
    let mut child = git_cmd(repo)
        .args(["fast-import", "--quiet", "--force"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(stream.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    run_git(repo, &["reset", "-q", "--hard"]);
}

/// A `fast-import` commit whose subject is its mark, before its parents.
fn import_commit(mark: usize, time: usize) -> String {
    format!(
        "commit refs/heads/main\nmark :{mark}\ncommitter C <c@example.com> {time} +0000\ndata 1\n{mark}\n"
    )
}

fn import_file(path: &str, text: &str) -> String {
    format!("M 100644 inline {path}\ndata {}\n{text}\n", text.len())
}

/// gix lost a line where a merge adds one of its own and the first of two
/// unrelated parents is the newer. In tmux, which merges OpenBSD's history, all
/// lines of `window.c` below such a merge's were off by one.
#[test]
fn blame_has_every_line_where_unrelated_histories_meet() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        &import_commit(1, 1_600_000_100),
        &import_file("file", "a\n"),
        "reset refs/heads/main\n\n",
        &import_commit(2, 1_600_000_000),
        &import_file("file", "b\n"),
        &import_commit(3, 1_600_000_200),
        "from :1\nmerge :2\n",
        &import_file("file", "c\na\n"),
    ];
    init_and_import(repo, &stream.concat());
    assert_eq!(blamed_subjects(repo, "file"), ["3", "1"]);
}

/// Lock files are often marked so. gix refused to blame them.
#[test]
fn blame_reads_a_file_whose_changes_are_not_to_be_shown() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file(".gitattributes", "*.lock -diff\n"),
        import_file("a.lock", "one\n"),
        import_commit(2, 1_600_000_001),
        import_file("a.lock", "one\ntwo\n"),
    ];
    init_and_import(repo, &stream.concat());
    assert_eq!(blamed_subjects(repo, "a.lock"), ["1", "2"]);
}

/// Revisions such as a reformatting, which Git is told to look behind.
#[test]
fn blame_follows_the_lists_of_revisions_to_ignore() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file("file", "fn a(){}\n"),
        import_commit(2, 1_600_000_001),
        import_file("file", "fn a() {}\n"),
    ];
    init_and_import(repo, &stream.concat());
    let list = repo.join("ignored");
    std::fs::write(&list, git_stdout(repo, &["rev-parse", "HEAD"])).unwrap();
    run_git(repo, &["config", "blame.ignoreRevsFile", "ignored"]);
    let opened = GixBackend.open(repo).unwrap();
    let subject = || {
        let lines = opened.blame_file(Path::new("file"), None).unwrap();
        lines[0].summary.to_string()
    };
    assert_eq!(subject(), "1");
    std::fs::write(&list, "").unwrap();
    assert_eq!(subject(), "2", "the list changed");
    // Git gives up then. A list for all repositories is missing from most.
    std::fs::remove_file(&list).unwrap();
    assert_eq!(subject(), "2", "no list");
}

#[test]
fn blame_follows_a_copied_file_where_copies_are_to_be_found() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file("file", "one\ntwo\nthree\n"),
        import_commit(2, 1_600_000_001),
        import_file("file", "one\ntwo\nfour\n"),
        import_file("copy", "one\ntwo\nthree\n"),
    ];
    init_and_import(repo, &stream.concat());
    assert_eq!(blamed_subjects(repo, "copy"), ["2", "2", "2"]);
    run_git(repo, &["config", "diff.renames", "copies"]);
    assert_eq!(blamed_subjects(repo, "copy"), ["1", "1", "1"]);
}

/// gix failed on every file whose lines reach the oldest commit of the clone.
#[test]
fn blame_ends_at_the_oldest_commit_of_a_shallow_clone() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full");
    std::fs::create_dir(&full).unwrap();
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file("file", "one\n"),
        import_commit(2, 1_600_000_001),
        import_file("file", "one\ntwo\n"),
        import_commit(3, 1_600_000_002),
        import_file("file", "one\ntwo\nthree\n"),
    ];
    init_and_import(&full, &stream.concat());
    let clone = [
        "clone",
        "-q",
        "--no-local",
        "--depth",
        "2",
        "full",
        "shallow",
    ];
    run_git(dir.path(), &clone);
    let shallow = dir.path().join("shallow");
    assert_eq!(blamed_subjects(&shallow, "file"), ["2", "2", "3"]);
    let opened = GixBackend.open(&shallow).unwrap();
    let lines = opened.blame_file(Path::new("file"), None).unwrap();
    let priors: Vec<_> = lines.iter().map(|line| line.prior_exists).collect();
    assert_eq!(priors, [false, false, true]);
}

/// Three commits that each rewrite the one line of `file`.
fn import_three_rewrites(repo: &Path) -> [String; 3] {
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file("file", "fn a(){}\n"),
        import_commit(2, 1_600_000_001),
        import_file("file", "fn a() {}\n"),
        import_commit(3, 1_600_000_002),
        import_file("file", "fn a() {\n}\n"),
    ];
    init_and_import(repo, &stream.concat());
    ["HEAD~2", "HEAD~1", "HEAD"].map(|rev| git_stdout(repo, &["rev-parse", rev]))
}

/// A list set for all repositories is missing from most. Git stops there, and
/// the blame must not come from gix then, which loses a line of this history.
#[test]
fn blame_has_every_line_where_a_list_of_revisions_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        &import_commit(1, 1_600_000_100),
        &import_file("file", "a\n"),
        "reset refs/heads/main\n\n",
        &import_commit(2, 1_600_000_000),
        &import_file("file", "b\n"),
        &import_commit(3, 1_600_000_200),
        "from :1\nmerge :2\n",
        &import_file("file", "c\na\n"),
    ];
    init_and_import(repo, &stream.concat());
    run_git(repo, &["config", "blame.ignoreRevsFile", "missing"]);
    let opened = GixBackend.open(repo).unwrap();
    // A Git before 2.98 cannot be told to pass over the list. Its refusal is
    // shown then, not the one line that gix has.
    let names_lists = git_names_lists();
    let blame = opened.blame_file(Path::new("file"), None);
    assert!(blame.is_ok() || !names_lists);
    if let Ok(lines) = blame {
        let subjects: Vec<_> = lines.iter().map(|line| line.summary.as_ref()).collect();
        assert_eq!(subjects, ["3", "1"]);
    }
}

/// Whether Git can be given the lists of revisions in place of those it finds,
/// which is so from 2.98. Probed once, as a probe that races another gets the
/// runtime without its version.
fn git_names_lists() -> bool {
    use gitcomet_core::process::{GitVersion, current_git_runtime, refresh_git_runtime};
    static PROBED: std::sync::Once = std::sync::Once::new();
    PROBED.call_once(|| drop(refresh_git_runtime()));
    let version = current_git_runtime().version();
    version.is_some_and(|version| version >= GitVersion::BLAME_DEFAULT_IGNORE_REVS)
}

/// The lists that exist still count beside one that is missing, from Git 2.98.
#[test]
fn blame_follows_the_lists_beside_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let [_, _, third] = import_three_rewrites(repo);
    std::fs::write(repo.join("ignored"), third).unwrap();
    run_git(repo, &["config", "blame.ignoreRevsFile", "missing"]);
    run_git(
        repo,
        &["config", "--add", "blame.ignoreRevsFile", "ignored"],
    );
    if !git_names_lists() {
        return;
    }
    assert_eq!(blamed_subjects(repo, "file")[0], "2");
    let opened = GixBackend.open(repo).unwrap();
    let area = gitcomet_core::domain::DiffArea::Unstaged;
    let lines = opened.blame_worktree_file(Path::new("file"), area).unwrap();
    assert_eq!(
        lines[0].commit_id,
        opened.blame_file(Path::new("file"), None).unwrap()[0].commit_id
    );
}

/// Where a file may be a copy, gix is asked, and it loses a line where
/// unrelated histories meet. Git's lines are shown then. `z` comes from a
/// commit that adds the file beside another, which is what asks gix.
#[test]
fn blame_has_every_line_where_copies_are_to_be_found() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        &import_commit(1, 1_600_000_100),
        &import_file("file", "a\n"),
        "reset refs/heads/main\n\n",
        &import_commit(4, 1_599_000_000),
        &import_file("other", "y\n"),
        &import_commit(2, 1_600_000_000),
        &import_file("file", "b\nz\n"),
        &import_commit(3, 1_600_000_200),
        "from :1\nmerge :2\n",
        &import_file("file", "c\na\nz\n"),
    ];
    init_and_import(repo, &stream.concat());
    run_git(repo, &["config", "diff.renames", "copies"]);
    assert_eq!(blamed_subjects(repo, "file"), ["3", "1", "2"]);
}

#[test]
fn blame_notices_every_change_to_the_lists_of_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let [_, second, third] = import_three_rewrites(repo);
    let opened = GixBackend.open(repo).unwrap();
    let subject = || {
        let lines = opened.blame_file(Path::new("file"), None).unwrap();
        lines[0].summary.to_string()
    };
    assert_eq!(subject(), "3");

    // A list named after the repository was opened.
    std::fs::write(repo.join("first"), &third).unwrap();
    std::fs::write(repo.join("last"), "").unwrap();
    run_git(repo, &["config", "blame.ignoreRevsFile", "first"]);
    run_git(repo, &["config", "--add", "blame.ignoreRevsFile", "last"]);
    assert_eq!(subject(), "2", "a list was configured");

    // Another revision of the same length, at the same time.
    let first = repo.join("first");
    let modified = std::fs::metadata(&first).unwrap().modified().unwrap();
    std::fs::write(&first, &second).unwrap();
    let file = std::fs::File::options().write(true).open(&first).unwrap();
    file.set_modified(modified).unwrap();
    drop(file);
    assert_eq!(subject(), "3", "the list names another revision");

    // The first of two lists changes; the last one does not.
    std::fs::write(&first, format!("{second}\n{third}\n")).unwrap();
    assert_eq!(subject(), "1", "the first list grew");
}

/// What gix would give without the list is not the blame, and must not be
/// kept as it. Opening a directory succeeds on Unix; reading it fails.
#[cfg(unix)]
#[test]
fn blame_fails_while_a_list_of_revisions_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let [_, _, third] = import_three_rewrites(repo);
    let list = repo.join("ignored");
    std::fs::create_dir(&list).unwrap();
    run_git(repo, &["config", "blame.ignoreRevsFile", "ignored"]);
    let opened = GixBackend.open(repo).unwrap();
    assert!(opened.blame_file(Path::new("file"), None).is_err());
    std::fs::remove_dir(&list).unwrap();
    std::fs::write(&list, third).unwrap();
    let lines = opened.blame_file(Path::new("file"), None).unwrap();
    assert_eq!(lines[0].summary.as_ref(), "2");
}

/// gix reads no list of revisions, so where Git has one, gix is not asked for
/// copies: it would name the revision that the list tells Git to look behind.
/// The file is added beside another, which is what would ask gix.
#[test]
fn blame_looks_behind_listed_revisions_where_copies_are_to_be_found() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stream = [
        import_commit(1, 1_600_000_000),
        import_file("other", "x\n"),
        import_commit(2, 1_600_000_001),
        import_file("file", "fn a(){}\n"),
        import_commit(3, 1_600_000_002),
        import_file("file", "fn a() {}\n"),
    ];
    init_and_import(repo, &stream.concat());
    run_git(repo, &["config", "diff.renames", "copies"]);
    assert_eq!(blamed_subjects(repo, "file"), ["3"]);
    std::fs::write(
        repo.join("ignored"),
        git_stdout(repo, &["rev-parse", "HEAD"]),
    )
    .unwrap();
    run_git(repo, &["config", "blame.ignoreRevsFile", "ignored"]);
    assert_eq!(blamed_subjects(repo, "file"), ["2"]);
}

/// Git passes over its own list where it is no regular file. Opening a pipe
/// to see what it holds would wait for a writer that never comes.
#[cfg(unix)]
#[test]
fn blame_does_not_open_a_list_that_is_a_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    import_three_rewrites(repo);
    let pipe = repo.join(".git-blame-ignore-revs");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    assert_eq!(blamed_subjects(repo, "file"), ["3", "3"]);
}
