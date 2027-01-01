//! Supervise Git and the workers holding its pipes. Adapters keep ownership of
//! the pipes and decide how to interpret the exit status after joining them.

use super::{GitChild, LivenessClock, command_cancellation_requested, git_command_wait_poll};
use crate::command_trace::CommandTimer;
use gitcomet_core::services::{CancellationToken, Result};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

pub(super) struct ChildWaitOutcome {
    pub(super) status: ExitStatus,
    pub(super) cancelled: bool,
    pub(super) timed_out: bool,
}

/// A hook may retain stdin, stdout or stderr after Git exits. Keep the process
/// group under the same cancellation and silence deadline until all workers are
/// safe to join. Kill and reap once even if termination itself takes time.
pub(super) fn wait_for_completion(
    child: &mut GitChild,
    timing: &mut CommandTimer,
    timeout: Duration,
    liveness: &LivenessClock,
    cancellation: Option<&CancellationToken>,
    operation_cancellation: Option<&CancellationToken>,
    workers_finished: impl Fn() -> bool,
) -> Result<ChildWaitOutcome> {
    timing.stage("workers-start");
    // Trace and progress monitors need the clock before spawn. Process
    // creation and attaching the pipe workers aren't child silence.
    liveness.touch();
    let start = Instant::now();
    let stop = || command_cancellation_requested(cancellation, operation_cancellation);
    let mut cancelled = false;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.leader().try_wait()? {
            break status;
        }
        let idle = liveness.idle();
        cancelled = stop();
        timed_out = !cancelled && idle >= timeout;
        if cancelled || timed_out {
            break child.terminate_and_wait()?;
        }
        if let Some(poll) = git_command_wait_poll(start.elapsed(), timeout.saturating_sub(idle)) {
            std::thread::sleep(poll);
        }
    };
    timing.stage("child-wait");

    while !cancelled && !timed_out && !workers_finished() {
        cancelled = stop();
        timed_out = !cancelled && liveness.idle() >= timeout;
        if cancelled || timed_out {
            child.terminate_and_wait()?;
            break;
        }
        std::thread::sleep(super::GIT_COMMAND_WAIT_POLL_MAX);
    }
    // Stop can arrive during termination, including when all the pipes
    // have closed. Keep a completed success independent of later requests.
    if timed_out && stop() {
        cancelled = true;
        timed_out = false;
    }
    timing.stage("output-drain");
    Ok(ChildWaitOutcome {
        status,
        cancelled,
        timed_out,
    })
}

#[test]
fn setup_does_not_consume_the_childs_silence_deadline() {
    use std::cell::Cell;
    use std::process::Stdio;

    // Model a slow spawn without making the test sleep. Even if the leader
    // has exited by the first poll, the pipe workers still need a turn.
    let mut clock = LivenessClock::new();
    clock.epoch -= Duration::from_secs(60);
    let mut command = crate::test_support::git_command();
    command
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    super::configure_git_process_tree(&mut command);
    let mut child =
        GitChild::spawn(command, "git --version", super::CommandMode::Standard).unwrap();
    let drained = Cell::new(false);
    let outcome = wait_for_completion(
        &mut child,
        &mut CommandTimer::new("git --version"),
        Duration::from_secs(30),
        &clock,
        None,
        None,
        || drained.replace(true),
    )
    .unwrap();
    assert!(
        !outcome.timed_out,
        "setup used up the child's silence deadline"
    );
    assert!(outcome.status.success());
    assert!(drained.get());
}

#[cfg(all(test, unix))]
#[test]
fn stop_during_timeout_termination_takes_precedence_after_the_pipes_close() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    // The trap acknowledges TERM and waits for our reply. The simulated pipe
    // workers have already completed, so they cannot trigger a later poll.
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        "trap 'printf t; read ack; exit 0' TERM; printf r; while :; do :; done",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    super::configure_git_process_tree(&mut cmd);
    let mut child = GitChild::spawn(cmd, "git synthetic", super::CommandMode::Standard).unwrap();
    let mut handshake = child.leader().stdout().take().unwrap();
    let mut ack = child.leader().stdin().take().unwrap();
    let mut signal = [0];
    handshake.read_exact(&mut signal).unwrap();
    assert_eq!(&signal, b"r");
    let token = CancellationToken::new();
    let stop = token.clone();
    let thread = std::thread::spawn(move || {
        handshake.read_exact(&mut signal).unwrap();
        assert_eq!(&signal, b"t");
        stop.cancel();
        ack.write_all(b"done\n").unwrap();
    });
    let outcome = wait_for_completion(
        &mut child,
        &mut CommandTimer::new("git synthetic"),
        Duration::ZERO,
        &LivenessClock::new(),
        Some(&token),
        None,
        || true,
    )
    .unwrap();
    thread.join().unwrap();
    assert!(outcome.cancelled);
    assert!(!outcome.timed_out);
    assert!(child.leader().try_wait().unwrap().is_some());
}
