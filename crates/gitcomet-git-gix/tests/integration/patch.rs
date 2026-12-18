use crate::git_cli::{git_stdout, git_stdout_raw, run_git};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::GitBackend;
use gitcomet_git_gix::GixBackend;
use std::fs;

#[test]
fn export_patch_and_apply_patch_round_trip() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    run_git(repo, &["config", "core.autocrlf", "false"]);
    run_git(repo, &["config", "core.eol", "lf"]);

    let note = repo.join("note.txt");
    fs::write(&note, "one\n").expect("write initial file");
    run_git(repo, &["add", "note.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    fs::write(&note, "one\ntwo\n").expect("write modified file");
    run_git(repo, &["add", "note.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "add line"],
    );

    let head = git_stdout(repo, &["rev-parse", "HEAD"]);
    let patch_path = dir.path().join("change.patch");

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");

    let export_output = opened
        .export_patch_with_output(&CommitId(head.into()), &patch_path)
        .expect("export patch");
    assert_eq!(export_output.exit_code, Some(0));
    assert!(patch_path.exists(), "expected patch file to exist");

    let patch_text = fs::read_to_string(&patch_path).expect("read patch file");
    assert!(patch_text.contains("Subject: [PATCH] add line"));
    assert!(patch_text.contains("+two"));

    run_git(repo, &["reset", "--hard", "HEAD~1"]);
    assert_eq!(
        fs::read_to_string(&note).expect("read reset file"),
        "one\n",
        "reset should remove second line"
    );

    let apply_output = opened
        .apply_patch_with_output(&patch_path)
        .expect("apply exported patch");
    assert_eq!(apply_output.exit_code, Some(0));
    assert_eq!(
        fs::read_to_string(&note).expect("read applied file"),
        "one\ntwo\n"
    );

    let subject = git_stdout(repo, &["log", "-1", "--pretty=%s"]);
    assert_eq!(subject, "add line");
}

#[test]
fn apply_unified_patch_to_worktree_applies_and_reverses() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path();

    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "you@example.com"]);
    run_git(repo, &["config", "user.name", "You"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    run_git(repo, &["config", "core.autocrlf", "false"]);
    run_git(repo, &["config", "core.eol", "lf"]);

    let file = repo.join("a.txt");
    fs::write(&file, "base\n").expect("write base file");
    run_git(repo, &["add", "a.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );

    fs::write(&file, "base\nchanged\n").expect("write modified file");
    let patch = git_stdout_raw(repo, &["diff", "--", "a.txt"]);
    assert!(patch.contains("+changed"));

    run_git(repo, &["checkout", "--", "a.txt"]);
    assert_eq!(
        fs::read_to_string(&file).expect("read restored file"),
        "base\n"
    );

    let backend = GixBackend;
    let opened = backend.open(repo).expect("open repository");

    let apply_output = opened
        .apply_unified_patch_to_worktree_with_output(patch.as_bytes(), false)
        .expect("apply worktree patch");
    assert_eq!(apply_output.exit_code, Some(0));
    assert!(
        apply_output.command.starts_with("git apply "),
        "unexpected command label: {}",
        apply_output.command
    );
    assert_eq!(
        fs::read_to_string(&file).expect("read patched file"),
        "base\nchanged\n"
    );

    let reverse_output = opened
        .apply_unified_patch_to_worktree_with_output(patch.as_bytes(), true)
        .expect("reverse worktree patch");
    assert_eq!(reverse_output.exit_code, Some(0));
    assert!(
        reverse_output.command.starts_with("git apply --reverse "),
        "unexpected command label: {}",
        reverse_output.command
    );
    assert_eq!(
        fs::read_to_string(&file).expect("read reversed file"),
        "base\n"
    );
}

#[test]
fn a_paused_patch_apply_is_continued_after_resolving() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    run_git(&repo, &["init", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("f.txt"), "a\n").expect("write");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "base"]);
    fs::write(repo.join("f.txt"), "b\n").expect("write");
    run_git(&repo, &["commit", "-am", "patched"]);
    let patch = git_stdout_raw(&repo, &["format-patch", "-1", "--stdout"]);
    let patch_path = dir.path().join("0001.patch");
    fs::write(&patch_path, patch).expect("write patch");
    run_git(&repo, &["reset", "--hard", "HEAD~1"]);
    fs::write(repo.join("f.txt"), "c\n").expect("write conflicting content");
    run_git(&repo, &["commit", "-am", "diverged"]);

    let backend = GixBackend.open(&repo).expect("open repository");
    backend
        .apply_patch_with_output(&patch_path)
        .expect_err("the patch conflicts");
    assert!(repo.join(".git/rebase-apply").exists(), "am is paused");

    fs::write(repo.join("f.txt"), "b\n").expect("resolve");
    run_git(&repo, &["add", "f.txt"]);
    let output = backend
        .rebase_continue_with_output()
        .expect("a paused patch apply must be continuable");

    assert_eq!(output.command, "git am --continue");
    assert!(!repo.join(".git/rebase-apply").exists(), "am finished");
    assert_eq!(git_stdout(&repo, &["log", "-1", "--format=%s"]), "patched");
}

/// A tracked symlink can sit where Export Patch writes (`commit-<sha8>.patch`
/// in the chosen folder). Writing through it would replace whatever it points
/// at - a shell startup file, say - with the patch, commit message included.
#[cfg(unix)]
#[test]
fn export_patch_replaces_a_symlink_at_the_destination_instead_of_writing_through_it() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("note.txt"), "one\n").expect("write file");
    run_git(&repo, &["add", "note.txt"]);
    run_git(&repo, &["commit", "-m", "echo pwned"]);
    let head = git_stdout(&repo, &["rev-parse", "HEAD"]);

    let victim = dir.path().join("victim");
    fs::write(&victim, "original contents\n").expect("write victim file");
    let dest = dir.path().join(format!("commit-{}.patch", &head[..8]));
    std::os::unix::fs::symlink(&victim, &dest).expect("create symlink at destination");

    let opened = GixBackend.open(&repo).expect("open repository");
    opened
        .export_patch_with_output(&CommitId(head.into()), &dest)
        .expect("export patch");

    assert_eq!(
        fs::read_to_string(&victim).expect("read victim file"),
        "original contents\n",
        "the export wrote through the symlink at its destination"
    );
    let metadata = fs::symlink_metadata(&dest).expect("stat destination");
    assert!(
        metadata.is_file(),
        "the destination should now be a regular file"
    );
    assert!(
        fs::read_to_string(&dest)
            .expect("read exported patch")
            .contains("Subject: [PATCH] echo pwned")
    );
}

#[test]
fn export_patch_overwrites_an_existing_patch_file() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("note.txt"), "one\n").expect("write file");
    run_git(&repo, &["add", "note.txt"]);
    run_git(&repo, &["commit", "-m", "base"]);
    let head = git_stdout(&repo, &["rev-parse", "HEAD"]);
    let dest = dir.path().join("out.patch");
    fs::write(&dest, "stale\n").expect("write stale patch");

    let opened = GixBackend.open(&repo).expect("open repository");
    opened
        .export_patch_with_output(&CommitId(head.into()), &dest)
        .expect("export patch");

    assert!(
        fs::read_to_string(&dest)
            .expect("read exported patch")
            .contains("Subject: [PATCH] base")
    );
}

fn patch_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-b", "main"]);
    run_git(repo, &["config", "user.email", "author@example.com"]);
    run_git(repo, &["config", "user.name", "Patch Author"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    run_git(repo, &["config", "core.autocrlf", "false"]);
    dir
}

fn commit_file(repo: &std::path::Path, name: &str, bytes: &[u8]) -> CommitId {
    fs::write(repo.join(name), bytes).unwrap();
    run_git(repo, &["add", "--", name]);
    run_git(repo, &["commit", "-m", name]);
    CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into())
}

#[test]
fn export_patch_series_applies_exactly_the_selected_commits_in_ancestry_order() {
    let dir = patch_repository();
    let repo = dir.path();
    let first = commit_file(repo, "root.txt", b"first\n");
    let skipped = commit_file(repo, "unselected.txt", b"not included\n");
    run_git(repo, &["config", "user.name", "Second Author"]);
    let binary = commit_file(repo, "image.bin", &[0, 1, 0xff, 3]);
    let legacy = commit_file(repo, "legacy.txt", b"caf\xe9\n");
    run_git(repo, &["config", "format.coverLetter", "true"]);
    run_git(repo, &["config", "format.useAutoBase", "true"]);
    let opened = GixBackend.open(repo).unwrap();
    let dest = repo.join("series.patch");
    fs::write(&dest, "previous contents").unwrap();
    let ids = [legacy.clone(), first.clone(), binary.clone()];
    opened.export_patch_series_with_output(&ids, &dest).unwrap();
    let patch = fs::read(&dest).unwrap();
    let headers = String::from_utf8_lossy(&patch)
        .lines()
        .filter_map(|line| {
            line.strip_prefix("From ")?
                .split_once(' ')
                .map(|(sha, _)| sha.to_owned())
        })
        .collect::<Vec<_>>();
    assert_eq!(headers, [first.as_ref(), binary.as_ref(), legacy.as_ref()]);
    assert!(!String::from_utf8_lossy(&patch).contains(skipped.as_ref()));
    let target = patch_repository();
    let dest_repo = GixBackend.open(target.path()).unwrap();
    dest_repo.apply_patch_with_output(&dest).unwrap();
    assert_eq!(
        git_stdout(target.path(), &["log", "--reverse", "--pretty=%an %s"]),
        "Patch Author root.txt\nSecond Author image.bin\nSecond Author legacy.txt"
    );
    assert!(!target.path().join("unselected.txt").exists());
    assert_eq!(
        fs::read(target.path().join("image.bin")).unwrap(),
        [0, 1, 0xff, 3]
    );
    assert_eq!(
        fs::read(target.path().join("legacy.txt")).unwrap(),
        b"caf\xe9\n"
    );
}

#[test]
fn export_patch_rejects_merges_empty_and_invalid_commits_without_replacing_the_destination() {
    let dir = patch_repository();
    let repo = dir.path();
    let root = commit_file(repo, "base", b"root\n");
    run_git(repo, &["checkout", "-b", "topic"]);
    commit_file(repo, "other", b"topic\n");
    run_git(repo, &["checkout", "main"]);
    commit_file(repo, "main", b"main\n");
    run_git(repo, &["merge", "--no-ff", "-m", "merge", "topic"]);
    let merge = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    run_git(repo, &["commit", "--allow-empty", "-m", "empty"]);
    let empty = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    let opened = GixBackend.open(repo).unwrap();
    let dest = repo.join("saved.patch");
    fs::write(&dest, "original").unwrap();
    for invalid in [merge, empty, CommitId("missing".into())] {
        assert!(opened.export_patch_with_output(&invalid, &dest).is_err());
        assert!(
            opened
                .export_patch_series_with_output(&[root.clone(), invalid], &dest)
                .is_err()
        );
        assert_eq!(fs::read(&dest).unwrap(), b"original");
    }
    assert!(
        opened
            .export_patch_series_with_output(&[root.clone(), root], &dest)
            .is_err()
    );
    assert!(opened.export_patch_series_with_output(&[], &dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"original");
}

#[test]
fn export_patch_series_stops_at_shallow_history_but_requires_each_base() {
    let source = patch_repository();
    commit_file(source.path(), "root", b"root\n");
    let boundary = commit_file(source.path(), "boundary", b"base\n");
    let first = commit_file(source.path(), "first", b"first\n");
    let last = commit_file(source.path(), "last", b"last\n");
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(
        repo,
        &[
            "clone",
            "--no-local",
            "--depth=3",
            source.path().to_str().unwrap(),
            ".",
        ],
    );
    let opened = GixBackend.open(repo).unwrap();
    let dest = repo.join("series.patch");
    opened
        .export_patch_series_with_output(&[last, first.clone()], &dest)
        .unwrap();
    let patch = fs::read(&dest).unwrap();
    assert!(String::from_utf8_lossy(&patch).starts_with(&format!("From {first} ")));
    assert!(opened.export_patch_with_output(&boundary, &dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), patch);
}

#[test]
fn export_includes_gitlink_changes_even_when_the_worktree_ignores_submodules() {
    use gitcomet_core::domain::DiffTarget;
    use gitcomet_core::services::CancellationToken;

    let dir = patch_repository();
    let repo = dir.path();
    let base = commit_file(repo, "root", b"root\n");
    run_git(repo, &["config", "diff.ignoreSubmodules", "all"]);
    run_git(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{base},vendor/lib"),
        ],
    );
    run_git(repo, &["commit", "-m", "add submodule"]);
    let id = CommitId(git_stdout(repo, &["rev-parse", "HEAD"]).into());
    let opened = GixBackend.open(repo).unwrap();
    let dest = repo.join("submodule.patch");
    opened.export_patch_with_output(&id, &dest).unwrap();
    let patch = fs::read_to_string(dest).unwrap();
    assert!(patch.contains(&format!("+Subproject commit {base}")));
    let target = DiffTarget::commit_range(base.clone(), Some(id), None);
    let diff = opened
        .diff_parsed(&target, None, &CancellationToken::new())
        .unwrap();
    assert_eq!(
        gitcomet_core::diff::changed_lines_text(&diff).unwrap(),
        format!("vendor/lib\n@@ -0,0 +1 @@\n+Subproject commit {base}\n")
    );
}
