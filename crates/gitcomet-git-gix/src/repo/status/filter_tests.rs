use crate::test_support::{git_success, init_test_repo, open_gix, open_repo, write_file};
use gix::filter::plumbing::{Driver, driver};
use rustix::process::{Pid, WaitOptions, waitpid};
use std::io::Read as _;
use std::path::Path;

/// Check only the children started by this fixture. A process-wide wait could
/// steal the status of an unrelated concurrent test's Git process.
fn assert_reaped(workdir: &Path) -> usize {
    let pids = std::fs::read_to_string(workdir.join(".git/filter-pids")).unwrap();
    let leaked: Vec<_> = pids
        .lines()
        .filter_map(|line| {
            let pid = Pid::from_raw(line.parse().unwrap()).unwrap();
            match waitpid(Some(pid), WaitOptions::NOHANG) {
                Err(rustix::io::Errno::CHILD) => None,
                other => Some((pid, other)),
            }
        })
        .collect();
    assert!(leaked.is_empty(), "unreaped filter children: {leaked:?}");
    assert!(!pids.is_empty());
    pids.lines().count()
}

#[test]
fn failed_handshake_reaps_children_and_retries_only_on_the_next_walk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, ".gitattributes", "*.bin filter=broken\n");
    for i in 0..64 {
        write_file(root, &format!("asset{i}.bin"), "asset\n");
    }
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for i in 0..64 {
        std::fs::File::open(root.join(format!("asset{i}.bin")))
            .unwrap()
            .set_modified(stale)
            .unwrap();
    }
    // As with a missing git-lfs, the shell exits before replying to the handshake.
    git_success(
        root,
        &[
            "config",
            "filter.broken.process",
            "echo $$ >> .git/filter-pids; exit 127",
        ],
    );
    let repo = open_repo(root);
    for _ in 0..2 {
        assert!(repo.status_impl().is_err());
        let attempts = assert_reaped(root);
        assert!(
            attempts <= 8,
            "{attempts} attempts for at most eight workers"
        );
        std::fs::remove_file(root.join(".git/filter-pids")).unwrap();
    }
}

#[test]
fn single_file_filters_finish_on_eof_and_preserve_optional_fallback() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let repo = open_gix(dir.path());
    let mut state = driver::State::new(repo.command_context().unwrap());
    for (required, exit, expected) in [(true, 0, "filtered\n"), (false, 1, "original\n")] {
        let driver = Driver {
            name: "test".into(),
            clean: Some(
                format!("echo $$ >> .git/filter-pids; cat >/dev/null; echo filtered; exit {exit}")
                    .into(),
            ),
            process: None,
            smudge: None,
            required,
        };
        let mut output = state
            .apply(
                &driver,
                &mut &b"original\n"[..],
                driver::Operation::Clean,
                driver::apply::Context {
                    rela_path: "file".into(),
                    ref_name: None,
                    treeish: None,
                    blob: None,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(output.read(&mut []).unwrap(), 0);
        let mut data = String::new();
        output.read_to_string(&mut data).unwrap();
        assert_eq!(data, expected);
    }
    assert_eq!(assert_reaped(dir.path()), 2);
}

#[test]
fn abandoning_a_one_shot_filter_reaps_its_child() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let repo = open_gix(dir.path());
    let mut state = driver::State::new(repo.command_context().unwrap());
    let driver = Driver {
        name: "test".into(),
        clean: Some("echo $$ > .git/filter-pids; echo ready; exec cat".into()),
        process: None,
        smudge: None,
        required: true,
    };
    let mut output = state
        .apply(
            &driver,
            &mut std::io::repeat(0).take(1024 * 1024),
            driver::Operation::Clean,
            driver::apply::Context {
                rela_path: "file".into(),
                ref_name: None,
                treeish: None,
                blob: None,
            },
        )
        .unwrap()
        .unwrap();
    let mut ready = [0; 6];
    output.read_exact(&mut ready).unwrap();
    assert_eq!(&ready, b"ready\n");
    drop(output);
    assert_eq!(assert_reaped(dir.path()), 1);
}
