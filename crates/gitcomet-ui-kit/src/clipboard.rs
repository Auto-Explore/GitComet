mod notifications;

pub use notifications::on_clipboard_notification;

use gpui::{ClipboardEntry, ClipboardItem, ClipboardKind, ClipboardString, ExternalPaths};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
            return write_to_x11_bridge(cx, &text, None);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = source;
    cx.write_clipboard(ClipboardKind::Standard, ClipboardItem::new_string(text));
    true
}

/// Whether pasted files stay where they were or leave their folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum FileTransferOperation {
    Copy,
    Move,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilePayload {
    pub paths: Vec<PathBuf>,
    pub intent: FileTransferOperation,
    pub ownership: u64,
}

/// What GPUI's file entry has no room for. It travels as the metadata of the
/// paths' text form, so only GitComet reads it: other applications see plain
/// files and leave a cut in place.
#[derive(Deserialize, Serialize)]
struct FileTransferTag {
    file_transfer: FileTransferOperation,
    ownership: u64,
}

impl FilePayload {
    /// One path a line, as file managers paste them into text.
    fn text(&self) -> String {
        path_lines(&self.paths)
    }

    fn into_item(self) -> ClipboardItem {
        let tag = FileTransferTag {
            file_transfer: self.intent,
            ownership: self.ownership,
        };
        let text = ClipboardString::new(self.text()).with_json_metadata(tag);
        ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(self.paths.into())),
                ClipboardEntry::String(text),
            ],
        }
    }

    fn from_item(item: &ClipboardItem) -> Option<Self> {
        let paths = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(files) => Some(files.paths().to_vec()),
            _ => None,
        })?;
        let tag = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::String(text) => text.metadata_json::<FileTransferTag>(),
            _ => None,
        });
        // Files another application copied carry no tag.
        let (intent, ownership) = tag.map_or((FileTransferOperation::Copy, 0), |tag| {
            (tag.file_transfer, tag.ownership)
        });
        Some(Self {
            paths,
            intent,
            ownership,
        })
    }
}

fn path_lines(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

thread_local! {
    /// The files last written through WSLg's X11 bridge, which carries only
    /// their paths as text; none when that was text of its own. They are still
    /// the clipboard's while that text is.
    #[cfg(target_os = "linux")]
    static BRIDGED_FILES: std::cell::RefCell<Option<FilePayload>> = const { std::cell::RefCell::new(None) };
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
    paths: Vec<PathBuf>,
    intent: FileTransferOperation,
) {
    write_files_owned(cx, paths, intent, gitcomet_base::next_operation_id());
}

pub fn copy_files<T: 'static>(
    window: gpui::WindowId,
    paths: Vec<PathBuf>,
    intent: FileTransferOperation,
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
        FileTransferOperation::Copy => "copied",
        FileTransferOperation::Move => "cut",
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
    paths: Vec<PathBuf>,
    intent: FileTransferOperation,
    ownership: u64,
) {
    try_write_files_owned(cx, paths, intent, ownership);
}

fn try_write_files_owned<T: 'static>(
    cx: &mut gpui::Context<T>,
    paths: Vec<PathBuf>,
    intent: FileTransferOperation,
    ownership: u64,
) -> bool {
    let files = FilePayload {
        paths,
        intent,
        ownership,
    };
    if !write_platform_files(cx, files) {
        return false;
    }
    bump_files_revision();
    cx.refresh_windows();
    true
}

fn write_platform_files<T: 'static>(cx: &mut gpui::Context<T>, files: FilePayload) -> bool {
    #[cfg(target_os = "linux")]
    if clipboard_backend() == ClipboardBackend::X11 {
        let text = files.text();
        return write_to_x11_bridge(cx, &text, Some(files));
    }
    // GPUI only logs a clipboard that another application holds open.
    #[cfg(target_os = "windows")]
    let ownership = files.ownership;
    cx.write_clipboard(ClipboardKind::Standard, files.into_item());
    #[cfg(target_os = "windows")]
    return read_platform_files(cx).is_some_and(|written| written.ownership == ownership);
    #[cfg(not(target_os = "windows"))]
    true
}

fn read_platform_files(cx: &gpui::App) -> Option<FilePayload> {
    let item = cx.read_clipboard(ClipboardKind::Standard)?;
    #[cfg(target_os = "linux")]
    if clipboard_backend() == ClipboardBackend::X11 {
        let text = item.text();
        return BRIDGED_FILES.with_borrow(|bridged| {
            bridged
                .clone()
                .filter(|files| text.as_ref() == Some(&files.text()))
        });
    }
    FilePayload::from_item(&item)
}

pub fn read_files<T: 'static>(cx: &gpui::Context<T>) -> Option<FilePayload> {
    #[cfg(any(test, feature = "test-support"))]
    FILE_CLIPBOARD_READS.with(|reads| reads.set(reads.get() + 1));
    read_platform_files(cx)
}

/// Follows a paste and its conflict continuations, and clears the clipboard
/// once every file it cut has been moved.
pub struct PasteReceipt {
    payload: FilePayload,
    remaining: Vec<PathBuf>,
    intent: FileTransferOperation,
}

impl PasteReceipt {
    /// `paths` are spelled as the receipt's `identity` spells its sources.
    pub fn completed(&mut self, paths: &[PathBuf]) {
        self.remaining
            .retain(|path| !paths.iter().any(|completed| path.starts_with(completed)));
    }

    pub fn finish<T: 'static>(self, cx: &mut gpui::Context<T>) {
        if self.remaining.is_empty()
            && self.intent == FileTransferOperation::Move
            && read_files(cx).as_ref() == Some(&self.payload)
        {
            write_text(cx, String::new(), CopySource::ContextMenu);
        }
    }
}

/// `identity` spells a source the way the receipt's completions will report it.
pub fn capture_paste<T: 'static>(
    cx: &gpui::Context<T>,
    paths: &[PathBuf],
    intent: FileTransferOperation,
    identity: fn(&Path) -> PathBuf,
) -> Option<PasteReceipt> {
    let payload = read_files(cx).filter(|payload| payload.paths == paths)?;
    Some(PasteReceipt {
        remaining: payload.paths.iter().map(|path| identity(path)).collect(),
        payload,
        intent,
    })
}

pub fn cancel_cut<T: 'static>(cx: &mut gpui::Context<T>) {
    let current = read_files(cx);
    if let Some(payload) = current
        && payload.intent == FileTransferOperation::Move
        && payload.ownership != 0
    {
        write_files(cx, payload.paths, FileTransferOperation::Copy);
    }
}

pub fn complete_file_move<T: 'static>(
    cx: &mut gpui::Context<T>,
    ownership: u64,
    completed: &[PathBuf],
) {
    let Some(mut current) = read_files(cx).filter(|p| p.ownership == ownership && ownership != 0)
    else {
        return;
    };
    current
        .paths
        .retain(|path| !completed.iter().any(|done| path.starts_with(done)));
    if current.paths.is_empty() {
        write_text(cx, String::new(), CopySource::ContextMenu);
    } else {
        write_files_owned(cx, current.paths, current.intent, ownership);
    }
}

pub struct ClipboardSnapshot {
    revision: u64,
    item: Option<ClipboardItem>,
    requires_focus: bool,
}

pub fn snapshot(cx: &gpui::App) -> ClipboardSnapshot {
    ClipboardSnapshot {
        revision: files_revision(),
        item: cx.read_clipboard(ClipboardKind::Standard),
        #[cfg(target_os = "linux")]
        requires_focus: cx.compositor_name() == "Wayland"
            && clipboard_backend() == ClipboardBackend::Gpui,
        #[cfg(not(target_os = "linux"))]
        requires_focus: false,
    }
}

impl ClipboardSnapshot {
    pub fn is_current(&self, cx: &gpui::App) -> bool {
        self.revision == files_revision() && self.item == cx.read_clipboard(ClipboardKind::Standard)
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
    let item = cx.read_clipboard(ClipboardKind::Standard)?;
    // GPUI would run the paths of several files together.
    match item.entries() {
        [ClipboardEntry::ExternalPaths(files)] => {
            Some(path_lines(files.paths())).filter(|text| !text.is_empty())
        }
        _ => item.text(),
    }
}

/// The first image on the clipboard, such as a screenshot copied there.
pub fn read_image<T: 'static>(cx: &gpui::Context<T>) -> Option<gpui::Image> {
    cx.read_clipboard(ClipboardKind::Standard)?
        .into_entries()
        .find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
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
    #[cfg(test)]
    if tests::ON_WSLG.get() {
        return ClipboardBackend::X11;
    }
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

/// `files` are the ones `text` stands for. A path copied as text reads the same
/// as its cut file, so each write replaces what the last one left.
#[cfg(target_os = "linux")]
fn write_to_x11_bridge(cx: &mut gpui::App, text: &str, files: Option<FilePayload>) -> bool {
    let written = write_text_to_x11(cx, text);
    if written {
        BRIDGED_FILES.set(files);
    }
    written
}

#[cfg(target_os = "linux")]
#[cfg_attr(not(test), allow(unused_variables))]
fn write_text_to_x11(cx: &mut gpui::App, text: &str) -> bool {
    // WSLg hands the text on to the clipboard that GPUI reads.
    #[cfg(test)]
    if tests::ON_WSLG.get() {
        let item = ClipboardItem::new_string(text.to_owned());
        cx.write_clipboard(ClipboardKind::Standard, item);
        return true;
    }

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
        ClipboardBackend, FilePayload, FileTransferOperation, capture_paste, read_files,
        replace_clipboard_owner, select_clipboard_backend, write_files,
    };
    #[cfg(target_os = "linux")]
    use super::{CopySource, clipboard_backend, copy_diagnostics_enabled, write_text};
    #[cfg(target_os = "linux")]
    use crate::ui_runtime::{UiRuntime, with_override};
    use gpui::AppContext as _;
    use std::path::{Path, PathBuf};

    #[cfg(target_os = "linux")]
    thread_local! {
        /// Copies take WSLg's X11 bridge, without an X11 server behind it.
        pub(super) static ON_WSLG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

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
        let reader = cx.new(|_| ());
        let read = |cx: &mut gpui::TestAppContext| {
            reader.update(cx, |_, cx| super::read_image(cx).map(|image| image.bytes))
        };
        let write = |cx: &mut gpui::TestAppContext, item| {
            cx.update(|app| app.write_clipboard(gpui::ClipboardKind::Standard, item));
        };
        write(cx, gpui::ClipboardItem::new_string("notes".into()));
        assert_eq!(read(cx), None);

        let png = gpui::Image::from_bytes(gpui::ImageFormat::PNG, b"\x89PNG\r\n\x1a\n".to_vec());
        let item = gpui::ClipboardItem {
            entries: vec![
                gpui::ClipboardEntry::String(gpui::ClipboardString::new("caption".into())),
                gpui::ClipboardEntry::Image(png),
            ],
        };
        write(cx, item);
        assert_eq!(read(cx), Some(b"\x89PNG\r\n\x1a\n".to_vec()));
    }

    #[gpui::test]
    fn a_cut_keeps_its_owner_and_reads_as_plain_files_elsewhere(cx: &mut gpui::TestAppContext) {
        let paths = vec![PathBuf::from("/one"), PathBuf::from("/two words")];
        let cut = FilePayload {
            paths: paths.clone(),
            intent: FileTransferOperation::Move,
            ownership: 11,
        };
        let item = cut.clone().into_item();
        assert_eq!(FilePayload::from_item(&item), Some(cut));
        assert_eq!(item.text().as_deref(), Some("/one\n/two words"));

        // Another application's copy of the same files has no owner here.
        let foreign = gpui::ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
                paths.clone().into(),
            ))],
        };
        assert_eq!(
            FilePayload::from_item(&foreign),
            Some(FilePayload {
                paths,
                intent: FileTransferOperation::Copy,
                ownership: 0,
            })
        );
        let reader = cx.new(|_| ());
        cx.update(|app| app.write_clipboard(gpui::ClipboardKind::Standard, foreign));
        let text = reader.update(cx, |_, cx| super::read_text(cx));
        assert_eq!(text.as_deref(), Some("/one\n/two words"));
    }

    #[test]
    fn wslg_all_copy_paths_exclusively_use_x11() {
        assert_eq!(
            select_clipboard_backend(true, true, true),
            ClipboardBackend::X11
        );
    }

    /// The bridge carries a cut file and its copied path as the same text.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn a_path_copied_as_text_on_wslg_is_not_the_file_cut_before(cx: &mut gpui::TestAppContext) {
        let paths = [PathBuf::from("/repo/notes.txt")];
        ON_WSLG.set(true);
        cx.new(|_| ()).update(cx, |_, cx| {
            let intent = FileTransferOperation::Move;
            write_files(cx, paths.to_vec(), intent);
            let cut = read_files(cx).expect("the cut file");
            assert_eq!((cut.paths.as_slice(), cut.intent), (&paths[..], intent));

            write_text(cx, "/repo/notes.txt".into(), CopySource::ContextMenu);
            assert_eq!(super::read_text(cx).as_deref(), Some("/repo/notes.txt"));
            assert_eq!(read_files(cx), None);

            // Nor is it once a paste has moved the file and cleared the cut.
            write_files(cx, paths.to_vec(), intent);
            let mut receipt = capture_paste(cx, &paths, intent, Path::to_path_buf)
                .expect("the clipboard holds this file");
            receipt.completed(&paths);
            receipt.finish(cx);
            let item = gpui::ClipboardItem::new_string("/repo/notes.txt".into());
            cx.write_clipboard(gpui::ClipboardKind::Standard, item);
            assert_eq!(read_files(cx), None);
        });
        ON_WSLG.set(false);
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

    #[gpui::test]
    fn receipts_match_completions_spelled_by_their_identity(cx: &mut gpui::TestAppContext) {
        let paths = ["alias/a.txt".into(), "alias/b.txt".into()];
        let intent = FileTransferOperation::Move;
        cx.new(|_| ()).update(cx, |_, cx| {
            write_files(cx, paths.to_vec(), intent);
            let mut receipt = capture_paste(cx, &paths, intent, |path| {
                Path::new("real").join(path.strip_prefix("alias").unwrap())
            })
            .expect("the clipboard holds these files");
            receipt.completed(&["real/a.txt".into()]);
            assert_eq!(receipt.remaining, [PathBuf::from("real/b.txt")]);
            receipt.completed(&["real".into()]);
            receipt.finish(cx);
            assert_eq!(read_files(cx), None);
        });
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
