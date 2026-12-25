use super::session::{self, CrashCause};
use gitcomet_core::panic::{ContainedPanic, Containment, note_contained, payload_message};
use gitcomet_core::startup_exit::{
    PanicCapture, PanicCaptureId, SessionToken, capture_private_panic, current_session_token,
};
use std::any::Any;
use std::backtrace::Backtrace;
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};

const MAX_OBSERVATION_BYTES: usize = 4 * 1024;

/// What Rust panics with, right before it aborts the process, when an earlier
/// panic reached a function that cannot unwind.
const CANNOT_UNWIND: &str = "panic in a function that cannot unwind";

thread_local! {
    /// The id a private capture was given for the newest panic the hook saw
    /// on this thread, until a confirmation takes it.
    static OBSERVED: Cell<Option<PanicCaptureId>> = const { Cell::new(None) };
    /// What that panic said, for the panic that may follow it.
    static MESSAGE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Records a panic that may still be caught. One that left a callback of the
/// operating system, which cannot unwind, is confirmed: nothing after the hook
/// can report it.
pub(super) fn observe(info: &PanicHookInfo<'_>) {
    let Containment::Report { escaped } = note_contained(info) else {
        return;
    };
    let aborting = info.payload_as_str() == Some(CANNOT_UNWIND);
    let earlier = if let Some(escaped) = &escaped {
        Some(escaped.message.clone())
    } else {
        let message = (!aborting).then(|| limited(payload_message(info.payload())));
        MESSAGE
            .try_with(|earlier| earlier.replace(message))
            .ok()
            .flatten()
    };
    if !aborting || escaped.is_some() {
        record(info, escaped);
    }
    if aborting {
        let message = earlier.unwrap_or_else(|| CANNOT_UNWIND.to_owned());
        confirm("Native callback", &message);
    }
}

fn record(info: &PanicHookInfo<'_>, escaped: Option<ContainedPanic>) {
    let token = current_session_token();
    let id = PanicCaptureId::new_v4();
    let _ = OBSERVED.try_with(|observed| observed.set(Some(id)));
    if capture_private_panic(PanicCapture::Observed { session: token, id })
        || !include_issue_details()
    {
        return;
    }
    if !super::SESSION_ACTIVE.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some(dir) = super::crash_dir() else {
        return;
    };
    let time = super::unix_time_ms();
    let mut text = format!(
        "Rust panic observed at {time} (Unix ms)\n{}\n",
        payload_message(info.payload())
    );
    if let Some(location) = info.location() {
        let _ = writeln!(text, "{}#L{}", location.file(), location.line());
    }
    if let Some(earlier) = escaped {
        let _ = writeln!(
            text,
            "Earlier panic observed on the same thread\n{}",
            earlier.message
        );
        if let Some(location) = earlier.location {
            let _ = writeln!(text, "{}#L{}", location.file, location.line);
        }
    }
    let _ = write!(text, "{}", Backtrace::force_capture());
    let _ = gitcomet_core::fs_utils::write_private_file(
        &observation_path(&dir, token),
        limited(text).as_bytes(),
    );
}

pub(crate) fn confirm(context: &'static str, payload: &(dyn Any + Send)) {
    let Some(dir) = super::crash_dir() else {
        return;
    };
    let event_time = super::unix_time_ms();
    let token = current_session_token();
    let capture_id = PanicCaptureId::new_v4();
    let private_capture = capture_private_panic(PanicCapture::Confirmed {
        session: token,
        id: capture_id,
        last_observed: OBSERVED.try_with(Cell::take).ok().flatten(),
    });
    let include_details = !private_capture && include_issue_details();
    let cause = CrashCause::RustPanic {
        capture_id: private_capture.then_some(capture_id),
        context: context.into(),
        message: include_details.then(|| limited(payload_message(payload))),
        thread: std::thread::current()
            .name()
            .filter(|_| include_details)
            .map(|name| limited(name.to_owned())),
        last_observed_panic: include_details
            .then(|| {
                session::read_limited(&observation_path(&dir, token), MAX_OBSERVATION_BYTES as u64)
                    .and_then(|bytes| String::from_utf8(bytes).ok())
            })
            .flatten(),
    };
    if let Err(error) = session::confirm_panic(&dir, cause, event_time) {
        eprintln!("Could not save a confirmed crash report: {error}");
    }
}

pub(super) fn include_issue_details() -> bool {
    !gitcomet_core::startup_exit::has_private_panic_capture()
        && gitcomet_core::identity::current()
            .links()
            .new_issue
            .is_some()
}

fn limited(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(MAX_OBSERVATION_BYTES.min(text.len())));
    text
}

pub(super) fn observation_path(dir: &Path, session: SessionToken) -> PathBuf {
    dir.join(format!("last-panic-{session}.log"))
}
