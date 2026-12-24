//! Separate test binary because a Git executable override is process-wide.
#![cfg(unix)]

#[path = "support/test_git_env.rs"]
mod test_git_env;

use gitcomet_core::error::ErrorKind;
use gitcomet_core::process::{background_command, select_git_executable_path};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_core::test_support::git_fixture::{append_config, git_command};
use gitcomet_git_gix::GixBackend;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

fn git(repo: &Path, args: &[&str]) -> String {
    let mut cmd = git_command();
    test_git_env::apply(&mut cmd);
    let output = cmd.current_dir(repo).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn cancelling_a_follow_walk_reaps_the_child_and_does_not_cache_partial_results() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "-b", "main"]);
    append_config(repo, &[("user.name", "A"), ("user.email", "a@example.com")]);
    fs::write(repo.join("old"), "original\n").unwrap();
    git(repo, &["add", "old"]);
    git(repo, &["commit", "-m", "original"]);
    for (from, to) in [("old", "middle"), ("middle", "current")] {
        git(repo, &["mv", from, to]);
        git(repo, &["commit", "-m", to]);
    }
    let path = Path::new("current");
    let expected = git(repo, &["log", "--follow", "--format=%H", "--", "current"]);
    let opened = GixBackend.open(repo).unwrap();
    let first = opened.log_file_page(path, 1, None).unwrap();
    let cursor = first.next_cursor.clone().unwrap();

    // Emit one valid record, then block with the stdout pipe still open.
    // The test only releases the gate on failure.
    assert!(
        background_command("mkfifo")
            .current_dir(repo)
            .args(["started", "release"])
            .status()
            .unwrap()
            .success()
    );
    let gate = |name| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(repo.join(name))
            .unwrap()
    };
    let mut started = gate("started");
    let mut release = gate("release");
    let wrapper = repo.join("git-wrapper");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
set -eu
dir=$(dirname "$0")
case " $* " in
    *" --follow "*)
        [ -e "$dir/slow" ] && exec sleep 60
        git -C "$dir" log -n1 --pretty=format:%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1e
        echo "$$" > "$dir/started"
        read -r release < "$dir/release"
        exit 1
        ;;
esac
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    select_git_executable_path(Some(wrapper));

    // What a slow answer about the rename holds back is only the older rows.
    fs::write(repo.join("slow"), "").unwrap();
    let cut_short = opened.log_file_page(path, 10, None).unwrap();
    assert_eq!(cut_short.commits, first.commits);
    assert_eq!(cut_short.next_cursor, Some(cursor.clone()));
    fs::remove_file(repo.join("slow")).unwrap();

    let token = CancellationToken::new();
    let (begin_tx, begin_rx) = mpsc::channel();
    let mut reader = BufReader::new(started.try_clone().unwrap());
    let signal = std::thread::spawn(move || {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let _ = begin_tx.send(line);
    });
    let (tx, rx) = mpsc::channel();
    let worker = {
        let token = token.clone();
        let cursor = cursor.clone();
        let opened = opened.clone();
        std::thread::spawn(move || {
            let _ =
                tx.send(opened.log_file_page_cancellable(path, usize::MAX, Some(&cursor), &token));
        })
    };
    let timeout = Duration::from_secs(5);
    let pid = begin_rx.recv_timeout(timeout);
    token.cancel();
    let result = rx.recv_timeout(timeout);
    if pid.is_err() {
        writeln!(started, "stop").unwrap();
    }
    if result.is_err() {
        writeln!(release, "stop").unwrap();
    }
    worker.join().unwrap();
    signal.join().unwrap();
    select_git_executable_path(None);
    let pid = pid
        .expect("entered follow command")
        .trim()
        .parse::<u32>()
        .unwrap();
    assert!(matches!(
        result.expect("cancel while blocked").unwrap_err().kind(),
        ErrorKind::Cancelled
    ));
    assert!(
        !background_command("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .unwrap()
            .status
            .success(),
        "child still present after cancellation"
    );

    let rest = opened
        .log_file_page_cancellable(path, usize::MAX, Some(&cursor), &CancellationToken::new())
        .unwrap();
    assert!(rest.next_cursor.is_none());
    let received: Vec<_> = first
        .commits
        .iter()
        .chain(&rest.commits)
        .map(|c| c.id.as_ref())
        .collect();
    assert_eq!(received, expected.lines().collect::<Vec<_>>());
    assert_eq!(received.len(), 3);
}
