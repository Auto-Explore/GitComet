use crate::test_support::{git_success, init_test_repo, open_gix, open_repo, write_file};
use crate::util::process_budget::ProcessBudget;
use gitcomet_core::services::CancellationToken;
use gix::filter::plumbing::{Driver, Pipeline, driver};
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

// The startup packets are fixed. Consume input until the pipeline closes
// stdin so we can inspect the lifetime of a successfully cached client.
fn process_driver(name: &str, response: &str) -> Driver {
    scripted_driver(name, &[response, ""])
}

fn scripted_driver(name: &str, responses: &[&str]) -> Driver {
    let mut replies = String::new();
    for line in [
        "git-filter-server\n",
        "version=2\n",
        "",
        "capability=clean\n",
        "",
    ]
    .into_iter()
    .chain(responses.iter().copied())
    {
        if line.is_empty() {
            replies.push_str("0000");
        } else {
            replies.push_str(&format!("{:04x}{line}", line.len() + 4));
        }
    }
    let program = format!(
        "echo $$ >> .git/filter-pids; printf '%s' '{replies}'; exec cat >/dev/null # {name}"
    );
    Driver {
        name: name.into(),
        process: Some(program.into()),
        clean: None,
        smudge: None,
        required: true,
    }
}

fn pipeline(root: &Path) -> Pipeline {
    let repo = open_gix(root);
    let mut options = gix::filter::Pipeline::options(&repo).unwrap();
    options.drivers = vec![process_driver("first", ""), process_driver("second", "")];
    Pipeline::new(repo.command_context().unwrap(), repo.object_hash(), options)
}

fn start(pipeline: &mut Pipeline, index: usize) -> gix::Result<()> {
    let driver = pipeline.options_mut().drivers[index].clone();
    let process = pipeline.driver_state_mut().maybe_launch_process(
        &driver,
        driver::Operation::Clean,
        "file".into(),
    )?;
    assert!(matches!(process, Some(driver::Process::MultiFile { .. })));
    Ok(())
}

#[test]
fn cached_processes_share_capacity_and_queued_workers_can_cancel() {
    static BUDGET: ProcessBudget = ProcessBudget::new(2, 0);
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let token = CancellationToken::new();
    let mut first = pipeline(dir.path());
    assert_eq!(
        super::worker_limit::limit_processes(&BUDGET, &mut first, &token),
        2
    );
    let mut second = first.clone();
    assert_eq!(BUDGET.in_use(), 0, "unused filters claim nothing");
    start(&mut first, 0).unwrap();
    assert_eq!(
        BUDGET.in_use(),
        2,
        "reserve all drivers before the first spawn"
    );
    start(&mut first, 1).unwrap();
    start(&mut first, 0).unwrap();
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let _ = tx.send(start(&mut second, 0));
        });
        BUDGET.wait_for_waiter();
        token.cancel();
        let result = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(first);
        assert!(result.expect("cancelled while queued").is_err());
    });
    assert_eq!(assert_reaped(dir.path()), 2);
    assert_eq!(BUDGET.in_use(), 0);
}

#[test]
fn more_drivers_than_slots_reap_the_previous_client_before_reuse() {
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let mut worker = pipeline(dir.path());
    assert_eq!(
        super::worker_limit::limit_processes(&BUDGET, &mut worker, &CancellationToken::new()),
        1
    );
    start(&mut worker, 0).unwrap();
    let first = std::fs::read_to_string(dir.path().join(".git/filter-pids")).unwrap();
    start(&mut worker, 1).unwrap();
    let pid = Pid::from_raw(first.trim().parse().unwrap()).unwrap();
    assert!(matches!(
        waitpid(Some(pid), WaitOptions::NOHANG),
        Err(rustix::io::Errno::CHILD)
    ));
    drop(worker);
    assert_eq!(assert_reaped(dir.path()), 2);
    assert_eq!(BUDGET.in_use(), 0);
}

fn apply<'a>(
    state: &'a mut driver::State,
    filter: &Driver,
    operation: driver::Operation,
) -> gix::Result<Option<Box<dyn std::io::Read + 'a>>> {
    state.apply(
        filter,
        &mut &b"content"[..],
        operation,
        driver::apply::Context {
            rela_path: "file".into(),
            ref_name: None,
            treeish: None,
            blob: None,
        },
    )
}

#[test]
fn required_filter_must_provide_the_requested_operation() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let mut worker = pipeline(dir.path());
    let state = worker.driver_state_mut();
    // Both programs only support clean. Only optional filters may pass the
    // original bytes through unmodified for a missing smudge operation.
    let single = Driver {
        name: "single".into(),
        clean: Some("cat".into()),
        smudge: None,
        process: None,
        required: true,
    };
    for mut filter in [single, process_driver("persistent", "")] {
        assert!(apply(state, &filter, driver::Operation::Smudge).is_err());
        filter.required = false;
        assert!(
            apply(state, &filter, driver::Operation::Smudge)
                .unwrap()
                .is_none()
        );
    }
    drop(worker);
    assert_eq!(assert_reaped(dir.path()), 1);
}

#[test]
fn invalid_status_reaps_an_established_filter_immediately() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let mut worker = pipeline(dir.path());
    for (name, status) in [("invalid", "status=unexpected\n"), ("missing", "")] {
        let filter = process_driver(name, status);
        assert!(apply(worker.driver_state_mut(), &filter, driver::Operation::Clean).is_err());
    }
    assert_eq!(assert_reaped(dir.path()), 2);
}

#[test]
fn process_reads_stop_at_each_trailer_across_packet_and_buffer_sizes() {
    let dir = tempfile::tempdir().unwrap();
    init_test_repo(dir.path());
    let mut worker = pipeline(dir.path());
    // Vary packet and reader boundaries independently on the same connection.
    // Both an empty trailer and an explicit success complete a file.
    let mut seed = 0x714_u64;
    let mut width = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        1 + ((seed >> 33) % 13) as usize
    };
    let data = "abcdefghijklmnopqrstuvwxyz012345";
    let mut replies = Vec::new();
    for len in 0..=data.len() {
        replies.extend(["status=success\n", ""]);
        let mut start = 0;
        while start < len {
            let end = (start + width()).min(len);
            replies.push(&data[start..end]);
            start = end;
        }
        replies.push("");
        if len % 2 == 0 {
            replies.push("status=success\n");
        }
        replies.push("");
    }
    let filter = scripted_driver("many", &replies);
    for len in 0..=data.len() {
        let mut reader = apply(worker.driver_state_mut(), &filter, driver::Operation::Clean)
            .unwrap()
            .unwrap();
        let mut output = Vec::new();
        let mut buffer = [0; 13];
        loop {
            assert_eq!(reader.read(&mut []).unwrap(), 0);
            let read = reader.read(&mut buffer[..width()]).unwrap();
            if read == 0 {
                break;
            }
            output.extend_from_slice(&buffer[..read]);
        }
        assert_eq!(output, &data.as_bytes()[..len]);
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    }
    drop(worker);
    assert_eq!(assert_reaped(dir.path()), 1);
}
