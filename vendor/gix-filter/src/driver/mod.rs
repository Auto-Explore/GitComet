use std::collections::{HashMap, HashSet};
use std::{num::NonZeroUsize, sync::Arc};

use bstr::{BStr, BString, ByteSlice, ByteVec};

///
pub mod init;

///
pub mod apply;

///
pub mod shutdown;

///
pub mod delayed;

///
pub mod process;

// std::process::Child doesn't reap on drop. Own it across fallible setup,
// protocol errors and readers that are dropped without draining their output.
// Normal shutdown closes the protocol pipes first and waits without killing.
struct ChildGuard(Option<std::process::Child>);

impl ChildGuard {
    fn new(child: std::process::Child) -> Self {
        Self(Some(child))
    }

    fn child(&mut self) -> &mut std::process::Child {
        self.0.as_mut().expect("owned until completion")
    }

    fn into_child(mut self) -> std::process::Child {
        self.0.take().expect("owned until completion")
    }

    fn wait(mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child().wait()?;
        self.0.take();
        Ok(status)
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A literal driver process.
pub enum Process<'a> {
    /// A spawned processes to handle a single file
    SingleFile {
        /// The child to use as handle for sending and receiving data.
        child: std::process::Child,
        /// The launched command that produced the `child` in the first place
        command: std::process::Command,
    },
    /// A multi-file process which is launched once to handle one or more files by using a custom IO protocol.
    MultiFile {
        /// A handle to interact with the long-running process.
        client: &'a mut process::Client,
        /// A way to refer to the `client` later if needed.
        key: Key,
    },
}

/// The kind of operation to apply using a driver
#[derive(Debug, Copy, Clone)]
pub enum Operation {
    /// Turn worktree content into content suitable for storage in `git`.
    Clean,
    /// Turn content stored in `git` to content suitable for the working tree.
    Smudge,
}

impl Operation {
    /// Return a string that identifies the operation. This happens to be the command-names used in long-running processes as well.
    pub fn as_str(&self) -> &'static str {
        match self {
            Operation::Clean => "clean",
            Operation::Smudge => "smudge",
        }
    }
}

type Reservation = Box<dyn Send + Sync>;

#[derive(Clone)]
struct ProcessLimit {
    capacity: NonZeroUsize,
    acquire: Arc<dyn Fn() -> std::io::Result<Reservation> + Send + Sync>,
}

/// State required to handle `process` filters, which are running until all their work is done.
///
/// These can be significantly faster on some platforms as they are launched only once, while supporting asynchronous processing.
///
/// ### Lifecycle
///
/// Call [`shutdown()`][State::shutdown()] to finalize long-running processes and observe their status.
/// Dropping the state also closes their pipes and waits for them on a best-effort basis.
#[derive(Default)]
pub struct State {
    /// The list of currently running processes. These are preferred over simple clean-and-smudge programs.
    ///
    /// These processes are expected to shut down once their stdin/stdout are dropped.
    running: ProcessMap,

    // Remember failed starts only within the current pipeline. A new walk
    // must pick up a repaired filter or a newly installed executable.
    failed: HashSet<BString>,

    // Drop the reservation only after ProcessMap has reaped the children.
    limit: Option<ProcessLimit>,
    reservation: Option<Reservation>,

    /// The context to pass to spawned filter programs, with `worktree_dir` as their working directory if set.
    pub context: gix_command::Context,
}

/// Initialization
impl State {
    /// Create a new instance using `context` to inform launched processes about their environment.
    pub fn new(context: gix_command::Context) -> Self {
        Self {
            context,
            ..Self::default()
        }
    }

    /// Limit a synchronous filter pipeline and all its worker clones. Each
    /// worker acquires its own reservation just before its first spawn. The
    /// caller reserves `capacity` processes together, so no worker can block
    /// waiting for another slot while it owns a cached driver.
    ///
    /// Set this on a fresh pipeline for non-delayed filtering only. At the
    /// limit, a cached driver is closed and reaped before starting another.
    pub fn set_process_limit<T: Send + Sync + 'static>(
        &mut self,
        capacity: NonZeroUsize,
        acquire: impl Fn() -> std::io::Result<T> + Send + Sync + 'static,
    ) {
        assert!(self.running.is_empty() && self.reservation.is_none());
        self.limit = Some(ProcessLimit {
            capacity,
            acquire: Arc::new(move || acquire().map(|permit| Box::new(permit) as Reservation)),
        });
    }

    fn before_spawn(&mut self) -> std::io::Result<()> {
        let Some(limit) = &self.limit else {
            return Ok(());
        };
        if self.reservation.is_none() {
            self.reservation = Some((limit.acquire)()?);
        }
        if self.running.len() >= limit.capacity.get() {
            let key = self.running.keys().next().expect("non-empty").clone();
            let old = self.running.remove(&key).expect("present");
            old.client.into_child().wait()?;
        }
        Ok(())
    }
}

impl Clone for State {
    fn clone(&self) -> Self {
        State {
            limit: self.limit.clone(),
            context: self.context.clone(),
            ..Self::default()
        }
    }
}

/// A way to reference a running multi-file filter process for later acquisition of delayed output.
#[derive(Debug, Clone, Ord, PartialOrd, Eq, PartialEq, Hash)]
pub struct Key(BString);

/// Substitute `path` as shell-save version into `cmd` which could be something like `cmd something %f`.
fn substitute_f_parameter(cmd: &BStr, path: &BStr) -> BString {
    let mut buf: BString = Vec::with_capacity(cmd.len()).into();

    let mut ofs = 0;
    while let Some(pos) = cmd[ofs..].find(b"%f") {
        buf.push_str(&cmd[ofs..ofs + pos]);
        buf.extend_from_slice(&gix_quote::single(path));
        ofs += pos + 2;
    }
    buf.push_str(&cmd[ofs..]);
    buf
}

struct RunningProcess {
    client: process::Client,
    command: std::process::Command,
}

/// Reaps all tracked filter processes on drop as a best-effort fallback to [`State::shutdown()`].
#[derive(Default)]
struct ProcessMap(HashMap<BString, RunningProcess>);

impl std::ops::Deref for ProcessMap {
    type Target = HashMap<BString, RunningProcess>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ProcessMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for ProcessMap {
    fn drop(&mut self) {
        for (_, process) in self.0.drain() {
            let _ = process.client.into_child().wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::substitute_f_parameter;

    #[test]
    fn each_f_parameter_is_replaced_with_the_quoted_path() {
        for (cmd, expected) in [
            ("cmd", "cmd"),
            ("cmd %f", "cmd 'path'"),
            ("cmd a %f b %f c", "cmd a 'path' b 'path' c"),
            ("%f %f %f", "'path' 'path' 'path'"),
        ] {
            assert_eq!(
                substitute_f_parameter(cmd.into(), "path".into()),
                expected,
                "only `%f` is replaced, the rest of the command is copied exactly once"
            );
        }
    }
}
