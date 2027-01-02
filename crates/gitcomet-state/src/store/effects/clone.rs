use crate::model::{CloneOptions, CloneRequest};
use crate::msg::Msg;
use gitcomet_core::auth::askpass::{
    AskPassScript, GIT_COMMAND_TIMEOUT_ENV, PromptAuth, append_host_prompt_to_stderr,
    configure_git_auth_prompt, create_askpass_script, git_command_timeout, resolve_auth_outcome,
    resolve_git_auth,
};
use gitcomet_core::auth::provided::{
    GitCredentialRequest, GitCredentialTarget, ProvidedGitCredentials, git_credential_source,
};
use gitcomet_core::auth::{AuthOutcome, StagedGitAuth};
use gitcomet_core::error::{Error, ErrorKind, GitFailure, GitFailureId};
use gitcomet_core::process::{bytes_to_text_preserving_utf8, git_command};
use gitcomet_core::remote_url::{RemoteUrlPolicy, validate_remote_url_with_policy};
use gitcomet_core::services::CommandOutput;
use gitcomet_core::text_utils::redact_url_userinfo;
use rustc_hash::FxHashMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::super::{executor::TaskExecutor, worker_channel::StoreWorkerSender};
use super::util::send_or_log;

const GIT_COMMAND_WAIT_POLL: Duration = Duration::from_millis(100);
struct ActiveCloneHandle {
    cancel_requested: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl ActiveCloneHandle {
    fn new() -> Self {
        Self {
            cancel_requested: AtomicBool::new(false),
            child: Mutex::new(None),
        }
    }

    fn set_child(&self, child: Child) {
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(child);
        if self.cancel_requested.load(Ordering::Relaxed)
            && let Some(child) = slot.as_mut()
        {
            let _ = child.kill();
        }
    }

    fn take_stdio(&self) -> (Option<ChildStdout>, Option<ChildStderr>) {
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let Some(child) = slot.as_mut() else {
            return (None, None);
        };
        (child.stdout.take(), child.stderr.take())
    }

    fn try_wait(&self) -> std::io::Result<Option<ExitStatus>> {
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_mut() {
            Some(child) => child.try_wait(),
            None => Err(std::io::Error::other("clone child missing")),
        }
    }

    fn wait(&self) -> std::io::Result<ExitStatus> {
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_mut() {
            Some(child) => child.wait(),
            None => Err(std::io::Error::other("clone child missing")),
        }
    }

    fn request_cancel(&self) {
        self.cancel_requested.store(true, Ordering::Relaxed);
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(child) = slot.as_mut() {
            let _ = child.kill();
        }
    }

    fn cancel_requested(&self) -> bool {
        self.cancel_requested.load(Ordering::Relaxed)
    }
}

struct ActiveCloneRegistration {
    dest: PathBuf,
    handle: Arc<ActiveCloneHandle>,
}

impl ActiveCloneRegistration {
    fn new(dest: PathBuf, handle: Arc<ActiveCloneHandle>) -> Self {
        active_clones()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(dest.clone(), Arc::clone(&handle));
        Self { dest, handle }
    }
}

impl Drop for ActiveCloneRegistration {
    fn drop(&mut self) {
        let mut clones = active_clones().lock().unwrap_or_else(|e| e.into_inner());
        if clones
            .get(&self.dest)
            .is_some_and(|current| Arc::ptr_eq(current, &self.handle))
        {
            clones.remove(&self.dest);
        }
    }
}

fn active_clones() -> &'static Mutex<FxHashMap<PathBuf, Arc<ActiveCloneHandle>>> {
    static ACTIVE_CLONES: OnceLock<Mutex<FxHashMap<PathBuf, Arc<ActiveCloneHandle>>>> =
        OnceLock::new();
    ACTIVE_CLONES.get_or_init(|| Mutex::new(FxHashMap::default()))
}

/// The label shown in the command log and in failure messages; the URL is
/// masked there because a pasted `https://user:token@host` must not be echoed.
fn clone_command_label(url: &str, dest: &Path, options: &CloneOptions) -> String {
    let mut words = vec!["git clone --progress".to_owned()];
    words.extend(clone_option_arguments(options));
    words.push(redact_url_userinfo(url));
    words.push(dest.display().to_string());
    words.join(" ")
}

/// Each value rides in its option's own argument, so one that starts with
/// `-` cannot be read as another option.
fn clone_option_arguments(options: &CloneOptions) -> Vec<String> {
    let mut arguments = Vec::new();
    if let Some(branch) = &options.branch {
        arguments.push(format!("--branch={branch}"));
    }
    if options.single_branch {
        arguments.push("--single-branch".to_owned());
    }
    if let Some(depth) = options.depth {
        arguments.push(format!("--depth={depth}"));
        // Git copies a repository on this machine whole, whatever the depth.
        arguments.push("--no-local".to_owned());
        // A depth alone makes Git fetch one branch, which was not asked for.
        if !options.single_branch {
            arguments.push("--no-single-branch".to_owned());
        }
    }
    if options.no_tags {
        arguments.push("--no-tags".to_owned());
    }
    if let Some(remote_name) = &options.remote_name {
        arguments.push(format!("--origin={remote_name}"));
    }
    arguments
}

/// `--` keeps a URL or destination that starts with `-` from being parsed as
/// a `git clone` option (`--upload-pack=<cmd>` would run `<cmd>` locally).
///
/// A destination inside a WSL distribution clones with that distribution's
/// Git, given Linux paths.
fn build_clone_command(
    url: &str,
    dest: &Path,
    options: &CloneOptions,
) -> Result<Command, gitcomet_core::wsl::OtherDistroPath> {
    let location = gitcomet_core::wsl::routing_location(dest);
    let mut cmd = location
        .as_ref()
        .map_or_else(git_command, gitcomet_core::wsl::wsl_git_command);
    cmd.arg("-c")
        .arg("color.ui=false")
        .arg("clone")
        .arg("--progress")
        .args(clone_option_arguments(options))
        .arg("--");
    match location {
        Some(location) => {
            let distro = &location.distro;
            let source = gitcomet_core::wsl::to_linux_path(url, distro)?;
            cmd.arg(source.as_deref().unwrap_or(url))
                .arg(location.linux_path);
        }
        None => {
            cmd.arg(url).arg(dest);
        }
    }
    Ok(cmd)
}

/// Starts the clone. A clone into WSL forwards its variables, whose paths are
/// GitComet's own temporary files on a Windows drive the distribution sees.
fn spawn_clone(cmd: &mut Command) -> std::io::Result<Child> {
    gitcomet_core::wsl::forward_environment(cmd).map_err(std::io::Error::other)?;
    cmd.spawn()
}

fn decode_clone_progress_fragment(fragment: &[u8]) -> Option<String> {
    let fragment = bytes_to_text_preserving_utf8(fragment);
    let fragment = fragment.trim_matches(|ch| matches!(ch, '\r' | '\n'));
    (!fragment.is_empty()).then(|| fragment.to_string())
}

fn take_clone_progress_fragments(pending: &mut Vec<u8>, eof: bool) -> Vec<String> {
    let mut fragments = Vec::new();
    let mut start = 0usize;
    let mut ix = 0usize;

    while ix < pending.len() {
        if matches!(pending[ix], b'\r' | b'\n') {
            if ix > start
                && let Some(fragment) = decode_clone_progress_fragment(&pending[start..ix])
            {
                fragments.push(fragment);
            }

            start = ix + 1;
            if pending[ix] == b'\r' && start < pending.len() && pending[start] == b'\n' {
                start += 1;
                ix += 1;
            }
        }
        ix += 1;
    }

    if eof {
        if start < pending.len()
            && let Some(fragment) = decode_clone_progress_fragment(&pending[start..])
        {
            fragments.push(fragment);
        }
        pending.clear();
    } else if start > 0 {
        pending.drain(..start);
    }

    fragments
}

/// Removes what a failed, aborted clone left behind. A failure to do so
/// replaces a plain abort, since it already says the clone was aborted.
fn clean_up_aborted_clone(
    result: Result<CommandOutput, Error>,
    dest: &Path,
    dest_preexisted: bool,
) -> Result<CommandOutput, Error> {
    let error = match result {
        Ok(output) => return Ok(output),
        Err(error) => error,
    };
    Err(aborted_clone_error(
        error,
        cleanup_aborted_clone_destination(dest, dest_preexisted),
        dest,
    ))
}

fn aborted_clone_error(error: Error, cleanup: Result<(), Error>, dest: &Path) -> Error {
    match cleanup {
        Ok(()) => error,
        Err(cleanup) if matches!(error.kind(), ErrorKind::Cancelled) => cleanup,
        Err(cleanup) => CloneCleanupError::combine(error, cleanup, dest),
    }
}

fn cleanup_aborted_clone_destination(dest: &Path, dest_preexisted: bool) -> Result<(), Error> {
    if dest_preexisted {
        return Ok(());
    }

    let metadata = match fs::symlink_metadata(dest) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(Error::new(ErrorKind::Backend(format!(
                "clone aborted, but failed to inspect partially created destination `{}`: {err}",
                dest.display()
            )))
            .with_source(err)
            .with_context("inspect aborted clone destination", Some(dest)));
        }
    };

    let remove = || {
        if metadata.file_type().is_dir() {
            fs::remove_dir_all(dest)
        } else {
            fs::remove_file(dest)
        }
    };

    #[cfg(windows)]
    let mut removal_result = remove();
    #[cfg(not(windows))]
    let removal_result = remove();
    #[cfg(windows)]
    for _ in 0..10 {
        if removal_result.is_ok() || !dest.exists() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        removal_result = remove();
    }

    removal_result.map_err(|err| {
        Error::new(ErrorKind::Backend(format!(
            "clone aborted, but failed to remove partially created destination `{}`: {err}",
            dest.display()
        )))
        .with_source(err)
        .with_context("remove aborted clone destination", Some(dest))
    })
}

#[derive(Debug)]
struct CloneCleanupError {
    original: Error,
    cleanup: Error,
}

impl CloneCleanupError {
    fn combine(original: Error, cleanup: Error, destination: &Path) -> Error {
        let cause = Self { original, cleanup };
        Error::new(ErrorKind::Backend(cause.to_string()))
            .with_source(cause)
            .with_context("clean up aborted clone", Some(destination))
    }
}

impl std::fmt::Display for CloneCleanupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; {}", self.original, self.cleanup)
    }
}

impl std::error::Error for CloneCleanupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.original)
    }
}

struct CloneCredentials {
    askpass: AskPassScript,
    prompt: Option<PromptAuth>,
    provided: Option<ProvidedGitCredentials>,
}

impl CloneCredentials {
    fn configure(
        cmd: &mut Command,
        auth: Option<StagedGitAuth>,
        url: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        let prompt = resolve_git_auth(auth);
        let askpass = create_askpass_script().map_err(|e| {
            Error::from(e).with_context("create Git authentication prompt script", None)
        })?;
        configure_git_auth_prompt(cmd, prompt.as_ref(), &askpass);
        let provided = match git_credential_source(cmd, || false) {
            Some(credentials) => credentials.provide(
                cmd,
                &GitCredentialRequest::new(GitCredentialTarget::Clone(url), cancelled),
                prompt.as_ref(),
            )?,
            None => None,
        };
        Ok(Self {
            askpass,
            prompt,
            provided,
        })
    }

    fn outcome(&self, stdout: &[u8], stderr: &mut Vec<u8>, success: bool) -> AuthOutcome {
        let outcome = resolve_auth_outcome(self.prompt.as_ref(), &self.askpass, stderr, success);
        match &self.provided {
            Some(provided) => provided.finish(outcome, stdout, stderr, success),
            None => outcome,
        }
    }

    /// For a failed clone that cannot run again: it names the provided
    /// credentials it used and asks for no login.
    fn note_failure(&self, stdout: &[u8], stderr: &mut Vec<u8>) {
        if let Some(provided) = &self.provided {
            provided.note_failure(stdout, stderr, false);
        }
    }
}

/// Reads the clone's stderr to its end, sending each progress line as it
/// comes and noting when the clone was last heard from. Returns all of it.
fn forward_clone_progress(
    stderr: Option<ChildStderr>,
    start: Instant,
    last_activity: &AtomicU64,
    msg_tx: &StoreWorkerSender,
    dest: Arc<PathBuf>,
) -> Vec<u8> {
    let progress = |line| {
        Msg::Internal(crate::msg::InternalMsg::CloneRepoProgress {
            dest: Arc::clone(&dest),
            line,
        })
    };
    let mut stderr_bytes = Vec::new();
    let mut pending = Vec::new();
    if let Some(mut stderr) = stderr {
        let mut buf = [0u8; 4096];
        loop {
            match stderr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    last_activity.fetch_max(millis, Ordering::Relaxed);
                    let chunk = &buf[..n];
                    stderr_bytes.extend_from_slice(chunk);
                    pending.extend_from_slice(chunk);
                    for line in take_clone_progress_fragments(&mut pending, false) {
                        send_or_log(msg_tx, progress(line));
                    }
                }
            }
        }
    }
    for line in take_clone_progress_fragments(&mut pending, true) {
        send_or_log(msg_tx, progress(line));
    }
    stderr_bytes
}

pub(super) fn schedule_clone_repo(
    executor: &TaskExecutor,
    msg_tx: StoreWorkerSender,
    request: CloneRequest,
    remote_url_policy: RemoteUrlPolicy,
    auth: Option<StagedGitAuth>,
) {
    let active_clone = Arc::new(ActiveCloneHandle::new());
    let registration =
        ActiveCloneRegistration::new(request.dest.clone(), Arc::clone(&active_clone));

    executor.spawn(move || {
        let _registration = registration;
        let (url, dest, options) = (&request.url, &request.dest, &request.options);
        let finished = |result| {
            Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished {
                request: request.clone(),
                result,
            })
        };

        if let Err(err) = validate_remote_url_with_policy(url, remote_url_policy) {
            send_or_log(&msg_tx, finished(Err(err)));
            return;
        }

        let mut cmd = match build_clone_command(url, dest, options) {
            Ok(cmd) => cmd,
            Err(err) => {
                let err = Error::new(ErrorKind::Backend(err.to_string()));
                send_or_log(&msg_tx, finished(Err(err)));
                return;
            }
        };
        // git-lfs is silent on a non-terminal stderr; its progress file is the
        // only sign of life while a large checkout downloads.
        let lfs_progress = tempfile::Builder::new()
            .prefix("gitcomet-clone-lfs-progress-")
            .tempfile()
            .ok()
            .map(|file| file.into_temp_path());
        if let Some(path) = lfs_progress.as_ref() {
            cmd.env("GIT_LFS_PROGRESS", path.as_os_str());
        }
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0");

        let credentials = match CloneCredentials::configure(&mut cmd, auth, url, &|| {
            active_clone.cancel_requested()
        }) {
            Ok(credentials) => credentials,
            Err(err) => {
                send_or_log(&msg_tx, finished(Err(err)));
                return;
            }
        };

        let command_str = clone_command_label(url, dest, options);

        let dest_preexisted = dest.exists();
        let had_repository = dest.join(".git").exists();
        let child = match spawn_clone(&mut cmd) {
            Ok(child) => child,
            Err(e) => {
                let err = Error::from(e)
                    .with_context("start git clone", Some(Path::new(cmd.get_program())));
                send_or_log(&msg_tx, finished(Err(err)));
                return;
            }
        };
        active_clone.set_child(child);

        let (stdout, stderr) = active_clone.take_stdio();
        // Millis since `start` of the last stderr chunk: the deadline measures
        // silence, so a clone that keeps reporting progress is never killed.
        let start = Instant::now();
        let last_activity = Arc::new(AtomicU64::new(0));
        let stdout_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut stdout) = stdout {
                let _ = stdout.read_to_end(&mut buf);
            }
            bytes_to_text_preserving_utf8(&buf)
        });

        let progress_dest = Arc::new(dest.clone());
        let progress_tx = msg_tx.clone();
        let stderr_activity = Arc::clone(&last_activity);
        let stderr_handle = std::thread::spawn(move || {
            forward_clone_progress(stderr, start, &stderr_activity, &progress_tx, progress_dest)
        });

        let timeout = git_command_timeout();
        let mut timed_out = false;
        let mut lfs_progress_len = 0u64;
        let status = loop {
            match active_clone.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if let Some(len) = lfs_progress
                        .as_ref()
                        .and_then(|path| fs::metadata(path).ok())
                        .map(|metadata| metadata.len())
                        .filter(|len| *len != lfs_progress_len)
                    {
                        lfs_progress_len = len;
                        let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                        last_activity.fetch_max(millis, Ordering::Relaxed);
                    }
                    let idle = start.elapsed().saturating_sub(Duration::from_millis(
                        last_activity.load(Ordering::Relaxed),
                    ));
                    if idle >= timeout {
                        timed_out = true;
                        active_clone.request_cancel();
                        break active_clone.wait();
                    }
                    std::thread::sleep(GIT_COMMAND_WAIT_POLL);
                }
                Err(e) => break Err(e),
            }
        };
        let stdout_str = stdout_handle.join().unwrap_or_default();
        let mut stderr_bytes = stderr_handle.join().unwrap_or_default();
        // A clone into WSL that wsl.exe itself could not start says so, as
        // the Git runners do, instead of showing wsl.exe's raw message.
        if let Some(distro) = gitcomet_core::wsl::routed_distro(&cmd)
            && let Ok(status) = status.as_ref()
            && !status.success()
            && let Some((message, _)) = gitcomet_core::wsl::wsl_own_failure(
                status.code(),
                stdout_str.as_bytes(),
                &stderr_bytes,
            )
        {
            let program = gitcomet_core::wsl::git_program_of(&cmd).to_string_lossy();
            stderr_bytes =
                gitcomet_core::wsl::describe_wsl_failure(&distro, &program, &message).into_bytes();
        }
        let success = status.as_ref().is_ok_and(|status| status.success());
        // Git removes what a failed transfer made, and keeps the repository
        // once it has fetched it. A login would clone into it again.
        let kept = (!success && !had_repository)
            .then(|| kept_repository_failure(dest))
            .flatten();
        let auth_outcome = if timed_out || active_clone.cancel_requested() {
            AuthOutcome::Unknown
        } else if kept.is_some() {
            credentials.note_failure(stdout_str.as_bytes(), &mut stderr_bytes);
            AuthOutcome::NotRequested
        } else {
            credentials.outcome(stdout_str.as_bytes(), &mut stderr_bytes, success)
        };
        append_host_prompt_to_stderr(&mut stderr_bytes, &credentials.askpass);
        let stderr_acc = bytes_to_text_preserving_utf8(&stderr_bytes);

        let mut result = match status {
            Ok(status) => {
                if timed_out {
                    Err(Error::new(ErrorKind::Backend(format!(
                        "{command_str} timed out after {} seconds without output (set {GIT_COMMAND_TIMEOUT_ENV} to override)",
                        timeout.as_secs()
                    ))))
                } else if active_clone.cancel_requested() && !status.success() {
                    Err(Error::new(ErrorKind::Cancelled))
                } else {
                    let out = CommandOutput {
                        command: command_str,
                        stdout: stdout_str,
                        stderr: stderr_acc,
                        exit_code: status.code(),
                    };
                    if status.success() {
                        Ok(out)
                    } else {
                        let combined = out.combined();
                        Err(Error::new(ErrorKind::Git(
                            GitFailure::new(
                                out.command,
                                kept.unwrap_or(GitFailureId::CommandFailed),
                                out.exit_code,
                                out.stdout.into_bytes(),
                                out.stderr.into_bytes(),
                                (!combined.is_empty()).then_some(combined),
                            )
                            .with_auth_outcome(auth_outcome),
                        )))
                    }
                }
            }
            Err(e) => Err(Error::from(e).with_context("wait for git clone", Some(dest))),
        };

        let aborted = active_clone.cancel_requested();
        if aborted {
            result = clean_up_aborted_clone(result, dest, dest_preexisted);
        }

        let cloned = result.is_ok();
        send_or_log(&msg_tx, finished(result));
        if let Some(open) = repository_to_open(request, cloned, kept.filter(|_| !aborted)) {
            send_or_log(&msg_tx, open);
        }
    });
}

/// How a clone failed that left a repository at `dest`, or `None` where it
/// left none. Git writes the index once every file is written, so a
/// repository without one stopped during the checkout, and one with it
/// failed after that.
fn kept_repository_failure(dest: &Path) -> Option<GitFailureId> {
    let git_dir = dest.join(".git");
    git_dir.exists().then(|| {
        if git_dir.join("index").exists() {
            GitFailureId::CloneFailedAfterCheckout
        } else {
            GitFailureId::CloneCheckoutFailed
        }
    })
}

/// What opens once a clone has ended: the clone, or the repository Git kept
/// once it had fetched it. One that is whole has its submodules updated
/// where that was asked for. One stopped during its checkout may not have
/// its `.gitmodules` yet.
fn repository_to_open(
    request: CloneRequest,
    cloned: bool,
    kept: Option<GitFailureId>,
) -> Option<Msg> {
    let whole = cloned || kept == Some(GitFailureId::CloneFailedAfterCheckout);
    match (whole, kept) {
        (true, _) if request.options.update_submodules => {
            Some(Msg::OpenRepoThenUpdateSubmodules(request.dest))
        }
        (true, _) | (false, Some(_)) => Some(Msg::OpenRepo(request.dest)),
        (false, None) => None,
    }
}

pub(super) fn schedule_abort_clone_repo(_msg_tx: StoreWorkerSender, dest: PathBuf) {
    let handle = active_clones()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&dest)
        .cloned();
    if let Some(handle) = handle {
        handle.request_cancel();
    }
}

#[cfg(test)]
mod tests {
    use gitcomet_core::remote_url::validate_remote_url;

    use super::*;
    use std::error::Error as _;

    #[test]
    fn clone_cleanup_failure_keeps_both_original_causes() {
        let destination = Path::new("clone-destination");
        let original = Error::new(ErrorKind::Backend("clone failed".into()))
            .with_source(std::io::Error::from_raw_os_error(5));
        let cleanup = Error::new(ErrorKind::Backend("cleanup failed".into()))
            .with_source(std::io::Error::from_raw_os_error(28));
        let error = CloneCleanupError::combine(original, cleanup, destination);
        assert!(matches!(
            error.kind(),
            ErrorKind::Backend(message) if message == "clone failed; cleanup failed"
        ));
        assert_eq!(error.context().unwrap().path(), Some(destination));
        let cloned = error.clone();
        assert!(std::ptr::eq(
            error.source().unwrap(),
            cloned.source().unwrap()
        ));
        drop(error);
        let cause = cloned
            .source()
            .unwrap()
            .downcast_ref::<CloneCleanupError>()
            .unwrap();
        for (error, expected) in [(&cause.original, 5), (&cause.cleanup, 28)] {
            assert_eq!(
                error
                    .source()
                    .unwrap()
                    .downcast_ref::<std::io::Error>()
                    .unwrap()
                    .raw_os_error(),
                Some(expected)
            );
        }
        assert!(std::ptr::addr_eq(cause.source().unwrap(), &cause.original));
    }

    /// Scheme coverage lives with the validator; this pins the clone-only shape.
    #[test]
    fn validate_clone_url_rejects_option_like_inputs() {
        for url in [
            "-",
            "-o=evil",
            "--upload-pack=touch /tmp/pwned",
            "  --template=/tmp/x",
        ] {
            let err = validate_remote_url(url).expect_err(url);
            assert!(
                err.to_string().contains("cannot start with '-'"),
                "{url}: {err}"
            );
        }
    }

    #[test]
    fn clone_command_label_masks_credentials_in_the_url() {
        let dest = Path::new("/tmp/gitcomet-clone-dest");
        let plain = CloneOptions::default();
        assert_eq!(
            clone_command_label("https://user:s3cret@example.com/org/repo.git", dest, &plain),
            "git clone --progress https://user:***@example.com/org/repo.git /tmp/gitcomet-clone-dest"
        );
        let cmd = build_clone_command("https://user:s3cret@example.com/org/repo.git", dest, &plain)
            .unwrap();
        assert!(
            cmd.get_args()
                .any(|arg| arg == "https://user:s3cret@example.com/org/repo.git"),
            "argv must carry the real URL"
        );
    }

    #[test]
    fn a_clones_options_go_before_the_separator_and_into_its_label() {
        let dest = Path::new("/tmp/gitcomet-clone-dest");
        let options = CloneOptions {
            branch: Some("release".to_owned()),
            single_branch: true,
            depth: std::num::NonZeroU32::new(5),
            no_tags: true,
            remote_name: Some("upstream".to_owned()),
            update_submodules: true,
        };
        let cmd = build_clone_command("https://example.com/org/repo.git", dest, &options).unwrap();
        let after_clone: Vec<_> = cmd
            .get_args()
            .skip_while(|argument| *argument != "clone")
            .collect();
        assert_eq!(
            after_clone,
            [
                std::ffi::OsStr::new("clone"),
                std::ffi::OsStr::new("--progress"),
                std::ffi::OsStr::new("--branch=release"),
                std::ffi::OsStr::new("--single-branch"),
                std::ffi::OsStr::new("--depth=5"),
                std::ffi::OsStr::new("--no-local"),
                std::ffi::OsStr::new("--no-tags"),
                std::ffi::OsStr::new("--origin=upstream"),
                std::ffi::OsStr::new("--"),
                std::ffi::OsStr::new("https://example.com/org/repo.git"),
                dest.as_os_str(),
            ]
        );
        assert_eq!(
            clone_command_label("https://example.com/org/repo.git", dest, &options),
            "git clone --progress --branch=release --single-branch --depth=5 --no-local --no-tags --origin=upstream https://example.com/org/repo.git /tmp/gitcomet-clone-dest"
        );
    }

    #[test]
    fn a_depth_fetches_one_branch_only_where_that_was_asked_for() {
        let arguments = |single_branch| {
            clone_option_arguments(&CloneOptions {
                single_branch,
                depth: std::num::NonZeroU32::new(2),
                ..CloneOptions::default()
            })
        };
        assert_eq!(
            arguments(false),
            ["--depth=2", "--no-local", "--no-single-branch"]
        );
        assert_eq!(
            arguments(true),
            ["--single-branch", "--depth=2", "--no-local"]
        );
        assert_eq!(
            clone_option_arguments(&CloneOptions::default()),
            [] as [String; 0],
            "a clone with no depth says nothing of its branches"
        );
    }

    #[test]
    fn an_option_value_that_starts_with_a_dash_stays_that_options_value() {
        let options = CloneOptions {
            branch: Some("--upload-pack=touch /tmp/owned".to_owned()),
            remote_name: Some("--config=core.fsmonitor=evil".to_owned()),
            ..CloneOptions::default()
        };
        let cmd = build_clone_command(
            "https://example.com/org/repo.git",
            Path::new("/tmp/gitcomet-clone-dest"),
            &options,
        )
        .unwrap();
        let between: Vec<_> = cmd
            .get_args()
            .skip_while(|argument| *argument != "--progress")
            .skip(1)
            .take_while(|argument| *argument != "--")
            .collect();
        assert_eq!(
            between,
            [
                std::ffi::OsStr::new("--branch=--upload-pack=touch /tmp/owned"),
                std::ffi::OsStr::new("--origin=--config=core.fsmonitor=evil"),
            ]
        );
    }

    #[test]
    fn build_clone_command_separates_positionals_from_options() {
        let dest = Path::new("/tmp/gitcomet-clone-dest");
        let cmd = build_clone_command(
            "git@github.com:org/repo.git",
            dest,
            &CloneOptions::default(),
        )
        .unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(
            args,
            [
                std::ffi::OsStr::new("-c"),
                std::ffi::OsStr::new("protocol.ext.allow=never"),
                std::ffi::OsStr::new("-c"),
                std::ffi::OsStr::new("maintenance.auto=false"),
                std::ffi::OsStr::new("-c"),
                std::ffi::OsStr::new("color.ui=false"),
                std::ffi::OsStr::new("clone"),
                std::ffi::OsStr::new("--progress"),
                std::ffi::OsStr::new("--"),
                std::ffi::OsStr::new("git@github.com:org/repo.git"),
                dest.as_os_str(),
            ]
        );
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
        let stderr = bytes_to_text_preserving_utf8(&stderr);

        assert!(stderr.contains("SSH host verification prompt:"));
        assert!(stderr.contains("ED25519 key fingerprint is: SHA256:+DiY..."));
        assert!(stderr.contains("yes/no/[fingerprint]"));
    }

    #[test]
    fn append_host_prompt_to_stderr_skips_when_prompt_already_present() {
        let askpass = create_askpass_script().expect("askpass script creation");
        let prompt = "Are you sure you want to continue connecting (yes/no/[fingerprint])?";
        std::fs::write(askpass.host_prompt_log_path(), prompt).expect("write prompt log");

        let mut stderr = format!("Host key verification failed.\n{prompt}\n").into_bytes();
        append_host_prompt_to_stderr(&mut stderr, &askpass);
        let stderr = bytes_to_text_preserving_utf8(&stderr);

        assert_eq!(stderr.matches("SSH host verification prompt:").count(), 0);
        assert_eq!(stderr.matches(prompt).count(), 1);
    }

    #[test]
    fn take_clone_progress_fragments_streams_carriage_return_updates() {
        let mut pending =
            b"Receiving objects:   1% (1/100)\rReceiving objects:  20% (20/100)".to_vec();

        let fragments = take_clone_progress_fragments(&mut pending, false);
        assert_eq!(fragments, vec!["Receiving objects:   1% (1/100)"]);
        assert_eq!(pending, b"Receiving objects:  20% (20/100)".to_vec());

        pending.extend_from_slice(b"\rResolving deltas:   5% (1/20)\n");
        let fragments = take_clone_progress_fragments(&mut pending, false);
        assert_eq!(
            fragments,
            vec![
                "Receiving objects:  20% (20/100)",
                "Resolving deltas:   5% (1/20)",
            ]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn take_clone_progress_fragments_retains_partial_chunks_between_reads() {
        let mut pending = b"Receiving objects:  4".to_vec();
        assert!(take_clone_progress_fragments(&mut pending, false).is_empty());
        assert_eq!(pending, b"Receiving objects:  4".to_vec());

        pending.extend_from_slice(b"2% (42/100)\rResolving deltas:  1");
        assert_eq!(
            take_clone_progress_fragments(&mut pending, false),
            vec!["Receiving objects:  42% (42/100)"]
        );
        assert_eq!(pending, b"Resolving deltas:  1".to_vec());

        pending.extend_from_slice(b"0% (2/20)\n");
        assert_eq!(
            take_clone_progress_fragments(&mut pending, false),
            vec!["Resolving deltas:  10% (2/20)"]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn take_clone_progress_fragments_handles_a_crlf_split_across_reads() {
        // The `\r\n` skip looks one byte past the terminator, which is not there
        // yet on the first read. Consuming the `\n` again on the second read
        // would emit an empty fragment and reset the toast to no progress.
        let mut pending = b"Receiving objects:  42% (42/100)\r".to_vec();
        assert_eq!(
            take_clone_progress_fragments(&mut pending, false),
            vec!["Receiving objects:  42% (42/100)"]
        );
        assert!(pending.is_empty(), "the lone carriage return is consumed");

        pending.extend_from_slice(b"\nResolving deltas: 100% (20/20)\r\n");
        assert_eq!(
            take_clone_progress_fragments(&mut pending, false),
            vec!["Resolving deltas: 100% (20/20)"],
            "the orphaned newline must not produce an empty fragment"
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn take_clone_progress_fragments_flushes_remainder_at_eof() {
        let mut pending = b"Updating files: 100% (4/4), done.".to_vec();
        let fragments = take_clone_progress_fragments(&mut pending, true);
        assert_eq!(fragments, vec!["Updating files: 100% (4/4), done."]);
        assert!(pending.is_empty());
    }

    fn backend_message(error: &Error) -> String {
        match error.kind() {
            ErrorKind::Backend(message) => message.clone(),
            kind => panic!("unexpected {kind:?}"),
        }
    }

    #[test]
    fn a_failed_cleanup_replaces_a_plain_abort_and_joins_any_other_failure() {
        let dest = Path::new("clone");
        let cleanup = || {
            Err(Error::new(ErrorKind::Backend(
                "clone aborted, but failed to remove it".into(),
            )))
        };
        let aborted = aborted_clone_error(Error::new(ErrorKind::Cancelled), cleanup(), dest);
        assert_eq!(
            backend_message(&aborted),
            "clone aborted, but failed to remove it"
        );

        let failed = Error::new(ErrorKind::Backend("clone failed".into()));
        let joined = backend_message(&aborted_clone_error(failed, cleanup(), dest));
        assert!(
            joined.starts_with("clone failed; ") && joined.contains("clone aborted, but failed"),
            "{joined}"
        );

        let kept = clean_up_aborted_clone(Err(Error::new(ErrorKind::Cancelled)), dest, true)
            .expect_err("still aborted");
        assert!(matches!(kept.kind(), ErrorKind::Cancelled));
    }

    /// A path under a regular file cannot be inspected on Unix. Windows
    /// reports such a path as missing, which needs no cleanup.
    #[cfg(unix)]
    #[test]
    fn a_destination_that_cannot_be_inspected_fails_the_cleanup() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("file");
        std::fs::write(&file, "x").expect("write file");
        let aborted = clean_up_aborted_clone(
            Err(Error::new(ErrorKind::Cancelled)),
            &file.join("clone"),
            false,
        )
        .expect_err("cleanup fails");
        assert!(backend_message(&aborted).starts_with("clone aborted, but failed to inspect"));
    }

    #[test]
    fn cleanup_aborted_clone_destination_removes_new_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dest = temp.path().join("clone");
        std::fs::create_dir_all(dest.join(".git").join("objects")).expect("create clone dir");
        std::fs::write(dest.join(".git").join("HEAD"), "ref: refs/heads/main\n")
            .expect("write head");

        cleanup_aborted_clone_destination(&dest, false).expect("cleanup succeeds");

        assert!(
            !dest.exists(),
            "aborted clone destination should be removed"
        );
    }

    #[test]
    fn cleanup_aborted_clone_destination_preserves_preexisting_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dest = temp.path().join("clone");
        std::fs::create_dir_all(&dest).expect("create preexisting dest");
        let sentinel = dest.join("keep.txt");
        std::fs::write(&sentinel, "keep\n").expect("write sentinel");

        cleanup_aborted_clone_destination(&dest, true).expect("cleanup succeeds");

        assert!(dest.exists(), "preexisting destination should be preserved");
        assert!(sentinel.exists(), "preexisting contents should remain");
    }

    #[test]
    fn cleanup_aborted_clone_destination_removes_new_file_like_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dest = temp.path().join("clone");
        std::fs::write(&dest, "partial\n").expect("create partial file");

        cleanup_aborted_clone_destination(&dest, false).expect("cleanup succeeds");

        assert!(!dest.exists(), "partial file should be removed");
    }

    fn run_clone(
        url: &str,
        dest: &Path,
        options: CloneOptions,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput, Error> {
        how_it_finished(clone_messages(url, dest, options, remote_url_policy))
    }

    fn how_it_finished(messages: Vec<Msg>) -> Result<CommandOutput, Error> {
        messages
            .into_iter()
            .find_map(|message| match message {
                Msg::Internal(crate::msg::InternalMsg::CloneRepoFinished { result, .. }) => {
                    Some(result)
                }
                _ => None,
            })
            .expect("the clone reports how it finished")
    }

    /// Everything a clone tells the store, in order, until it has ended.
    fn clone_messages(
        url: &str,
        dest: &Path,
        options: CloneOptions,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Vec<Msg> {
        let executor = TaskExecutor::new(1);
        let (sender, messages) = std::sync::mpsc::channel();
        schedule_clone_repo(
            &executor,
            StoreWorkerSender::for_test_msg_sender(sender),
            CloneRequest {
                url: url.to_owned(),
                dest: dest.to_path_buf(),
                options,
            },
            remote_url_policy,
            None,
        );
        messages.into_iter().collect()
    }

    fn opened(messages: &[Msg]) -> Vec<&Path> {
        messages
            .iter()
            .filter_map(|message| match message {
                Msg::OpenRepo(path) | Msg::OpenRepoThenUpdateSubmodules(path) => {
                    Some(path.as_path())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_depth_limits_the_history_of_a_clone_made_from_a_path_on_this_machine() {
        use gitcomet_core::test_support::git_tool::{
            commit_all, init_repo, output_text, run_git_capture, write_file,
        };
        let root = tempfile::tempdir().expect("fixture directory");
        let source = root.path().join("source");
        fs::create_dir(&source).expect("create the source repository");
        init_repo(&source);
        for revision in ["first", "second", "third", "fourth"] {
            write_file(&source, "file.txt", revision);
            commit_all(&source, revision);
        }
        let dest = root.path().join("clone");

        run_clone(
            source.to_str().expect("a UTF-8 fixture path"),
            &dest,
            CloneOptions {
                depth: std::num::NonZeroU32::new(1),
                ..CloneOptions::default()
            },
            RemoteUrlPolicy::default(),
        )
        .expect("the clone succeeds");

        let answer = |arguments: &[&str]| {
            output_text(&run_git_capture(&dest, arguments))
                .trim()
                .to_owned()
        };
        assert_eq!(answer(&["rev-list", "--count", "HEAD"]), "1");
        assert_eq!(answer(&["rev-parse", "--is-shallow-repository"]), "true");
    }

    #[test]
    fn a_kept_repository_has_its_submodules_updated_only_where_it_is_whole() {
        let asked_to_update = || CloneRequest {
            url: "https://example.com/team/example.git".to_owned(),
            dest: PathBuf::from("/tmp/example"),
            options: CloneOptions {
                update_submodules: true,
                ..CloneOptions::default()
            },
        };
        let opens = |cloned, kept| repository_to_open(asked_to_update(), cloned, kept);

        assert!(matches!(
            opens(true, None),
            Some(Msg::OpenRepoThenUpdateSubmodules(_))
        ));
        assert!(matches!(
            opens(false, Some(GitFailureId::CloneFailedAfterCheckout)),
            Some(Msg::OpenRepoThenUpdateSubmodules(_))
        ));
        assert!(matches!(
            opens(false, Some(GitFailureId::CloneCheckoutFailed)),
            Some(Msg::OpenRepo(_))
        ));
        assert!(opens(false, None).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_clone_whose_hook_fails_after_the_checkout_is_whole_and_says_so() {
        use gitcomet_core::test_support::git_tool::{commit_all, init_repo, write_file};
        use std::os::unix::fs::PermissionsExt as _;
        let mut fixture = None;
        let with_the_hook_as_the_users_own = gitcomet_core::test_support::child_test::in_child(
            "GITCOMET_CLONE_TEST_HOOK_FAILS",
            module_path!(),
            "a_clone_whose_hook_fails_after_the_checkout_is_whole_and_says_so",
            |child| {
                let root = tempfile::tempdir().expect("fixture directory");
                let hooks = root.path().join("template/hooks");
                fs::create_dir_all(&hooks).expect("a template directory");
                let hook = hooks.join("post-checkout");
                fs::write(&hook, "#!/bin/sh\nexit 1\n").expect("a hook that fails");
                fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))
                    .expect("make the hook runnable");
                let users_config = root.path().join("gitconfig");
                fs::write(
                    &users_config,
                    format!(
                        "[init]\n\ttemplateDir = {}\n",
                        root.path().join("template").display()
                    ),
                )
                .expect("the user's Git configuration");
                child
                    .env("GIT_CONFIG_GLOBAL", &users_config)
                    .env("GIT_CONFIG_NOSYSTEM", "1");
                fixture = Some(root);
            },
        );
        if !with_the_hook_as_the_users_own {
            return;
        }
        let root = tempfile::tempdir().expect("fixture directory");
        let source = root.path().join("source");
        fs::create_dir(&source).expect("create the source repository");
        init_repo(&source);
        write_file(&source, "file.txt", "first\n");
        commit_all(&source, "a file");
        let dest = root.path().join("clone");

        let told = clone_messages(
            &source.to_string_lossy(),
            &dest,
            CloneOptions::default(),
            RemoteUrlPolicy::default(),
        );

        assert_eq!(
            fs::read_to_string(dest.join("file.txt")).expect("the checked out file"),
            "first\n"
        );
        assert_eq!(opened(&told), [dest.as_path()]);
        let failed = how_it_finished(told).expect_err("the hook failed the clone");
        let ErrorKind::Git(failure) = failed.kind() else {
            panic!("a Git failure: {failed:?}");
        };
        assert_eq!(failure.id(), GitFailureId::CloneFailedAfterCheckout);
        assert_eq!(failure.auth_outcome(), Some(&AuthOutcome::NotRequested));
    }

    #[cfg(unix)]
    #[test]
    fn a_clone_aborted_during_its_checkout_opens_nothing() {
        use gitcomet_core::test_support::git_tool::{commit_all, init_repo, write_file};
        // The filter says it has started and then waits to be let go, so
        // the checkout lasts until the clone has been aborted. Aborting
        // stops Git alone, and its output stays open while the filter runs.
        let mut fixture = None;
        let with_the_filter_as_the_users_own = gitcomet_core::test_support::child_test::in_child(
            "GITCOMET_CLONE_TEST_HOLDS_CHECKOUT",
            module_path!(),
            "a_clone_aborted_during_its_checkout_opens_nothing",
            |child| {
                let root = tempfile::tempdir().expect("fixture directory");
                let pipe = |name: &str| {
                    let pipe = root.path().join(name);
                    let made = std::process::Command::new("mkfifo")
                        .arg(&pipe)
                        .status()
                        .expect("run mkfifo");
                    assert!(made.success());
                    pipe
                };
                let users_config = root.path().join("gitconfig");
                fs::write(
                    &users_config,
                    format!(
                        "[filter \"held\"]\n\tsmudge = \"echo > '{}'; read line < '{}'\"\n",
                        pipe("started").display(),
                        pipe("let-go").display()
                    ),
                )
                .expect("the user's Git configuration");
                child
                    .env("GIT_CONFIG_GLOBAL", &users_config)
                    .env("GIT_CONFIG_NOSYSTEM", "1");
                fixture = Some(root);
            },
        );
        if !with_the_filter_as_the_users_own {
            return;
        }
        let users_config = PathBuf::from(std::env::var_os("GIT_CONFIG_GLOBAL").expect("set above"));
        let root = users_config.parent().expect("the fixture directory");
        let (started, let_go) = (root.join("started"), root.join("let-go"));
        let source = root.join("source");
        fs::create_dir(&source).expect("create the source repository");
        init_repo(&source);
        write_file(&source, ".gitattributes", "*.bin filter=held\n");
        write_file(&source, "a.bin", "held\n");
        commit_all(&source, "a held file");

        for was_there in [false, true] {
            let dest = root.join(format!("clone-{was_there}"));
            if was_there {
                fs::create_dir(&dest).expect("an empty destination");
            }
            let (started, let_go, aborted) = (started.clone(), let_go.clone(), dest.clone());
            let abort = std::thread::spawn(move || {
                fs::read(started).expect("the checkout has started");
                let (sender, _messages) = std::sync::mpsc::channel();
                schedule_abort_clone_repo(StoreWorkerSender::for_test_msg_sender(sender), aborted);
                fs::write(let_go, "\n").expect("let the filter go");
            });

            let told = clone_messages(
                &source.to_string_lossy(),
                &dest,
                CloneOptions::default(),
                RemoteUrlPolicy::default(),
            );

            assert_eq!(opened(&told), [] as [&Path; 0], "{was_there}");
            let finished = how_it_finished(told).expect_err("the clone was aborted");
            assert!(
                matches!(finished.kind(), ErrorKind::Cancelled),
                "{was_there}: {finished:?}"
            );
            abort.join().expect("the abort ran");
            assert_eq!(dest.exists(), was_there, "only what the clone made goes");
        }
    }

    #[cfg(unix)]
    mod provided_credentials {
        use super::*;
        use gitcomet_core::auth::AuthChallenge;
        use gitcomet_core::auth::provided::{GitCredentialAnswer, ProvidedGitCredential};
        use gitcomet_core::remote_url::RemoteProtocol;
        use gitcomet_core::test_support::git_credentials;
        use gitcomet_core::test_support::git_tool::{commit_all, init_repo, write_file};
        use gitcomet_core::test_support::http_remote::HttpRemote;
        use std::sync::Arc;

        const USERNAME: &str = "x-access-token";
        const TOKEN: &str = "accepted-test-token";

        fn served(root: &Path) -> HttpRemote {
            let remote = root.join("remote");
            fs::create_dir(&remote).expect("create the fixture remote");
            init_repo(&remote);
            write_file(&remote, "file.txt", "first\n");
            commit_all(&remote, "first");
            HttpRemote::start(&remote, USERNAME, TOKEN)
        }

        fn signing_in(
            server: &HttpRemote,
            token: &str,
        ) -> git_credentials::InstalledGitCredentialProvider {
            let asked_for = server.url();
            let credential = ProvidedGitCredential::new(
                server.url(),
                USERNAME,
                token,
                "Git signed in as alice through a test connection.",
            )
            .expect("a valid credential");
            git_credentials::install(Some(Arc::new(move |request| {
                let credentials = match request.target {
                    GitCredentialTarget::Clone(url) if url == asked_for => {
                        vec![credential.clone()]
                    }
                    _ => Vec::new(),
                };
                GitCredentialAnswer::new(credentials)
            })))
        }

        fn clone(url: &str, dest: &Path) -> Result<CommandOutput, Error> {
            how_it_finished(clone_telling(url, dest))
        }

        fn clone_telling(url: &str, dest: &Path) -> Vec<Msg> {
            clone_messages(
                url,
                dest,
                CloneOptions::default(),
                RemoteUrlPolicy::default().with_allowed(RemoteProtocol::Http, true),
            )
        }

        #[test]
        fn a_clone_signs_in_with_the_provided_credential() {
            let root = tempfile::tempdir().expect("fixture directory");
            let server = served(root.path());
            let _installed = signing_in(&server, TOKEN);
            let dest = root.path().join("clone");

            clone(&server.url(), &dest).expect("the provided credential permits the clone");

            assert_eq!(
                fs::read_to_string(dest.join("file.txt")).expect("the cloned file"),
                "first\n"
            );
            assert!(!server.authorized_requests().is_empty());
        }

        #[test]
        fn a_clone_whose_provided_credential_is_rejected_asks_for_a_login() {
            let root = tempfile::tempdir().expect("fixture directory");
            let server = served(root.path());
            let _installed = signing_in(&server, "revoked-test-token");

            let rejected = clone(&server.url(), &root.path().join("clone"))
                .expect_err("the server refuses the revoked token");

            let ErrorKind::Git(failure) = rejected.kind() else {
                panic!("a Git failure: {rejected:?}");
            };
            assert_eq!(
                failure.auth_outcome(),
                Some(&AuthOutcome::Rejected(
                    AuthChallenge::for_refused_credential(&server.url())
                ))
            );
        }

        #[test]
        fn a_clone_aborted_while_its_credentials_are_looked_up_leaves_the_destination_alone() {
            const URL: &str = "https://forge.test/team/aborted-during-lookup.git";
            let root = tempfile::tempdir().expect("fixture directory");
            let dest = root.path().join("clone");
            let appeared = dest.clone();
            let _installed = git_credentials::install(Some(Arc::new(move |request| {
                if matches!(request.target, GitCredentialTarget::Clone(url) if url == URL) {
                    fs::create_dir(&appeared).expect("someone else makes the directory");
                    fs::write(appeared.join("theirs.txt"), "kept\n").expect("and a file in it");
                    let (sender, _messages) = std::sync::mpsc::channel();
                    schedule_abort_clone_repo(
                        StoreWorkerSender::for_test_msg_sender(sender),
                        appeared.clone(),
                    );
                }
                GitCredentialAnswer::default()
            })));

            let aborted = clone(URL, &dest).expect_err("the clone was aborted");

            assert!(
                matches!(aborted.kind(), ErrorKind::Cancelled),
                "{aborted:?}"
            );
            assert_eq!(
                fs::read_to_string(dest.join("theirs.txt")).expect("the other file"),
                "kept\n"
            );
        }

        #[test]
        fn a_clone_whose_large_files_are_refused_keeps_its_repository_and_asks_for_no_login() {
            use gitcomet_core::test_support::git_fixture::{append_config, append_config_file};
            use gitcomet_core::test_support::git_lfs::{LFS_FILTER, git_lfs_available};
            if !git_lfs_available() {
                return;
            }
            let users_git = tempfile::tempdir().expect("the user's Git home");
            let users_config = users_git.path().join("gitconfig");
            fs::write(&users_config, "").expect("the user's Git configuration");
            append_config_file(&users_config, &LFS_FILTER);
            let with_the_lfs_filter_as_the_users_own =
                gitcomet_core::test_support::child_test::in_child(
                    "GITCOMET_CLONE_TEST_USES_LFS",
                    module_path!(),
                    "a_clone_whose_large_files_are_refused_keeps_its_repository_and_asks_for_no_login",
                    |child| {
                        child
                            .env("GIT_CONFIG_GLOBAL", &users_config)
                            .env("GIT_CONFIG_NOSYSTEM", "1");
                    },
                );
            if !with_the_lfs_filter_as_the_users_own {
                return;
            }
            let root = tempfile::tempdir().expect("fixture directory");
            let remote = root.path().join("remote");
            fs::create_dir(&remote).expect("create the fixture remote");
            init_repo(&remote);
            append_config(&remote, &LFS_FILTER);
            write_file(&remote, ".gitattributes", "*.bin filter=lfs -text\n");
            write_file(&remote, "a.bin", "a large file\n");
            commit_all(&remote, "a large file");
            let server = HttpRemote::start_refusing_large_files(&remote, USERNAME, TOKEN);
            let dest = root.path().join("clone");
            let _installed = signing_in(&server, TOKEN);

            let told = clone_telling(&server.url(), &dest);

            assert!(dest.join(".git").is_dir(), "the repository Git made stays");
            assert_eq!(
                opened(&told),
                [dest.as_path()],
                "and is opened, where its checkout can be finished"
            );
            let failed = how_it_finished(told).expect_err("no large file can be downloaded");
            let ErrorKind::Git(failure) = failed.kind() else {
                panic!("a Git failure: {failed:?}");
            };
            assert_eq!(failure.id(), GitFailureId::CloneCheckoutFailed);
            assert!(
                !matches!(
                    failure.auth_outcome(),
                    Some(AuthOutcome::Rejected(_) | AuthOutcome::NeedsInput(_))
                ),
                "a login would run the clone again, into the repository it left: {:?}",
                failure.auth_outcome()
            );
            let said = String::from_utf8_lossy(failure.stderr());
            assert!(
                said.contains("Git signed in as alice through a test connection."),
                "{said}"
            );
        }

        #[test]
        fn without_a_provider_the_same_clone_is_refused() {
            let root = tempfile::tempdir().expect("fixture directory");
            let server = served(root.path());
            let _nothing = git_credentials::install(None);

            let told = clone_telling(&server.url(), &root.path().join("clone"));

            assert_eq!(opened(&told), [] as [&Path; 0], "Git kept no repository");
            assert!(
                how_it_finished(told).is_err(),
                "nothing signs this clone in"
            );
            assert_eq!(server.authorized_requests(), [] as [String; 0]);
        }
    }
}
