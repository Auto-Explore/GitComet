//! Supervise Git and the workers holding its pipes. Adapters keep ownership of
//! the pipes and decide how to interpret the exit status after joining them.

use super::{
    CommandTimeout, GitChild, LivenessClock, command_cancellation_requested, git_command_wait_poll,
};
use crate::command_trace::CommandTimer;
use gitcomet_core::services::{CancellationToken, Result};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

pub(super) struct ChildWaitOutcome {
    pub(super) status: ExitStatus,
    pub(super) cancelled: bool,
    pub(super) timed_out: bool,
}

/// Start the silence budget and adaptive poll interval for a child or the
/// next step of an interactive command. Setup time is not child silence.
pub(super) fn start_wait(
    liveness: &LivenessClock,
) -> impl Fn(Duration) -> Option<Duration> + use<> {
    liveness.touch();
    let start = Instant::now();
    move |remaining| git_command_wait_poll(start.elapsed(), remaining)
}

/// A hook may retain stdin, stdout or stderr after Git exits. Keep the process
/// group under the same cancellation and silence deadline until all workers are
/// safe to join. Kill and reap once even if termination itself takes time.
pub(super) fn wait_for_completion(
    child: &mut GitChild,
    timing: &mut CommandTimer,
    timeout: CommandTimeout,
    liveness: &LivenessClock,
    cancellation: Option<&CancellationToken>,
    operation_cancellation: Option<&CancellationToken>,
    workers_finished: impl Fn() -> bool,
) -> Result<ChildWaitOutcome> {
    timing.stage("workers-start");
    let next_poll = start_wait(liveness);
    let stop = || command_cancellation_requested(cancellation, operation_cancellation);
    let mut cancelled = false;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.leader().try_wait()? {
            break status;
        }
        let remaining = timeout.remaining(liveness);
        cancelled = stop();
        timed_out = !cancelled && remaining.is_zero();
        if cancelled || timed_out {
            break child.terminate_and_wait()?;
        }
        if let Some(poll) = next_poll(remaining) {
            std::thread::sleep(poll);
        }
    };
    timing.stage("child-wait");

    while !cancelled && !timed_out && !workers_finished() {
        cancelled = stop();
        let remaining = timeout.remaining(liveness);
        timed_out = !cancelled && remaining.is_zero();
        if cancelled || timed_out {
            child.terminate_and_wait()?;
            break;
        }
        std::thread::sleep(super::GIT_COMMAND_WAIT_POLL_MAX.min(remaining));
    }
    // Both the leader and the pipe workers may have finished by the first
    // poll. An end-to-end deadline still includes their setup and completion.
    if !cancelled
        && timeout
            .deadline()
            .is_some_and(super::ProcessDeadline::expired)
    {
        timed_out = true;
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
#[cfg(unix)]
fn a_child_dropped_during_pipe_setup_is_reaped() {
    use rustix::process::{Pid, WaitOptions, waitpid};

    let mut command = crate::test_support::git_command();
    command
        .arg("--version")
        .stdout(std::process::Stdio::piped());
    super::configure_git_process_tree(&mut command);
    let mut child =
        GitChild::spawn(command, "git --version", super::CommandMode::Standard).unwrap();
    let pid = Pid::from_raw(child.leader().id() as i32).unwrap();
    drop(child);
    assert!(matches!(
        waitpid(Some(pid), WaitOptions::empty()),
        Err(rustix::io::Errno::CHILD)
    ));
}

#[test]
fn expired_preview_cannot_take_a_free_slot_or_spawn() {
    use crate::util::process_budget::{ProcessBudget, with_git_process_budget};
    use gitcomet_core::error::{ErrorKind, GitFailureId};
    static BUDGET: ProcessBudget = ProcessBudget::new(1, 0);
    let token = CancellationToken::new();
    let batch = super::GitPreviewBatch {
        cancellation: &token,
        deadline: super::ProcessDeadline::after(Duration::ZERO),
    };
    let run = || {
        with_git_process_budget(&BUDGET, || {
            batch.run(
                std::process::Command::new("must-not-execute"),
                "git preview",
            )
        })
    };
    let error = run().unwrap_err();
    assert!(
        matches!(error.kind(), ErrorKind::Git(failure) if failure.id() == GitFailureId::Timeout)
    );
    token.cancel();
    assert!(matches!(run().unwrap_err().kind(), ErrorKind::Cancelled));
    assert_eq!(BUDGET.peak(), 0);
}

#[test]
fn a_preview_finishing_during_a_slow_spawn_still_observes_its_deadline() {
    let mut command = crate::test_support::git_command();
    command.arg("--version").stdout(std::process::Stdio::null());
    super::configure_git_process_tree(&mut command);
    let mut child =
        GitChild::spawn(command, "git --version", super::CommandMode::Standard).unwrap();
    // The first wait poll sees a successful exit, but the caller's
    // deadline already passed while setting up the command.
    assert!(child.leader().wait().unwrap().success());
    let outcome = wait_for_completion(
        &mut child,
        &mut CommandTimer::new("git --version"),
        CommandTimeout::Deadline(super::ProcessDeadline::after(Duration::ZERO)),
        &LivenessClock::new(),
        None,
        None,
        || true,
    )
    .unwrap();
    assert!(outcome.timed_out);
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
        CommandTimeout::Silence(Duration::from_secs(30)),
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
        CommandTimeout::Silence(Duration::ZERO),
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
