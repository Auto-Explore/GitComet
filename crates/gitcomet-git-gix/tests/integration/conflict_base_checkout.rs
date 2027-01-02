use crate::git_cli::{git_cmd, run_git};
use gitcomet_core::domain::FileStatusKind;
use gitcomet_core::services::GitBackend;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

fn hash_blob(repo: &Path, contents: &[u8]) -> String {
    let mut child = git_cmd(repo)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git hash-object to run");

    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(contents)
        .expect("write blob contents");

    let output = child.wait_with_output().expect("wait for hash-object");
    assert!(
        output.status.success(),
        "git hash-object failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout)
        .expect("hash-object stdout utf8")
        .trim()
        .to_owned()
}

fn set_unmerged_stages(
    repo: &Path,
    path: &str,
    base_blob: Option<&str>,
    ours_blob: Option<&str>,
    theirs_blob: Option<&str>,
) {
    run_git(repo, &["update-index", "--force-remove", "--", path]);
    let _ = fs::remove_file(repo.join(path));

    let mut index_info = String::new();
    if let Some(blob) = base_blob {
        index_info.push_str(&format!("100644 {blob} 1\t{path}\n"));
    }
    if let Some(blob) = ours_blob {
        index_info.push_str(&format!("100644 {blob} 2\t{path}\n"));
    }
    if let Some(blob) = theirs_blob {
        index_info.push_str(&format!("100644 {blob} 3\t{path}\n"));
    }

    let mut child = git_cmd(repo)
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git update-index --index-info to run");

    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(index_info.as_bytes())
        .expect("write index-info");

    let output = child.wait_with_output().expect("wait for update-index");
    assert!(
        output.status.success(),
        "git update-index --index-info failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn checkout_conflict_base_restores_non_utf8_stage_and_resolves_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    crate::git_cli::configure_test_commits(repo);

    fs::write(repo.join("seed.txt"), b"seed\n").unwrap();
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    let base_bytes = vec![0x00, 0x9f, 0x92, 0x96, 0xff, b'\n'];
    let base_blob = hash_blob(repo, &base_bytes);
    set_unmerged_stages(repo, "bin.dat", Some(base_blob.as_str()), None, None);

    let opened = GixBackend.open(repo).unwrap();
    let before = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        before
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("bin.dat") && e.kind == FileStatusKind::Conflicted),
        "expected staged-shape fixture to appear as conflicted"
    );

    opened.checkout_conflict_base(Path::new("bin.dat")).unwrap();

    assert_eq!(fs::read(repo.join("bin.dat")).unwrap(), base_bytes);
    let after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        after
            .unstaged
            .iter()
            .all(|e| !(e.path == Path::new("bin.dat") && e.kind == FileStatusKind::Conflicted)),
        "expected bin.dat conflict to be cleared after base restore; status={after:?}"
    );
    assert!(
        after.staged.iter().any(|e| e.path == Path::new("bin.dat")),
        "expected restored base path to be staged; status={after:?}"
    );
}

/// During a rebase the worktree holds the upstream side of a symlink conflict.
/// "Use base" wrote the base's link text with `fs::write`, which followed that
/// symlink and overwrote whatever file upstream pointed it at, anywhere on
/// disk, and still left `notes` a symlink instead of the base's link.
#[cfg(unix)]
#[test]
fn checkout_conflict_base_replaces_a_symlink_instead_of_writing_through_it() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let outside = dir.path().join("bashrc");
    fs::write(&outside, "precious\n").unwrap();
    fs::create_dir_all(&repo).unwrap();
    let repo = repo.as_path();

    run_git(repo, &["init", "-b", "main"]);
    crate::git_cli::configure_test_commits(repo);
    symlink("target-a", repo.join("notes")).unwrap();
    run_git(repo, &["add", "notes"]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["checkout", "-b", "mine"]);
    fs::remove_file(repo.join("notes")).unwrap();
    symlink("target-mine", repo.join("notes")).unwrap();
    run_git(repo, &["commit", "-am", "mine"]);
    run_git(repo, &["checkout", "main"]);
    fs::remove_file(repo.join("notes")).unwrap();
    symlink(&outside, repo.join("notes")).unwrap();
    run_git(repo, &["commit", "-am", "upstream"]);
    run_git(repo, &["checkout", "mine"]);
    let rebase = git_cmd(repo)
        .args(["rebase", "main"])
        .output()
        .expect("git rebase to run");
    assert!(
        !rebase.status.success(),
        "the rebase must stop at the conflict"
    );

    let opened = GixBackend.open(repo).unwrap();
    opened.checkout_conflict_base(Path::new("notes")).unwrap();

    assert_eq!(fs::read_to_string(&outside).unwrap(), "precious\n");
    assert_eq!(
        fs::read_link(repo.join("notes")).unwrap(),
        Path::new("target-a")
    );
    let after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        after
            .unstaged
            .iter()
            .all(|e| !(e.path == Path::new("notes") && e.kind == FileStatusKind::Conflicted)),
        "the base must resolve the conflict; status={after:?}"
    );
}

/// The base used to be written as raw blob bytes, skipping the checkout
/// filters: with `eol=crlf` the restored file came out with LF endings.
#[test]
fn checkout_conflict_base_applies_the_checkout_filters() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init", "-b", "main"]);
    crate::git_cli::configure_test_commits(repo);
    fs::write(repo.join(".gitattributes"), "x.txt text eol=crlf\n").unwrap();
    fs::write(repo.join("x.txt"), "base\r\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["checkout", "-b", "theirs"]);
    fs::write(repo.join("x.txt"), "theirs\r\n").unwrap();
    run_git(repo, &["commit", "-am", "theirs"]);
    run_git(repo, &["checkout", "main"]);
    fs::write(repo.join("x.txt"), "ours\r\n").unwrap();
    run_git(repo, &["commit", "-am", "ours"]);
    let merge = git_cmd(repo)
        .args(["merge", "theirs"])
        .output()
        .expect("git merge to run");
    assert!(!merge.status.success(), "the merge must conflict");

    let opened = GixBackend.open(repo).unwrap();
    opened.checkout_conflict_base(Path::new("x.txt")).unwrap();

    assert_eq!(fs::read(repo.join("x.txt")).unwrap(), b"base\r\n");
    let after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        after
            .unstaged
            .iter()
            .all(|e| !(e.path == Path::new("x.txt") && e.kind == FileStatusKind::Conflicted)),
        "the base must resolve the conflict; status={after:?}"
    );
}

/// `checkout-index` skips a gitlink, so the `git add` after it recorded the
/// submodule's checked-out commit (ours) and called it the base.
#[test]
fn checkout_conflict_base_refuses_a_submodule_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    crate::git_cli::configure_test_commits(repo);
    fs::write(repo.join("seed.txt"), b"seed\n").unwrap();
    run_git(repo, &["add", "seed.txt"]);
    run_git(repo, &["commit", "-m", "seed"]);

    let sub = repo.join("s");
    fs::create_dir_all(&sub).unwrap();
    run_git(&sub, &["init"]);
    gitcomet_core::test_support::git_fixture::append_config(
        &sub,
        &[("user.email", "you@example.com"), ("user.name", "You")],
    );
    run_git(&sub, &["commit", "--allow-empty", "-m", "checked out"]);
    let ours = git_cmd(&sub)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse");
    let ours = String::from_utf8(ours.stdout).unwrap().trim().to_string();
    let base = "1".repeat(ours.len());
    let theirs = "2".repeat(ours.len());

    let mut child = git_cmd(repo)
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("git update-index --index-info to run");
    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(
            format!("160000 {base} 1\ts\n160000 {ours} 2\ts\n160000 {theirs} 3\ts\n").as_bytes(),
        )
        .expect("write index-info");
    assert!(child.wait().expect("update-index").success());

    let opened = GixBackend.open(repo).unwrap();
    opened
        .checkout_conflict_base(Path::new("s"))
        .expect_err("a submodule conflict has no base to check out");

    let unmerged = git_cmd(repo)
        .args(["ls-files", "-u", "--", "s"])
        .output()
        .expect("ls-files");
    assert_eq!(
        String::from_utf8(unmerged.stdout).unwrap().lines().count(),
        3,
        "the conflict must stay unresolved"
    );
}

#[test]
fn checkout_conflict_base_errors_when_base_stage_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();

    run_git(repo, &["init"]);
    crate::git_cli::configure_test_commits(repo);

    fs::write(repo.join("seed.txt"), b"seed\n").unwrap();
    run_git(repo, &["add", "seed.txt"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    let ours_blob = hash_blob(repo, b"ours\n");
    let theirs_blob = hash_blob(repo, b"theirs\n");
    set_unmerged_stages(
        repo,
        "a.txt",
        None,
        Some(ours_blob.as_str()),
        Some(theirs_blob.as_str()),
    );

    let opened = GixBackend.open(repo).unwrap();
    let before = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        before
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Conflicted),
        "expected fixture to appear as conflicted"
    );

    let err = opened
        .checkout_conflict_base(Path::new("a.txt"))
        .expect_err("base checkout should fail when stage-1 is absent");
    let msg = format!("{err}");
    assert!(
        msg.contains("base conflict stage is not available"),
        "unexpected error: {msg}"
    );

    let after = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        after
            .unstaged
            .iter()
            .any(|e| e.path == Path::new("a.txt") && e.kind == FileStatusKind::Conflicted),
        "expected conflict to remain unresolved when base stage is missing"
    );
}

/// The index holds a side as Git stores it. Taking it whole writes what a
/// checkout would, with the path's line endings and encoding.
#[test]
fn a_whole_side_is_converted_as_a_checkout_converts_it() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q"]);
    // Git for Windows writes CRLF where the attributes leave it open.
    run_git(repo, &["config", "core.autocrlf", "false"]);
    run_git(repo, &["config", "core.eol", "lf"]);
    fs::write(
        repo.join(".gitattributes"),
        "crlf.txt text eol=crlf\nnested/wide.txt text working-tree-encoding=UTF-16LE-BOM\n",
    )
    .unwrap();
    let ours = b"ours\nside\n";
    let blob = hash_blob(repo, ours);
    let mut wide = vec![0xff, 0xfe];
    wide.extend("ours\nside\n".encode_utf16().flat_map(u16::to_le_bytes));

    let opened = GixBackend.open(repo).unwrap();
    for (path, expected) in [
        ("crlf.txt", b"ours\r\nside\r\n".to_vec()),
        ("nested/wide.txt", wide),
        ("plain.txt", ours.to_vec()),
    ] {
        set_unmerged_stages(repo, path, None, Some(&blob), Some(&blob));
        assert_eq!(
            opened
                .checked_out_conflict_side(Path::new(path), ours)
                .unwrap(),
            expected,
            "{path}"
        );
    }
    assert!(
        opened
            .checked_out_conflict_side(Path::new("../outside"), ours)
            .is_err()
    );
}
