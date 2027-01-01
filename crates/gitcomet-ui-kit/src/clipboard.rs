mod notifications;

pub use notifications::on_clipboard_notification;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CopySource {
    CommitDetailsDiff,
    CommitRangeDiff,
    StagedDiff,
    UnstagedDiff,
    DiffContextMenu,
    FilePathShortcut,
    FileName,
    TextInputShortcut,
    TextInputContextMenu,
    TerminalShortcut,
    TerminalContextMenu,
    HookActivity,
    ErrorDetails,
    ContextMenu,
    /// The copy button beside a commit SHA.
    CommitSha,
    EnvironmentDetails,
    /// A copy an extension makes.
    Extension,
}

impl CopySource {
    #[cfg(target_os = "linux")]
    fn as_str(self) -> &'static str {
        match self {
            Self::CommitDetailsDiff => "commit-details-diff",
            Self::CommitRangeDiff => "commit-range-diff",
            Self::StagedDiff => "staged-diff",
            Self::UnstagedDiff => "unstaged-diff",
            Self::DiffContextMenu => "diff-context-menu",
            Self::FilePathShortcut => "file-path-shortcut",
            Self::FileName => "file-name",
            Self::TextInputShortcut => "text-input-shortcut",
            Self::TextInputContextMenu => "text-input-context-menu",
            Self::TerminalShortcut => "terminal-shortcut",
            Self::TerminalContextMenu => "terminal-context-menu",
            Self::HookActivity => "hook-activity",
            Self::ErrorDetails => "error-details",
            Self::ContextMenu => "context-menu",
            Self::CommitSha => "commit-sha",
            Self::EnvironmentDetails => "environment-details",
            Self::Extension => "extension",
        }
    }
}

#[cfg(target_os = "linux")]
fn copy_diagnostics_enabled() -> bool {
    crate::ui_runtime::current().uses_clipboard_diagnostics()
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClipboardBackend {
    Gpui,
    X11,
}

pub fn write_text(cx: &mut gpui::App, text: String, source: CopySource) {
    write_text_with(cx, None, |cx| write_platform_text(cx, text, source));
}

pub fn copy_text(
    window: gpui::WindowId,
    text: String,
    source: CopySource,
    subject: &str,
    cx: &mut gpui::App,
) {
    if text.is_empty() {
        return;
    }
    confirm_text_write(
        window,
        text,
        source,
        format!("{subject} copied to clipboard"),
        cx,
    );
}

pub fn copy_selected_text(
    window: gpui::WindowId,
    selection: Option<String>,
    source: CopySource,
    cx: &mut gpui::App,
) {
    if let Some(text) = selection {
        confirm_text_write(
            window,
            text,
            source,
            "Selected text copied to clipboard".into(),
            cx,
        );
    }
}

pub fn cut_text<T: 'static>(
    window: gpui::WindowId,
    text: String,
    source: CopySource,
    cx: &mut gpui::Context<T>,
    remove_selection: impl FnOnce(&mut gpui::Context<T>) -> bool,
) {
    if text.is_empty() {
        return;
    }
    let copied = write_text_with(cx, None, |cx| write_platform_text(cx, text, source));
    let message = if copied && remove_selection(cx) {
        "Selected text cut to clipboard"
    } else {
        "Selected text copied to clipboard"
    };
    notifications::report(window, copied, message.into(), cx);
}

fn confirm_text_write(
    window: gpui::WindowId,
    text: String,
    source: CopySource,
    message: String,
    cx: &mut gpui::App,
) -> bool {
    write_text_with(cx, Some((window, message)), |cx| {
        write_platform_text(cx, text, source)
    })
}

fn write_text_with(
    cx: &mut gpui::App,
    confirmation: Option<(gpui::WindowId, String)>,
    write: impl FnOnce(&mut gpui::App) -> bool,
) -> bool {
    let copied = write(cx);
    if copied {
        FILE_CLIPBOARD.with(|owned| owned.borrow_mut().take());
        bump_files_revision();
    }
    if let Some((window, message)) = confirmation {
        notifications::report(window, copied, message, cx);
    }
    copied
}

fn write_platform_text(cx: &mut gpui::App, text: String, source: CopySource) -> bool {
    #[cfg(target_os = "linux")]
    {
        let backend = clipboard_backend();
        write_copy_diagnostic(source, text.len(), backend);
        if backend == ClipboardBackend::X11 {
            return write_text_to_x11(&text);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = source;
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    true
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilePayload {
    pub paths: Vec<std::path::PathBuf>,
    pub intent: gpui::FileTransferOperation,
    pub ownership: u64,
}

thread_local! {
    static FILE_CLIPBOARD: std::cell::RefCell<Option<(FilePayload, gpui::ClipboardItem)>> = const { std::cell::RefCell::new(None) };
    /// Bumped whenever this process changes the file clipboard. Views key a
    /// cached cut set on it rather than reading the platform clipboard every
    /// frame -- on X11 that read is a synchronous selection transfer.
    ///
    /// Only our own writes move it, so a cut made in another application is not
    /// reflected until something here touches the clipboard. That is the
    /// deliberate trade: dimming another app's cut is not worth a poll.
    static FILE_CLIPBOARD_REV: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Counts platform clipboard reads so tests can pin that the file-browser
    /// row builder is not doing one per frame.
    pub static FILE_CLIPBOARD_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Changes whenever this process writes or clears the file clipboard.
pub fn files_revision() -> u64 {
    FILE_CLIPBOARD_REV.with(|rev| rev.get())
}

fn bump_files_revision() {
    FILE_CLIPBOARD_REV.with(|rev| rev.set(rev.get().wrapping_add(1)));
}

pub fn write_files<T: 'static>(
    cx: &mut gpui::Context<T>,
    paths: Vec<std::path::PathBuf>,
    intent: gpui::FileTransferOperation,
) {
    write_files_owned(cx, paths, intent, gitcomet_base::next_operation_id());
}

pub fn copy_files<T: 'static>(
    window: gpui::WindowId,
    paths: Vec<std::path::PathBuf>,
    intent: gpui::FileTransferOperation,
    ownership: Option<u64>,
    cx: &mut gpui::Context<T>,
) -> bool {
    let count = paths.len();
    if count == 0 {
        return false;
    }
    let id = ownership.unwrap_or_else(gitcomet_base::next_operation_id);
    let copied = try_write_files_owned(cx, paths, intent, id);
    let noun = if count == 1 { "item" } else { "items" };
    let verb = match intent {
        gpui::FileTransferOperation::Copy => "copied",
        gpui::FileTransferOperation::Move => "cut",
    };
    notifications::report(
        window,
        copied,
        format!("{count} {noun} {verb} to clipboard"),
        cx,
    );
    copied
}

pub fn write_files_owned<T: 'static>(
    cx: &mut gpui::Context<T>,
    paths: Vec<std::path::PathBuf>,
    intent: gpui::FileTransferOperation,
    ownership: u64,
) {
    try_write_files_owned(cx, paths, intent, ownership);
}

#[cfg(any(target_os = "windows", test))]
fn matches_native_transfer(item: Option<gpui::ClipboardItem>, sent: &gpui::FileTransfer) -> bool {
    item.and_then(|item| item.file_transfer())
        .is_some_and(|current| {
            current.ownership == sent.ownership
                && current.operation == sent.operation
                && current.paths.paths().len() == sent.paths.paths().len()
        })
}

fn try_write_files_owned<T: 'static>(
    cx: &mut gpui::Context<T>,
    paths: Vec<std::path::PathBuf>,
    intent: gpui::FileTransferOperation,
    ownership: u64,
) -> bool {
    let files = gpui::FileTransfer {
        paths: gpui::ExternalPaths(paths.iter().cloned().collect()),
        operation: intent,
        ownership,
    };
    let item = gpui::ClipboardItem {
        entries: vec![gpui::ClipboardEntry::Files(files.clone())],
    };
    #[cfg(target_os = "linux")]
    if clipboard_backend() == ClipboardBackend::X11 {
        if let Err(error) = gpui_platform::write_files_to_x11_clipboard(&files) {
            eprintln!("Could not copy files: {error}");
            return false;
        }
    } else {
        cx.write_to_clipboard(item.clone());
    }
    #[cfg(not(target_os = "linux"))]
    cx.write_to_clipboard(item.clone());
    #[cfg(target_os = "windows")]
    if !matches_native_transfer(cx.read_from_clipboard(), &files) {
        return false;
    }
    FILE_CLIPBOARD.with(|owned| {
        *owned.borrow_mut() = Some((
            FilePayload {
                paths,
                intent,
                ownership,
            },
            item,
        ))
    });
    bump_files_revision();
    cx.refresh_windows();
    true
}

pub fn read_files<T: 'static>(cx: &gpui::Context<T>) -> Option<FilePayload> {
    #[cfg(any(test, feature = "test-support"))]
    FILE_CLIPBOARD_READS.with(|reads| reads.set(reads.get() + 1));
    #[cfg(target_os = "linux")]
    let item = if clipboard_backend() == ClipboardBackend::X11 {
        gpui_platform::read_files_from_x11_clipboard().map(|files| gpui::ClipboardItem {
            entries: vec![gpui::ClipboardEntry::Files(files)],
        })
    } else {
        cx.read_from_clipboard()
    };
    #[cfg(not(target_os = "linux"))]
    let item = cx.read_from_clipboard();
    FILE_CLIPBOARD.with(|owned| {
        let mut owned = owned.borrow_mut();
        if let Some((payload, written)) = owned.as_ref()
            && item.as_ref() == Some(written)
        {
            return Some(payload.clone());
        }
        owned.take();
        let item = item?;
        let files = item.file_transfer()?;
        Some(FilePayload {
            paths: files.paths.paths().to_vec(),
            intent: files.operation,
            ownership: files.ownership,
        })
    })
}

/// Keeps the native owner alive across a paste and its conflict continuations.
pub struct PasteReceipt {
    native: Option<gpui::FilePaste>,
    payload: FilePayload,
    remaining: Vec<std::path::PathBuf>,
    intent: gpui::FileTransferOperation,
}
impl PasteReceipt {
    /// `identity` spells a source the way `completed` will report it.
    pub fn from_drop(
        paths: Vec<std::path::PathBuf>,
        transfer: gpui::FileDropTransfer,
        intent: gpui::FileTransferOperation,
        identity: fn(&std::path::Path) -> std::path::PathBuf,
    ) -> Self {
        Self {
            native: Some(transfer.completion),
            remaining: paths.iter().map(|path| identity(path)).collect(),
            payload: FilePayload {
                paths,
                intent,
                ownership: 0,
            },
            intent,
        }
    }
    /// `paths` are spelled as the receipt's `identity` spells its sources.
    pub fn completed(&mut self, paths: &[std::path::PathBuf]) {
        self.remaining
            .retain(|path| !paths.iter().any(|completed| path.starts_with(completed)));
    }
    pub fn finish<T: 'static>(self, cx: &mut gpui::Context<T>) {
        let complete = self.remaining.is_empty();
        let operation = complete.then_some(self.intent);
        if let Some(native) = self.native {
            native.complete(operation);
        } else if complete
            && self.intent == gpui::FileTransferOperation::Move
            && read_files(cx).as_ref() == Some(&self.payload)
        {
            write_text(cx, String::new(), CopySource::ContextMenu);
        }
    }
}

/// `identity` spells a source the way the receipt's completions will report it.
pub fn capture_paste<T: 'static>(
    cx: &gpui::Context<T>,
    paths: &[std::path::PathBuf],
    intent: gpui::FileTransferOperation,
    identity: fn(&std::path::Path) -> std::path::PathBuf,
) -> Option<PasteReceipt> {
    let payload = read_files(cx)?;
    if payload.paths != paths {
        return None;
    }
    let files = gpui::FileTransfer {
        paths: gpui::ExternalPaths(payload.paths.iter().cloned().collect()),
        operation: payload.intent,
        ownership: payload.ownership,
    };
    let native = cx.capture_file_paste(&files);
    Some(PasteReceipt {
        remaining: payload.paths.iter().map(|path| identity(path)).collect(),
        native,
        payload,
        intent,
    })
}

pub fn cancel_cut<T: 'static>(cx: &mut gpui::Context<T>) {
    let current = read_files(cx);
    if let Some(payload) = current
        && payload.intent == gpui::FileTransferOperation::Move
        && payload.ownership != 0
    {
        write_files(cx, payload.paths, gpui::FileTransferOperation::Copy);
    }
}

pub fn complete_file_move<T: 'static>(
    cx: &mut gpui::Context<T>,
    ownership: u64,
    completed: &[std::path::PathBuf],
) {
    let Some(mut current) = read_files(cx).filter(|p| p.ownership == ownership && ownership != 0)
    else {
        return;
    };
    current
        .paths
        .retain(|path| !completed.iter().any(|done| path.starts_with(done)));
    if current.paths.is_empty() {
        FILE_CLIPBOARD.with(|owned| owned.borrow_mut().take());
        write_text(cx, String::new(), CopySource::ContextMenu);
    } else {
        write_files_owned(cx, current.paths, current.intent, ownership);
    }
}

pub struct ClipboardSnapshot {
    revision: u64,
    item: Option<gpui::ClipboardItem>,
    requires_focus: bool,
}

pub fn snapshot(cx: &gpui::App) -> ClipboardSnapshot {
    ClipboardSnapshot {
        revision: files_revision(),
        item: cx.read_from_clipboard(),
        #[cfg(target_os = "linux")]
        requires_focus: cx.compositor_name() == "Wayland"
            && clipboard_backend() == ClipboardBackend::Gpui,
        #[cfg(not(target_os = "linux"))]
        requires_focus: false,
    }
}

impl ClipboardSnapshot {
    pub fn is_current(&self, cx: &gpui::App) -> bool {
        self.revision == files_revision() && self.item == cx.read_from_clipboard()
    }

    pub fn copy_text_if_unchanged(
        self,
        window: gpui::WindowId,
        text: String,
        source: CopySource,
        subject: &str,
        cx: &mut gpui::App,
    ) {
        if self.requires_focus && cx.active_window().is_none() {
            notifications::report(window, false, String::new(), cx);
        } else if self.is_current(cx) {
            copy_text(window, text, source, subject, cx);
        }
    }
}

pub fn read_text<T: 'static>(cx: &gpui::Context<T>) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// The first image on the clipboard, such as a screenshot copied there.
pub fn read_image<T: 'static>(cx: &gpui::Context<T>) -> Option<gpui::Image> {
    cx.read_from_clipboard()?
        .into_entries()
        .find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image),
            _ => None,
        })
}

#[cfg(any(target_os = "linux", test))]
fn select_clipboard_backend(
    is_wsl: bool,
    wayland_available: bool,
    x11_available: bool,
) -> ClipboardBackend {
    if is_wsl && wayland_available && x11_available {
        // WSLg has disconnected GitComet for both mouse- and keyboard-initiated
        // GPUI Wayland clipboard writes. Route every write through its X11
        // clipboard bridge instead. This is the complete operation, not a
        // second write or a fallback after submitting a Wayland request.
        ClipboardBackend::X11
    } else {
        ClipboardBackend::Gpui
    }
}

#[cfg(target_os = "linux")]
fn clipboard_backend() -> ClipboardBackend {
    if !copy_diagnostics_enabled() {
        return ClipboardBackend::Gpui;
    }
    let environment = crate::linux_gui_env::LinuxGuiEnvironment::detect();
    select_clipboard_backend(
        environment.is_wsl,
        environment.has_wayland,
        environment.has_x11,
    )
}

#[cfg(target_os = "linux")]
fn write_copy_diagnostic(source: CopySource, text_len: usize, backend: ClipboardBackend) {
    if !copy_diagnostics_enabled() {
        return;
    }
    if let Err(err) = write_copy_diagnostic_inner(source, text_len, backend) {
        eprintln!(
            "Failed to write {} copy crash diagnostics: {err}",
            gitcomet_base::identity::current().display_name()
        );
    }
}

#[cfg(target_os = "linux")]
fn write_copy_diagnostic_inner(
    source: CopySource,
    text_len: usize,
    backend: ClipboardBackend,
) -> std::io::Result<()> {
    let dir = gitcomet_base::platform::dirs::crash_dir().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no per-user state directory is configured",
        )
    })?;

    let text = format!(
        "copy_source={}\ncopy_text_bytes={text_len}\ndisplay={}\nwayland_display={}\n\
         clipboard_backend={}\n",
        source.as_str(),
        env_value("DISPLAY"),
        env_value("WAYLAND_DISPLAY"),
        match backend {
            ClipboardBackend::Gpui => "gpui",
            ClipboardBackend::X11 => "x11",
        },
    );
    gitcomet_base::fs_utils::write_private_file(
        &dir.join(format!(
            "last-operation-{}.log",
            gitcomet_base::platform::dirs::current_session_token()
        )),
        text.as_bytes(),
    )
}

#[cfg(target_os = "linux")]
fn env_value(name: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "<unset>".to_string())
}

#[cfg(target_os = "linux")]
fn write_text_to_x11(text: &str) -> bool {
    thread_local! {
        static X11_CLIPBOARD: std::cell::RefCell<Option<x11_clipboard::Clipboard>> =
            const { std::cell::RefCell::new(None) };
    }

    let result = X11_CLIPBOARD.with(|clipboard| {
        let mut clipboard = clipboard.borrow_mut();
        replace_clipboard_owner(
            &mut clipboard,
            || x11_clipboard::Clipboard::new().map_err(|err| err.to_string()),
            |next| {
                let atoms = &next.setter.atoms;
                next.store(atoms.clipboard, atoms.utf8_string, text.as_bytes().to_vec())
                    .map_err(|err| err.to_string())
            },
        )
    });

    if let Err(err) = result {
        // Calling the Wayland setter as a fallback here would reintroduce the
        // process-terminating WSLg failure this path exists to avoid.
        eprintln!("Failed to copy text through the X11 clipboard bridge: {err}");
        return false;
    }
    true
}

#[cfg(any(target_os = "linux", test))]
fn replace_clipboard_owner<Clipboard, Error>(
    active: &mut Option<Clipboard>,
    create: impl FnOnce() -> Result<Clipboard, Error>,
    store: impl FnOnce(&Clipboard) -> Result<(), Error>,
) -> Result<(), Error> {
    let next = create()?;
    store(&next)?;
    *active = Some(next);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ClipboardBackend, PasteReceipt, replace_clipboard_owner, select_clipboard_backend,
    };
    #[cfg(target_os = "linux")]
    use super::{clipboard_backend, copy_diagnostics_enabled};
    #[cfg(target_os = "linux")]
    use crate::ui_runtime::{UiRuntime, with_override};

    /// The switch is the runtime, not `cfg(test)`, which a dependent's tests
    /// never see: deterministic runs neither probe the desktop nor log.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_live_runs_probe_the_platform_clipboard_or_log_copies() {
        with_override(UiRuntime::deterministic(), || {
            assert!(!copy_diagnostics_enabled());
            assert_eq!(clipboard_backend(), ClipboardBackend::Gpui);
        });
        with_override(UiRuntime::live(), || {
            assert!(copy_diagnostics_enabled());
        });
    }

    #[gpui::test]
    fn an_image_is_read_from_the_clipboard_and_text_is_not_one(cx: &mut gpui::TestAppContext) {
        let reader = gpui::context::AppContextEntity::new(cx, |_| ());
        let read = |cx: &mut gpui::TestAppContext| {
            reader.update(cx, |_, cx| super::read_image(cx).map(|image| image.bytes))
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("notes".into()));
        assert_eq!(read(cx), None);

        let png = gpui::Image::from_bytes(gpui::ImageFormat::Png, b"\x89PNG\r\n\x1a\n".to_vec());
        cx.write_to_clipboard(gpui::ClipboardItem {
            entries: vec![
                gpui::ClipboardEntry::String(gpui::ClipboardString::new("caption".into())),
                gpui::ClipboardEntry::Image(png),
            ],
        });
        assert_eq!(read(cx), Some(b"\x89PNG\r\n\x1a\n".to_vec()));
    }

    #[test]
    fn native_file_confirmation_requires_the_matching_transfer() {
        use gpui::FileTransferOperation::{Copy, Move};
        let sent = gpui::FileTransfer {
            paths: gpui::ExternalPaths(["a".into()].into_iter().collect()),
            ownership: 11,
            operation: Move,
        };
        let matches = |ownership, operation, paths: &[&str]| {
            let files = gpui::FileTransfer {
                paths: gpui::ExternalPaths(paths.iter().map(std::path::PathBuf::from).collect()),
                ownership,
                operation,
            };
            let mut item = gpui::ClipboardItem::new_string("a".to_owned());
            item.entries.push(gpui::ClipboardEntry::Files(files));
            super::matches_native_transfer(Some(item), &sent)
        };
        assert!(matches(11, Move, &["A"]));
        assert!(!matches(10, Move, &["a"]));
        assert!(!matches(11, Copy, &["a"]));
        assert!(!matches(11, Move, &["a", "b"]));
        assert!(!super::matches_native_transfer(None, &sent));
    }

    #[test]
    fn wslg_all_copy_paths_exclusively_use_x11() {
        assert_eq!(
            select_clipboard_backend(true, true, true),
            ClipboardBackend::X11
        );
    }

    #[test]
    fn non_wsl_and_non_hybrid_copies_keep_using_gpui() {
        assert_eq!(
            select_clipboard_backend(false, true, true),
            ClipboardBackend::Gpui
        );
        assert_eq!(
            select_clipboard_backend(true, true, false),
            ClipboardBackend::Gpui
        );
        assert_eq!(
            select_clipboard_backend(true, false, true),
            ClipboardBackend::Gpui
        );
    }

    #[test]
    fn successive_x11_writes_replace_the_selection_owner() {
        #[derive(Debug, Eq, PartialEq)]
        struct FakeClipboard(u8);

        let mut active = None;
        let mut served = Vec::new();
        replace_clipboard_owner(
            &mut active,
            || Ok::<_, ()>(FakeClipboard(1)),
            |owner| {
                served.push((owner.0, "first"));
                Ok(())
            },
        )
        .expect("store first selection");
        replace_clipboard_owner(
            &mut active,
            || Ok::<_, ()>(FakeClipboard(2)),
            |owner| {
                served.push((owner.0, "second"));
                Ok(())
            },
        )
        .expect("store second selection");

        assert_eq!(served, vec![(1, "first"), (2, "second")]);
        assert_eq!(active, Some(FakeClipboard(2)));
    }

    #[test]
    fn drop_receipts_match_completions_spelled_by_their_identity() {
        let mut receipt = PasteReceipt::from_drop(
            vec!["alias/a.txt".into(), "alias/b.txt".into()],
            gpui::FileDropTransfer {
                operation: gpui::FileTransferOperation::Move,
                source_owns_move: false,
                completion: gpui::FilePaste::new(|_| {}),
            },
            gpui::FileTransferOperation::Move,
            |path| std::path::Path::new("real").join(path.strip_prefix("alias").unwrap()),
        );
        receipt.completed(&["real/a.txt".into()]);
        assert_eq!(
            receipt.remaining,
            vec![std::path::PathBuf::from("real/b.txt")]
        );
        receipt.completed(&["real".into()]);
        assert!(receipt.remaining.is_empty());
    }

    #[test]
    fn production_clipboard_access_is_centralized_in_this_module() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let offenders = crate::test_support::source_guards::direct_clipboard_access(
            &src_dir,
            &["clipboard.rs"],
        );
        assert!(
            offenders.is_empty(),
            "these access the GPUI clipboard directly; use the kit's clipboard module: {offenders:?}"
        );
    }
}
