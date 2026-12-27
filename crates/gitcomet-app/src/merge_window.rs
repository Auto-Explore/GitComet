//! One window for all files of a `git mergetool` run.
//!
//! Git starts `gitcomet mergetool` once for every file and waits until it
//! exits. The first call starts the window in a process of its own and hands
//! its file over. The next call finds that window and does the same. Each
//! call then waits, and exits with the code that its file ended with.
//!
//! Every repository has a window of its own. The files that are in none, which
//! come from other version control systems, share one.

use crate::cli::{self, exit_code};
use crate::local_broker::{
    BrokerServer, Claim, InstanceDescriptor, Protocol, WirePath, acquire_claim, authenticate,
    bind_candidate, connect_to_descriptor, greet_client, read_descriptor, read_request,
    upstream_product_id,
};
use crate::loose_merges::LooseMerges;
use gitcomet_ui_gpui::{
    CallerGone, FocusedMergetoolConfig, LooseSides, MergeCaller, MergeOutcome, MergeRequest,
    MergeRequestReceiver, MergeRequestSender, caller_presence, merge_request_channel,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// The hidden option that makes a process the window at the path after it.
const WINDOW_OPTION: &str = "--__gitcomet-merge-window";

static PROTOCOL: Protocol = Protocol {
    version: 1,
    proof: b"merge-window-server-v1",
    name: "merge-window-broker",
};

/// The window has the file on screen, or in the list of those that wait.
const SHOWN_REPLY: &str = "shown";

/// How long a started process has to listen. It does so before it draws.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a window has to show a file. One that just started opens first.
const SHOW_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a window process waits for its first file.
const FIRST_FILE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a window process waits for another one that closes.
const CLAIM_TIMEOUT: Duration = Duration::from_secs(3);

/// How a merge gets its window.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum MergeWindow {
    /// This process opens one, for its file alone.
    Own,
    /// It hands the file to the window of the repository. Without one, it
    /// starts itself again with these arguments to have one.
    Shared(Vec<OsString>),
    /// This process is that window, and listens at the path.
    Listening(PathBuf),
}

impl MergeWindow {
    /// What the arguments ask for, and the arguments without the hidden
    /// option. That one is taken out by hand, because a merge can also be
    /// written the way other tools write it.
    pub(crate) fn from_args(mut args: Vec<OsString>, foreground: bool) -> (Vec<OsString>, Self) {
        if let Some(at) = args.iter().position(|arg| arg == WINDOW_OPTION)
            && at + 1 < args.len()
        {
            let path = args.remove(at + 1);
            args.remove(at);
            return (args, Self::Listening(path.into()));
        }
        let window = if foreground {
            Self::Own
        } else {
            Self::Shared(args.clone())
        };
        (args, window)
    }
}

/// Whether a merge stays in the process that Git started, as the browser does
/// when it is told to stay in the foreground.
pub(crate) fn stays_in_process() -> bool {
    // The browser reports a value that means neither.
    cli::foreground_requested(false, std::env::var_os("GITCOMET_FOREGROUND")).unwrap_or(true)
}

#[derive(Debug, Deserialize, Serialize)]
struct WireMerge {
    version: u32,
    token: String,
    #[serde(default = "upstream_product_id")]
    product: String,
    repository: WirePath,
    file: WirePath,
    label_local: String,
    label_remote: String,
    label_base: String,
    loose_sides: Option<WireSides>,
}

/// The versions of a file that is in no repository.
#[derive(Debug, Deserialize, Serialize)]
struct WireSides {
    base: Option<WirePath>,
    local: WirePath,
    remote: WirePath,
}

impl WireSides {
    fn new(sides: &LooseSides) -> Self {
        Self {
            base: sides.base.as_deref().map(WirePath::from_path),
            local: WirePath::from_path(&sides.local),
            remote: WirePath::from_path(&sides.remote),
        }
    }

    fn into_sides(self) -> io::Result<LooseSides> {
        Ok(LooseSides {
            base: self.base.map(WirePath::into_path).transpose()?,
            local: self.local.into_path()?,
            remote: self.remote.into_path()?,
        })
    }
}

impl WireMerge {
    fn new(descriptor: &InstanceDescriptor, file: &FocusedMergetoolConfig) -> Self {
        Self {
            version: descriptor.version,
            token: descriptor.token.clone(),
            product: descriptor.product.clone(),
            repository: WirePath::from_path(&file.repo_path),
            file: WirePath::from_path(&file.conflicted_file_path),
            label_local: file.label_local.clone(),
            label_remote: file.label_remote.clone(),
            label_base: file.label_base.clone(),
            loose_sides: file.loose_sides.as_ref().map(WireSides::new),
        }
    }

    fn into_file(self) -> io::Result<FocusedMergetoolConfig> {
        FocusedMergetoolConfig {
            repo_path: self.repository.into_path()?,
            conflicted_file_path: self.file.into_path()?,
            label_local: self.label_local,
            label_remote: self.label_remote,
            label_base: self.label_base,
            loose_sides: self.loose_sides.map(WireSides::into_sides).transpose()?,
        }
        .validated()
    }
}

/// Names the window that `file` belongs in. Windows on two displays are two
/// windows.
fn instance_key(file: &FocusedMergetoolConfig, displays: [OsString; 2]) -> String {
    let mut key = Sha256::new();
    if file.loose_sides.is_none() {
        key.update(file.repo_path.as_os_str().as_encoded_bytes());
    }
    for display in displays {
        key.update([0]);
        key.update(display.as_encoded_bytes());
    }
    crate::hex_encode(&key.finalize()[..16])
}

/// Merge `file` in the window that it belongs in, which `args` start when it
/// is not open. `None` when no window took it, so the caller has to open one.
pub(crate) fn merge(file: &FocusedMergetoolConfig, args: &[OsString]) -> Option<i32> {
    let displays = ["DISPLAY", "WAYLAND_DISPLAY"];
    let displays = displays.map(|name| std::env::var_os(name).unwrap_or_default());
    let key = instance_key(file, displays);
    let instance = gitcomet_state::session::merge_window_file_path(&key)?;
    merge_at(&instance, file, || start_window(&instance, args))
}

fn merge_at(
    instance: &Path,
    file: &FocusedMergetoolConfig,
    start: impl FnOnce() -> io::Result<Child>,
) -> Option<i32> {
    if let Some(code) = hand_over(instance, file) {
        return Some(code);
    }
    let mut window = start()
        .inspect_err(|error| log::warn!("could not start a merge window: {error}"))
        .ok()?;
    let deadline = Instant::now() + LISTEN_TIMEOUT;
    loop {
        // Before the attempt, because the window of another call may have
        // been faster, and then this one leaves.
        let ended = !matches!(window.try_wait(), Ok(None));
        if let Some(code) = hand_over(instance, file) {
            return Some(code);
        }
        if ended {
            return None;
        }
        if Instant::now() >= deadline {
            let _ = window.kill();
            let _ = window.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Give `file` to the window at `instance` and wait until it is merged.
/// `None` when no window took it.
fn hand_over(instance: &Path, file: &FocusedMergetoolConfig) -> Option<i32> {
    let descriptor = read_descriptor(instance)?;
    let mut stream = connect_to_descriptor(&descriptor, &PROTOCOL).ok()?;
    let mut line = serde_json::to_vec(&WireMerge::new(&descriptor, file)).ok()?;
    line.push(b'\n');
    stream.write_all(&line).ok()?;
    stream.set_read_timeout(Some(SHOW_TIMEOUT)).ok()?;
    let mut replies = BufReader::new(stream);
    let mut reply = String::new();
    replies.read_line(&mut reply).ok()?;
    if reply.trim_end() != SHOWN_REPLY {
        return None;
    }
    // Merging takes as long as it takes.
    replies.get_ref().set_read_timeout(None).ok()?;
    reply.clear();
    let code = replies
        .read_line(&mut reply)
        .ok()
        .and_then(|_| reply.trim_end().strip_prefix("exit ")?.parse().ok())
        .filter(|code| (exit_code::SUCCESS..=exit_code::ERROR).contains(code));
    Some(code.unwrap_or_else(|| {
        eprintln!(
            "The merge window closed before {} was merged.",
            file.conflicted_file_path.display()
        );
        exit_code::ERROR
    }))
}

/// Starts this program again as the window at `instance`, apart from the
/// terminal: Ctrl+C there must not close a window that has unsaved work, or
/// files of other calls.
fn start_window(instance: &Path, args: &[OsString]) -> io::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(args.iter().skip(1))
        .arg(WINDOW_OPTION)
        .arg(instance)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    command.spawn()
}

/// Be the window at `instance`: `open` gets the first file and those that come
/// later, and returns once the window closed. `loose` knows the first one before
/// that, and every other one as soon as the window takes it.
pub(crate) fn serve_window(
    instance: &Path,
    loose: &LooseMerges,
    open: impl FnOnce(MergeRequest, MergeRequestReceiver) -> i32,
) -> i32 {
    match listen(instance, loose) {
        Ok(Some((server, requests))) => {
            let Some(first) = requests.recv_timeout(FIRST_FILE_TIMEOUT) else {
                return exit_code::SUCCESS;
            };
            loose.add(&first.file);
            let code = open(first, requests);
            // Until here, a call that came too late was refused.
            drop(server);
            code
        }
        // Another window was faster, and takes the file instead.
        Ok(None) => exit_code::SUCCESS,
        Err(error) => {
            log::warn!("could not open a merge window: {error}");
            exit_code::ERROR
        }
    }
}

/// Takes files at `instance`. `None` when another window does so already.
fn listen(
    instance: &Path,
    loose: &LooseMerges,
) -> io::Result<Option<(BrokerServer, MergeRequestReceiver)>> {
    let is_listening = || {
        read_descriptor(instance)
            .is_some_and(|descriptor| connect_to_descriptor(&descriptor, &PROTOCOL).is_ok())
    };
    let claim = acquire_claim(instance, CLAIM_TIMEOUT, || io::Result::Ok(is_listening()))?;
    let Claim::Acquired(claim) = claim else {
        return Ok(None);
    };
    let (sender, requests) = merge_request_channel();
    let loose = loose.clone();
    let server = BrokerServer::start(
        instance,
        bind_candidate(instance)?,
        claim,
        &PROTOCOL,
        move |stream, descriptor| {
            let descriptor = descriptor.clone();
            let loose = loose.clone();
            let sender = sender.clone();
            // The connection stays open until its file is merged.
            let _ = thread::Builder::new()
                .name("merge-window-caller".to_string())
                .spawn(move || serve(stream, &descriptor, &loose, &sender));
        },
    )?;
    Ok(Some((server, requests)))
}

/// Takes the file of one call, and then waits until that call ends.
fn serve(
    mut stream: TcpStream,
    descriptor: &InstanceDescriptor,
    loose: &LooseMerges,
    requests: &MergeRequestSender,
) -> io::Result<()> {
    greet_client(&mut stream, descriptor, &PROTOCOL)?;
    let wire: WireMerge = read_request(&mut stream)?;
    authenticate(
        descriptor,
        &PROTOCOL,
        wire.version,
        &wire.token,
        &wire.product,
    )?;
    let file = wire.into_file()?;
    let (presence, gone) = caller_presence();
    let caller = Box::new(WaitingCall {
        stream: stream.try_clone()?,
        file: file.clone(),
        loose: loose.clone(),
        gone: Some(gone),
    });
    // A refused request tells the call by itself, when it is dropped.
    if !requests.send(MergeRequest { file, caller }) {
        return Ok(());
    }
    // A call sends nothing more, so this ends when the call does.
    stream.set_read_timeout(None)?;
    let _ = stream.read(&mut [0]);
    drop(presence);
    Ok(())
}

/// A `gitcomet mergetool` that waits for its answer.
struct WaitingCall {
    stream: TcpStream,
    file: FocusedMergetoolConfig,
    loose: LooseMerges,
    gone: Option<CallerGone>,
}

impl MergeCaller for WaitingCall {
    fn taken(&mut self) {
        // Not before: the window can have other versions of the same file.
        self.loose.add(&self.file);
        let _ = writeln!(self.stream, "{SHOWN_REPLY}");
    }

    fn answer(mut self: Box<Self>, outcome: MergeOutcome) {
        let _ = writeln!(self.stream, "exit {}", outcome.exit_code());
    }

    fn gone(&mut self) -> Option<CallerGone> {
        self.gone.take()
    }
}

impl Drop for WaitingCall {
    fn drop(&mut self) {
        // The call hears that nothing more comes, although `serve` still
        // reads from the same connection.
        let _ = self.stream.shutdown(Shutdown::Write);
    }
}

#[cfg(test)]
mod tests;
