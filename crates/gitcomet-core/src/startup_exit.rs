//! A recoverable session report can be acknowledged after a native support receipt.
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
pub use uuid::Uuid as SessionToken;
pub type PanicCaptureId = uuid::Uuid;
pub use gitcomet_base::platform::dirs::current_session_token;

type PrivateCapture = dyn Fn(PanicCapture) + Send + Sync;
static PRIVATE_CAPTURE: OnceLock<Box<PrivateCapture>> = OnceLock::new();

/// Which call a private panic capture receives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanicCapture {
    /// From the panic hook, while the panicking stack is still live.
    Observed {
        session: SessionToken,
        id: PanicCaptureId,
    },
    /// A panic ended the session; `id` is the one its report keeps.
    /// `last_observed` is the newest panic the hook observed on the
    /// confirming thread that no confirmation took yet: usually this panic.
    /// Unlike the issue report's last observed panic, which is the session's
    /// from any thread, it is this thread's alone, so a panic re-raised from
    /// another thread's `join` by `resume_unwind` is confirmed with `None`,
    /// or with an earlier panic this thread recovered from.
    Confirmed {
        session: SessionToken,
        id: PanicCaptureId,
        last_observed: Option<PanicCaptureId>,
    },
}

/// A product's own crash capture, in place of the issue details written
/// locally.
pub fn set_private_panic_capture(capture: impl Fn(PanicCapture) + Send + Sync + 'static) {
    let _ = PRIVATE_CAPTURE.set(Box::new(capture));
}

#[doc(hidden)]
pub fn capture_private_panic(capture: PanicCapture) -> bool {
    if let Some(private) = PRIVATE_CAPTURE.get() {
        private(capture);
        return true;
    }
    false
}

#[doc(hidden)]
pub fn has_private_panic_capture() -> bool {
    PRIVATE_CAPTURE.get().is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum StartupExitReason {
    UnknownExit,
    X11EventLoopError,
    WaylandEventLoopError,
    RustPanic,
    NativeFault,
}

impl StartupExitReason {
    pub fn description(self) -> &'static str {
        match self {
            Self::UnknownExit => "The previous session ended unexpectedly. The cause is unknown.",
            Self::X11EventLoopError => "The X11 event loop returned an error.",
            Self::WaylandEventLoopError => "The Wayland event loop returned an error.",
            Self::RustPanic => "A Rust panic ended the previous session.",
            Self::NativeFault => "The operating system recorded a fatal fault.",
        }
    }
}

/// A fatal fault the operating system recorded, as one of the signals and
/// exceptions crash recovery recognises.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NativeFaultCode {
    /// Linux: `SIGSEGV` with a fault-specific code.
    Sigsegv,
    /// Linux: `SIGBUS` with a fault-specific code.
    Sigbus,
    /// Linux: `SIGILL` with a fault-specific code.
    Sigill,
    /// Linux: `SIGFPE` with a fault-specific code.
    Sigfpe,
    /// macOS: an invalid memory access (`EXC_BAD_ACCESS`).
    BadAccess,
    /// macOS: the process called `abort()` (`EXC_CRASH`, `SIGABRT`).
    Abort,
    /// Windows: `0xC0000005`.
    AccessViolation,
    /// Windows: `0xC0000006`.
    InPageError,
    /// Windows: `0xC000001D`.
    IllegalInstruction,
    /// Windows: `0xC0000094`.
    IntegerDivideByZero,
    /// Windows: `0xC00000FD`.
    StackOverflow,
    /// Windows: `0xC0000374`.
    HeapCorruption,
    /// Windows: `0xC0000409`.
    FastFail,
}

impl NativeFaultCode {
    pub fn description(self) -> &'static str {
        match self {
            Self::Sigsegv => "Segmentation fault (SIGSEGV)",
            Self::Sigbus => "Bus error (SIGBUS)",
            Self::Sigill => "Illegal instruction (SIGILL)",
            Self::Sigfpe => "Arithmetic exception (SIGFPE)",
            Self::BadAccess => "macOS recorded an invalid memory access.",
            Self::Abort => "macOS recorded a call to abort() by the process.",
            Self::AccessViolation => "Access violation (0xC0000005)",
            Self::InPageError => "In-page error (0xC0000006)",
            Self::IllegalInstruction => "Illegal instruction (0xC000001D)",
            Self::IntegerDivideByZero => "Integer divide by zero (0xC0000094)",
            Self::StackOverflow => "Stack overflow (0xC00000FD)",
            Self::HeapCorruption => "Heap corruption (0xC0000374)",
            Self::FastFail => "Native fast-fail (0xC0000409)",
        }
    }
}

/// What the operating system recorded about the fault that ended a session.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct NativeFault {
    pub code: NativeFaultCode,
    /// Where the operating system names it (Windows).
    pub module: Option<FaultingModule>,
}

impl NativeFault {
    #[doc(hidden)]
    pub fn new(code: NativeFaultCode, module: Option<FaultingModule>) -> Self {
        Self { code, module }
    }
}

/// The module a native fault happened in: a file name, never a path.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct FaultingModule {
    pub name: String,
    pub offset: Option<u64>,
}

impl FaultingModule {
    #[doc(hidden)]
    pub fn new(name: String, offset: Option<u64>) -> Self {
        Self { name, offset }
    }
}

/// An opaque acknowledgement for the exact recovery snapshot shown in a window.
#[derive(Clone)]
pub struct StartupExitReport(Arc<Snapshot>);

struct Snapshot {
    path: PathBuf,
    digest: [u8; 32],
    reason: StartupExitReason,
    session_token: Option<SessionToken>,
    panic_capture_id: Option<PanicCaptureId>,
    native_fault: Option<NativeFault>,
    acknowledged: AtomicBool,
}

impl std::fmt::Debug for StartupExitReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartupExitReport")
            .field("reason", &self.reason())
            .finish_non_exhaustive()
    }
}

impl PartialEq for StartupExitReport {
    fn eq(&self, other: &Self) -> bool {
        self.0.path == other.0.path
            && self.0.digest == other.0.digest
            && self.reason() == other.reason()
            && self.session_token() == other.session_token()
            && self.panic_capture_id() == other.panic_capture_id()
            && self.native_fault() == other.native_fault()
    }
}

impl Eq for StartupExitReport {}

/// Coordinates recovery, dismissal and submission across running processes.
pub fn lock_snapshot(path: &Path) -> io::Result<File> {
    crate::fs_utils::lock_private_file(&path.with_file_name("startup-report.lock"))
}

impl StartupExitReport {
    #[doc(hidden)]
    pub fn new(path: PathBuf, contents: &[u8], reason: StartupExitReason) -> Self {
        Self::new_with_session(path, contents, reason, None)
    }

    #[doc(hidden)]
    pub fn new_with_session(
        path: PathBuf,
        contents: &[u8],
        reason: StartupExitReason,
        session_token: Option<SessionToken>,
    ) -> Self {
        Self(Arc::new(Snapshot {
            path,
            digest: Sha256::digest(contents).into(),
            reason,
            session_token,
            panic_capture_id: None,
            native_fault: None,
            acknowledged: AtomicBool::new(false),
        }))
    }

    pub fn reason(&self) -> StartupExitReason {
        self.0.reason
    }

    /// Local diagnostic correlation. Exclude this value from submissions and exports.
    pub fn session_token(&self) -> Option<SessionToken> {
        self.0.session_token
    }

    #[doc(hidden)]
    pub fn with_panic_capture_id(self, id: PanicCaptureId) -> Self {
        Self(Arc::new(Snapshot {
            panic_capture_id: Some(id),
            ..self.copied()
        }))
    }

    #[doc(hidden)]
    pub fn with_native_fault(self, fault: NativeFault) -> Self {
        Self(Arc::new(Snapshot {
            native_fault: Some(fault),
            ..self.copied()
        }))
    }

    fn copied(&self) -> Snapshot {
        Snapshot {
            path: self.0.path.clone(),
            digest: self.0.digest,
            reason: self.0.reason,
            session_token: self.0.session_token,
            panic_capture_id: self.0.panic_capture_id,
            native_fault: self.0.native_fault.clone(),
            acknowledged: AtomicBool::new(self.acknowledged()),
        }
    }

    pub fn panic_capture_id(&self) -> Option<PanicCaptureId> {
        self.0.panic_capture_id
    }

    /// What the operating system recorded, for a session a native fault
    /// ended.
    pub fn native_fault(&self) -> Option<&NativeFault> {
        self.0.native_fault.as_ref()
    }

    pub fn acknowledged(&self) -> bool {
        self.0.acknowledged.load(Ordering::Acquire)
    }

    /// Performs blocking disk I/O. A newer incident remains available for review.
    pub fn acknowledge(&self) -> io::Result<()> {
        let snapshot = &self.0;
        let _lock = lock_snapshot(&snapshot.path)?;
        if self.acknowledged() {
            return Ok(());
        }
        match std::fs::read(&snapshot.path) {
            Ok(bytes) => {
                if <[u8; 32]>::from(Sha256::digest(&bytes)) == snapshot.digest {
                    std::fs::remove_file(&snapshot.path)?;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        snapshot.acknowledged.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_clears_only_the_reviewed_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.log");
        let reviewed =
            StartupExitReport::new(path.clone(), b"first\n", StartupExitReason::UnknownExit);
        std::fs::write(&path, b"first\n\nsecond\n").unwrap();
        reviewed.acknowledge().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first\n\nsecond\n");
        reviewed.acknowledge().unwrap();
        let second = StartupExitReport::new(
            path.clone(),
            b"first\n\nsecond\n",
            StartupExitReason::UnknownExit,
        );
        second.acknowledge().unwrap();
        assert!(!path.exists());
        assert!(second.acknowledged());
    }
}
