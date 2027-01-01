//! The two-phase update-ref protocol. Keep the Git process and its hooks
//! supervised while the caller owns the prepared ref locks.
use super::{
    CommandMode, CommandTimeout, GitChild, LivenessClock, ProcessPermit, Trace2Monitor,
    configure_git_process_tree, git_timeout_error, lifecycle::start_wait,
    reject_cancelled_operation, reserve_ref_transaction,
};
use gitcomet_core::{
    auth::askpass::git_command_timeout,
    error::{Error, ErrorKind},
    git_operation::{self, GitOperationContext},
    process::configure_background_command,
    services::Result,
};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::process::{ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;

const LABEL: &str = "git update-ref transaction";

pub(crate) struct RefTransaction {
    child: GitChild,
    stdin: Option<ChildStdin>,
    // Git acknowledges commit/abort on stdout. Closing it early can give
    // Git a broken pipe after it has already committed.
    stdout: Option<BufReader<ChildStdout>>,
    stderr: std::fs::File,
    clock: LivenessClock,
    _trace: Option<Trace2Monitor>,
    // Released after Git has exited, including on abort.
    pub(crate) reservation: ProcessPermit<'static>,
}

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(message.into()))
}

impl RefTransaction {
    pub(crate) fn prepare(mut command: Command, input: &str, sync_worktrees: bool) -> Result<Self> {
        let reservation = reserve_ref_transaction(sync_worktrees)?;
        // A verbose hook can fill a pipe before Git acknowledges prepare.
        // Keep diagnostics on disk and count writes as progress.
        let stderr = tempfile::tempfile()?;
        configure_background_command(&mut command);
        configure_git_process_tree(&mut command);
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["update-ref", "--no-deref", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr.try_clone()?);
        let clock = LivenessClock::new();
        let trace = Trace2Monitor::start(&mut command, git_operation::current().as_ref(), &clock);
        reject_cancelled_operation()?;
        let mut child = GitChild::spawn(command, LABEL, CommandMode::Standard)?;
        let mut stdin = child
            .leader()
            .stdin()
            .take()
            .ok_or_else(|| failed("Missing transaction input"))?;
        let mut stdout = BufReader::new(
            child
                .leader()
                .stdout()
                .take()
                .ok_or_else(|| failed("Missing transaction output"))?,
        );
        let mut transaction = Self {
            child,
            stdin: None,
            stdout: None,
            stderr,
            clock,
            _trace: trace,
            reservation,
        };

        // Either writing a large batch or reading the reply can block.
        // Keep both off the thread watching for cancellation and timeouts.
        // On interruption the scope drops the transaction (and reaps Git)
        // before joining the worker, so it cannot leave a blocked thread.
        thread::scope(move |scope| {
            let handshake = thread::Builder::new().spawn_scoped(scope, move || {
                stdin.write_all(b"start\n")?;
                stdin.write_all(input.as_bytes())?;
                stdin.write_all(b"prepare\n")?;
                stdin.flush()?;
                for expected in ["start: ok", "prepare: ok"] {
                    let mut line = String::new();
                    stdout.read_line(&mut line)?;
                    if line.trim() != expected {
                        return Ok::<_, io::Error>(None);
                    }
                }
                Ok(Some((stdin, stdout)))
            })?;
            transaction.wait_for(|_| Ok(handshake.is_finished().then_some(())))?;
            let pipes = handshake
                .join()
                .map_err(|_| failed("Git reference transaction worker failed"))?;
            let Some((stdin, stdout)) = pipes.map_err(|e| {
                Error::from(e).with_context("prepare Git reference transaction", None)
            })?
            else {
                transaction.wait_for_exit()?;
                return Err(failed(
                    String::from_utf8_lossy(&transaction.diagnostics()?).into_owned(),
                ));
            };
            transaction.stdin = Some(stdin);
            transaction.stdout = Some(stdout);
            reject_cancelled_operation()?;
            Ok(transaction)
        })
    }

    fn wait_for<T>(&mut self, poll: impl Fn(&mut GitChild) -> io::Result<Option<T>>) -> Result<T> {
        let operation = git_operation::current();
        let timeout = CommandTimeout::Silence(git_command_timeout());
        let next_poll = start_wait(&self.clock);
        let mut bytes = 0;
        loop {
            if let Some(value) = poll(&mut self.child)? {
                return Ok(value);
            }
            if operation
                .as_ref()
                .is_some_and(GitOperationContext::is_cancelled)
            {
                self.child.terminate_and_wait()?;
                return Err(Error::new(ErrorKind::Cancelled));
            }
            let len = self.stderr.metadata()?.len();
            if len != bytes {
                self.clock.touch();
                bytes = len;
            }
            let Some(delay) = next_poll(timeout.remaining(&self.clock)) else {
                let status = self.child.terminate_and_wait()?;
                return Err(git_timeout_error(
                    LABEL,
                    timeout,
                    status.code(),
                    Vec::new(),
                    self.diagnostics()?,
                ));
            };
            thread::sleep(delay);
        }
    }

    fn wait_for_exit(&mut self) -> Result<ExitStatus> {
        self.wait_for(|child| child.leader().try_wait())
    }

    fn diagnostics(&mut self) -> Result<Vec<u8>> {
        self.stderr.rewind()?;
        let mut bytes = Vec::new();
        self.stderr.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn commit(mut self) -> Result<()> {
        self.stdin
            .take()
            .expect("prepared transaction has stdin")
            .write_all(b"commit\n")
            .map_err(|e| {
                Error::from(e).with_context("write Git reference transaction commit", None)
            })?;
        // A committed hook runs after the refs have moved. A stop at this
        // point cannot safely be treated as an aborted preparation.
        let status = self.wait_for_exit().map_err(|error| {
            failed(format!("Git may already have updated the refs. Check the transaction before retrying. {error}"))
                .with_source(error)
        })?;
        if !status.success() {
            return Err(failed(format!(
                "Ref transaction needs recovery: {}",
                String::from_utf8_lossy(&self.diagnostics()?)
            )));
        }
        Ok(())
    }
}

impl Drop for RefTransaction {
    fn drop(&mut self) {
        // EOF asks Git to abort. Its aborted hook can also stall.
        if self.stdin.take().is_some() {
            let _ = self.wait_for_exit();
        }
    }
}
