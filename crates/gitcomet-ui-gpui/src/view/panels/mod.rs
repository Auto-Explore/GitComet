use super::*;
use crate::view::settings_window::SettingsDestination;
use gitcomet_core::domain::Upstream;
use gitcomet_core::services::InteractiveRebaseAction;

const EXTERNAL_MERGE_LABEL: &str = "Open in external merge tool";
const COMMIT_DETAILS_MESSAGE_MAX_HEIGHT_PX: f32 = 240.0;
pub(in crate::view) const COMMIT_MESSAGE_INPUT_MAX_HEIGHT_PX: f32 = 200.0;

#[derive(Clone, PartialEq)]
pub(in crate::view) enum AppMenuAction {
    CommandPalette,
    /// Reveal the open file in the sidebar's file explorer.
    LocateFileInExplorer,
    /// Open the active repository's remote in the browser, or its picker.
    OpenRemoteInBrowser,
    Settings,
    RepositorySettings {
        path: Option<std::path::PathBuf>,
    },
    OpenWorkspace,
    /// Zoom this window; its footer zoom button offers the presets.
    ZoomIn,
    ZoomOut,
    ResetZoom,
    OpenInCodeEditor {
        path: Option<std::path::PathBuf>,
    },
    ApplyPatch {
        repo_id: Option<RepoId>,
    },
    CheckForUpdates,
    /// Show the reflog panel for the active repository, in the bottom panel.
    ShowReflog {
        repo_id: Option<RepoId>,
    },
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    InstallDesktopIntegration,
    Quit,
    CloseWindow,
    /// An extension command, by contribution id.
    ExtensionCommand {
        id: SharedString,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::view) enum AddRepoMenuAction {
    Open,
    Clone,
    Initialize,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub(in crate::view) enum HistoryMenuRef {
    Branch(BranchMenuTarget),
    Tag(String),
}

/// Which of the commit's refs its menu lists.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum CommitMenuRefs {
    All,
    /// The one ref picked from the row's ref list.
    Only(HistoryMenuRef),
    /// The detached HEAD picked from the row's ref list: no ref of its own.
    Hidden,
}

impl CommitMenuRefs {
    pub(in crate::view) fn admits(&self, target: &HistoryMenuRef) -> bool {
        match self {
            Self::All => true,
            Self::Only(only) => only == target,
            Self::Hidden => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum ShaKind {
    Commit,
    Stash,
    Recorded,
}

impl ShaKind {
    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::Commit => "Copy commit SHA",
            Self::Stash => "Copy stash SHA",
            Self::Recorded => "Copy recorded SHA",
        }
    }

    pub(in crate::view) fn action(self, commit_id: CommitId) -> ContextMenuAction {
        ContextMenuAction::CopyCommitSha {
            kind: self,
            commit_id,
        }
    }

    pub(in crate::view) fn copy(self, id: &CommitId, window: gpui::WindowId, cx: &mut App) {
        let short = crate::view::caches::short_commit_sha(id.as_ref());
        let subject = match self {
            Self::Commit => format!("Commit {short}"),
            Self::Stash => format!("Stash SHA {short}"),
            Self::Recorded => format!("Recorded SHA {short}"),
        };
        crate::clipboard::copy_text(
            window,
            id.as_ref().to_owned(),
            crate::clipboard::CopySource::CommitSha,
            &subject,
            cx,
        );
    }
}

impl ContextMenuAction {
    pub(in crate::view) fn copy_text(subject: &'static str, text: String) -> Self {
        Self::CopyText { subject, text }
    }
}

/// How a paused Git Flow finish goes on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum GitFlowResume {
    Continue,
    /// Every local step is done; push again.
    RetryPush,
}

impl GitFlowResume {
    pub(in crate::view) fn message(self, repo_id: RepoId) -> gitcomet_state::msg::GitFlowMsg {
        match self {
            Self::Continue => gitcomet_state::msg::GitFlowMsg::Continue { repo_id },
            Self::RetryPush => gitcomet_state::msg::GitFlowMsg::RetryPush { repo_id },
        }
    }
}

#[derive(Clone, PartialEq)]
pub(in crate::view) enum ContextMenuAction {
    /// Go to a place Back (or Forward) leads to.
    NavigateTo {
        forward: bool,
        row: crate::view::nav_timeline::NavigationRow,
    },
    PreviewDisableBareMode {
        repo_id: RepoId,
    },
    Explorer {
        repo_id: RepoId,
        path: std::path::PathBuf,
        action: panes::ExplorerAction,
    },
    Hosted(gitcomet_extension_api::HostedAction),
    /// An extension command for one repository tab.
    RunExtensionCommand {
        id: SharedString,
        repo_id: RepoId,
    },
    /// An extension's branch or commit menu entry, for the menu's target.
    RunRefMenuItem {
        id: SharedString,
        repo_id: RepoId,
        target: gitcomet_extension_api::RefMenuTarget,
    },
    SetImageSampling {
        mode: crate::view::image_preview::ImageSamplingMode,
    },
    SetImageSmoothFilter {
        filter: crate::view::image_preview::ImageSmoothFilter,
    },
    ImageZoom {
        zoom: crate::view::image_preview::Zoom,
    },
    /// Read the open file in this encoding; `None` goes back to attributes
    /// and detection.
    SetTextEncoding {
        encoding: Option<gitcomet_core::text_format::TextEncoding>,
    },
    ConvertLineEndings {
        ending: gitcomet_core::text_format::LineEnding,
    },
    /// Write the editor's buffer in another encoding on its next save.
    SaveWithEncoding {
        format: gitcomet_core::text_format::TextFormat,
    },
    /// Tab width for the open file; `None` goes back to its attributes or
    /// Settings.
    SetTabSize {
        size: Option<u8>,
    },
    AddGitattributesRule {
        rule: String,
    },
    ToggleHistoryRefGroup {
        target: HistoryMenuRef,
    },
    AppMenu(AppMenuAction),
    AddRepoMenu(AddRepoMenuAction),
    SelectDiff {
        repo_id: RepoId,
        target: DiffTarget,
    },
    LaunchDifftool {
        repo_id: RepoId,
        target: DiffTarget,
        kind: gitcomet_core::domain::FileStatusKind,
    },
    SelectConflictDiff {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    OpenFile {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    OpenWorktreeDiff {
        repo_id: RepoId,
        worktree_path: std::path::PathBuf,
        target: DiffTarget,
    },
    OpenWorktreeFile {
        worktree_path: std::path::PathBuf,
        path: std::path::PathBuf,
    },
    OpenWorktreeFileLocation {
        worktree_path: std::path::PathBuf,
        path: std::path::PathBuf,
    },
    OpenFileLocation {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    OpenRepositoryLocation {
        path: std::path::PathBuf,
    },
    OpenInCodeEditor {
        repo_id: Option<RepoId>,
        path: std::path::PathBuf,
    },
    OpenFileContent {
        repo_id: RepoId,
        source: gitcomet_core::domain::FileSource,
        path: std::path::PathBuf,
    },
    /// Open the working-tree file in GitComet's own editor. Carries no source:
    /// editing is always of the workspace copy, whatever view it was invoked
    /// from.
    EditFile {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    /// Throw away the editor's unsaved buffer for this file and reload it from
    /// disk. Handled in the view rather than dispatched: the buffer lives in
    /// `DiffRenderer`, and the store has no message for it.
    DiscardFileEdits {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    /// Open or close one folder in the file explorer — the menu's counterpart
    /// to clicking the row.
    ToggleFileBrowserDir {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    /// Drive one sidebar collapse key to an explicit state.
    SetSidebarCollapseKey {
        collapse_key: SharedString,
        collapsed: bool,
    },
    /// Hide a sidebar section, by its header's key, in every repository.
    /// Settings > Sidebar shows it again.
    HideSidebarSection {
        section_key: SharedString,
    },
    /// Open or close a branch group together with every group beneath it.
    SetBranchGroupCollapsedRecursive {
        section: BranchSection,
        remote: Option<String>,
        path: String,
        collapsed: bool,
    },
    /// Drop every pin in one branch section.
    UnpinAllBranches {
        repo_id: RepoId,
        section: BranchSection,
    },
    /// Resolve a branch group's members and open the delete confirmation.
    ///
    /// Carries the group rather than the resolved names: the menu model is
    /// rebuilt on every repaint while it is open, and materialising a few
    /// hundred branch names per frame to render one count is waste. The confirm
    /// still freezes the list it is handed.
    ConfirmDeleteBranchGroup {
        repo_id: RepoId,
        section: BranchSection,
        remote: Option<String>,
        path: String,
        group_label: String,
    },
    /// Focus the history on every branch in a group, or stop focusing them.
    /// Like the delete above, the members are resolved on activation.
    SetBranchGroupFocus {
        repo_id: RepoId,
        section: BranchSection,
        remote: Option<String>,
        path: String,
        focused: bool,
    },
    /// Open or close a folder together with every directory beneath it.
    SetFileBrowserDirExpandedRecursive {
        repo_id: RepoId,
        path: std::path::PathBuf,
        expanded: bool,
    },
    /// Scroll the history to a commit referenced from somewhere else and
    /// show its details.
    RevealHistoryCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    ShowFileChangesAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        path: std::path::PathBuf,
    },
    OpenFileAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
        path: std::path::PathBuf,
    },
    OpenFileAtCommitParent {
        repo_id: RepoId,
        commit_id: CommitId,
        path: std::path::PathBuf,
    },
    BrowseRepositoryAtCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    ResetBrowseToLive {
        repo_id: RepoId,
    },
    OpenRepo {
        path: std::path::PathBuf,
    },
    /// Opens the Add-worktree dialog with these fields filled in.
    OpenWorktreeAddPrompt {
        repo_id: RepoId,
        prefill: WorktreeAddPrefill,
    },
    ActivateRepo {
        repo_id: RepoId,
    },
    CloseRepo {
        repo_id: RepoId,
    },
    CloseRepos {
        repo_ids: Vec<RepoId>,
        activate_after: Option<RepoId>,
    },
    MoveRepoToWorkspace {
        repo_id: RepoId,
        path: std::path::PathBuf,
        target_workspace: Option<gitcomet_state::session::WorkspaceId>,
    },
    /// Open a workspace from its picker row: adopted into an empty window,
    /// otherwise focused or opened in its own.
    ActivateWorkspace {
        workspace_id: gitcomet_state::session::WorkspaceId,
    },
    /// Forget the workspace; its window closes, or returns to Home if last.
    DeleteWorkspace {
        workspace_id: gitcomet_state::session::WorkspaceId,
    },
    OpenSettings(SettingsDestination),
    /// Keep a repository in the picker's Pinned section. Pins outlive both the
    /// recents cap and the repository being closed, so this is what keeps one
    /// reachable for good.
    PinRepository {
        path: std::path::PathBuf,
    },
    UnpinRepository {
        path: std::path::PathBuf,
    },
    /// Drop a repository from the session's recent list. A pinned repository is
    /// refused: the pin is what keeps a closed repository listed at all, so
    /// forgetting one would strand it with nothing to bring it back.
    ForgetRecentRepository {
        path: std::path::PathBuf,
    },
    OpenSubmoduleDiffInTab {
        path: std::path::PathBuf,
        target: DiffTarget,
    },
    ExportPatch {
        repo_id: RepoId,
        commit_id: CommitId,
        multiple: bool,
    },
    CopyCommitChanges {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    MarkForComparison {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    CompareWithMarked {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    CompareWithMergeBase {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    CompareWithWorkingTree {
        repo_id: RepoId,
        commit_id: CommitId,
        label: String,
    },
    ClearComparisonMark {
        repo_id: RepoId,
    },
    CheckoutCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    CherryPickCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    RevertCommit {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// Expands or collapses a file list folder; `recursive` takes every folder
    /// below it along.
    SetFileListFolderCollapsed {
        repo_id: RepoId,
        list: crate::view::rows::FileListId,
        key: std::sync::Arc<std::path::Path>,
        chain: std::sync::Arc<[std::sync::Arc<std::path::Path>]>,
        collapsed: bool,
        recursive: bool,
    },
    /// Stages (or, in the staged section, unstages) everything under a status
    /// tree folder.
    StageStatusFolder {
        repo_id: RepoId,
        section: StatusSection,
        key: std::sync::Arc<std::path::Path>,
    },
    /// Opens the "Apply change" confirmation for files of a commit or comparison.
    ApplyFileChange {
        repo_id: RepoId,
        target: gitcomet_core::domain::ApplyChangeTarget,
    },
    /// Opens the squash confirmation prompt for the current multi-selection.
    SquashSelectedCommits {
        repo_id: RepoId,
    },
    CheckoutBranch {
        repo_id: RepoId,
        name: String,
    },
    DeleteBranch {
        repo_id: RepoId,
        name: String,
    },
    /// A branch or group, addressed by its exact sidebar key.
    ToggleSidebarPin {
        repo_id: RepoId,
        key: String,
    },
    /// The message itself: the store filters the history as asked.
    HistoryFilter(gitcomet_state::history_filter::HistoryFilterMsg),
    /// Continue a paused Git Flow finish or retry its push.
    GitFlow {
        repo_id: RepoId,
        resume: GitFlowResume,
    },
    SetCommitFileSort {
        list: crate::view::rows::FileListId,
        sort: crate::view::rows::CommitFileSort,
    },
    SetFileListLayout {
        repo_id: RepoId,
        list: crate::view::rows::FileListId,
        layout: crate::view::FileListLayout,
    },
    SetDiffContentMode {
        mode: DiffContentMode,
    },
    /// Shows every file of the list in one scrolling stream, or one at a time.
    SetDiffStream {
        on: bool,
    },
    SetDiffPlacement {
        placement: DiffPlacement,
    },
    SetDiffWhitespaceMode {
        mode: DiffWhitespaceMode,
    },
    SetDiffCaseMode {
        mode: DiffCaseMode,
    },
    SetDiffEngineOverride {
        engine: Option<DiffEngine>,
    },
    SetDiffRevealWhitespaceChars {
        enabled: bool,
    },
    SetDiffWordWrap {
        enabled: bool,
    },
    SetDiffShowLineNumbers {
        enabled: bool,
    },
    SetShowMarkerMap {
        enabled: bool,
    },
    SetItalicComments {
        enabled: bool,
    },
    SetExplorerVisibility {
        repo_id: RepoId,
        hidden: Option<bool>,
        ignored: Option<bool>,
    },
    SetRemoteHistoryVisibility {
        repo_id: RepoId,
        remote: String,
        hidden: bool,
    },
    SetChangeTrackingView {
        view: ChangeTrackingView,
    },
    /// This window's zoom; `None` follows the default UI scale.
    SetUiScale {
        percent: Option<u32>,
    },
    UseCommitMessage {
        message: String,
    },
    StageSelectionOrPath {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    UnstageSelectionOrPath {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    DiscardWorktreeChangesSelectionOrPath {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    AddExplorerToGitignore {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    AddToGitignoreSelectionOrPath {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    CheckoutConflictSideSelectionOrPath {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
        side: gitcomet_core::services::ConflictSide,
    },
    LaunchMergetool {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    RunLargeFileCommand {
        repo_id: RepoId,
        command: gitcomet_core::large_files::LargeFileCommand,
    },
    LoadLfsLocks {
        repo_id: RepoId,
    },
    FetchAll {
        repo_id: RepoId,
    },
    FetchRemote {
        repo_id: RepoId,
        remote: String,
    },
    PruneMergedBranches {
        repo_id: RepoId,
    },
    /// Fetch `remote`'s tags without forcing any local tag to move.
    FetchTags {
        repo_id: RepoId,
        remote: String,
    },
    PruneLocalTags {
        repo_id: RepoId,
    },
    UpdateSubmodules {
        repo_id: RepoId,
    },
    LoadSubmodule {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    /// The guarded checkout of a first-level submodule's recorded commit.
    UpdateSubmoduleToRecorded {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    LoadStashes {
        repo_id: RepoId,
    },
    LoadWorktrees {
        repo_id: RepoId,
    },
    Pull {
        repo_id: RepoId,
        mode: PullMode,
    },
    PullBranch {
        repo_id: RepoId,
        remote: String,
        branch: String,
    },
    MergeRef {
        repo_id: RepoId,
        reference: String,
        fast_forward: MergeFastForward,
    },
    SquashRef {
        repo_id: RepoId,
        reference: String,
    },
    Stash {
        purpose: StashPickerPurpose,
        repo_id: RepoId,
        stash: StashTarget,
    },
    PushWithTags {
        repo_id: RepoId,
        mode: gitcomet_core::tag_push::TagPushMode,
    },
    Push {
        repo_id: RepoId,
    },
    SetUpstreamBranch {
        repo_id: RepoId,
        branch: String,
        upstream: Upstream,
    },
    UnsetUpstreamBranch {
        repo_id: RepoId,
        branch: String,
    },
    OpenFileHistory {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    OpenPopover {
        kind: PopoverKind,
    },
    LoadInteractiveRebaseSetup {
        repo_id: RepoId,
        base: String,
    },
    OpenInteractiveCherryPickSetup {
        repo_id: RepoId,
        entries: Vec<gitcomet_core::services::InteractiveRebaseEntry>,
        source_colors: Vec<(String, u8)>,
    },
    SetInteractiveRebaseAction {
        ix: usize,
        action: InteractiveRebaseAction,
    },
    SetInteractiveRebaseAutosquashMode {
        mode: AutosquashMode,
    },
    ConflictResolverPick {
        target: ResolverPickTarget,
    },
    ConflictResolverUnresolve {
        conflict_ix: usize,
    },
    ConflictResolverSplitSelection,
    /// kdiff3 manual diff help: pin the marked lines onto one another.
    ConflictResolverAlignManually,
    /// kdiff3 manual diff help: drop every pin and replan automatically.
    ConflictResolverClearManualAlignments,
    ConflictResolverJoinRegions {
        target: ConflictResolverJoinTarget,
    },
    SetMergetoolAutoAdvance {
        enabled: bool,
    },
    ToggleMergetoolCollapseUnchanged,
    SetMergetoolOutputScrollSync {
        enabled: bool,
    },
    SetMergetoolShowLineNumbers {
        enabled: bool,
    },
    SetMergetoolThreeWayView {
        enabled: bool,
    },
    ConflictResolverOutputCut {
        text: String,
    },
    ConflictResolverOutputPaste,
    CopyText {
        subject: &'static str,
        text: String,
    },
    /// Open the details pane's editor for the message of the commit it shows.
    EditCommitMessage {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// Copy a commit's full SHA and confirm it with a toast.
    CopyCommitSha {
        kind: ShaKind,
        commit_id: CommitId,
    },
    /// Approve one repository-controlled remote image in the current Markdown
    /// preview. The pane re-checks that Ask mode is still active when invoked.
    LoadRemoteMarkdownImage {
        url: SharedString,
    },
    OpenWebUrl {
        url: String,
    },
    CopyDiffSelection {
        text: String,
    },
    CopyDiffText {
        visible_ix: usize,
        region: DiffTextRegion,
    },
    TerminalCommand {
        repo_id: RepoId,
        session_seq: u64,
        command: gitcomet_ui_terminal::TerminalCommand,
    },
    TerminalOpenExternal {
        repo_id: RepoId,
        session_seq: u64,
    },
    ApplyIndexPatch {
        repo_id: RepoId,
        patch: gitcomet_state::msg::ContentBytes,
        reverse: bool,
    },
    ApplyWorktreePatch {
        repo_id: RepoId,
        patch: gitcomet_state::msg::ContentBytes,
        reverse: bool,
    },
    StageHunk {
        repo_id: RepoId,
        src_ix: usize,
    },
    UnstageHunk {
        repo_id: RepoId,
        src_ix: usize,
    },
    DeleteTag {
        repo_id: RepoId,
        name: String,
    },
    PushTag {
        repo_id: RepoId,
        remote: String,
        name: String,
    },
    DeleteRemoteTag {
        repo_id: RepoId,
        remote: String,
        name: String,
    },
}

#[derive(Clone, PartialEq)]
enum ContextMenuItem {
    Separator,
    Header(components::ContextMenuText),
    /// Muted helper text placed directly under the menu's header.
    Description(components::ContextMenuText),
    Label(components::ContextMenuText),
    Submenu {
        label: &'static str,
        icon: &'static str,
        tone: components::ContextMenuTone,
        menu: std::rc::Rc<ContextMenuModel>,
    },
    Entry {
        label: SharedString,
        icon: Option<SharedString>,
        shortcut: Option<SharedString>,
        disabled_reason: Option<SharedString>,
        action: Box<ContextMenuAction>,
    },
    /// A caption plus a segmented control, for settings whose options are
    /// mutually exclusive and read better side by side than as a checked list
    /// (the merge tool's view mode). Segments are clicked, not
    /// keyboard-selected, so the row is skipped by arrow navigation.
    Segmented {
        label: SharedString,
        segments: Vec<ContextMenuSegment>,
    },
}

impl ContextMenuItem {
    fn submenu(label: &'static str, icon: &'static str, menu: ContextMenuModel) -> Self {
        Self::Submenu {
            label,
            icon,
            tone: components::ContextMenuTone::Neutral,
            menu: std::rc::Rc::new(menu),
        }
    }

    fn is_selectable(&self) -> bool {
        match self {
            Self::Entry {
                disabled_reason, ..
            } => disabled_reason.is_none(),
            Self::Submenu { menu, .. } => menu.first_selectable().is_some(),
            _ => false,
        }
    }

    fn disabled_reason(&self) -> Option<&SharedString> {
        match self {
            Self::Entry {
                disabled_reason, ..
            } => disabled_reason.as_ref(),
            Self::Submenu { menu, .. } if menu.first_selectable().is_none() => {
                menu.items.iter().find_map(Self::disabled_reason)
            }
            _ => None,
        }
    }

    fn clear_shortcuts(&mut self) {
        match self {
            Self::Entry { shortcut, .. } => *shortcut = None,
            Self::Submenu { menu, .. } => {
                for item in &mut std::rc::Rc::make_mut(menu).items {
                    item.clear_shortcuts();
                }
            }
            _ => {}
        }
    }
}

/// One option inside a [`ContextMenuItem::Segmented`] row.
#[derive(Clone, PartialEq)]
struct ContextMenuSegment {
    /// Stable element id, also used as the debug selector.
    id: SharedString,
    label: SharedString,
    tooltip: Option<SharedString>,
    selected: bool,
    action: ContextMenuAction,
}

#[derive(Clone, PartialEq)]
struct ContextMenuModel {
    items: Vec<ContextMenuItem>,
    /// Render shortcut labels as individual keycaps, matching the Command
    /// Palette. Most context menus use shortcuts as single-key mnemonics, so
    /// this remains opt-in.
    shortcut_keycaps: bool,
    /// Optional hover tooltip per entry index (e.g. the full commit message in the
    /// browse-history menu). Sparse — most menus leave this empty.
    entry_tooltips: FxHashMap<usize, SharedString>,
    /// Optional muted second line per entry index, under its label. Sparse.
    entry_details: FxHashMap<usize, SharedString>,
    /// Stable debug selectors for menus whose entries predate the shared context-menu
    /// renderer. Sparse so ordinary menus continue deriving selectors from labels.
    entry_debug_selectors: FxHashMap<usize, SharedString>,
    /// Item ranges painted as one tinted block: an inline submenu's header
    /// plus the rows it expands to. Sparse and ordered.
    groups: Vec<std::ops::Range<usize>>,
    /// The item an extension's entries go before, so a menu's destructive
    /// tail stays last. `None` is the end of the menu.
    extension_slot: Option<usize>,
}

#[cfg(test)]
impl ContextMenuModel {
    /// The labels of the entries once an extension adds one called `label`.
    fn entry_labels_with_extension_entry(self, label: &'static str) -> Vec<String> {
        use gitcomet_extension_api::{HostedAction, HostedMenuItem};
        self.with_extension_entries(vec![HostedMenuItem::action(HostedAction::new(
            label,
            |_| {},
        ))])
        .entry_labels()
        .into_iter()
        .map(ToOwned::to_owned)
        .collect()
    }

    /// The labels of the model's entries, in order.
    fn entry_labels(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { label, .. } => Some(label.as_ref()),
                ContextMenuItem::Submenu { label, .. } => Some(*label),
                _ => None,
            })
            .collect()
    }

    fn submenu(&self, name: &str) -> &Self {
        self.items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Submenu { label, menu, .. } if *label == name => {
                    Some(menu.as_ref())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected {name} submenu"))
    }
}

impl ContextMenuModel {
    fn new(items: Vec<ContextMenuItem>) -> Self {
        Self {
            items,
            shortcut_keycaps: false,
            entry_tooltips: FxHashMap::default(),
            entry_details: FxHashMap::default(),
            entry_debug_selectors: FxHashMap::default(),
            groups: Vec::new(),
            extension_slot: None,
        }
    }

    /// Ends the menu with "Hide <title>", under a separator when the menu
    /// has other entries.
    fn with_hide_section(mut self, section_key: SharedString, title: &str) -> Self {
        if self.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry { .. } | ContextMenuItem::Submenu { .. }
            )
        }) {
            self.items.push(ContextMenuItem::Separator);
        }
        self.items.push(ContextMenuItem::Entry {
            label: crate::view::panes::hidden_sections::hide_section_label(title),
            icon: Some("icons/eye_off.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::HideSidebarSection { section_key }),
        });
        self
    }

    fn has_icons(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry { icon: Some(_), .. } | ContextMenuItem::Submenu { .. }
            )
        })
    }

    fn with_extension_slot(mut self, index: usize) -> Self {
        self.extension_slot = Some(index);
        self
    }

    /// Adds an extension's entries under a separator, at the menu's slot for
    /// them. What the menu keys by item index moves with its items.
    fn with_extension_entries(
        mut self,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
    ) -> Self {
        if items.is_empty() {
            return self;
        }
        let at = self
            .extension_slot
            .map_or(self.items.len(), |slot| slot.min(self.items.len()));
        let (entries, tooltips) = popover::hosted_menu_entries(items, at + 1);
        let added = entries.len() + 1;
        let moved = |index: usize| if index >= at { index + added } else { index };
        self.entry_tooltips = std::mem::take(&mut self.entry_tooltips)
            .into_iter()
            .map(|(index, tooltip)| (moved(index), tooltip))
            .collect();
        self.entry_details = std::mem::take(&mut self.entry_details)
            .into_iter()
            .map(|(index, detail)| (moved(index), detail))
            .collect();
        self.entry_debug_selectors = std::mem::take(&mut self.entry_debug_selectors)
            .into_iter()
            .map(|(index, selector)| (moved(index), selector))
            .collect();
        for group in &mut self.groups {
            *group = moved(group.start)..moved(group.end);
        }
        self.items.splice(
            at..at,
            std::iter::once(ContextMenuItem::Separator).chain(entries),
        );
        self.entry_tooltips.extend(tooltips);
        self
    }

    fn with_shortcut_keycaps(mut self) -> Self {
        self.shortcut_keycaps = true;
        self
    }

    fn tooltip(&self, index: usize) -> Option<&SharedString> {
        self.items
            .get(index)?
            .disabled_reason()
            .or_else(|| self.entry_tooltips.get(&index))
    }

    fn with_entry_tooltips(mut self, entry_tooltips: FxHashMap<usize, SharedString>) -> Self {
        self.entry_tooltips = entry_tooltips;
        self
    }

    fn with_entry_details(mut self, entry_details: FxHashMap<usize, SharedString>) -> Self {
        self.entry_details = entry_details;
        self
    }

    fn with_entry_debug_selectors(
        mut self,
        entry_debug_selectors: FxHashMap<usize, SharedString>,
    ) -> Self {
        self.entry_debug_selectors = entry_debug_selectors;
        self
    }

    fn is_selectable(&self, ix: usize) -> bool {
        self.items
            .get(ix)
            .is_some_and(ContextMenuItem::is_selectable)
    }

    fn first_selectable(&self) -> Option<usize> {
        (0..self.items.len()).find(|&ix| self.is_selectable(ix))
    }

    fn last_selectable(&self) -> Option<usize> {
        (0..self.items.len())
            .rev()
            .find(|&ix| self.is_selectable(ix))
    }

    fn next_selectable(&self, from: Option<usize>, dir: isize) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let Some(mut ix) = from else {
            return if dir >= 0 {
                self.first_selectable()
            } else {
                self.last_selectable()
            };
        };

        let n = self.items.len() as isize;
        for _ in 0..self.items.len() {
            ix = ((ix as isize + dir).rem_euclid(n)) as usize;
            if self.is_selectable(ix) {
                return Some(ix);
            }
        }
        None
    }
}

mod action_bar;
pub(in crate::view) mod bar_items;
mod bars;
mod bottom_status_bar;
mod layout;
mod main;
pub(in crate::view) mod popover;
mod repo_tabs_bar;

#[cfg(test)]
pub(in crate::view) use action_bar::action_bar_breakpoints;
pub(super) use action_bar::{ActionBarView, action_bar_density, action_bar_height};
pub(super) use bottom_status_bar::{BottomStatusBarView, bottom_status_bar_height};
pub(in crate::view) use layout::commit_reword_availability;
#[cfg(test)]
pub(in crate::view) use layout::commit_reword_blocker;
pub(in crate::view) use layout::commit_reword_submittable;
pub(super) use popover::{PopoverHost, PopoverHostInit};
#[cfg(feature = "benchmarks")]
pub(in crate::view) use popover::{benchmark_branch_checkout_rows, benchmark_workspace_rows};
/// Layout guards outside this module assert against the tab padding, so they
/// follow the constant instead of hardcoding the current value.
#[cfg(test)]
pub(in crate::view) use repo_tabs_bar::REPO_TAB_SIDE_PADDING_PX;
pub(super) use repo_tabs_bar::RepoTabsBarView;
#[allow(unused_imports)]
pub(in crate::view) use repo_tabs_bar::repo_tab_insert_before_for_drag_cursor;

#[cfg(test)]
mod tests;
pub(in crate::view) use popover::compare_with_mark_label;
