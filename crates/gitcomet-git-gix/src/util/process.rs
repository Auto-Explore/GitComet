//! Running git: command setup, auth, timeouts, cancellation, and process-tree cleanup.

use super::process_budget::{ProcessDeadline, ProcessPermit};
use super::*;

mod lifecycle;
use lifecycle::{ChildWaitOutcome, wait_for_completion};
mod ref_transaction;
pub(crate) use ref_transaction::RefTransaction;

/// Poll cadence for a child wait: tight right after spawn so short commands
/// return promptly, capped afterwards, never past the silence budget left.
pub(super) fn git_command_wait_poll(
    since_start: Duration,
    remaining: Duration,
) -> Option<Duration> {
    if remaining.is_zero() {
        return None;
    }

    let poll = if since_start < Duration::from_millis(2) {
        Duration::from_micros(250)
    } else if since_start < Duration::from_millis(20) {
        Duration::from_millis(1)
    } else {
        GIT_COMMAND_WAIT_POLL_MAX
    };

    Some(poll.min(remaining))
}

pub(super) fn configure_git_process_tree(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

pub(super) fn configure_non_interactive_git(cmd: &mut Command) {
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::null());
}

/// For reads nobody is waiting on: credential helpers may answer from stored
/// credentials but must not open a sign-in dialog. Call before the subcommand.
pub(crate) fn credentials_without_prompts(cmd: &mut Command) {
    cmd.args(["-c", "credential.interactive=false"]);
    cmd.env("GCM_INTERACTIVE", "Never");
}

/// Appends `--` and a user's file paths. Paths after `--` are still
/// pathspecs, so without literal pathspecs `[a].txt` also matches `a.txt`
/// and `*` matches everything: every git pathspec built from a user's file
/// goes through here or [`push_literal_pathspec_file`].
pub(crate) fn push_literal_paths<P: AsRef<std::ffi::OsStr>>(
    cmd: &mut Command,
    paths: impl IntoIterator<Item = P>,
) {
    cmd.env("GIT_LITERAL_PATHSPECS", "1").arg("--").args(paths);
}

/// A path for `git submodule`, a shell script on Git for Windows. Git starts
/// its MSYS2 `sh` without quoting `[`, and the runtime globs unquoted
/// arguments against the working tree, so `[z]` reached Git as a tracked `z`.
/// A `\` gets the argument quoted, and Git normalizes `.\[z]` back to `[z]`.
/// (`MSYS=noglob` would also drop the runtime's `\"` unescaping.)
pub(crate) fn submodule_script_path(path: &Path) -> std::borrow::Cow<'_, std::ffi::OsStr> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if cfg!(windows) && path.is_relative() && bytes.contains(&b'[') && !bytes.contains(&b'\\') {
        let mut quoted = std::ffi::OsString::from(".\\");
        quoted.push(path);
        std::borrow::Cow::Owned(quoted)
    } else {
        std::borrow::Cow::Borrowed(path.as_os_str())
    }
}

/// [`push_literal_paths`] for a NUL-separated `--pathspec-from-file` list.
pub(crate) fn push_literal_pathspec_file(cmd: &mut Command, pathspec_file: &Path) {
    let mut arg = std::ffi::OsString::from("--pathspec-from-file=");
    arg.push(pathspec_file);
    cmd.env("GIT_LITERAL_PATHSPECS", "1")
        .arg("--pathspec-file-nul")
        .arg(arg);
}

/// For a `git diff` that is only shown: without it Git writes refreshed stat
/// data to the index. With it, `--name-only` and `--raw` also list a file
/// whose stat data alone moved, so a diff that decides something must not
/// use it.
pub(crate) fn push_display_diff_flags(cmd: &mut Command) {
    cmd.args(["-c", "diff.autoRefreshIndex=false"]);
}

const DISABLE_FSMONITOR: &str = "core.fsmonitor=false";

/// gix starts clean and process filters itself, outside our Git command.
/// A filter such as Git LFS may read the index through Git. Append the
/// equivalent of `git -c` to inherited settings for the whole filter script.
pub(crate) fn guard_read_filter(command: &[u8]) -> Vec<u8> {
    // Let gix launch simple commands like `git-lfs filter-process` directly
    // on Windows. Compound scripts need the export for every command.
    let simple = command
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b" -_./".contains(b));
    let prefix = if simple && std::env::var_os("GIT_CONFIG_PARAMETERS").is_none() {
        format!(r#"GIT_CONFIG_PARAMETERS="'{DISABLE_FSMONITOR}'" GIT_OPTIONAL_LOCKS=0 "#)
    } else {
        format!(
            r#"export GIT_CONFIG_PARAMETERS="${{GIT_CONFIG_PARAMETERS:+$GIT_CONFIG_PARAMETERS }}'{DISABLE_FSMONITOR}'" GIT_OPTIONAL_LOCKS=0; "#
        )
    };
    let mut guarded = prefix.into_bytes();
    guarded.extend_from_slice(command);
    guarded
}

/// `git -C <workdir>` for a command that leaves the checkout's index alone.
///
/// `core.fsmonitor` can name a program, and a repository's own config can set
/// it, so looking at a repository must not start it. Off, Git checks the
/// files itself. `--no-optional-locks` keeps `status` from writing the index,
/// which would drop the monitor's data from it. Neither flag changes what a
/// command answers.
pub(crate) fn git_workdir_cmd_for(workdir: &Path) -> Command {
    let mut cmd = git_index_write_cmd_for(workdir);
    cmd.args(["--no-optional-locks", "-c", DISABLE_FSMONITOR]);
    cmd
}

/// `git -C <workdir>` for a command that rewrites a checkout's index: stage,
/// commit, checkout, reset, stash, merge, rebase, `write-tree`, a git-lfs or
/// git-annex checkout and the like.
///
/// The file monitor stays as configured: switched off, Git would drop its
/// data from the index it writes, and these commands already run the
/// repository's hooks and filters.
pub(crate) fn git_index_write_cmd_for(workdir: &Path) -> Command {
    let mut cmd = git_command();
    if super::background::background_git_enabled() {
        credentials_without_prompts(&mut cmd);
    }
    #[cfg(any(test, feature = "test-support"))]
    crate::test_support::apply_git_command_environment(&mut cmd);
    cmd.arg("-C").arg(workdir);
    cmd
}

pub(super) fn command_may_require_auth(cmd: &Command) -> bool {
    // Network commands need credentials. The remaining commands can create
    // signatures and, with `gpg.format = ssh`, invoke `ssh-keygen -Y sign`,
    // which also obtains its passphrase through askpass. Git LFS and git-annex
    // reach their servers through Git's credentials.
    git_subcommand(cmd, false).is_some_and(|(subcommand, _)| {
        matches!(
            subcommand,
            "clone"
                | "fetch"
                | "pull"
                | "push"
                | "submodule"
                | "ls-remote"
                | "commit"
                | "commit-tree"
                | "tag"
                | "merge"
                | "rebase"
                | "cherry-pick"
                | "revert"
                | "am"
                | "lfs"
                | "annex"
        )
    })
}

/// Ordinary Git commands get a fresh silence interval on progress. History
/// and previews have an absolute deadline, including their time in the queue.
#[derive(Clone, Copy)]
pub(super) enum CommandTimeout {
    Silence(Duration),
    Deadline(ProcessDeadline),
}

impl CommandTimeout {
    fn deadline(self) -> Option<ProcessDeadline> {
        match self {
            Self::Silence(_) => None,
            Self::Deadline(end) => Some(end),
        }
    }

    fn remaining(self, clock: &LivenessClock) -> Duration {
        match self {
            Self::Silence(limit) => limit.saturating_sub(clock.idle()),
            Self::Deadline(end) => end.remaining(),
        }
    }
}

pub(super) fn git_timeout_error(
    label: &str,
    timeout: CommandTimeout,
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
) -> Error {
    Error::new(ErrorKind::Git(
        GitFailure::new(
            label,
            GitFailureId::Timeout,
            exit_code,
            stdout,
            stderr,
            Some(match timeout {
                CommandTimeout::Silence(limit) => format!(
                    "after {} seconds without output or progress (set {GIT_COMMAND_TIMEOUT_ENV} to override)",
                    limit.as_secs()
                ),
                CommandTimeout::Deadline(_) => "at the request deadline".to_owned(),
            }),
        )
        .with_auth_outcome(AuthOutcome::Unknown),
    ))
}

/// "a.txt", "a.txt and b.txt", or "a.txt, b.txt and 3 more" for messages.
pub(crate) fn describe_path_list<P: AsRef<[u8]>>(paths: &[P]) -> String {
    const SHOWN: usize = 3;
    let names: Vec<String> = paths
        .iter()
        .take(if paths.len() > SHOWN + 1 {
            SHOWN
        } else {
            paths.len()
        })
        .map(|path| bytes_to_text_preserving_utf8(path.as_ref()))
        .collect();
    match (names.as_slice(), paths.len() - names.len()) {
        ([], _) => String::new(),
        ([only], 0) => only.clone(),
        ([init @ .., last], 0) => format!("{} and {last}", init.join(", ")),
        (shown, more) => format!("{} and {more} more", shown.join(", ")),
    }
}

pub(crate) fn git_command_failed_error(label: &str, output: GitOutput) -> Error {
    let id = classify_git_failure(&String::from_utf8_lossy(&output.stderr));
    git_command_failed_error_with_id(label, output, id)
}

/// A failure whose kind the caller established from repository state
/// rather than Git's (translated) message.
pub(crate) fn git_command_failed_error_with_id(
    label: &str,
    output: GitOutput,
    id: GitFailureId,
) -> Error {
    let GitOutput {
        status,
        stdout,
        stderr,
        auth_outcome,
    } = output;
    let mut message = bytes_to_text_preserving_utf8(&stderr);
    if id == GitFailureId::CommandFailed
        && label.starts_with("git push ")
        && let Some(reason) = rejected_push_branch(&stdout)
    {
        message = format!("{reason}\n{message}");
    } else if message.trim().is_empty() {
        message = bytes_to_text_preserving_utf8(&stdout);
    }
    let message = message.trim();
    let detail = (!message.is_empty())
        .then(|| add_lfs_failure_hint(add_git_failure_hint(message.to_owned()), id));
    Error::new(ErrorKind::Git(
        GitFailure::new(label, id, status.code(), stdout, stderr, detail)
            .with_auth_outcome(auth_outcome),
    ))
}

/// With `push --porcelain` the reason is on stdout, while stderr may only
/// say "failed to push some refs". Prefer the stale ref over collateral
/// rejections from an atomic push and leave the remote URL out of the hint.
pub(super) fn rejected_push_branch(stdout: &[u8]) -> Option<String> {
    let mut rejection = None;
    for line in bytes_to_text_preserving_utf8(stdout).lines() {
        let Some((spec, reason)) = line.strip_prefix("!\t").and_then(|s| s.split_once('\t')) else {
            continue;
        };
        let Some((_, branch)) = spec.split_once(":refs/heads/") else {
            continue;
        };
        if branch.is_empty() || reason.is_empty() {
            continue;
        }
        if reason == "[rejected] (stale info)" {
            return Some(format!(
                "Remote branch '{branch}' changed. Fetch and review it before pushing again."
            ));
        }
        rejection.get_or_insert_with(|| format!("Push to '{branch}' failed: {reason}"));
    }
    rejection
}

pub(super) fn add_git_failure_hint(mut detail: String) -> String {
    if git_failure_looks_like_missing_gpg(&detail)
        && !detail.contains("git config --global gpg.program")
    {
        let name = gitcomet_core::identity::current().display_name();
        detail.push_str(&format!(
            "\n\nHint: Git could not complete GPG signing. {name} may be running with a GUI app PATH that differs from your shell PATH. If Git cannot find gpg, configure an absolute GPG path with `git config --global gpg.program /path/to/gpg`, or make gpg available on {name}'s PATH.",
        ));
    }
    detail
}

/// Recognise failures the UI can offer a next step for: local overwrites,
/// refused worktree removals, and Git LFS filter or hook errors.
pub(super) fn classify_git_failure(stderr: &str) -> GitFailureId {
    let lower = stderr.to_ascii_lowercase();
    // One line must name git-lfs as the program that is missing: a present
    // git-lfs also says "no such file or directory" about a missing object.
    let lfs_binary_missing = lower.lines().any(|line| {
        line.contains("'git-lfs' was not found on your path")
            || line.contains("'lfs' is not a git command")
            || (line.contains("git-lfs")
                && (line.contains("command not found")
                    || line.contains(": not found")
                    || line.contains("is not recognized as")
                    || ((line.contains("cannot run git-lfs")
                        || line.contains("cannot spawn git-lfs"))
                        && line.contains("no such file or directory"))))
    });
    if lower.contains("your local changes to the following files would be overwritten")
        || lower.contains("the following untracked working tree files would be overwritten")
    {
        GitFailureId::WorktreeWouldBeOverwritten
    } else if lower.contains("contains modified or untracked files, use --force to delete it") {
        GitFailureId::WorktreeRemovalBlocked(WorktreeRemovalBlocker::Changes)
    } else if lower.contains("working trees containing submodules cannot be moved or removed") {
        GitFailureId::WorktreeRemovalBlocked(WorktreeRemovalBlocker::Submodules)
    } else if lfs_binary_missing {
        GitFailureId::LfsNotInstalled
    } else if lower.contains("unable to push locked files")
        || lower.contains("lock exists")
        || lower.contains("already created lock")
    {
        GitFailureId::LfsLocked
    } else if lower.contains("lfs upload failed")
        || lower.contains("unable to find source for object")
    {
        GitFailureId::LfsUploadFailed
    } else if lower.contains("smudge error")
        || lower.contains("smudge filter lfs failed")
        || lower.contains("object does not exist on the server")
    {
        GitFailureId::LfsObjectMissing
    } else {
        GitFailureId::CommandFailed
    }
}

pub(super) fn add_lfs_failure_hint(mut detail: String, id: GitFailureId) -> String {
    let name = gitcomet_core::identity::current().display_name();
    let hint: std::borrow::Cow<'static, str> = match id {
        GitFailureId::LfsNotInstalled => format!(
            "Git LFS is not installed where Git can find it. Install git-lfs, then run `git lfs install`. Global Settings > Executables shows whether {name} can see it."
        )
        .into(),
        GitFailureId::LfsObjectMissing => "An LFS object could not be downloaded. Check that the remote has it (`git lfs fetch --all`) and that you can authenticate to its LFS server.".into(),
        GitFailureId::LfsLocked => "Another user holds an LFS lock on a file you changed. Ask them to unlock it, or unlock it yourself if you have permission.".into(),
        GitFailureId::LfsUploadFailed => "LFS objects could not be uploaded. Run `git lfs push --all <remote>` or check the LFS server's credentials.".into(),
        _ => return detail,
    };
    detail.push_str("\n\nHint: ");
    detail.push_str(&hint);
    detail
}

pub(super) fn git_failure_looks_like_missing_gpg(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("cannot run") && lower.contains("gpg")
}

/// Last sign of life from a child's process tree: an output chunk, a trace2
/// event, or a progress line. Deadlines measure silence rather than run time,
/// so a long transfer that keeps reporting is never killed mid-way.
#[derive(Clone)]
pub(super) struct LivenessClock {
    epoch: Instant,
    last_millis: Arc<AtomicU64>,
}

impl LivenessClock {
    pub(super) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            last_millis: Arc::new(AtomicU64::new(0)),
        }
    }

    pub(super) fn touch(&self) {
        let now = u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last_millis.fetch_max(now, Ordering::Relaxed);
    }

    pub(super) fn idle(&self) -> Duration {
        self.epoch.elapsed().saturating_sub(Duration::from_millis(
            self.last_millis.load(Ordering::Relaxed),
        ))
    }
}

/// Reader that keeps the child alive for the silence deadline while a caller
/// consumes its stdout directly instead of through [`spawn_read_pipe`].
pub(crate) struct ActivityReader<R> {
    inner: R,
    liveness: LivenessClock,
}

impl<R: Read> Read for ActivityReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if read > 0 {
            self.liveness.touch();
        }
        Ok(read)
    }
}

pub(super) fn command_cancellation_requested(
    cancellation: Option<&CancellationToken>,
    operation_cancellation: Option<&CancellationToken>,
) -> bool {
    cancellation.is_some_and(CancellationToken::is_cancelled)
        || operation_cancellation.is_some_and(CancellationToken::is_cancelled)
        || super::background::command_scope_cancelled()
}

/// Waits for a slot in the process-wide Git budget ([`super::process_budget`]).
/// A queued command watches the same cancellation as its run, so a refresh
/// superseded while it waits never starts a process.
fn acquire_git_process_slots(
    cancellation: Option<&CancellationToken>,
    operation: Option<&GitOperationContext>,
    slots: usize,
    deadline: Option<ProcessDeadline>,
) -> Result<Option<ProcessPermit<'static>>> {
    use super::process_budget::{ProcessPriority, git_processes};
    let priority = if operation.is_some() {
        ProcessPriority::Foreground
    } else {
        ProcessPriority::Background
    };
    git_processes().acquire_until(priority, slots, deadline, || {
        command_cancellation_requested(
            cancellation,
            operation.map(GitOperationContext::cancellation),
        )
    })
}

fn acquire_git_process_slot(
    cancellation: Option<&CancellationToken>,
    operation: Option<&GitOperationContext>,
) -> Result<ProcessPermit<'static>> {
    acquire_git_process_slots(cancellation, operation, 1, None)
        .map(|permit| permit.expect("no deadline"))
}

/// Reserve the update-ref process and, when needed, one sequential read-tree
/// process. Never wait for more capacity while holding prepared ref locks.
fn reserve_ref_transaction(sync_worktrees: bool) -> Result<ProcessPermit<'static>> {
    let slots = 1 + usize::from(sync_worktrees);
    acquire_git_process_slots(None, git_operation::current().as_ref(), slots, None)
        .map(|permit| permit.expect("no deadline"))
}

/// Run a user-started, long-lived Git service. Keep room for the four
/// foreground commands and a background transaction even when the services
/// never stop. The reaper owns both permits until the child exits.
pub(crate) fn start_git_service(mut cmd: Command, label: &'static str) -> Result<()> {
    use super::process_budget::{
        GIT_PROCESS_FOREGROUND_RESERVE, GIT_PROCESS_LIMIT, ProcessBudget, ProcessPriority,
    };
    static SERVICES: ProcessBudget =
        ProcessBudget::new(GIT_PROCESS_LIMIT - GIT_PROCESS_FOREGROUND_RESERVE - 2, 0);
    reject_cancelled_operation()?;
    let service = SERVICES
        .try_acquire(ProcessPriority::Background)
        .ok_or_else(|| {
            Error::new(ErrorKind::Backend(format!(
                "Too many Git services running. Stop one before starting {label}."
            )))
        })?;
    let slot = acquire_git_process_slot(None, git_operation::current().as_ref())?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Create the reaper first. Thread creation can fail under exactly the
    // resource pressure this limit is meant to handle.
    let (started, result) = mpsc::sync_channel(1);
    thread::Builder::new().name(label.into()).spawn(move || {
        let permits = (service, slot);
        match cmd.spawn() {
            Ok(mut child) => {
                let _ = started.send(Ok(()));
                let _ = child.wait();
            }
            Err(error) => {
                drop(permits);
                let error = Error::new(ErrorKind::Backend(format!(
                    "Could not start {label}: {error}"
                )))
                .with_source(error)
                .with_context(label, Some(Path::new(cmd.get_program())));
                let _ = started.send(Err(error));
            }
        }
    })?;
    result.recv().map_err(|error| {
        Error::new(ErrorKind::Backend(format!(
            "Could not start {label}: {error}"
        )))
        .with_source(error)
    })?
}

pub(super) fn reject_cancelled_command(
    cancellation: Option<&CancellationToken>,
    operation_cancellation: Option<&CancellationToken>,
) -> Result<()> {
    if command_cancellation_requested(cancellation, operation_cancellation) {
        Err(Error::new(ErrorKind::Cancelled))
    } else {
        Ok(())
    }
}

/// Refuses work that runs no Git command for an operation the user stopped.
pub(crate) fn reject_cancelled_operation() -> Result<()> {
    reject_cancelled_command(
        None,
        git_operation::current()
            .as_ref()
            .map(GitOperationContext::cancellation),
    )
}

enum GitChild {
    Process(std::process::Child),
    #[cfg(windows)]
    HookJob(Box<dyn process_wrap::std::ChildWrapper>),
}

impl Drop for GitChild {
    fn drop(&mut self) {
        // Starting pipe workers can fail after spawn, especially under
        // process pressure. A completed wait caches its status, so the
        // normal path never signals a process or waits a second time.
        if matches!(self.leader().try_wait(), Ok(None)) {
            let _ = self.terminate_and_wait();
        }
    }
}

impl GitChild {
    fn spawn(mut command: Command, label: &str, mode: CommandMode<'_>) -> Result<Self> {
        match mode {
            // Assign Git to the job before its shell can start descendants.
            // A later taskkill /T can miss them if an intermediate shell exits.
            #[cfg(windows)]
            CommandMode::FlowHook => {
                use process_wrap::std::{CommandWrap, CreationFlags, JobObject};

                let mut job = CommandWrap::from(command);
                job.wrap(CreationFlags(gitcomet_core::process::CREATE_NO_WINDOW))
                    .wrap(JobObject);
                job.spawn().map(Self::HookJob).map_err(|error| {
                    Error::from(error)
                        .with_context(label, Some(Path::new(job.command().get_program())))
                })
            }
            _ => command.spawn().map(Self::Process).map_err(|error| {
                Error::from(error).with_context(label, Some(Path::new(command.get_program())))
            }),
        }
    }

    // Poll the leader on normal exit. Only cancellation and timeout need
    // to wait for the whole job, including descendants holding output pipes.
    fn leader(&mut self) -> &mut dyn process_wrap::std::ChildWrapper {
        match self {
            Self::Process(child) => child,
            #[cfg(windows)]
            Self::HookJob(job) => job.inner_mut(),
        }
    }

    fn terminate_and_wait(&mut self) -> io::Result<ExitStatus> {
        match self {
            Self::Process(child) => terminate_process_tree_and_wait(child),
            #[cfg(windows)]
            Self::HookJob(job) => {
                job.start_kill()?;
                job.wait()
            }
        }
    }
}

/// Report whether a process group still holds a member that can run.
///
/// On Linux, `kill(-pgid, 0)` — what `test_kill_process_group` performs — also
/// succeeds for zombies, and a descendant that outlives our leader goes to the
/// init process, which in a container frequently never reaps (GitHub Actions
/// runs job containers with `tail -f /dev/null` as init). Such a zombie answers
/// the signal probe forever and would keep every cancellation waiting out the
/// whole `GIT_PROCESS_TERMINATE_GRACE`. A zombie has already released its
/// descriptors and cannot run a hook, so it must not count as a live member.
#[cfg(unix)]
pub(super) fn process_group_has_live_member(pgid: rustix::process::Pid) -> bool {
    if rustix::process::test_kill_process_group(pgid).is_err() {
        return false;
    }

    #[cfg(target_os = "linux")]
    {
        // Without `/proc` to separate zombies from running members, the signal
        // probe is all we have.
        proc_process_group_has_live_member(pgid.as_raw_nonzero().get()).unwrap_or(true)
    }

    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Scan `/proc` for a member of `pgid` that has not exited yet. Returns `None`
/// when the group is not represented in `/proc` at all, so the caller keeps
/// trusting the signal probe rather than declaring a group finished that an
/// unreadable, filtered, or racing `/proc` merely failed to show.
#[cfg(target_os = "linux")]
fn proc_process_group_has_live_member(pgid: i32) -> Option<bool> {
    process_group_has_live_member_in(pgid, proc_process_ids, proc_process_state_and_group)
}

/// [`proc_process_group_has_live_member`] over any process table.
///
/// A listing does not show what a member starts after it. Bash holds back TERM
/// while it forks, so it can start a program after the listing and be gone
/// when its own state is read, and that program never got the signal. What an
/// exited member started is in the next listing, so the group is finished only
/// when a second listing names no member that the first did not show exited.
/// A member that exited in between ran until then, and the caller asks again.
#[cfg(target_os = "linux")]
pub(super) fn process_group_has_live_member_in(
    pgid: i32,
    mut process_ids: impl FnMut() -> Option<Vec<i32>>,
    state_and_group: impl Fn(i32) -> Option<(char, i32)>,
) -> Option<bool> {
    let mut exited = Vec::new();
    for _ in 0..2 {
        let mut members = Vec::new();
        for pid in process_ids()? {
            let Some((state, group)) = state_and_group(pid) else {
                // The process exited mid-scan, or its stat line is unreadable.
                continue;
            };
            if group != pgid {
                continue;
            }
            if state != 'Z' && state != 'X' {
                return Some(true);
            }
            members.push(pid);
        }
        if members.iter().all(|pid| exited.contains(pid)) {
            return (!exited.is_empty()).then_some(false);
        }
        exited = members;
    }
    Some(true)
}

/// The ids of the processes that `/proc` shows now.
#[cfg(target_os = "linux")]
fn proc_process_ids() -> Option<Vec<i32>> {
    Some(
        std::fs::read_dir("/proc")
            .ok()?
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect(),
    )
}

/// Read the process state and process-group id out of `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
pub(super) fn proc_process_state_and_group(pid: i32) -> Option<(char, i32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid pgrp ...`, where `comm` may itself contain spaces
    // and parentheses, so the fixed-width fields start after its final `)`.
    let (_, fields) = stat.rsplit_once(')')?;
    let mut fields = fields.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let _ppid = fields.next()?;
    let group = fields.next()?.parse().ok()?;
    Some((state, group))
}

pub(super) fn terminate_process_tree_and_wait(
    child: &mut std::process::Child,
) -> io::Result<std::process::ExitStatus> {
    #[cfg(unix)]
    {
        terminate_process_group_and_wait(child, process_group_has_live_member)
    }

    #[cfg(windows)]
    {
        // For commands outside a job, try the process tree first and fall
        // back to killing Git if the tree walk races with process exit.
        let _ = gitcomet_win32_window_utils::terminate_process_tree(child.id());
        let _ = child.kill();
        child.wait()
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = child.kill();
        child.wait()
    }
}

/// Ends the process group that `child` leads: with TERM, and with KILL once
/// `has_live_member` finds none or the grace period is over. KILL also ends a
/// member that `has_live_member` could not see: a program that was started
/// during the search by a parent that is gone since.
#[cfg(unix)]
pub(super) fn terminate_process_group_and_wait(
    child: &mut std::process::Child,
    has_live_member: impl Fn(rustix::process::Pid) -> bool,
) -> io::Result<std::process::ExitStatus> {
    use rustix::process::{Pid, Signal, kill_process_group};

    let Some(group) = Pid::from_raw(child.id() as i32) else {
        let _ = child.kill();
        return child.wait();
    };
    let _ = kill_process_group(group, Signal::TERM);
    let deadline = ProcessDeadline::after(GIT_PROCESS_TERMINATE_GRACE);
    let mut leader_status = None;
    loop {
        if leader_status.is_none() {
            leader_status = child.try_wait()?;
        }
        // The leader can exit before a TERM-resistant hook descendant, so wait
        // for the group and not for its leader.
        if !has_live_member(group) || deadline.expired() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // Linux signals the whole group at once. macOS can miss a program that a
    // member is just starting, so repeat KILL there until it finds nobody. It
    // finds no zombies, so the leader needs no reaping first.
    let deadline = ProcessDeadline::after(GIT_PROCESS_TERMINATE_GRACE);
    while kill_process_group(group, Signal::KILL).is_ok()
        && cfg!(not(target_os = "linux"))
        && !deadline.expired()
    {
        thread::sleep(Duration::from_millis(10));
    }
    match leader_status {
        Some(status) => Ok(status),
        None => child.wait(),
    }
}

pub(super) fn run_command_with_timeout(
    cmd: Command,
    label: &str,
    timeout: Duration,
    cancellation: Option<&CancellationToken>,
) -> Result<GitOutput> {
    run_command_with_timeout_auth(cmd, label, timeout, cancellation, true)
}

const PREVIEW_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct GitPreviewBatch<'a> {
    cancellation: &'a CancellationToken,
    deadline: ProcessDeadline,
}

impl<'a> GitPreviewBatch<'a> {
    pub(crate) fn new(cancellation: &'a CancellationToken) -> Self {
        Self {
            cancellation,
            deadline: ProcessDeadline::after(PREVIEW_TIMEOUT),
        }
    }

    pub(crate) fn run(&self, command: Command, label: &str) -> Result<GitOutput> {
        run_command_with_timeout_auth_activity(
            command,
            label,
            CommandTimeout::Deadline(self.deadline),
            Some(self.cancellation),
            false,
            CommandMode::Standard,
        )
    }
}

/// Read-only network probes must not open auth prompts or consume credentials
/// staged for a user-initiated command.
pub(crate) fn run_git_preview_output(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<GitOutput> {
    GitPreviewBatch::new(cancellation).run(cmd, label)
}

/// Background reads leave credentials staged for a user-initiated command
/// alone, like [`run_git_preview_output`], but keep the usual silence budget.
pub(crate) fn run_git_background_capture(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<String> {
    background_capture(cmd, label, git_command_timeout(), cancellation)
}

/// A background read that prints nothing until it is done (`git annex
/// unused` scans every ref first): cancellable, but no silence deadline.
pub(crate) fn run_git_background_capture_until_done(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<String> {
    background_capture(cmd, label, Duration::MAX, cancellation)
}

fn background_capture(
    cmd: Command,
    label: &str,
    timeout: Duration,
    cancellation: &CancellationToken,
) -> Result<String> {
    let output = run_command_with_timeout_auth(cmd, label, timeout, Some(cancellation), false)?;
    if !output.status.success() {
        return Err(git_command_failed_error(label, output));
    }
    Ok(bytes_to_text_preserving_utf8(&output.stdout))
}

/// Like the background capture, but lets callers interpret expected nonzero
/// statuses before turning genuine command failures into errors.
pub(crate) fn run_git_background_output(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<GitOutput> {
    run_command_with_timeout_auth(cmd, label, git_command_timeout(), Some(cancellation), false)
}

pub(crate) fn run_git_flow_hook_output(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<GitOutput> {
    run_command_with_timeout_auth_activity(
        cmd,
        label,
        CommandTimeout::Silence(git_command_timeout()),
        Some(cancellation),
        false,
        CommandMode::FlowHook,
    )
}

pub(crate) fn run_git_background_output_until_done(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<GitOutput> {
    run_command_with_timeout_auth(cmd, label, Duration::MAX, Some(cancellation), false)
}

pub(super) fn run_command_with_timeout_auth(
    cmd: Command,
    label: &str,
    timeout: Duration,
    cancellation: Option<&CancellationToken>,
    allow_auth: bool,
) -> Result<GitOutput> {
    run_command_with_timeout_auth_activity(
        cmd,
        label,
        CommandTimeout::Silence(timeout),
        cancellation,
        allow_auth,
        CommandMode::Standard,
    )
}

/// The askpass helper and staged auth for a command that may prompt.
struct AskpassContext {
    script: gitcomet_core::auth::askpass::AskPassScript,
    auth: Option<PromptAuth>,
}

impl AskpassContext {
    fn configure(cmd: &mut Command, allow_auth: bool) -> Result<Option<Self>> {
        if !command_may_require_auth(cmd) {
            return Ok(None);
        }
        let auth = if allow_auth { command_git_auth() } else { None };
        let script = create_askpass_script()
            .map_err(|error| Error::from(error).with_context("create Git askpass helper", None))?;
        configure_git_auth_prompt(cmd, auth.as_ref(), &script);
        Ok(Some(Self { script, auth }))
    }

    /// The command's auth outcome; appends the host prompt git saw and, when
    /// a passphrase was asked for, its trailer to `stderr`.
    fn finish(&self, stderr: &mut Vec<u8>, success: bool) -> AuthOutcome {
        let outcome = resolve_auth_outcome(self.auth.as_ref(), &self.script, stderr, success);
        append_host_prompt_to_stderr(stderr, &self.script);
        // On a failure with another cause, such as a pull refused for local
        // changes, a passphrase trailer would mislead.
        if matches!(
            outcome,
            AuthOutcome::NeedsInput(_) | AuthOutcome::Rejected(_)
        ) {
            append_passphrase_prompt_to_stderr(stderr, &self.script);
        }
        outcome
    }
}

enum CommandMode<'a> {
    Standard,
    Metadata,
    FlowHook,
    /// The caller holds both slots until the transaction finishes. Borrow
    /// exclusively so only one worktree command can use the second slot.
    WorktreeSync(&'a mut ProcessPermit<'static>),
}

fn run_command_with_timeout_auth_activity(
    mut cmd: Command,
    label: &str,
    timeout: CommandTimeout,
    cancellation: Option<&CancellationToken>,
    allow_auth: bool,
    mode: CommandMode<'_>,
) -> Result<GitOutput> {
    let mut timing = crate::command_trace::CommandTimer::new(label);
    configure_background_command(&mut cmd);
    configure_git_process_tree(&mut cmd);
    configure_non_interactive_git(&mut cmd);
    let operation = git_operation::current();
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    // Held until the child is reaped and its pipes drained.
    let _process_slot = match &mode {
        CommandMode::WorktreeSync(permit) => {
            assert_eq!(permit.slots(), 2, "worktree sync needs a reserved slot");
            None
        }
        _ => Some(
            acquire_git_process_slots(cancellation, operation.as_ref(), 1, timeout.deadline())?
                .ok_or_else(|| git_timeout_error(label, timeout, None, Vec::new(), Vec::new()))?,
        ),
    };
    timing.stage("process-slot");
    let liveness = LivenessClock::new();
    let activity = match mode {
        CommandMode::Standard | CommandMode::FlowHook | CommandMode::WorktreeSync(_) => {
            operation.as_ref()
        }
        CommandMode::Metadata => None,
    };
    let trace2 = Trace2Monitor::start(&mut cmd, activity, &liveness);
    let lfs_progress = LfsProgressMonitor::start(&mut cmd, activity, &liveness);
    let askpass_context = AskpassContext::configure(&mut cmd, allow_auth)?;
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Meters stream to the operation's progress; the captured stderr reads as
    // it would without them.
    let strip_progress = cmd.get_args().any(|arg| arg == "--progress");

    timing.stage("prepare");
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    if timeout.deadline().is_some_and(ProcessDeadline::expired) {
        return Err(git_timeout_error(
            label,
            timeout,
            None,
            Vec::new(),
            Vec::new(),
        ));
    }
    let mut child = GitChild::spawn(cmd, label, mode)?;
    timing.stage("spawn");

    let (activity_sender, activity_handle) = start_activity_output_aggregator(activity)?;
    let stdout_handle = spawn_read_pipe(
        child.leader().stdout().take(),
        activity_sender
            .as_ref()
            .map(|sender| (sender.clone(), GitOutputStream::Stdout)),
        liveness.clone(),
    )?;
    let stderr_handle = spawn_read_pipe(
        child.leader().stderr().take(),
        activity_sender
            .as_ref()
            .map(|sender| (sender.clone(), GitOutputStream::Stderr)),
        liveness.clone(),
    )?;
    drop(activity_sender);

    let ChildWaitOutcome {
        status,
        cancelled,
        timed_out,
    } = wait_for_completion(
        &mut child,
        &mut timing,
        timeout,
        &liveness,
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
        || stdout_handle.is_finished() && stderr_handle.is_finished(),
    )?;

    let stdout = stdout_handle.join().unwrap_or_default();
    let mut stderr = stderr_handle.join().unwrap_or_default();
    if strip_progress && let Ok(text) = std::str::from_utf8(&stderr) {
        stderr = gitcomet_core::git_progress::strip_progress(text).into_bytes();
    }
    timing.stage("workers-join");
    join_activity_output_aggregator(activity_handle);
    timing.stage("activity-finish");
    if let Some(trace2) = trace2 {
        trace2.finish();
    }
    // Drain the last progress line before reporting the result.
    drop(lfs_progress);
    timing.stage("trace-finish");

    let auth_outcome = askpass_context
        .as_ref()
        .map_or(AuthOutcome::NotRequested, |context| {
            context.finish(&mut stderr, status.success())
        });

    if cancelled {
        return Err(Error::new(ErrorKind::Cancelled));
    }

    if timed_out {
        return Err(git_timeout_error(
            label,
            timeout,
            status.code(),
            stdout,
            stderr,
        ));
    }

    Ok(GitOutput {
        status,
        stdout,
        stderr,
        auth_outcome,
    })
}

pub(crate) fn run_git_raw_output(cmd: Command, label: &str) -> Result<GitOutput> {
    run_command_with_timeout(cmd, label, git_command_timeout(), None)
}

pub(crate) fn run_git_metadata_output(cmd: Command, label: &str) -> Result<GitOutput> {
    run_command_with_timeout_auth_activity(
        cmd,
        label,
        CommandTimeout::Silence(git_command_timeout()),
        None,
        false,
        CommandMode::Metadata,
    )
}

pub(crate) fn run_git_metadata_capture(cmd: Command, label: &str) -> Result<Vec<u8>> {
    let output = run_git_metadata_output(cmd, label)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(git_command_failed_error(label, output))
    }
}

/// Run a local git command, feeding `input` to its stdin and returning captured
/// stdout. Used for `git blame --contents -`, where the file content to blame is
/// provided on stdin. Writes stdin and drains stdout/stderr on separate threads
/// so large inputs cannot deadlock the pipes.
pub(crate) fn run_git_with_stdin_capture(
    mut cmd: Command,
    input: Vec<u8>,
    label: &str,
    timeout: Duration,
    cancellation: Option<&CancellationToken>,
) -> Result<Vec<u8>> {
    use std::io::Write as _;

    let timeout = CommandTimeout::Silence(timeout);
    let mut timing = crate::command_trace::CommandTimer::new(label);
    configure_background_command(&mut cmd);
    configure_git_process_tree(&mut cmd);
    let operation = git_operation::current();
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    // Held until the child is reaped and its pipes drained.
    let _process_slot = acquire_git_process_slot(cancellation, operation.as_ref())?;
    timing.stage("process-slot");
    let liveness = LivenessClock::new();
    let trace2 = Trace2Monitor::start(&mut cmd, operation.as_ref(), &liveness);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    timing.stage("prepare");
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    let mut child = GitChild::spawn(cmd, label, CommandMode::Standard)?;
    timing.stage("spawn");

    let stdin = child.leader().stdin().take();
    let writer = thread::Builder::new().spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input);
            // Dropping `stdin` here closes the pipe so git sees EOF.
        }
    })?;
    let (activity_sender, activity_handle) = start_activity_output_aggregator(operation.as_ref())?;
    let stdout_handle = spawn_read_pipe(
        child.leader().stdout().take(),
        activity_sender
            .as_ref()
            .map(|sender| (sender.clone(), GitOutputStream::Stdout)),
        liveness.clone(),
    )?;
    let stderr_handle = spawn_read_pipe(
        child.leader().stderr().take(),
        activity_sender
            .as_ref()
            .map(|sender| (sender.clone(), GitOutputStream::Stderr)),
        liveness.clone(),
    )?;
    drop(activity_sender);

    let ChildWaitOutcome {
        status,
        cancelled,
        timed_out,
    } = wait_for_completion(
        &mut child,
        &mut timing,
        timeout,
        &liveness,
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
        || writer.is_finished() && stdout_handle.is_finished() && stderr_handle.is_finished(),
    )?;

    let _ = writer.join();
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    timing.stage("workers-join");
    join_activity_output_aggregator(activity_handle);
    timing.stage("activity-finish");
    if let Some(trace2) = trace2 {
        trace2.finish();
    }
    timing.stage("trace-finish");

    if cancelled {
        return Err(Error::new(ErrorKind::Cancelled));
    }

    if timed_out {
        return Err(git_timeout_error(
            label,
            timeout,
            status.code(),
            stdout,
            stderr,
        ));
    }

    if !status.success() {
        return Err(git_command_failed_error(
            label,
            GitOutput {
                status,
                stdout,
                stderr,
                auth_outcome: AuthOutcome::NotRequested,
            },
        ));
    }
    Ok(stdout)
}

pub(crate) fn run_git_with_stdin_to_file(
    cmd: Command,
    input: std::fs::File,
    mut output: std::fs::File,
    label: &str,
) -> Result<()> {
    run_git_parsed_stdout_maybe_cancellable(
        cmd,
        label,
        false,
        Some(input),
        None,
        git_command_timeout(),
        move |mut stdout| {
            io::copy(&mut stdout, &mut output)?;
            Ok(())
        },
    )
}

/// For commands the user started and can cancel, whose tools print nothing
/// while one item runs (git-annex transfers): no silence deadline.
pub(crate) fn run_git_parsed_stdout_until_done<T, F>(
    cmd: Command,
    label: &str,
    parse_stdout: F,
) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(ActivityReader<ChildStdout>) -> Result<T> + Send + 'static,
{
    run_git_parsed_stdout_maybe_cancellable(
        cmd,
        label,
        false,
        None,
        None,
        Duration::MAX,
        parse_stdout,
    )
}

/// Hands the command's output to `parse_stdout` as it comes, for output too
/// large to hold. The usual silence deadline applies.
pub(crate) fn run_git_parsed_stdout<T, F>(cmd: Command, label: &str, parse_stdout: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(ActivityReader<ChildStdout>) -> Result<T> + Send + 'static,
{
    run_git_parsed_stdout_maybe_cancellable(
        cmd,
        label,
        false,
        None,
        None,
        git_command_timeout(),
        parse_stdout,
    )
}

pub(crate) fn run_git_parsed_stdout_cancellable<T, F>(
    cmd: Command,
    label: &str,
    allow_exit_code_one: bool,
    cancellation: &CancellationToken,
    parse_stdout: F,
) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(ActivityReader<ChildStdout>) -> Result<T> + Send + 'static,
{
    run_git_parsed_stdout_maybe_cancellable(
        cmd,
        label,
        allow_exit_code_one,
        None,
        Some(cancellation),
        git_command_timeout(),
        parse_stdout,
    )
}

pub(super) fn run_git_parsed_stdout_maybe_cancellable<T, F>(
    mut cmd: Command,
    label: &str,
    allow_exit_code_one: bool,
    input: Option<std::fs::File>,
    cancellation: Option<&CancellationToken>,
    timeout: Duration,
    parse_stdout: F,
) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(ActivityReader<ChildStdout>) -> Result<T> + Send + 'static,
{
    let timeout = CommandTimeout::Silence(timeout);
    let mut timing = crate::command_trace::CommandTimer::new(label);
    configure_background_command(&mut cmd);
    configure_git_process_tree(&mut cmd);
    configure_non_interactive_git(&mut cmd);
    if let Some(input) = input {
        cmd.stdin(input);
    }
    let operation = git_operation::current();
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    // Held until the child is reaped and its pipes drained.
    let _process_slot = acquire_git_process_slot(cancellation, operation.as_ref())?;
    timing.stage("process-slot");
    let liveness = LivenessClock::new();
    let trace2 = Trace2Monitor::start(&mut cmd, operation.as_ref(), &liveness);
    let askpass_context = AskpassContext::configure(&mut cmd, true)?;
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    timing.stage("prepare");
    reject_cancelled_command(
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
    )?;
    let mut child = GitChild::spawn(cmd, label, CommandMode::Standard)?;
    timing.stage("spawn");
    let stdout = child.leader().stdout().take().ok_or_else(|| {
        Error::new(ErrorKind::Backend(format!(
            "{label} did not provide piped stdout"
        )))
    })?;
    let (activity_sender, activity_handle) = start_activity_output_aggregator(operation.as_ref())?;
    let stderr_handle = spawn_read_pipe(
        child.leader().stderr().take(),
        activity_sender
            .as_ref()
            .map(|sender| (sender.clone(), GitOutputStream::Stderr)),
        liveness.clone(),
    )?;
    drop(activity_sender);
    let stdout = ActivityReader {
        inner: stdout,
        liveness: liveness.clone(),
    };
    let stdout_handle = thread::Builder::new().spawn(move || parse_stdout(stdout))?;

    let ChildWaitOutcome {
        status,
        cancelled,
        timed_out,
    } = wait_for_completion(
        &mut child,
        &mut timing,
        timeout,
        &liveness,
        cancellation,
        operation.as_ref().map(GitOperationContext::cancellation),
        || stdout_handle.is_finished() && stderr_handle.is_finished(),
    )?;

    let parsed_result = stdout_handle
        .join()
        .unwrap_or_else(|_| Err(Error::new(ErrorKind::Io(io::ErrorKind::Other))));
    let mut stderr = stderr_handle.join().unwrap_or_default();
    timing.stage("workers-join");
    join_activity_output_aggregator(activity_handle);
    timing.stage("activity-finish");
    if let Some(trace2) = trace2 {
        trace2.finish();
    }
    timing.stage("trace-finish");

    let auth_outcome = askpass_context
        .as_ref()
        .map_or(AuthOutcome::NotRequested, |context| {
            context.finish(&mut stderr, status.success())
        });

    if cancelled {
        return Err(Error::new(ErrorKind::Cancelled));
    }

    if timed_out {
        return Err(git_timeout_error(
            label,
            timeout,
            status.code(),
            Vec::new(),
            stderr,
        ));
    }

    let ok_exit = status.success() || (allow_exit_code_one && status.code() == Some(1));
    if !ok_exit {
        return Err(git_command_failed_error(
            label,
            GitOutput {
                status,
                stdout: Vec::new(),
                stderr,
                auth_outcome,
            },
        ));
    }

    parsed_result
}

pub(super) fn run_git_checked_output(cmd: Command, label: &str) -> Result<GitOutput> {
    let output = run_git_raw_output(cmd, label)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(git_command_failed_error(label, output))
    }
}

pub(crate) fn run_git_simple(cmd: Command, label: &str) -> Result<()> {
    run_git_checked_output(cmd, label)?;
    Ok(())
}

pub(crate) fn run_git_worktree_sync(
    cmd: Command,
    label: &str,
    reservation: &mut ProcessPermit<'static>,
) -> Result<()> {
    let output = run_command_with_timeout_auth_activity(
        cmd,
        label,
        CommandTimeout::Silence(git_command_timeout()),
        None,
        true,
        CommandMode::WorktreeSync(reservation),
    )?;
    if !output.status.success() {
        return Err(git_command_failed_error(label, output));
    }
    Ok(())
}

pub(super) fn command_path_budget_len(path: &Path) -> usize {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;

        path.as_os_str().as_bytes().len().saturating_add(1)
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;

        path.as_os_str()
            .encode_wide()
            .count()
            .saturating_mul(std::mem::size_of::<u16>())
            .saturating_add(std::mem::size_of::<u16>())
    }
}

/// Run a Git command over literal paths in batches that fit a command line.
pub(crate) fn run_git_with_paths(
    make_command: impl Fn() -> Command,
    label: &str,
    args: &[&str],
    paths: &[&Path],
) -> Result<()> {
    const MAX_PATH_BYTES_PER_CMD: usize = 28_000;
    const MAX_PATHS_PER_CMD: usize = 1024;

    let run_batch = |batch: &[&Path]| -> Result<()> {
        let mut cmd = make_command();
        cmd.args(args);
        if !batch.is_empty() {
            push_literal_paths(&mut cmd, batch);
        }
        run_git_simple(cmd, label)
    };

    if paths.is_empty() {
        return run_batch(&[]);
    }

    let mut batch: Vec<&Path> = Vec::with_capacity(paths.len().min(MAX_PATHS_PER_CMD));
    let mut bytes: usize = 0;
    for path in paths {
        let path_len = command_path_budget_len(path);

        if !batch.is_empty()
            && (batch.len() >= MAX_PATHS_PER_CMD
                || bytes.saturating_add(path_len) > MAX_PATH_BYTES_PER_CMD)
        {
            run_batch(&batch)?;
            batch.clear();
            bytes = 0;
        }

        batch.push(*path);
        bytes = bytes.saturating_add(path_len);
    }

    if !batch.is_empty() {
        run_batch(&batch)?;
    }

    Ok(())
}

pub(crate) use gitcomet_core::process::bytes_to_text_preserving_utf8;

pub(crate) fn run_git_with_output(cmd: Command, label: &str) -> Result<CommandOutput> {
    let output = run_git_checked_output(cmd, label)?;
    Ok(command_output(label, &output))
}

/// Like [`run_git_parsed_stdout_until_done`]: ends when the command does or
/// the user cancels it, never on silence.
pub(crate) fn run_git_with_output_until_done(cmd: Command, label: &str) -> Result<CommandOutput> {
    run_git_with_output_and_timeout(cmd, label, Duration::MAX)
}

/// [`run_git_with_output`] for work that can rightly take hours, such as a
/// repack of a large repository; the user stops it rather than a timeout.
pub(crate) fn run_git_with_output_and_timeout(
    cmd: Command,
    label: &str,
    timeout: Duration,
) -> Result<CommandOutput> {
    let output = run_command_with_timeout(cmd, label, timeout, None)?;
    if !output.status.success() {
        return Err(git_command_failed_error(label, output));
    }
    Ok(command_output(label, &output))
}

pub(crate) fn command_output(label: &str, output: &GitOutput) -> CommandOutput {
    CommandOutput {
        command: label.to_string(),
        stdout: bytes_to_text_preserving_utf8(&output.stdout),
        stderr: bytes_to_text_preserving_utf8(&output.stderr),
        exit_code: output.status.code(),
    }
}

pub(crate) fn run_git_capture(cmd: Command, label: &str) -> Result<String> {
    let bytes = run_git_capture_bytes(cmd, label)?;
    Ok(bytes_to_text_preserving_utf8(&bytes))
}

pub(crate) fn run_git_capture_cancellable(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<String> {
    let bytes = run_git_capture_bytes_cancellable(cmd, label, cancellation)?;
    Ok(bytes_to_text_preserving_utf8(&bytes))
}

pub(crate) fn run_git_capture_bytes_cancellable(
    cmd: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>> {
    let output = run_command_with_timeout(cmd, label, git_command_timeout(), Some(cancellation))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(git_command_failed_error(label, output))
    }
}

/// [`run_git_capture_bytes_cancellable`], but `None` if Git needs longer than
/// `wait`.
pub(crate) fn run_git_capture_bytes_within(
    cmd: Command,
    label: &str,
    wait: Option<Duration>,
    cancellation: &CancellationToken,
) -> Result<Option<Vec<u8>>> {
    let Some(deadline) = wait.map(ProcessDeadline::after) else {
        return run_git_capture_bytes_cancellable(cmd, label, cancellation).map(Some);
    };
    match run_command_with_timeout_auth_activity(
        cmd,
        label,
        CommandTimeout::Deadline(deadline),
        Some(cancellation),
        true,
        CommandMode::Standard,
    ) {
        Ok(output) if output.status.success() => Ok(Some(output.stdout)),
        Ok(output) => Err(git_command_failed_error(label, output)),
        Err(error)
            if matches!(error.kind(), ErrorKind::Git(failure)
                if failure.id() == GitFailureId::Timeout) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn run_git_capture_bytes(cmd: Command, label: &str) -> Result<Vec<u8>> {
    let output = run_git_checked_output(cmd, label)?;
    Ok(output.stdout)
}
