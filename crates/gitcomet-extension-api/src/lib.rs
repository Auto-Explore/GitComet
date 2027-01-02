//! The contract between the GitComet host and compiled-in extensions.
//!
//! An [`Extension`] declares what it contributes through a [`Registrar`]:
//! repository views, status items, settings pages, commands and their key
//! bindings and menu entries, assets, repository-entry gates, and close
//! guards. The host validates every declaration and freezes the set before
//! the first window opens, so contributions never change while windows run.
//!
//! At run time an extension reaches the host only through handles:
//! [`WindowHost`] for a window and [`RepositoryHandle`] for a repository in a
//! window. Handles are weak: once their window closes or their repository
//! closes they report [`HostError`] instead of keeping anything alive.
//!
//! Core and state types (snapshots, `Msg` dispatch) are available as
//! revision-pinned integration APIs: extensions may read existing state and
//! dispatch existing messages, but reducers stay the host's.
//!
//! Tests can run extension code against `fake_host::FakeWindowHost`
//! (`test-support` feature), which keeps workspace state in memory and records
//! the dialogs, notifications and messages an extension asks for.

mod annotations;
pub mod bars;
pub use bars::{BarItemLocation, BuiltinBarItem};
pub mod contributions;
pub use annotations::*;
pub mod files;
pub use files::*;
pub mod side_panels;
pub use side_panels::{
    SidePanelHandle, SidePanelLayout, SidePanelOwner, SidePanelPlacement, SidePanelRequest,
};
pub mod sidebar;
pub use sidebar::*;
pub mod host;
pub use gitcomet_core::startup_exit::{
    FaultingModule, NativeFault, NativeFaultCode, StartupExitReason, StartupExitReport,
};
pub mod id;
pub mod lifecycle;
pub mod markdown;
pub mod navigation;
pub use markdown::{MarkdownTextStyle, MarkdownView, MarkdownViewImpl};
pub use navigation::{
    HistoryVisitHandler, Place, PlaceDecision, PlaceHandler, PlaceRestore, ShowPlace,
};
pub mod panes;
pub mod presentation;
pub mod progress;
pub use presentation::{HostedAction, HostedMenuItem, NotificationKind};
pub use progress::{ProgressCard, ProgressCardSpec, ProgressDetail, ProgressUpdate};
#[cfg(feature = "test-support")]
pub mod fake_host;
pub mod registry;
pub mod repository_source;
pub use repository_source::{
    AskRepositoryListing, ListedRepository, RepositoryListing, RepositoryListingBody,
    RepositoryListingMenu, RepositoryListingShown, RepositoryMenu, RepositorySource, SetupStep,
};
pub mod services;
pub mod storage;
pub use services::{RepositoryReader, StoreView, SyntaxService};

pub use contributions::{
    ABORT_HOOK_WAIT, AbortHook, AbortRequest, BottomPanelDescriptor, CanvasOverlayDescriptor,
    CanvasOverlayObserver, CanvasOverlayVisibility, ChromeDescriptor, CloseDecision, CloseGuard,
    CloseRequest, CloseScope, CommandContext, CommandDescriptor, CommandHandler,
    CommitBoxItemDescriptor, CrashReportAction, CrashReportDismiss, DetailsTabDescriptor,
    EntryOrigin, GateDecision, MenuLocation, PanelArea, PanelContentPolicy, PanelTabDescriptor,
    RefMenuContext, RefMenuHandler, RefMenuItemDescriptor, RefMenuTarget, RepositoryEntryGate,
    RepositoryEntryRequest, RepositoryViewContext, RepositoryViewDescriptor, SettingsPageContext,
    SettingsPageDescriptor, SettingsTarget, SidebarTabDescriptor, StatusItemDescriptor,
    UpdateCheckAction, ViewBuilder, ViewFocus, ViewTarget, WindowGateDescriptor,
    WindowGatePredicate,
};
/// Revision-pinned state types hosted panes take.
pub use gitcomet_state::diff_session::ChangeSource;
pub use host::{
    DialogContent, DialogHandle, HostError, OnMenuClosed, OnWindowClosed, OnWorkspaceOpened,
    PopOutWindow, RepositoryHandle, RepositoryWatch, StateObserver, StateSubscription, TerminalId,
    TerminalTab, WindowContent, WindowHost,
};
pub use id::{ContributionId, ExtensionId, IdError};
pub use lifecycle::{HostNotifier, ShellEvent, Slot, SlotSignal, WindowExtension};
pub use panes::{
    DiffAlign, DiffAnnotation, DiffAnnotations, DiffBar, DiffBarItem, DiffBarItemStyle, DiffBarRun,
    DiffChangeStops, DiffFile, DiffFileDecor, DiffFileDecorProvider, DiffFileNavigation,
    DiffFilePosition, DiffGlyph, DiffGutterAction, DiffHeaderButton, DiffHeaderButtonStyle,
    DiffHeaderItem, DiffHeaderProvider, DiffHostedView, DiffInset, DiffLayout, DiffLegendItem,
    DiffLineRange, DiffLineSide, DiffPane, DiffPaneEvent, DiffPaneEventHandler, DiffPaneOptions,
    DiffPanePolicy, DiffPlacement, DiffRowDecor, DiffRowDecorProvider, DiffRowStyle,
    DiffScrollAnchor, DiffSelectionAction, DiffSelectionRun, DiffSnapshot, FileList,
    FileListHeaderItem, FileListMode, FileSelected,
};
pub use registry::{
    KeyBindingDeclaration, MenuItemDeclaration, Registrar, RegistrationError, Registry,
};
pub use storage::StorageError;

/// A compiled-in extension. The host calls [`Extension::register`] once, before
/// any window opens.
pub trait Extension: 'static {
    fn id(&self) -> ExtensionId;

    fn register(&self, registrar: &mut Registrar);

    /// Called once per window after it opens; [`WindowHost::kind`] says which.
    /// The returned state receives that window's [`ShellEvent`]s and is
    /// dropped with it.
    fn window_opened(
        &self,
        _host: WindowHost,
        _window: &mut gitcomet_ui_kit::gpui::Window,
        _cx: &mut gitcomet_ui_kit::gpui::App,
    ) -> Option<Box<dyn WindowExtension>> {
        None
    }
}

mod startup;
pub use gitcomet_core::auth::provided::{
    GitCredentialAnswer, GitCredentialProvider, GitCredentialRequest, GitCredentialTarget,
    InvalidGitCredential, ProvidedGitCredential,
};
pub use gitcomet_core::commit_identity::{CommitIdentity, CommitIdentityResolver};
pub use startup::{StartupContinuation, StartupWorkflow};
