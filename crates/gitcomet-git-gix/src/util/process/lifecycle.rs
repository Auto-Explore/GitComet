//! Supervise Git and the workers holding its pipes. Adapters keep ownership of
//! the pipes and decide how to interpret the exit status after joining them.

use super::{
    LivenessClock, command_cancellation_requested, git_command_wait_poll,
    terminate_process_tree_and_wait,
};
use crate::command_trace::CommandTimer;
use gitcomet_core::services::{CancellationToken, Result};
use std::process::{Child, ExitStatus};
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
    child: &mut Child,
    timing: &mut CommandTimer,
    timeout: Duration,
    liveness: &LivenessClock,
    cancellation: Option<&CancellationToken>,
    operation_cancellation: Option<&CancellationToken>,
    workers_finished: impl Fn() -> bool,
) -> Result<ChildWaitOutcome> {
    timing.stage("workers-start");
    let start = Instant::now();
    let stop = || command_cancellation_requested(cancellation, operation_cancellation);
    let mut cancelled = false;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let idle = liveness.idle();
        cancelled = stop();
        timed_out = !cancelled && idle >= timeout;
        if cancelled || timed_out {
            break terminate_process_tree_and_wait(child)?;
        }
        if let Some(poll) = git_command_wait_poll(start.elapsed(), timeout.saturating_sub(idle)) {
            std::thread::sleep(poll);
        }
    };
    timing.stage("child-wait");

    while !workers_finished() {
        // A stop while a timeout is terminating the group takes precedence
        // over reporting the timeout to the caller.
        let already_terminated = cancelled || timed_out;
        cancelled |= stop();
        timed_out |= !cancelled && liveness.idle() >= timeout;
        if cancelled || timed_out {
            if !already_terminated {
                terminate_process_tree_and_wait(child)?;
            }
            break;
        }
        std::thread::sleep(super::GIT_COMMAND_WAIT_POLL_MAX);
    }
    timing.stage("output-drain");
    Ok(ChildWaitOutcome {
        status,
        cancelled,
        timed_out,
    })
}
