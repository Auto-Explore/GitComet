use super::*;
use crate::test_support::git_success;

#[cfg(windows)]
#[test]
fn windows_tree_termination_helper_stops_a_running_process_without_a_console() {
    // No `cmd /C` wrapper: its `ping` could start after taskkill walks the
    // tree, outlive the test and keep the test's inherited output pipes open.
    let mut command = Command::new("ping.exe");
    configure_background_command(&mut command);
    let mut child = command
        .args(["-n", "30", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the synthetic process");
    let result = gitcomet_win32_window_utils::terminate_process_tree(child.id());
    // Windows termination is asynchronous; helper exit is not a notification
    // that the target has finished exiting.
    let deadline = Instant::now() + Duration::from_secs(30);
    let already_exited = loop {
        let status = child.try_wait().expect("query the process");
        if status.is_some() || Instant::now() >= deadline {
            break status;
        }
        thread::sleep(Duration::from_millis(10));
    };
    // Keep failure paths from leaving the synthetic process running.
    let _ = child.kill();
    let _ = child.wait();
    result.expect("run the process-tree termination helper");
    assert!(already_exited.is_some_and(|status| !status.success()));
}

#[test]
fn fnv_preserves_existing_cache_hashes() {
    for (bytes, expected) in [
        (&b""[..], 0xcbf2_9ce4_8422_2325),
        (&b"hello"[..], 0xa430_d846_80aa_bd0b),
        (&b"/tmp/repo\0\xff"[..], 0xa2a3_b27f_0667_4725),
    ] {
        assert_eq!(fnv1a_64(bytes), expected);
    }
}

#[test]
fn activity_progress_deadline_survives_continuous_small_chunks() {
    let start = Instant::now();
    let mut buffer = ActivityOutputBuffer::default();
    for ms in [0, 20, 40, 60, 80] {
        buffer.push(
            GitOutputStream::Stderr,
            "progress\r".into(),
            start + Duration::from_millis(ms),
        );
        assert!(!buffer.ready(start + Duration::from_millis(ms)));
    }
    assert_eq!(
        buffer.wait(start + Duration::from_millis(90)),
        Duration::from_millis(10)
    );
    buffer.push(
        GitOutputStream::Stderr,
        "still transferring\r".into(),
        start + GIT_ACTIVITY_OUTPUT_FLUSH,
    );
    assert!(buffer.ready(start + GIT_ACTIVITY_OUTPUT_FLUSH));
    let chunks = buffer.take();
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].text.ends_with("still transferring\r"));
    assert!(!buffer.ready(start + Duration::from_secs(1)));
    assert_eq!(
        buffer.wait(start + Duration::from_secs(1)),
        GIT_ACTIVITY_OUTPUT_FLUSH
    );
}

#[test]
fn activity_progress_flushes_large_output_and_preserves_stream_order() {
    let start = Instant::now();
    let mut buffer = ActivityOutputBuffer::default();
    buffer.push(GitOutputStream::Stdout, "out".into(), start);
    buffer.push(GitOutputStream::Stderr, "err".into(), start);
    buffer.push(
        GitOutputStream::Stdout,
        "x".repeat(GIT_ACTIVITY_OUTPUT_BATCH_BYTES - 6),
        start,
    );
    assert!(buffer.ready(start));
    let chunks = buffer.take();
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0].stream, GitOutputStream::Stdout);
    assert_eq!(chunks[1].stream, GitOutputStream::Stderr);
    assert_eq!(chunks[2].stream, GitOutputStream::Stdout);
}

#[test]
fn activity_output_drains_final_partial_batch_on_disconnect() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let context = GitOperationContext::new("output", move |_, event| {
        if let GitOperationEvent::Output { chunks } = event {
            captured.lock().unwrap().extend(chunks);
        }
    });
    let (sender, handle) = start_activity_output_aggregator(Some(&context)).unwrap();
    sender
        .as_ref()
        .unwrap()
        .send((GitOutputStream::Stderr, "final λ\r".into()))
        .unwrap();
    drop(sender);
    join_activity_output_aggregator(handle);
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].text, "final λ\r");
}
use gitcomet_core::auth::askpass::{
    GITCOMET_ASKPASS_PASSPHRASE_PROMPT_LOG_ENV, GITCOMET_ASKPASS_PROMPT_LOG_ENV, PromptAuth,
};
use gitcomet_core::auth::{
    CachedPassphraseEntry, GITCOMET_AUTH_CACHE_SIZE_ENV, GITCOMET_AUTH_KIND_ENV,
    GITCOMET_AUTH_KIND_HOST_VERIFICATION, GITCOMET_AUTH_KIND_PASSPHRASE,
    GITCOMET_AUTH_KIND_PASSPHRASE_CACHED, GITCOMET_AUTH_KIND_USERNAME_PASSWORD,
    GITCOMET_AUTH_SECRET_ENV, GITCOMET_AUTH_USERNAME_ENV, GitAuthKind, StagedGitAuth,
};
use std::process::Command;
use std::sync::Mutex;

const GITPY_FOR_EACH_REF_WITH_PATH_COMPONENT: &[u8] =
    include_bytes!("../../tests/fixtures/gitpython/for_each_ref_with_path_component");
const GITPY_UNCOMMON_BRANCH_PREFIX_FETCH_HEAD: &str =
    include_str!("../../tests/fixtures/gitpython/uncommon_branch_prefix_FETCH_HEAD");
const GITPY_REV_LIST_SINGLE: &str = include_str!("../../tests/fixtures/gitpython/rev_list_single");
const GITPY_REV_LIST_COMMIT_STATS: &str =
    include_str!("../../tests/fixtures/gitpython/rev_list_commit_stats");

#[cfg(unix)]
#[test]
fn path_buf_from_git_bytes_preserves_non_utf8_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let raw_path = b"docs/\xff-topic.md";
    let path = path_buf_from_git_bytes(raw_path, "test").expect("path conversion");
    assert_eq!(path.as_os_str(), OsStr::from_bytes(raw_path));
}

#[cfg(unix)]
#[test]
fn git_stage_blob_spec_preserves_non_utf8_path_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let path = Path::new(OsStr::from_bytes(b"nested/\xff-file.bin"));
    let rev = git_stage_blob_spec(2, path).expect("stage spec");
    assert_eq!(rev.as_os_str().as_bytes(), b":2:nested/\xff-file.bin");
}

#[cfg(windows)]
#[test]
fn git_stage_blob_spec_normalizes_windows_separators() {
    let rev = git_stage_blob_spec(3, Path::new(r"nested\file.bin")).expect("stage spec");
    assert_eq!(
        rev.to_str()
            .expect("ascii revision should be valid unicode"),
        ":3:nested/file.bin"
    );
}

fn gitpython_fetch_head_to_remote_ref_output(fetch_head: &str, remote: &str) -> String {
    let mut out = String::new();
    for line in fetch_head.lines() {
        let Some((sha, rest)) = line.split_once('\t') else {
            continue;
        };
        let sha = sha.trim();
        if sha.is_empty() {
            continue;
        }
        let Some(start) = rest.find("'refs/") else {
            continue;
        };
        let refs_and_after = &rest[start + 1..];
        let Some((full_ref, _)) = refs_and_after.split_once('\'') else {
            continue;
        };
        let short_ref = full_ref.strip_prefix("refs/").unwrap_or(full_ref);
        out.push_str(remote);
        out.push('/');
        out.push_str(short_ref);
        out.push('\t');
        out.push_str(sha);
        out.push('\n');
    }
    out
}

#[cfg(unix)]
fn shell_command(script: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(script);
    cmd
}

#[cfg(windows)]
fn shell_command(script: &str) -> Command {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", script]);
    cmd
}

#[cfg(unix)]
fn failing_command_with_streams() -> Command {
    shell_command("printf out; printf err >&2; exit 7")
}

#[cfg(windows)]
fn failing_command_with_streams() -> Command {
    shell_command("[Console]::Out.Write('out'); [Console]::Error.Write('err'); exit 7")
}

#[cfg(unix)]
fn failing_command_with_stdout_only() -> Command {
    shell_command("printf 'stdout only'; exit 9")
}

#[cfg(windows)]
fn failing_command_with_stdout_only() -> Command {
    shell_command("[Console]::Out.Write('stdout only'); exit 9")
}

#[cfg(unix)]
fn failing_command_with_missing_gpg() -> Command {
    shell_command(
        "printf 'error: cannot run gpg: No such file or directory\nerror: gpg failed to sign the data:\nfatal: failed to write commit object\n' >&2; exit 128",
    )
}

#[cfg(windows)]
fn failing_command_with_missing_gpg() -> Command {
    shell_command(
        "[Console]::Error.Write(\"error: cannot run gpg: No such file or directory`nerror: gpg failed to sign the data:`nfatal: failed to write commit object`n\"); exit 128",
    )
}

#[cfg(unix)]
fn failing_command_with_gpg_signing_error() -> Command {
    shell_command(
        "printf 'error: gpg failed to sign the data\nfatal: failed to write commit object\n' >&2; exit 128",
    )
}

#[cfg(windows)]
fn failing_command_with_gpg_signing_error() -> Command {
    shell_command(
        "[Console]::Error.Write(\"error: gpg failed to sign the data`nfatal: failed to write commit object`n\"); exit 128",
    )
}

#[cfg(unix)]
fn failing_command_with_missing_gpg_program_path() -> Command {
    shell_command(
        "printf 'error: cannot run /opt/homebrew/bin/gpg: Datei oder Verzeichnis nicht gefunden\nerror: gpg failed to sign the data:\nfatal: failed to write commit object\n' >&2; exit 128",
    )
}

#[cfg(windows)]
fn failing_command_with_missing_gpg_program_path() -> Command {
    shell_command(
        "[Console]::Error.Write(\"error: cannot run C:/Program Files/Git/usr/bin/gpg.exe: Het systeem kan het opgegeven bestand niet vinden.`nerror: gpg failed to sign the data:`nfatal: failed to write commit object`n\"); exit 128",
    )
}

#[cfg(unix)]
fn sleep_command(seconds: u64) -> Command {
    shell_command(&format!("sleep {seconds}"))
}

#[cfg(windows)]
fn sleep_command(seconds: u64) -> Command {
    shell_command(&format!("Start-Sleep -Seconds {seconds}"))
}

fn write_test_hook(workdir: &Path, name: &str, script: &str) {
    let hooks = workdir.join(".githooks");
    std::fs::create_dir_all(&hooks).expect("create test hooks directory");
    gitcomet_core::test_support::script::write_executable(&hooks.join(name), script);
}

#[test]
fn hook_free_commands_do_not_enable_trace2() {
    let operation = GitOperationContext::new("test", |_, _| {});
    for args in [
        vec![
            "-c",
            "protocol.ext.allow=never",
            "-C",
            "unicode space é",
            "remote",
            "set-url",
            "--",
            "origin",
            "url",
        ],
        vec!["--no-optional-locks", "config", "--get", "core.editor"],
        vec!["config", "get", "user.name"],
    ] {
        let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
        cmd.args(args);
        assert!(Trace2Monitor::start(&mut cmd, Some(&operation), &LivenessClock::new()).is_none());
        assert!(!cmd.get_envs().any(|(key, _)| key == "GIT_TRACE2_EVENT"));
    }
    for args in [
        vec!["commit", "-m", "hook"],
        vec!["status", "--porcelain=v2"],
        vec!["remote", "update"],
        vec!["config", "--edit"],
        vec!["--paginate", "config", "--list"],
        vec!["--unknown", "config", "--list"],
        vec!["custom-alias"],
        vec!["-C"],
    ] {
        let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
        cmd.args(args);
        assert!(!command_is_known_hook_free(&cmd));
        assert!(Trace2Monitor::start(&mut cmd, Some(&operation), &LivenessClock::new()).is_some());
    }
    let mut wrapper = Command::new("custom-git-wrapper");
    wrapper.args(["remote", "set-url", "origin", "url"]);
    assert!(!command_is_known_hook_free(&wrapper));
    let mut custom_git = Command::new("custom/bin/git.exe");
    custom_git.args(["remote", "set-url", "origin", "url"]);
    assert!(!command_is_known_hook_free(&custom_git));
}

#[test]
fn trace2_monitor_finish_and_drop_wake_a_parked_worker() {
    for finish in [false, true] {
        let done = Arc::new(AtomicBool::new(false));
        let worker_done = Arc::clone(&done);
        let (ready_tx, ready_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            while !worker_done.load(Ordering::Acquire) {
                ready_tx.send(()).unwrap();
                // A long poll makes the regression independent of tight
                // elapsed-time assertions on a loaded CI machine.
                thread::park_timeout(Duration::from_secs(30));
            }
        });
        let worker = handle.thread().clone();
        let monitor = Trace2Monitor {
            _path: tempfile::NamedTempFile::new().unwrap().into_temp_path(),
            done,
            handle: Some(handle),
        };
        ready_rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let shutdown = thread::spawn(move || {
            if finish {
                monitor.finish();
            } else {
                drop(monitor);
            }
            stopped_tx.send(()).unwrap();
        });
        let result = stopped_rx.recv_timeout(Duration::from_secs(30));
        // Clean up promptly even if shutdown failed to wake the worker.
        worker.unpark();
        shutdown.join().unwrap();
        result.expect("trace monitor shutdown must wake its worker");
    }
}

#[test]
fn trace2_monitor_finish_and_drop_drain_the_final_unterminated_event() {
    for finish in [false, true] {
        let (sender, receiver) = mpsc::channel();
        let context = GitOperationContext::new("trace drain", move |_, event| {
            sender.send(event).unwrap();
        });
        let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
        let monitor =
            Trace2Monitor::start(&mut cmd, Some(&context), &LivenessClock::new()).unwrap();
        std::fs::write(
            &monitor._path,
            concat!(
                "{\"event\":\"child_start\",\"sid\":\"test\",\"child_id\":1,",
                "\"child_class\":\"hook\",\"hook_name\":\"pre-commit\"}\n",
                "{\"event\":\"child_exit\",\"sid\":\"test\",\"child_id\":1,\"code\":7}"
            ),
        )
        .unwrap();
        if finish {
            monitor.finish();
        } else {
            drop(monitor);
        }
        let events: Vec<_> = receiver.try_iter().collect();
        assert!(matches!(events.as_slice(), [
            GitOperationEvent::HookStarted { name, id },
            GitOperationEvent::HookFinished { name: finished_name, id: finished_id, exit_code: Some(7), .. },
        ] if name == "pre-commit" && finished_name == name && finished_id == id));
    }
}

#[test]
fn operation_context_reports_real_hooks_output_and_exit_codes() {
    let repo = tempfile::tempdir().expect("create test repository");
    git_success(repo.path(), &["init", "--quiet"]);
    git_success(repo.path(), &["config", "user.name", "GitComet Test"]);
    git_success(
        repo.path(),
        &["config", "user.email", "gitcomet@example.invalid"],
    );
    git_success(repo.path(), &["config", "commit.gpgsign", "false"]);
    git_success(repo.path(), &["config", "core.hooksPath", ".githooks"]);
    write_test_hook(
        repo.path(),
        "pre-commit",
        "#!/bin/sh\nprintf 'pre-commit stdout\\n'\nprintf 'pre-commit stderr\\n' >&2\n",
    );
    write_test_hook(
        repo.path(),
        "post-commit",
        "#!/bin/sh\nprintf 'post-commit stdout\\n'\nprintf 'post-commit stderr\\n' >&2\nexit 7\n",
    );
    std::fs::write(repo.path().join("file.txt"), "content\n").expect("write test file");
    git_success(repo.path(), &["add", "--", "file.txt"]);

    let events = Arc::new(Mutex::new(Vec::<GitOperationEvent>::new()));
    let captured = Arc::clone(&events);
    let operation = GitOperationContext::new("Commit", move |_, event| {
        captured
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(event);
    });
    let mut cmd = git_workdir_cmd_for(repo.path());
    cmd.args(["commit", "--quiet", "-m", "exercise hooks"]);
    {
        let _scope = git_operation::attach(&operation);
        run_git_simple(cmd, "git commit")
            .expect("post-commit failures must not fail the outer commit");
    }

    let events = events.lock().unwrap_or_else(|error| error.into_inner());
    let started = events
        .iter()
        .filter_map(|event| match event {
            GitOperationEvent::HookStarted { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(started, ["pre-commit", "post-commit"]);

    let finished = events
        .iter()
        .filter_map(|event| match event {
            GitOperationEvent::HookFinished {
                name, exit_code, ..
            } => Some((name.as_str(), *exit_code)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        finished,
        [("pre-commit", Some(0)), ("post-commit", Some(7))]
    );

    let output = events
        .iter()
        .filter_map(|event| match event {
            GitOperationEvent::Output { chunks } => Some(chunks),
            _ => None,
        })
        .flatten()
        .map(|chunk| chunk.text.as_str())
        .collect::<String>();
    assert!(output.contains("pre-commit stdout"));
    assert!(output.contains("pre-commit stderr"));
    assert!(output.contains("post-commit stdout"));
    assert!(output.contains("post-commit stderr"));
}

#[test]
fn metadata_output_keeps_status_and_bytes_without_operation_events() {
    let (sender, receiver) = mpsc::channel();
    let operation = GitOperationContext::new("metadata", move |_, event| {
        sender.send(event).unwrap();
    });
    let _scope = git_operation::attach(&operation);
    let output = run_git_metadata_output(failing_command_with_streams(), "git metadata").unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr, b"err");
    assert!(receiver.try_iter().next().is_none());
}

#[test]
fn metadata_output_observes_attached_cancellation_before_spawn() {
    let operation = GitOperationContext::new("metadata", |_, _| {});
    let _scope = git_operation::attach(&operation);
    assert!(git_operation::cancel(operation.id()));
    let error = run_git_metadata_output(
        Command::new("gitcomet-command-that-must-not-be-spawned"),
        "git metadata",
    )
    .unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
}

#[test]
fn run_git_with_output_failure_preserves_structured_details() {
    let err = run_git_with_output(failing_command_with_streams(), "git synthetic")
        .expect_err("expected failing command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            assert_eq!(failure.command(), "git synthetic");
            assert_eq!(failure.id(), GitFailureId::CommandFailed);
            assert_eq!(failure.exit_code(), Some(7));
            assert_eq!(failure.stdout(), b"out");
            assert_eq!(failure.stderr(), b"err");
            assert_eq!(failure.detail(), Some("err"));
            assert_eq!(failure.to_string(), "git synthetic failed: err");
            assert_eq!(failure.auth_outcome(), Some(&AuthOutcome::NotRequested));
        }
        other => panic!("expected structured git failure, got {other:?}"),
    }
}

#[test]
fn run_git_with_output_failure_falls_back_to_stdout_when_stderr_is_empty() {
    let err = run_git_with_output(failing_command_with_stdout_only(), "git synthetic")
        .expect_err("expected failing command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            assert_eq!(failure.command(), "git synthetic");
            assert_eq!(failure.id(), GitFailureId::CommandFailed);
            assert_eq!(failure.exit_code(), Some(9));
            assert_eq!(failure.stdout(), b"stdout only");
            assert_eq!(failure.stderr(), b"");
            assert_eq!(failure.detail(), Some("stdout only"));
            assert_eq!(failure.to_string(), "git synthetic failed: stdout only");
        }
        other => panic!("expected structured git failure, got {other:?}"),
    }
}

#[test]
fn porcelain_push_reports_the_stale_branch_in_an_atomic_rejection() {
    let stdout = b"To /repo.git\n!\t123:refs/heads/main\t[rejected] (atomic push failed)\n\
        !\t456:refs/heads/topic/one\t[rejected] (stale info)\r\nDone\n";
    let reason = rejected_push_branch(stdout).unwrap();
    assert!(reason.contains("topic/one"));
    assert!(reason.contains("Fetch"));
    assert!(!reason.contains("/repo.git"));
}

#[test]
fn porcelain_push_keeps_other_rejection_reasons_without_suggesting_a_fetch() {
    let stdout = b"!\t123:refs/heads/main\t[remote rejected] (protected branch)\n";
    let reason = rejected_push_branch(stdout).unwrap();
    assert!(reason.contains("protected branch"));
    assert!(!reason.contains("Fetch"));
    assert_eq!(
        rejected_push_branch(b"!\t:refs/tags/v1\t[rejected] (stale info)\n!\tmalformed\n"),
        None
    );
}

#[test]
fn run_git_failure_adds_gpg_signing_hint() {
    let err = run_git_with_output(failing_command_with_missing_gpg(), "git commit")
        .expect_err("expected failing command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            let detail = failure.detail().expect("expected failure detail");
            assert!(detail.contains("cannot run gpg"));
            assert!(detail.contains("GUI app PATH"));
            assert!(detail.contains("git config --global gpg.program /path/to/gpg"));
        }
        other => panic!("expected structured git failure, got {other:?}"),
    }
}

#[test]
fn run_git_failure_does_not_add_path_hint_for_other_gpg_signing_errors() {
    let err = run_git_with_output(failing_command_with_gpg_signing_error(), "git commit")
        .expect_err("expected failing command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            let detail = failure.detail().expect("expected failure detail");
            assert!(detail.contains("gpg failed to sign the data"));
            assert!(!detail.contains("GUI app PATH"));
            assert!(!detail.contains("git config --global gpg.program /path/to/gpg"));
        }
        other => panic!("expected structured git failure, got {other:?}"),
    }
}

#[test]
fn run_git_failure_adds_gpg_signing_hint_for_missing_gpg_program_path() {
    let err = run_git_with_output(
        failing_command_with_missing_gpg_program_path(),
        "git commit",
    )
    .expect_err("expected failing command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            let detail = failure.detail().expect("expected failure detail");
            assert!(detail.contains("cannot run"));
            assert!(detail.contains("gpg"));
            assert!(detail.contains("GUI app PATH"));
            assert!(detail.contains("git config --global gpg.program /path/to/gpg"));
        }
        other => panic!("expected structured git failure, got {other:?}"),
    }
}

#[test]
fn classifies_git_lfs_failures_from_stderr() {
    let cases = [
        (
            "git-lfs filter-process: line 1: git-lfs: command not found\nfatal: a.bin: smudge filter lfs failed",
            GitFailureId::LfsNotInstalled,
        ),
        (
            "git: 'lfs' is not a git command. See 'git --help'.",
            GitFailureId::LfsNotInstalled,
        ),
        (
            "Error downloading object: a.bin (6667b2d): Smudge error: Error downloading a.bin",
            GitFailureId::LfsObjectMissing,
        ),
        (
            "fatal: a.bin: smudge filter lfs failed",
            GitFailureId::LfsObjectMissing,
        ),
        (
            "Unable to push locked files:\n* art/hero.psd - alice\nerror: failed to push",
            GitFailureId::LfsLocked,
        ),
        (
            "LFS upload failed:\n  (missing) a.bin",
            GitFailureId::LfsUploadFailed,
        ),
        ("fatal: not a git repository", GitFailureId::CommandFailed),
        (
            "error: cannot run gpg: No such file or directory",
            GitFailureId::CommandFailed,
        ),
    ];
    for (stderr, expected) in cases {
        assert_eq!(classify_git_failure(stderr), expected, "{stderr}");
    }
    let detail = add_lfs_failure_hint("boom".to_string(), GitFailureId::LfsNotInstalled);
    assert!(detail.starts_with("boom\n\nHint: Git LFS is not installed"));
    assert_eq!(
        add_lfs_failure_hint("boom".to_string(), GitFailureId::CommandFailed),
        "boom"
    );
}

#[test]
fn classifies_local_overwrites_independently_of_auth_prompt_diagnostics() {
    for stderr in [
        "error: Your local changes to the following files would be overwritten by merge:\n file.txt\nPlease commit your changes or stash them before you merge.\nAborting\nSSH key passphrase prompt:\nEnter passphrase for key 'C:/Users/test/.ssh/id_ed25519':",
        "error: The following untracked working tree files would be overwritten by checkout:\n file.txt",
    ] {
        assert_eq!(
            classify_git_failure(stderr),
            GitFailureId::WorktreeWouldBeOverwritten
        );
    }
}

#[test]
fn classifies_worktree_removal_refusals() {
    for (stderr, blocker) in [
        (
            "fatal: '/tmp/linked' contains modified or untracked files, use --force to delete it",
            WorktreeRemovalBlocker::Changes,
        ),
        (
            "fatal: working trees containing submodules cannot be moved or removed",
            WorktreeRemovalBlocker::Submodules,
        ),
    ] {
        assert_eq!(
            classify_git_failure(stderr),
            GitFailureId::WorktreeRemovalBlocked(blocker),
            "{stderr}"
        );
    }
}

#[test]
fn parsed_stdout_failure_preserves_authoritative_auth_outcome() {
    let error = run_git_parsed_stdout_cancellable(
        failing_command_with_streams(),
        "git synthetic",
        false,
        &CancellationToken::new(),
        |mut stdout| {
            let mut bytes = Vec::new();
            stdout.read_to_end(&mut bytes).unwrap();
            Ok(bytes)
        },
    )
    .expect_err("the process failed after producing stdout");
    let ErrorKind::Git(failure) = error.kind() else {
        panic!("expected structured failure: {error:?}");
    };
    assert_eq!(failure.exit_code(), Some(7));
    assert_eq!(failure.auth_outcome(), Some(&AuthOutcome::NotRequested));
}

/// Real stderr: the LFS hooks' own message, dash's (Debian/Ubuntu `sh`)
/// missing-command form, and a present git-lfs reporting a missing object,
/// whose "no such file or directory" is about the object, not the binary.
#[test]
fn missing_git_lfs_is_told_apart_from_missing_lfs_objects() {
    for stderr in [
        "\nThis repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer wish to use Git LFS, remove this hook by deleting the 'pre-push' file in the hooks directory (set by 'core.hookspath'; usually '.git/hooks').\n\nerror: failed to push some refs to '../r2.git'",
        "git-lfs filter-process: 1: git-lfs: not found\nerror: could not read greeting from subprocess 'git-lfs filter-process'\nfatal: a.bin: clean filter 'lfs' failed",
        "'git-lfs' is not recognized as an internal or external command,\noperable program or batch file.",
    ] {
        assert_eq!(
            classify_git_failure(stderr),
            GitFailureId::LfsNotInstalled,
            "{stderr}"
        );
    }
    let missing_object = "Error downloading object: a.bin (6667b2d): Smudge error: Error reading from media file: open /r/.git/lfs/objects/66/67/6667b2d: no such file or directory\n\nerror: external filter 'git-lfs filter-process' failed\nfatal: a.bin: smudge filter lfs failed";
    assert_eq!(
        classify_git_failure(missing_object),
        GitFailureId::LfsObjectMissing
    );
    assert_ne!(
        classify_git_failure(
            "git-lfs: open .git/lfs/objects/66/67/6667b2d: no such file or directory"
        ),
        GitFailureId::LfsNotInstalled
    );
}

#[test]
fn run_command_with_timeout_returns_structured_timeout_failure() {
    let err = run_command_with_timeout(
        sleep_command(2),
        "git synthetic",
        Duration::from_millis(50),
        None,
    )
    .expect_err("expected timed out command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            assert_eq!(failure.command(), "git synthetic");
            assert_eq!(failure.id(), GitFailureId::Timeout);
            assert!(failure.detail().is_some_and(|detail| {
                detail.contains("set GITCOMET_GIT_COMMAND_TIMEOUT_SECS to override")
            }));
            assert!(
                failure
                    .to_string()
                    .starts_with("git synthetic timed out after")
            );
        }
        other => panic!("expected structured git timeout, got {other:?}"),
    }
}

#[test]
fn git_timeout_reason_survives_nonempty_output() {
    let error = git_timeout_error(
        "git -C /repo pull --rebase --no-prune -- origin refs/heads/main",
        CommandTimeout::Silence(Duration::from_secs(300)),
        None,
        b"Updating abc123..def456\n".to_vec(),
        b"Receiving objects: 45%\r".to_vec(),
    );
    let ErrorKind::Git(failure) = error.kind() else {
        panic!("expected structured timeout: {error:?}");
    };
    assert_eq!(failure.id(), GitFailureId::Timeout);
    assert_eq!(
        failure.detail(),
        Some(
            "after 300 seconds without output or progress (set GITCOMET_GIT_COMMAND_TIMEOUT_SECS to override)"
        )
    );
    assert_eq!(failure.stdout(), b"Updating abc123..def456\n");
    assert_eq!(failure.stderr(), b"Receiving objects: 45%\r");
}

#[test]
fn git_command_wait_poll_is_short_for_fast_commands_and_capped_for_slow_ones() {
    assert_eq!(
        git_command_wait_poll(Duration::from_micros(500), Duration::from_secs(1)),
        Some(Duration::from_micros(250))
    );
    assert_eq!(
        git_command_wait_poll(Duration::from_millis(10), Duration::from_secs(1)),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        git_command_wait_poll(Duration::from_millis(50), Duration::from_secs(1)),
        Some(Duration::from_millis(5))
    );
    assert_eq!(
        git_command_wait_poll(Duration::from_millis(50), Duration::from_millis(2)),
        Some(Duration::from_millis(2))
    );
    assert_eq!(
        git_command_wait_poll(Duration::from_millis(50), Duration::ZERO),
        None
    );
}

#[cfg(unix)]
#[test]
fn history_rename_wait_is_not_extended_by_progress() {
    let output = run_git_capture_bytes_within(
        shell_command("for i in 1 2 3 4 5 6; do echo tick; sleep 0.1; done"),
        "git synthetic",
        Some(Duration::from_millis(300)),
        &CancellationToken::new(),
    )
    .unwrap();
    assert!(output.is_none());
}

#[cfg(unix)]
#[test]
fn chatty_command_outlives_a_silence_deadline_shorter_than_its_runtime() {
    let output = run_command_with_timeout(
        shell_command("for i in 1 2 3 4 5 6; do echo tick; sleep 0.25; done"),
        "git synthetic",
        Duration::from_millis(600),
        None,
    )
    .expect("regular output keeps the command alive");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .matches("tick")
            .count(),
        6
    );
}

/// git-lfs prints nothing without a TTY, so its progress file is the only
/// sign of life. A checkout (or a new worktree's) can bring LFS into a
/// repository whose current commit has none, so it is monitored all the same.
#[cfg(unix)]
#[test]
fn checkout_that_brings_in_lfs_stays_alive_through_its_progress_file() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    let git = |args: &[&str]| {
        let mut cmd = crate::test_support::git_command();
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
            .arg(workdir)
            .args(args);
        assert!(cmd.status().unwrap().success(), "{args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "no lfs"]);
    git(&["switch", "-q", "-c", "assets"]);
    std::fs::write(workdir.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(workdir.join("a.bin"), "content\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "lfs"]);
    git(&["switch", "-q", "main"]);
    git(&[
        "config",
        "filter.lfs.smudge",
        "for i in 1 2 3 4 5 6 7 8 9 10; do if [ -n \"$GIT_LFS_PROGRESS\" ]; then \
         echo \"download $i/10 1/1 a.bin\" >> \"$GIT_LFS_PROGRESS\"; fi; sleep 0.2; done; cat",
    ]);
    git(&["config", "filter.lfs.required", "true"]);
    let repo = crate::test_support::open_repo(workdir);
    let worktree = dir.path().join("wt");
    let worktree_arg = worktree.to_str().unwrap();
    for (label, args, checked_out) in [
        (
            "git worktree add",
            vec!["worktree", "add", "-q", "--detach", worktree_arg, "assets"],
            worktree.as_path(),
        ),
        ("git checkout", vec!["checkout", "-q", "assets"], workdir),
    ] {
        let mut cmd = repo.git_workdir_cmd();
        cmd.args(&args);
        // 2 s of filter runtime outlasts the 1.5 s deadline only through the
        // progress file; the slack absorbs git startup/exit on loaded runners.
        run_command_with_timeout(cmd, label, Duration::from_millis(1500), None)
            .unwrap_or_else(|e| panic!("progress lines keep `{label}` alive: {e}"));
        assert_eq!(
            std::fs::read_to_string(checked_out.join("a.bin")).unwrap(),
            "content\n"
        );
    }
}

#[test]
fn submodule_and_worktree_checkouts_may_transfer_lfs_content() {
    for args in [["submodule", "update"], ["worktree", "add"]] {
        let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
        cmd.args(args);
        assert!(may_transfer_lfs_content(&cmd), "{args:?}");
    }
}

#[test]
fn lfs_progress_drains_a_line_written_during_the_last_emit() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "download 1/2 500/1000 a.bin\n").unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let writer_done = Arc::clone(&done);
    let path = file.path().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let context = GitOperationContext::new("lfs progress", move |_, event| {
        if !writer_done.load(Ordering::Acquire) {
            use std::io::Write;
            let mut writer = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(writer, "download 2/2 1000/1000 a.bin").unwrap();
            writer_done.store(true, Ordering::Release);
        }
        sender.send(event).unwrap();
    });
    lfs_progress_tail_loop(file.path(), Some(&context), &done, &LivenessClock::new());
    let events: Vec<_> = receiver.try_iter().collect();
    assert!(
        matches!(events.last(), Some(GitOperationEvent::TransferProgress(p)) if p.bytes_done == 1000),
        "{events:?}"
    );
}

#[test]
fn lfs_progress_monitor_reports_lines_and_keeps_the_command_alive() {
    let (sender, receiver) = mpsc::channel();
    let context = GitOperationContext::new("lfs progress", move |_, event| {
        sender.send(event).unwrap();
    });
    let liveness = LivenessClock::new();
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.args(["lfs", "pull"]);
    let mut monitor = LfsProgressMonitor::start(&mut cmd, Some(&context), &liveness)
        .expect("lfs commands are monitored");
    thread::sleep(Duration::from_millis(40));
    let written = Instant::now();
    std::fs::write(&monitor._path, "download 1/2 500/1000 a.bin\n").unwrap();
    monitor.stop();
    // Bounded by the time since the write, not a fixed 40 ms: a loaded runner
    // can stall between the touch and this check. The clock keeps whole ms.
    assert!(
        liveness.idle() <= written.elapsed() + Duration::from_millis(1),
        "a line counts as activity"
    );
    let events: Vec<_> = receiver.try_iter().collect();
    assert!(
        events.iter().any(|event| matches!(
            event,
            GitOperationEvent::TransferProgress(progress) if progress.files_done == 1 && progress.bytes_total == 1000
        )),
        "{events:?}"
    );

    let mut status = gitcomet_core::test_support::git_fixture::git_command();
    status.arg("status");
    assert!(LfsProgressMonitor::start(&mut status, None, &liveness).is_none());
}

#[test]
fn liveness_clock_measures_time_since_last_touch() {
    let clock = LivenessClock::new();
    thread::sleep(Duration::from_millis(30));
    assert!(clock.idle() >= Duration::from_millis(30));
    // Bound the idle time by a clock read before the touch, not by a fixed
    // budget a descheduled test thread can overrun.
    let before_touch = Instant::now();
    clock.touch();
    let idle = clock.idle();
    // The clock keeps whole milliseconds, so it can read up to one too long.
    assert!(idle <= before_touch.elapsed() + Duration::from_millis(1));
}

fn gitpython_rev_list_fixture_to_pretty_record(fixture: &str) -> String {
    let id = fixture
        .lines()
        .find_map(|line| line.strip_prefix("commit "))
        .expect("rev-list fixture should contain commit id")
        .trim();

    let parents = fixture
        .lines()
        .filter_map(|line| line.strip_prefix("parent "))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");

    let author_line = fixture
        .lines()
        .find(|line| line.starts_with("author "))
        .expect("rev-list fixture should contain author line");
    let author = author_line
        .strip_prefix("author ")
        .and_then(|line| line.split_once(" <").map(|(name, _)| name))
        .expect("author line should include actor and email");
    let time = author_line
        .split_whitespace()
        .rev()
        .nth(1)
        .expect("author line should contain unix timestamp")
        .trim();

    let summary = fixture
        .lines()
        .find_map(|line| line.strip_prefix("    "))
        .unwrap_or_default()
        .trim();

    format!("{id}\x1f{parents}\x1f{author}\x1f{time}\x1f{summary}\x1e")
}

#[test]
fn parse_remote_branches_splits_and_skips_head() {
    let output = "origin/HEAD\tdeadbeef\norigin/main\t1111111\nupstream/feature/foo\t2222222\n\n";
    let branches = parse_remote_branches(output);
    assert_eq!(
        branches,
        vec![
            RemoteBranch {
                remote: "origin".to_string(),
                name: "main".to_string(),
                target: CommitId("1111111".into())
            },
            RemoteBranch {
                remote: "upstream".to_string(),
                name: "feature/foo".to_string(),
                target: CommitId("2222222".into())
            },
        ]
    );
}

#[test]
fn unix_seconds_to_system_time_clamps_negative_to_epoch() {
    assert_eq!(
        unix_seconds_to_system_time_or_epoch(-1),
        SystemTime::UNIX_EPOCH
    );
    assert_eq!(
        unix_seconds_to_system_time_or_epoch(1),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1)
    );
}

#[test]
fn unix_seconds_the_clock_cannot_hold_do_not_panic() {
    // `git commit --date=@999999999999999` is accepted, and Windows' clock
    // ends near the year 30828.
    for seconds in [999_999_999_999_999, i64::MAX] {
        let expected = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64));
        assert_eq!(unix_seconds_to_system_time(seconds), expected);
        assert_eq!(
            unix_seconds_to_system_time_or_epoch(seconds),
            expected.unwrap_or(SystemTime::UNIX_EPOCH)
        );
    }
}

#[test]
fn parse_remote_branches_handles_path_components_from_gitpython_fixture() {
    let raw = std::str::from_utf8(GITPY_FOR_EACH_REF_WITH_PATH_COMPONENT)
        .expect("fixture should be valid UTF-8");
    let mut fields = raw.trim().split('\0');
    let full_ref = fields.next().expect("refname field");
    let oid = fields.next().expect("object id field");
    let short = full_ref
        .strip_prefix("refs/heads/")
        .expect("heads ref prefix in fixture");

    let output = format!("origin/{short}\t{oid}\norigin/HEAD\tdeadbeef\n");
    let branches = parse_remote_branches(&output);

    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].remote, "origin");
    assert_eq!(branches[0].name, "refactoring/feature1");
    assert_eq!(branches[0].target, CommitId(oid.to_string().into()));
}

#[test]
fn parse_git_log_pretty_records_parses_single_commit_from_gitpython_fixture() {
    let output = gitpython_rev_list_fixture_to_pretty_record(GITPY_REV_LIST_SINGLE);
    let page = parse_git_log_pretty_records(&output);

    assert_eq!(page.commits.len(), 1);
    assert!(page.next_cursor.is_none());
    let commit = &page.commits[0];
    assert_eq!(
        commit.id,
        CommitId("4c8124ffcf4039d292442eeccabdeca5af5c5017".into())
    );
    assert_eq!(
        commit.parent_ids.as_slice(),
        &[CommitId("634396b2f541a9f2d58b00be1a07f0c358b999b3".into())]
    );
    assert_eq!(&*commit.author, "Tom Preston-Werner");
    assert_eq!(&*commit.summary, "implement Grit#heads");
    assert_eq!(
        commit.time,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_191_999_972)
    );
}

#[test]
fn parse_git_log_pretty_records_parses_multiple_gitpython_fixtures() {
    let output = format!(
        "{}{}",
        gitpython_rev_list_fixture_to_pretty_record(GITPY_REV_LIST_SINGLE),
        gitpython_rev_list_fixture_to_pretty_record(GITPY_REV_LIST_COMMIT_STATS)
    );
    let page = parse_git_log_pretty_records(&output);

    assert_eq!(page.commits.len(), 2);
    assert!(page.next_cursor.is_none());

    assert_eq!(
        page.commits[1].id,
        CommitId("634396b2f541a9f2d58b00be1a07f0c358b999b3".into())
    );
    assert!(page.commits[1].parent_ids.is_empty());
    assert_eq!(&*page.commits[1].author, "Tom Preston-Werner");
    assert_eq!(&*page.commits[1].summary, "initial grit setup");
    assert!(Arc::ptr_eq(
        &page.commits[0].author,
        &page.commits[1].author
    ));
    assert!(Arc::ptr_eq(
        &page.commits[0].parent_ids[0].0,
        &page.commits[1].id.0
    ));
    assert_eq!(
        page.commits[1].time,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_191_997_100)
    );
}

#[test]
fn parse_git_log_pretty_records_from_reader_matches_string_parser() {
    let output = format!(
        "{}{}",
        gitpython_rev_list_fixture_to_pretty_record(GITPY_REV_LIST_SINGLE),
        gitpython_rev_list_fixture_to_pretty_record(GITPY_REV_LIST_COMMIT_STATS)
    );

    let from_string = parse_git_log_pretty_records(&output);
    let from_reader =
        parse_git_log_pretty_records_from_reader(std::io::Cursor::new(output.as_bytes()))
            .expect("streaming parser");

    assert_eq!(from_reader, from_string);
    assert!(Arc::ptr_eq(
        &from_reader.commits[0].author,
        &from_reader.commits[1].author
    ));
    assert!(Arc::ptr_eq(
        &from_reader.commits[0].parent_ids[0].0,
        &from_reader.commits[1].id.0
    ));
}

#[test]
fn parse_remote_branches_handles_pull_ref_prefixes_from_gitpython_fixture() {
    let mut output = gitpython_fetch_head_to_remote_ref_output(
        GITPY_UNCOMMON_BRANCH_PREFIX_FETCH_HEAD,
        "origin",
    );
    output.push_str("origin/HEAD\tdeadbeef\n");
    let branches = parse_remote_branches(&output);

    let names = branches.iter().map(|b| b.name.as_str()).collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "pull/1/head",
            "pull/1/merge",
            "pull/2/head",
            "pull/2/merge",
            "pull/3/head",
            "pull/3/merge",
        ]
    );
    assert_eq!(branches.len(), 6);
    assert_eq!(
        branches[0].target,
        CommitId("c2e3c20affa3e2b61a05fdc9ee3061dd416d915e".into())
    );
}

#[test]
fn command_may_require_auth_detects_auth_related_git_commands() {
    let mut push = gitcomet_core::test_support::git_fixture::git_command();
    push.args(["-C", "/tmp/repo", "push", "origin", "main"]);
    assert!(command_may_require_auth(&push));

    let mut fetch = gitcomet_core::test_support::git_fixture::git_command();
    fetch.args(["-c", "color.ui=false", "fetch", "--all"]);
    assert!(command_may_require_auth(&fetch));

    let mut ls_remote = gitcomet_core::test_support::git_fixture::git_command();
    ls_remote.args(["ls-remote", "origin"]);
    assert!(command_may_require_auth(&ls_remote));

    let mut commit = gitcomet_core::test_support::git_fixture::git_command();
    commit.args(["commit", "-m", "msg"]);
    assert!(command_may_require_auth(&commit));

    let mut status = gitcomet_core::test_support::git_fixture::git_command();
    status.args(["-C", "/tmp/repo", "status", "--short"]);
    assert!(!command_may_require_auth(&status));

    let mut log = gitcomet_core::test_support::git_fixture::git_command();
    log.args(["log", "--oneline", "-n", "1"]);
    assert!(!command_may_require_auth(&log));
}

#[test]
fn command_may_require_auth_covers_ssh_signing_commands() {
    for args in [
        vec!["commit-tree", "-S", "HEAD^{tree}", "-m", "message"],
        vec!["tag", "-s", "v1", "HEAD"],
        vec!["merge", "--no-ff", "topic"],
        vec!["rebase", "--continue"],
        vec!["cherry-pick", "abc123"],
        vec!["revert", "--no-edit", "abc123"],
        vec!["revert", "--continue"],
        vec!["commit", "--no-verify", "-F", "MERGE_MSG"],
        vec!["am", "--3way"],
    ] {
        let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
        cmd.arg("-C").arg("/tmp/repo").args(&args);
        assert!(
            command_may_require_auth(&cmd),
            "expected askpass for `git {}`",
            args.join(" ")
        );
    }
}

#[test]
fn create_askpass_script_writes_expected_content_and_permissions() {
    let askpass = create_askpass_script().expect("askpass script creation");
    assert!(askpass.path().exists());

    let contents =
        std::fs::read_to_string(askpass.path()).expect("askpass script should be readable");
    assert!(contents.contains("GITCOMET_AUTH_SECRET"));
    assert!(contents.contains("GITCOMET_AUTH_KIND"));
    assert!(contents.contains("host_verification"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mode = std::fs::metadata(askpass.path())
            .expect("askpass metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }
}

#[test]
fn append_host_prompt_to_stderr_includes_logged_prompt_with_fingerprint() {
    let askpass = create_askpass_script().expect("askpass script creation");
    std::fs::write(
        askpass.host_prompt_log_path(),
        "The authenticity of host 'github.com (140.82.121.3)' can't be established.\nED25519 key fingerprint is: SHA256:+DiY...\nAre you sure you want to continue connecting (yes/no/[fingerprint])?",
    )
    .expect("write prompt log");

    let mut stderr = b"Host key verification failed.\n".to_vec();
    append_host_prompt_to_stderr(&mut stderr, &askpass);

    let rendered = String::from_utf8(stderr).expect("stderr should be utf-8 for test");
    assert!(rendered.contains("SSH host verification prompt:"));
    assert!(rendered.contains("ED25519 key fingerprint is: SHA256:+DiY..."));
    assert!(rendered.contains("yes/no/[fingerprint]"));
}

#[test]
fn append_host_prompt_to_stderr_skips_when_prompt_already_present() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let prompt = "Are you sure you want to continue connecting (yes/no/[fingerprint])?";
    std::fs::write(askpass.host_prompt_log_path(), prompt).expect("write prompt log");

    let mut stderr = format!("Host key verification failed.\n{prompt}\n").into_bytes();
    append_host_prompt_to_stderr(&mut stderr, &askpass);

    let rendered = String::from_utf8(stderr).expect("stderr should be utf-8 for test");
    assert_eq!(rendered.matches("SSH host verification prompt:").count(), 0);
    assert_eq!(rendered.matches(prompt).count(), 1);
}

fn command_env_value(cmd: &Command, key: &str) -> Option<String> {
    use std::ffi::OsStr;

    cmd.get_envs().find_map(|(k, v)| {
        if k == OsStr::new(key) {
            v.and_then(|value| value.to_str().map(ToOwned::to_owned))
        } else {
            None
        }
    })
}

fn command_env_removed(cmd: &Command, key: &str) -> bool {
    use std::ffi::OsStr;

    cmd.get_envs()
        .any(|(k, v)| k == OsStr::new(key) && v.is_none())
}

#[test]
fn repository_git_commands_disable_the_ext_protocol() {
    let cmd = git_workdir_cmd_for(Path::new("repo"));
    let args = cmd.get_args().collect::<Vec<_>>();
    assert!(args.windows(2).any(|args| {
        args == [
            std::ffi::OsStr::new("-c"),
            std::ffi::OsStr::new("protocol.ext.allow=never"),
        ]
    }));
}

#[test]
fn repository_git_commands_do_not_start_auto_maintenance() {
    let repo = tempfile::tempdir().expect("tempdir");
    let trace_dir = tempfile::tempdir().expect("trace tempdir");
    let trace = trace_dir.path().join("trace2.json");
    git_success(repo.path(), &["init", "--quiet"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git_success(repo.path(), &["config", key, value]);
    }

    let output = git_workdir_cmd_for(repo.path())
        .env("GIT_TRACE2_EVENT", &trace)
        .args(["commit", "--allow-empty", "--quiet", "-m", "c"])
        .output()
        .expect("run git commit");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Git starts `maintenance run --auto` after every commit unless
    // `maintenance.auto` is false; GitComet only recommends maintenance.
    let events = std::fs::read_to_string(&trace).expect("trace2 events");
    assert!(events.contains("\"name\":\"commit\""), "{events}");
    assert!(!events.contains("\"maintenance\""), "{events}");
}

#[cfg(unix)]
#[test]
fn repository_config_cannot_reenable_the_ext_protocol() {
    let repo = tempfile::tempdir().expect("tempdir");
    git_success(repo.path(), &["init", "--quiet"]);
    git_success(repo.path(), &["config", "protocol.ext.allow", "always"]);

    let mut cmd = git_workdir_cmd_for(repo.path());
    // Git's refusal text is translated; assert on the exit status.
    let output = cmd
        .env("LC_ALL", "C")
        .args(["ls-remote", "ext::printf invoked"])
        .output()
        .expect("run git");
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A committed `f` with an unstaged edit, in a repository whose config names
/// a file monitor program that leaves `marker` behind when Git starts it.
fn repo_with_file_monitor_marker() -> (tempfile::TempDir, PathBuf) {
    let repo = tempfile::tempdir().expect("tempdir");
    crate::test_support::init_test_repo(repo.path());
    crate::test_support::write_file(repo.path(), "f", "one\n");
    git_success(repo.path(), &["add", "f"]);
    git_success(repo.path(), &["commit", "--quiet", "-m", "f"]);
    crate::test_support::write_file(repo.path(), "f", "one\ntwo\n");

    let marker =
        gitcomet_core::test_support::git_fixture::configure_file_monitor_marker(repo.path());
    (repo, marker)
}

#[test]
fn workdir_commands_do_not_start_a_file_monitor_the_repository_configures() {
    let (repo, marker) = repo_with_file_monitor_marker();
    for (args, expected) in [
        (&["status", "--porcelain"][..], 0),
        (&["diff", "--quiet"], 1),
        (&["diff-tree", "-r", "HEAD"], 0),
        (&["ls-files", "--modified"], 0),
        (&["check-attr", "--all", "--", "f"], 0),
        (&["blame", "--porcelain", "--", "f"], 0),
    ] {
        let output = git_workdir_cmd_for(repo.path())
            .args(args)
            .output()
            .expect("run git");
        assert_eq!(
            output.status.code(),
            Some(expected),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!marker.exists(), "git {args:?} started the file monitor");
    }

    // The marker is able to appear: the same command starts the monitor when
    // it is built to keep it.
    let output = git_index_write_cmd_for(repo.path())
        .args(["status", "--porcelain"])
        .output()
        .expect("run git");
    assert!(output.status.success());
    assert!(marker.exists());
}

fn repo_with_touched_file() -> tempfile::TempDir {
    let repo = tempfile::tempdir().expect("tempdir");
    crate::test_support::init_test_repo(repo.path());
    crate::test_support::write_file(repo.path(), "f", "one\n");
    git_success(repo.path(), &["add", "f"]);
    git_success(repo.path(), &["commit", "--quiet", "-m", "f"]);
    // Same content at another time: Git has to read the file to see that it
    // is unchanged, and would record the new time in the index.
    crate::test_support::set_file_mtime(
        repo.path().join("f"),
        filetime::FileTime::from_unix_time(1_000_000_000, 0),
    )
    .expect("set the file time");
    repo
}

#[test]
fn workdir_status_leaves_the_index_file_alone() {
    let repo = repo_with_touched_file();
    let index = repo.path().join(".git/index");
    let recorded = std::fs::read(&index).expect("read the index");

    let status = git_workdir_cmd_for(repo.path())
        .env("GIT_OPTIONAL_LOCKS", "1")
        .args(["status", "--porcelain"])
        .output()
        .expect("run git status");
    assert!(status.status.success());
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    assert_eq!(std::fs::read(&index).expect("read the index"), recorded);

    // Let Git take optional locks even if the test runner disabled them.
    let status = git_index_write_cmd_for(repo.path())
        .env("GIT_OPTIONAL_LOCKS", "1")
        .args(["status", "--porcelain"])
        .status()
        .expect("run git status");
    assert!(status.success());
    assert_ne!(std::fs::read(&index).expect("read the index"), recorded);
}

#[test]
fn only_display_diffs_disable_index_refresh() {
    let repo = repo_with_touched_file();
    let index = repo.path().join(".git/index");
    let recorded = std::fs::read(&index).unwrap();
    let mut display = git_workdir_cmd_for(repo.path());
    push_display_diff_flags(&mut display);
    let patch = display.arg("diff").output().unwrap();
    assert!(patch.status.success());
    assert!(patch.stdout.is_empty());
    assert_eq!(std::fs::read(&index).unwrap(), recorded);

    // This checks the default answer only. A plain diff may refresh the
    // index despite --no-optional-locks, so decision diffs use the writer.
    let names = git_workdir_cmd_for(repo.path())
        .args(["diff", "--name-only"])
        .output()
        .unwrap();
    assert!(names.status.success());
    assert!(names.stdout.is_empty());
}

#[test]
fn configure_git_auth_prompt_sets_username_password_env() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    let auth = PromptAuth::Explicit(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".to_string()),
        secret: "secret-token".to_string(),
    });

    configure_git_auth_prompt(&mut cmd, Some(&auth), &askpass);

    let askpass_path = askpass
        .path()
        .to_str()
        .expect("temporary askpass path should be unicode")
        .to_string();
    assert_eq!(
        command_env_value(&cmd, "GIT_ASKPASS").as_deref(),
        Some(askpass_path.as_str())
    );
    assert_eq!(
        command_env_value(&cmd, "SSH_ASKPASS").as_deref(),
        Some(askpass_path.as_str())
    );
    assert_eq!(
        command_env_value(&cmd, "SSH_ASKPASS_REQUIRE").as_deref(),
        Some("force")
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_ASKPASS_PROMPT_LOG_ENV).as_deref(),
        askpass.host_prompt_log_path().to_str()
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_ASKPASS_PASSPHRASE_PROMPT_LOG_ENV).as_deref(),
        askpass.passphrase_prompt_log_path().to_str()
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_KIND_ENV).as_deref(),
        Some(GITCOMET_AUTH_KIND_USERNAME_PASSWORD)
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_USERNAME_ENV).as_deref(),
        Some("alice")
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_SECRET_ENV).as_deref(),
        Some("secret-token")
    );
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_CACHE_SIZE_ENV).as_deref(),
        Some("0")
    );

    if cfg!(all(unix, not(target_os = "macos"))) && std::env::var_os("DISPLAY").is_none() {
        assert_eq!(
            command_env_value(&cmd, "DISPLAY").as_deref(),
            Some("gitcomet:0")
        );
    }
}

#[test]
fn configure_git_auth_prompt_sets_passphrase_env_and_removes_username() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.env(GITCOMET_AUTH_USERNAME_ENV, "legacy-user");
    let auth = PromptAuth::Explicit(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::Passphrase,
        username: None,
        secret: "ssh-passphrase".to_string(),
    });

    configure_git_auth_prompt(&mut cmd, Some(&auth), &askpass);

    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_KIND_ENV).as_deref(),
        Some(GITCOMET_AUTH_KIND_PASSPHRASE)
    );
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_USERNAME_ENV));
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_SECRET_ENV).as_deref(),
        Some("ssh-passphrase")
    );
}

#[test]
fn configure_git_auth_prompt_sets_cached_passphrase_env_and_removes_username() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.env(GITCOMET_AUTH_USERNAME_ENV, "legacy-user");
    let auth = PromptAuth::CachedPassphrases(vec![
        CachedPassphraseEntry {
            prompt: "Enter passphrase for key '/tmp/key-a':".to_string(),
            secret: "ssh-passphrase-a".to_string(),
        },
        CachedPassphraseEntry {
            prompt: "Enter passphrase for key '/tmp/key-b':".to_string(),
            secret: "ssh-passphrase-b".to_string(),
        },
    ]);

    configure_git_auth_prompt(&mut cmd, Some(&auth), &askpass);

    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_KIND_ENV).as_deref(),
        Some(GITCOMET_AUTH_KIND_PASSPHRASE_CACHED)
    );
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_USERNAME_ENV));
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_SECRET_ENV));
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_CACHE_SIZE_ENV).as_deref(),
        Some("2")
    );
    assert_eq!(
        command_env_value(&cmd, "GITCOMET_AUTH_CACHE_PROMPT_0").as_deref(),
        Some("Enter passphrase for key '/tmp/key-a':")
    );
    assert_eq!(
        command_env_value(&cmd, "GITCOMET_AUTH_CACHE_SECRET_0").as_deref(),
        Some("ssh-passphrase-a")
    );
    assert_eq!(
        command_env_value(&cmd, "GITCOMET_AUTH_CACHE_PROMPT_1").as_deref(),
        Some("Enter passphrase for key '/tmp/key-b':")
    );
    assert_eq!(
        command_env_value(&cmd, "GITCOMET_AUTH_CACHE_SECRET_1").as_deref(),
        Some("ssh-passphrase-b")
    );
}

#[test]
fn configure_git_auth_prompt_sets_host_verification_env_and_removes_username() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.env(GITCOMET_AUTH_USERNAME_ENV, "legacy-user");
    let auth = PromptAuth::Explicit(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::HostVerification,
        username: None,
        secret: "yes".to_string(),
    });

    configure_git_auth_prompt(&mut cmd, Some(&auth), &askpass);

    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_KIND_ENV).as_deref(),
        Some(GITCOMET_AUTH_KIND_HOST_VERIFICATION)
    );
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_USERNAME_ENV));
    assert_eq!(
        command_env_value(&cmd, GITCOMET_AUTH_SECRET_ENV).as_deref(),
        Some("yes")
    );
}

#[test]
fn configure_git_auth_prompt_without_staged_auth_clears_auth_env() {
    let askpass = create_askpass_script().expect("askpass script creation");
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.env(GITCOMET_AUTH_KIND_ENV, "legacy-kind");
    cmd.env(GITCOMET_AUTH_USERNAME_ENV, "legacy-user");
    cmd.env(GITCOMET_AUTH_SECRET_ENV, "legacy-secret");

    configure_git_auth_prompt(&mut cmd, None, &askpass);

    let askpass_path = askpass
        .path()
        .to_str()
        .expect("temporary askpass path should be unicode")
        .to_string();
    assert_eq!(
        command_env_value(&cmd, "GIT_ASKPASS").as_deref(),
        Some(askpass_path.as_str())
    );
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_KIND_ENV));
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_USERNAME_ENV));
    assert!(command_env_removed(&cmd, GITCOMET_AUTH_SECRET_ENV));
}

#[test]
fn run_git_with_stdin_capture_times_out_when_command_exceeds_timeout() {
    let err = run_git_with_stdin_capture(
        sleep_command(2),
        vec![],
        "git synthetic",
        Duration::from_millis(50),
        None,
    )
    .expect_err("expected timed out command");

    match err.kind() {
        ErrorKind::Git(failure) => {
            assert_eq!(failure.command(), "git synthetic");
            assert_eq!(failure.id(), GitFailureId::Timeout);
        }
        other => panic!("expected structured git timeout, got {other:?}"),
    }
}

#[test]
fn run_git_with_stdin_capture_respects_cancellation() {
    let token = CancellationToken::new();
    let child_token = token.clone();

    let handle = thread::spawn(move || {
        run_git_with_stdin_capture(
            sleep_command(10),
            vec![],
            "git synthetic",
            Duration::from_secs(30),
            Some(&child_token),
        )
    });

    thread::sleep(Duration::from_millis(50));
    token.cancel();

    let result = handle.join().expect("thread should not panic");
    match result {
        Err(err) => match err.kind() {
            ErrorKind::Cancelled => {}
            other => panic!("expected cancellation error, got {other:?}"),
        },
        Ok(_) => panic!("expected cancellation error, but command succeeded"),
    }
}

#[test]
fn command_spawn_error_preserves_the_executable_and_io_cause() {
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("missing-git");
    let error = run_git_raw_output(Command::new(&executable), "git status").unwrap_err();

    assert!(matches!(
        error.kind(),
        ErrorKind::Io(io::ErrorKind::NotFound)
    ));
    let source = std::error::Error::source(&error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(source.kind(), io::ErrorKind::NotFound);
    assert!(source.raw_os_error().is_some());
    let context = error.context().unwrap();
    assert_eq!(context.operation(), "git status");
    assert_eq!(context.path(), Some(executable.as_path()));
}

#[test]
fn pre_cancelled_command_returns_cancelled_before_spawn() {
    let token = CancellationToken::new();
    token.cancel();
    let missing_command = Command::new("gitcomet-command-that-must-not-be-spawned");

    let error = run_command_with_timeout(
        missing_command,
        "git synthetic",
        Duration::from_secs(1),
        Some(&token),
    )
    .expect_err("an already-cancelled operation must reject the command");

    assert!(
        matches!(error.kind(), ErrorKind::Cancelled),
        "cancellation must win before spawn, got {error:?}"
    );
}

#[test]
fn submodule_byte_capture_stops_an_in_flight_command() {
    let token = CancellationToken::new();
    let child_token = token.clone();
    let handle = thread::spawn(move || {
        run_git_capture_bytes_cancellable(
            sleep_command(60),
            "git synthetic submodule numstat",
            &child_token,
        )
    });
    thread::sleep(Duration::from_millis(50));
    let cancelled_at = Instant::now();
    token.cancel();
    let error = handle
        .join()
        .expect("capture worker")
        .expect_err("cancelled capture");
    assert!(matches!(error.kind(), ErrorKind::Cancelled));
    assert!(cancelled_at.elapsed() < Duration::from_secs(30));
}

#[cfg(unix)]
#[test]
fn cancellation_after_leader_exit_stops_pipe_holding_descendant() {
    let token = CancellationToken::new();
    let worker_token = token.clone();
    let handle = thread::spawn(move || {
        run_command_with_timeout(
            shell_command("sleep 60 &"),
            "git synthetic",
            Duration::from_secs(60),
            Some(&worker_token),
        )
    });

    // The shell leader exits immediately; its background child keeps the
    // captured stdout/stderr descriptors open.
    thread::sleep(Duration::from_millis(150));
    let cancelled_at = Instant::now();
    token.cancel();
    let result = handle.join().expect("command thread should not panic");

    assert!(
        matches!(result, Err(ref error) if matches!(error.kind(), ErrorKind::Cancelled)),
        "Stop must remain observable while output readers drain, got {result:?}"
    );
    assert!(
        cancelled_at.elapsed() < Duration::from_secs(30),
        "the pipe-holding descendant was not terminated promptly"
    );
}

#[test]
fn operation_registry_cancellation_stops_the_attached_process() {
    let operation = GitOperationContext::new("synthetic", |_, _| {});
    let worker_operation = operation.clone();
    let handle = thread::spawn(move || {
        let _scope = git_operation::attach(&worker_operation);
        run_git_with_stdin_capture(
            sleep_command(10),
            vec![],
            "git synthetic",
            Duration::from_secs(30),
            None,
        )
    });

    thread::sleep(Duration::from_millis(50));
    assert!(git_operation::cancel(operation.id()));

    let result = handle.join().expect("thread should not panic");
    match result {
        Err(err) => match err.kind() {
            ErrorKind::Cancelled => {}
            other => panic!("expected cancellation error, got {other:?}"),
        },
        Ok(_) => panic!("expected cancellation error, but command succeeded"),
    }
}

/// Spawn a member of `group_id` that exits immediately and is never
/// reaped, reproducing the orphan a container init such as
/// `tail -f /dev/null` adopts and then leaves as a permanent zombie.
#[cfg(target_os = "linux")]
fn spawn_unreaped_zombie_in_group(group_id: u32) -> std::process::Child {
    use std::os::unix::process::CommandExt as _;

    let mut cmd = shell_command("exit 0");
    cmd.process_group(group_id as i32);
    let mut child = cmd.spawn().expect("group member should start");

    let pid = child.id() as i32;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if proc_process_state_and_group(pid).is_some_and(|(state, _)| state == 'Z') {
            return child;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("group member {pid} never became a zombie");
}

#[cfg(target_os = "linux")]
#[test]
fn process_group_liveness_ignores_unreaped_zombies() {
    use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};

    // Replace the shell so waiting for the leader also waits for sleep.
    // A separate sleep child could still be exiting after the shell is reaped.
    let mut cmd = shell_command("exec sleep 10");
    configure_git_process_tree(&mut cmd);
    let mut leader = cmd.spawn().expect("synthetic process group should start");
    let group_id = leader.id();
    let pid = Pid::from_raw(group_id as i32).expect("group id should be a valid pid");

    let mut zombie = spawn_unreaped_zombie_in_group(group_id);
    let leader_was_live = process_group_has_live_member(pid);

    let kill_result = kill_process_group(pid, Signal::KILL);
    let leader_wait_result = leader.wait();

    // The zombie still answers the signal probe, which is exactly why the
    // probe alone cannot decide when a process group is finished.
    let zombie_kept_group_addressable = test_kill_process_group(pid).is_ok();
    let zombie_group_was_live = process_group_has_live_member(pid);

    // Reap both owned children before assertions so failures do not leak them.
    let zombie_wait_result = zombie.wait();
    kill_result.expect("process group should receive KILL");
    leader_wait_result.expect("process-group leader should be reaped");
    zombie_wait_result.expect("unreaped zombie should be reaped after observation");
    assert!(
        leader_was_live,
        "a running leader must count as a live group member"
    );
    assert!(
        zombie_kept_group_addressable,
        "the unreaped zombie should keep the process group addressable"
    );
    assert!(
        !zombie_group_was_live,
        "a group holding only zombies has nothing left to terminate"
    );
}

/// Bash holds back TERM while it forks: the shell exits, and the program that
/// it started after the listing was taken runs on without the signal.
#[cfg(target_os = "linux")]
#[test]
fn a_program_started_during_the_liveness_scan_keeps_the_group_alive() {
    const GIT: i32 = 10;
    let state_and_group = |pid| match pid {
        1 => Some(('S', 1)),
        10 | 11 => Some(('Z', GIT)),
        12 => Some(('S', GIT)),
        _ => None,
    };
    let listings = [vec![1, 10, 11], vec![1, 10, 11, 12]];

    let mut taken = listings.iter().cloned();
    assert_eq!(
        process_group_has_live_member_in(GIT, || taken.next(), state_and_group),
        Some(true),
        "the program that the exited shell started is still running"
    );
    assert_eq!(
        process_group_has_live_member_in(GIT, || Some(listings[0].clone()), state_and_group),
        Some(false),
        "a second listing without anything new ends the scan"
    );
}

/// Members that start one another and exit show a new exited member in every
/// listing. The caller's grace period ends only between two scans.
#[cfg(target_os = "linux")]
#[test]
fn a_liveness_scan_ends_while_members_keep_exiting() {
    const GIT: i32 = 10;
    let listings = std::cell::Cell::new(0);
    let process_ids = || {
        let listing = listings.replace(listings.get() + 1);
        // A scan that goes on is stopped here: it would never end by itself.
        (listing < 100).then(|| vec![GIT, GIT + 1 + listing])
    };

    assert_eq!(
        process_group_has_live_member_in(GIT, process_ids, |_| Some(('Z', GIT))),
        Some(true),
        "a member that exited since the listing before ran until then"
    );
    assert_eq!(listings.get(), 2, "one listing confirms the other");
}

#[cfg(target_os = "linux")]
#[test]
fn process_tree_termination_returns_promptly_past_unreaped_zombies() {
    use rustix::process::{Pid, Signal, kill_process_group};

    // Keep the leader as the only live member so this measures zombie handling.
    let mut cmd = shell_command("exec sleep 10");
    configure_git_process_tree(&mut cmd);
    let mut child = cmd.spawn().expect("synthetic process group should start");
    let group_id = child.id();
    let pid = Pid::from_raw(group_id as i32).expect("group id should be a valid pid");
    let mut zombie = spawn_unreaped_zombie_in_group(group_id);

    let started = Instant::now();
    let result = terminate_process_tree_and_wait(&mut child);
    let elapsed = started.elapsed();

    let cleanup_result = kill_process_group(pid, Signal::KILL);
    let leader_wait_result = child.wait();
    let zombie_wait_result = zombie.wait();
    cleanup_result.expect("process group should receive cleanup KILL");
    leader_wait_result.expect("process-group leader should be reaped");
    zombie_wait_result.expect("unreaped zombie should be reaped after observation");
    result.expect("process-group termination should reap the leader");

    assert!(
        elapsed < GIT_PROCESS_TERMINATE_GRACE,
        "termination waited {elapsed:?} on a zombie that had already released its descriptors"
    );
}

#[cfg(unix)]
#[test]
fn process_tree_termination_keeps_the_group_grace_when_the_leader_exits() {
    use rustix::process::{Pid, Signal, kill_process_group};

    let mut cmd =
        shell_command("trap 'exit 0' TERM; (trap '' TERM; sleep 10) & while :; do sleep 1; done");
    configure_git_process_tree(&mut cmd);
    let mut child = cmd.spawn().expect("synthetic process group should start");
    let group_id = child.id();
    thread::sleep(Duration::from_millis(100));

    let started = Instant::now();
    let result = terminate_process_tree_and_wait(&mut child);
    let elapsed = started.elapsed();

    // Always clean up the intentionally TERM-resistant descendant when
    // this regression fails against the old implementation.
    if let Some(pid) = Pid::from_raw(group_id as i32) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
    result.expect("process-group termination should reap the leader");

    assert!(
        elapsed >= GIT_PROCESS_TERMINATE_GRACE.saturating_sub(Duration::from_millis(100)),
        "termination returned after {elapsed:?}, before TERM-resistant descendants received the final KILL"
    );
}

/// A scan of the processes cannot see a member that was started while it ran
/// by a parent that is gone already. Cancelling still leaves none running.
#[cfg(unix)]
#[test]
fn process_group_termination_ends_a_member_that_the_scan_did_not_see() {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::io::BufRead as _;

    let mut cmd = shell_command(
        "trap 'exit 0' TERM; (trap '' TERM; echo ready; sleep 30) & while :; do sleep 1; done",
    );
    configure_git_process_tree(&mut cmd);
    cmd.stdout(std::process::Stdio::piped());
    let mut child = cmd.spawn().expect("synthetic process group should start");
    let group = Pid::from_raw(child.id() as i32).expect("group id should be a valid pid");
    let mut ready = String::new();
    std::io::BufReader::new(child.stdout.take().expect("piped output"))
        .read_line(&mut ready)
        .expect("the member that ignores TERM should report in");

    let result = terminate_process_group_and_wait(&mut child, |_| false);

    let deadline = Instant::now() + Duration::from_secs(10);
    while process_group_has_live_member(group) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let outlived = process_group_has_live_member(group);
    let _ = kill_process_group(group, Signal::KILL);
    result.expect("process-group termination should reap the leader");
    assert_eq!(ready, "ready\n");
    assert!(!outlived, "a member that ignores TERM kept running");
}

#[test]
fn run_git_with_stdin_capture_forwards_stdin_and_captures_stdout() {
    #[cfg(unix)]
    let cmd = shell_command("cat");
    #[cfg(windows)]
    let cmd = shell_command("[Console]::Out.Write([Console]::In.ReadToEnd())");

    let input = b"hello stdin\nline two\n".to_vec();

    let output = run_git_with_stdin_capture(
        cmd,
        input.clone(),
        "cat stdin",
        Duration::from_secs(5),
        None,
    )
    .expect("stdin forwarding should succeed");

    assert_eq!(output, input);
}

#[test]
fn large_binary_input_round_trips_through_both_captured_and_streamed_output() {
    use crate::test_support::{git_command, init_test_repo};
    let temp = tempfile::tempdir().unwrap();
    init_test_repo(temp.path());
    let command = |args: &[&str]| {
        let mut cmd = git_command();
        cmd.current_dir(temp.path()).args(args);
        cmd
    };
    let bytes: Vec<u8> = (0..4 * 1024 * 1024 + 19).map(|i| (i % 251) as u8).collect();
    let timeout = Duration::from_secs(30);
    let id = run_git_with_stdin_capture(
        command(&["hash-object", "-w", "--stdin"]),
        bytes.clone(),
        "git hash-object",
        timeout,
        None,
    )
    .unwrap();
    let id = std::str::from_utf8(&id).unwrap().trim();
    let cat = || command(&["cat-file", "blob", id]);
    let output = run_command_with_timeout(cat(), "git cat-file", timeout, None).unwrap();
    assert!(output.status.success());
    assert!(output.stdout == bytes);

    let count = run_git_parsed_stdout_maybe_cancellable(
        cat(),
        "git cat-file",
        false,
        None,
        None,
        timeout,
        |mut reader| {
            let mut chunk = [0; 8192];
            let mut offset = 0;
            loop {
                let read = reader.read(&mut chunk)?;
                if read == 0 {
                    return Ok(offset);
                }
                for (i, &byte) in chunk[..read].iter().enumerate() {
                    assert_eq!(byte, ((offset + i) % 251) as u8);
                }
                offset += read;
            }
        },
    )
    .unwrap();
    assert_eq!(count, bytes.len());
}

#[test]
fn streamed_parse_errors_follow_process_failure_and_timeout_but_survive_allowed_exits() {
    let parse = |command, allow_one, timeout| {
        run_git_parsed_stdout_maybe_cancellable(
            command,
            "git synthetic",
            allow_one,
            None,
            None,
            timeout,
            |mut stdout| {
                io::copy(&mut stdout, &mut io::sink())?;
                Err::<(), _>(Error::new(ErrorKind::Backend("parser".into())))
            },
        )
        .unwrap_err()
    };
    let timeout = Duration::from_secs(10);
    let error = parse(failing_command_with_streams(), false, timeout);
    assert!(matches!(error.kind(), ErrorKind::Git(failure) if failure.exit_code() == Some(7)));
    let error = parse(shell_command("exit 1"), true, timeout);
    assert!(matches!(error.kind(), ErrorKind::Backend(text) if text == "parser"));
    let error = parse(sleep_command(3), false, Duration::from_millis(100));
    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::Timeout)
    );
}

#[cfg(unix)]
#[test]
fn stdin_writer_remains_subject_to_timeout_after_the_leader_exits() {
    // The background child inherits the read end of stdin but neither output
    // pipe. Only the writer is blocked once the leader exits.
    let started = Instant::now();
    let error = run_git_with_stdin_capture(
        shell_command("exec 3<&0; sleep 15 <&3 >/dev/null 2>&1 &"),
        vec![0; 4 * 1024 * 1024],
        "git synthetic",
        Duration::from_millis(150),
        None,
    )
    .unwrap_err();
    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::Timeout)
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "the descendant retained stdin until it exited"
    );
}

#[cfg(unix)]
#[test]
fn concurrent_git_commands_wait_for_the_shared_process_budget() {
    use super::process_budget::{ProcessBudget, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(2, 0);
    let repo = tempfile::tempdir().expect("create temp repo");
    git_success(repo.path(), &["init", "-q"]);
    thread::scope(|scope| {
        let runs: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    with_git_process_budget(&BUDGET, || {
                        let mut cmd = git_workdir_cmd_for(repo.path());
                        cmd.args(["-c", "alias.nap=!sleep 0.2", "nap"]);
                        run_git_raw_output(cmd, "git nap")
                    })
                })
            })
            .collect();
        for run in runs {
            let output = run.join().expect("join command thread").expect("run git");
            assert!(output.status.success(), "{output:?}");
        }
    });
    assert_eq!(BUDGET.peak(), 2);
    assert_eq!(BUDGET.in_use(), 0);
}

#[test]
fn a_command_cancelled_while_queued_for_the_process_budget_never_starts() {
    use super::process_budget::{ProcessBudget, ProcessPriority, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let held = BUDGET
        .acquire(ProcessPriority::Background, || false)
        .expect("take the only slot");
    let cancellation = CancellationToken::new();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let token = cancellation.clone();
        scope.spawn(move || {
            let result = with_git_process_budget(&BUDGET, || {
                run_command_with_timeout(
                    Command::new("gitcomet-command-that-must-not-be-spawned"),
                    "git queued",
                    Duration::from_secs(30),
                    Some(&token),
                )
            });
            let _ = tx.send(result);
        });
        BUDGET.wait_for_waiter();
        cancellation.cancel();
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        let error = result.expect("cancelled while still queued").unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error}");
    });
    assert_eq!(BUDGET.peak(), 1);
}

#[test]
fn user_operations_run_while_background_commands_fill_the_process_budget() {
    use super::process_budget::{ProcessBudget, ProcessPriority, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(2, 1);
    let _background = BUDGET
        .acquire(ProcessPriority::Background, || false)
        .expect("fill the background share");
    let operation = GitOperationContext::new("Commit", |_, _| {});
    let _scope = git_operation::attach(&operation);
    let mut cmd = git_command();
    cmd.arg("--version");
    let output = with_git_process_budget(&BUDGET, || run_git_raw_output(cmd, "git --version"))
        .expect("a user operation takes the reserved slot");
    assert!(output.status.success());
    assert_eq!(BUDGET.peak(), 2);
}

#[test]
fn failed_git_service_start_returns_its_slot() {
    use super::process_budget::{ProcessBudget, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let result = with_git_process_budget(&BUDGET, || {
        start_git_service(
            Command::new("gitcomet-test-missing-service"),
            "test service",
        )
    });
    assert!(matches!(result.unwrap_err().kind(), ErrorKind::Backend(_)));
    assert_eq!(BUDGET.peak(), 1);
    assert_eq!(BUDGET.in_use(), 0);
}

#[cfg(unix)]
#[test]
fn git_service_keeps_its_slot_until_exit() {
    use super::process_budget::{ProcessBudget, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = shell_command("for i in 1 2 3 4 5; do test -e release && exit 0; sleep 1; done");
    cmd.current_dir(dir.path());
    with_git_process_budget(&BUDGET, || start_git_service(cmd, "test service")).unwrap();
    assert_eq!(BUDGET.in_use(), 1);
    std::fs::write(dir.path().join("release"), "").unwrap();
    let start = Instant::now();
    while BUDGET.in_use() != 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn history_rename_wait_expires_in_the_queue_without_spawning_git() {
    use super::process_budget::{ProcessBudget, ProcessPriority, with_git_process_budget};
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let held = BUDGET
        .acquire(ProcessPriority::Background, || false)
        .unwrap();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        scope.spawn(move || {
            let result = with_git_process_budget(&BUDGET, || {
                run_git_capture_bytes_within(
                    Command::new("gitcomet-command-that-must-not-be-spawned"),
                    "git log",
                    Some(Duration::from_millis(100)),
                    &CancellationToken::new(),
                )
            });
            let _ = tx.send(result);
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        assert_eq!(result.expect("expired while still queued").unwrap(), None);
    });
    assert_eq!(BUDGET.in_use(), 0);
}

#[test]
fn nested_command_scopes_keep_outer_cancellation_and_restore_the_thread() {
    let outer = CancellationToken::new();
    let inner = CancellationToken::new();
    let result = background::with_command_cancellation(&outer, || {
        background::with_command_cancellation(&inner, || {
            outer.cancel();
            assert!(!background::background_git_enabled());
            assert!(command_cancellation_requested(None, None));
            Ok(())
        })
    });
    assert!(matches!(result.unwrap_err().kind(), ErrorKind::Cancelled));
    assert!(!command_cancellation_requested(None, None));
    assert!(!inner.is_cancelled());
}

#[test]
fn a_queued_status_can_cancel_while_rechecking_the_repository_mode() {
    use super::process_budget::{ProcessBudget, ProcessPriority, with_git_process_budget};
    use gitcomet_core::services::GitBackend as _;
    static BUDGET: ProcessBudget = ProcessBudget::new(2, 1);
    let dir = tempfile::tempdir().unwrap();
    git_success(dir.path(), &["init", "-q"]);
    let repo = crate::GixBackend.open(dir.path()).unwrap();
    git_success(dir.path(), &["config", "test.changed", "yes"]);
    let held = BUDGET
        .acquire(ProcessPriority::Background, || false)
        .unwrap();
    let token = CancellationToken::new();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let child = token.clone();
        let pending = Arc::clone(&repo);
        scope.spawn(move || {
            let _ = tx.send(with_git_process_budget(&BUDGET, || pending.status(&child)));
        });
        BUDGET.wait_for_waiter();
        // A foreground read can still revalidate the same checkout using
        // its own slot while the status command waits.
        let (done, read) = mpsc::channel();
        scope.spawn(move || {
            let operation = GitOperationContext::new("Read tags", |_, _| {});
            let _scope = git_operation::attach(&operation);
            let _ = done.send(with_git_process_budget(&BUDGET, || {
                repo.list_tags(&CancellationToken::new())
            }));
        });
        let tags = read.recv_timeout(Duration::from_secs(2));
        token.cancel();
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        let error = result.expect("cancelled while queued").unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error}");
        assert!(tags.expect("topology lock was free").unwrap().is_empty());
    });
    assert_eq!(BUDGET.peak(), 2);
    assert_eq!(BUDGET.in_use(), 0);
}

#[test]
fn cancelled_open_stops_while_its_metadata_command_is_still_queued() {
    static BUDGET: process_budget::ProcessBudget = process_budget::ProcessBudget::new(1, 0);
    let dir = tempfile::tempdir().unwrap();
    git_success(dir.path(), &["init", "-q"]);
    assert_cancelled_open(dir.path(), &BUDGET);
}

#[test]
fn cancelled_open_stops_while_its_reftable_version_check_is_still_queued() {
    static BUDGET: process_budget::ProcessBudget = process_budget::ProcessBudget::new(1, 0);
    let dir = tempfile::tempdir().unwrap();
    git_success(dir.path(), &["init", "-q", "--ref-format=reftable"]);
    assert_cancelled_open(dir.path(), &BUDGET);
}

fn assert_cancelled_open(workdir: &Path, budget: &'static process_budget::ProcessBudget) {
    use super::process_budget::{ProcessPriority, with_git_process_budget};
    use gitcomet_core::services::GitBackend as _;
    let held = budget
        .acquire(ProcessPriority::Background, || false)
        .unwrap();
    let token = CancellationToken::new();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let child = token.clone();
        scope.spawn(move || {
            let result = with_git_process_budget(budget, || {
                crate::GixBackend
                    .open_cancellable(workdir, &child)
                    .map(drop)
            });
            let _ = tx.send(result);
        });
        budget.wait_for_waiter();
        token.cancel();
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        let error = result.expect("cancelled while still queued").unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error}");
    });
    assert_eq!(budget.in_use(), 0);
}
