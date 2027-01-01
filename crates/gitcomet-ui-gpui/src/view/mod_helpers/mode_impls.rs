use super::*;
use gitcomet_ui_terminal::TerminalViewportView;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum ResolverPickTarget {
    /// Append a specific line from the 3-way resolver pane.
    ThreeWayLine {
        line_ix: usize,
        choice: conflict_resolver::ConflictChoice,
    },
    /// Append a specific line from the 2-way split resolver pane.
    TwoWaySplitLine {
        row_ix: usize,
        side: conflict_resolver::ConflictPickSide,
    },
    /// Pick a full conflict chunk for the requested side.
    Chunk {
        conflict_ix: usize,
        choice: conflict_resolver::ConflictChoice,
        /// Optional resolved-output line that initiated this pick.
        /// When present, chunk pick scopes to the marker chunk at this line.
        output_line_ix: Option<usize>,
    },
}

/// Identity captured when a conflict-region Join entry is built. The action
/// is accepted only while this exact resolver revision remains current, so an
/// open menu cannot join a different pair after region indices shift.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct ConflictResolverJoinTarget {
    pub(crate) repo_id: RepoId,
    pub(crate) path: gitcomet_state::msg::RepoPath,
    pub(crate) conflict_rev: u64,
    pub(crate) first_region_index: usize,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct TerminalMenuContext {
    pub(crate) has_session: bool,
    pub(crate) has_buffer: bool,
    pub(crate) has_selection: bool,
    pub(crate) connected: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BranchPickerPurpose {
    Checkout,
    Delete,
    RebaseOnto,
    /// Fetches the chosen branch's upstream and fast-forwards it.
    FastForward,
    /// Pushes the chosen branch without checking it out.
    Push,
}

/// A remote branch picker for the named local branch, acting as `purpose` says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RemoteBranchPickerSpec {
    pub(crate) repo_id: RepoId,
    pub(crate) branch: String,
    pub(crate) purpose: RemoteBranchPurpose,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum RemoteBranchPurpose {
    /// Selects or clears the local branch's remote-tracking branch.
    SetUpstream,
    /// Pulls the chosen remote branch into the local branch, which is checked out.
    PullIntoCurrent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StashPickerPurpose {
    Pop,
    Apply,
    Drop,
}

/// Auto-squash strategy: which commit in each identical-message group survives,
/// the others being folded (fixup) into it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AutosquashMode {
    /// Fold each duplicate group into its newest (top) commit.
    ToTop,
    /// Only merge duplicates that are already adjacent in the list.
    Neighbor,
    /// Fold each duplicate group into its oldest (bottom) commit.
    ToBottom,
}

impl AutosquashMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            AutosquashMode::ToTop => "To Top Commit",
            AutosquashMode::Neighbor => "Neighboring Commit",
            AutosquashMode::ToBottom => "To Bottom Commit",
        }
    }
}

/// What the repository picker lists. `WorkspacesOnly` is the Open Workspace chooser.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum RepoPickerScope {
    All,
    WorkspacesOnly,
}

/// The version of the repository a local markdown link opens.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum LocalFileLinkSource {
    Version(gitcomet_core::domain::FileSource),
    /// The version before this commit: a link on the old side of its diff.
    ParentOf(CommitId),
}

/// Which status-strip chip a [`PopoverKind::TextFormatMenu`] belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum TextFormatMenuSection {
    Image(crate::view::image_preview::ImageMenu),
    Encoding,
    LineEnding,
    TabSize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StashSeed {
    All,
    Selected {
        repo_id: RepoId,
        area: DiffArea,
        paths: gitcomet_state::msg::RepoPathList,
    },
}

impl StashSeed {
    pub(crate) fn repository(&self, active: Option<RepoId>) -> Option<RepoId> {
        match self {
            Self::All => active,
            Self::Selected { repo_id, .. } => Some(*repo_id),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) struct RepoGroupClose {
    pub(in crate::view) key: std::sync::Arc<std::path::Path>,
    pub(in crate::view) name: SharedString,
    pub(in crate::view) tabs: Vec<RepoGroupCloseTab>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) struct RepoGroupCloseTab {
    pub(in crate::view) is_submodule: bool,
    pub(in crate::view) id: RepoId,
    pub(in crate::view) lifetime: gitcomet_state::model::RepoLifetime,
    pub(in crate::view) workdir: std::path::PathBuf,
    pub(in crate::view) label: SharedString,
}

/// The commit form's question before a commit in `repo_id` that would leave
/// changes in first-level `submodules` behind. Its answers commit that tab.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct SubmoduleLeaveBehindPrompt {
    pub(crate) repo_id: RepoId,
    pub(crate) submodules: Vec<std::path::PathBuf>,
    /// The commit message's first line, for the stash message.
    pub(crate) subject: String,
    pub(crate) push_after_commit: bool,
    /// The whole message when the command palette's Commit asked; `None`
    /// when the commit form did, whose message stays in the form.
    pub(crate) palette_message: Option<String>,
}

impl SubmoduleLeaveBehindPrompt {
    /// The question before committing `message` in `repo_id`, which would
    /// leave the changes in `submodules` behind.
    pub(crate) fn new(
        repo_id: RepoId,
        submodules: Vec<std::path::PathBuf>,
        message: &str,
        push_after_commit: bool,
        palette_message: Option<String>,
    ) -> Self {
        Self {
            repo_id,
            submodules,
            subject: message
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .to_string(),
            push_after_commit,
            palette_message,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PopoverKind {
    /// A dialog an extension opened; its content lives on the popover host.
    Hosted {
        menu: bool,
        id: u64,
    },
    HookActivity {
        repo_id: RepoId,
        operation_id: Option<GitOperationId>,
    },
    /// The errors on screen, opened on the one toast `toast_id` shows.
    ErrorDetails {
        toast_id: u64,
    },
    /// The searchable keyboard shortcut reference.
    KeyboardShortcuts,
    RepoPicker {
        scope: RepoPickerScope,
    },
    BranchPicker {
        purpose: BranchPickerPurpose,
    },
    RemoteBranchPicker(RemoteBranchPickerSpec),
    CreateBranchFromRefPrompt {
        repo_id: RepoId,
        target: String,
        source_selectable: bool,
        /// Text the name field opens with, so "create a branch in this group"
        /// can hand over `feat/` and leave the user typing only the leaf.
        ///
        /// Carried on the kind rather than kept beside it on the host because
        /// two prompts differing only by prefix are different popovers; sharing
        /// a value would make them compare equal.
        name_prefix: String,
    },
    RenameBranchPrompt {
        repo_id: RepoId,
        name: String,
        is_current_branch: bool,
    },
    CheckoutRemoteBranchPrompt {
        repo_id: RepoId,
        remote: String,
        branch: String,
    },
    CommitPrompt {
        repo_id: RepoId,
    },
    StashPrompt(StashSeed),
    StashDropConfirm {
        repo_id: RepoId,
        stash: StashTarget,
    },
    StashPickerPrompt {
        repo_id: RepoId,
        purpose: StashPickerPurpose,
    },
    FileHistoryFilePicker {
        repo_id: RepoId,
    },
    StashMenu {
        repo_id: RepoId,
        stash: StashTarget,
    },
    /// The Stashes section header's menu.
    StashSectionMenu {
        repo_id: RepoId,
    },
    /// Names the branch `git stash branch` makes from a stash, which is found
    /// again by its reflog entry when submitted, since indices shift.
    StashBranchPrompt {
        repo_id: RepoId,
        stash: StashTarget,
    },
    CloneRepo,
    ResetPrompt {
        repo_id: RepoId,
        target: String,
        mode: ResetMode,
    },
    SquashPrompt {
        repo_id: RepoId,
    },
    CreateTagPrompt {
        repo_id: RepoId,
        target: String,
    },
    Repo {
        repo_id: RepoId,
        kind: RepoPopoverKind,
    },
    /// Right-click menu on a reflog panel row: the same reset actions the
    /// history log's commit context menu offers, targeting the commit the
    /// clicked reflog entry points at.
    ReflogEntryMenu {
        repo_id: RepoId,
        target: CommitId,
        selector: SharedString,
    },
    /// Right-click menu on a row of the sidebar's file history tab.
    FileHistoryCommitMenu {
        repo_id: RepoId,
        commit_id: CommitId,
        path: std::path::PathBuf,
    },
    PushSetUpstreamPrompt {
        repo_id: RepoId,
        remote: String,
        /// None uses the current branch (including pushes with tags).
        target: Option<crate::view::branch_ops::NamedUpstream>,
    },
    ForcePushConfirm {
        repo_id: RepoId,
    },
    CherryPickCommitConfirm {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// Commit-or-not choice for a multi-commit cherry-pick; `entries` is the
    /// editor's plan as it was when Start was clicked.
    InteractiveCherryPickConfirm {
        repo_id: RepoId,
        entries: Vec<gitcomet_core::services::InteractiveRebaseEntry>,
    },
    RevertCommitConfirm {
        repo_id: RepoId,
        commit_id: CommitId,
    },
    /// "Apply change": `target` names the files whose change is applied.
    ApplyFileChangeConfirm {
        repo_id: RepoId,
        target: gitcomet_core::domain::ApplyChangeTarget,
    },
    MergeCommitConfirm {
        repo_id: RepoId,
        commit_id: CommitId,
        fast_forward: MergeFastForward,
    },
    MergeAbortConfirm {
        repo_id: RepoId,
    },
    /// Shown when a branch-creation checkout names a branch that already exists
    /// locally. Asks whether to check out the existing branch, overwrite it
    /// with the target commit and check it out, or cancel.
    BranchExistsPrompt {
        repo_id: RepoId,
        name: String,
        target: String,
        operation: BranchExistsPromptOperation,
    },
    UnpushedSubmodulesConfirm(gitcomet_state::model::UnpushedSubmodulesPrompt),
    LinkedPushConfirm(gitcomet_state::model::LinkedPushPrompt),
    SubmoduleCheckoutConfirm(gitcomet_state::model::SubmoduleCheckoutPrompt),
    SubmoduleLeaveBehindConfirm(SubmoduleLeaveBehindPrompt),
    TrashFilesConfirm {
        repo_id: RepoId,
        lifetime: u64,
        area: DiffArea,
        paths: gitcomet_state::msg::RepoPathList,
    },
    DiscardChangesConfirm {
        repo_id: RepoId,
        area: DiffArea,
        path: Option<std::path::PathBuf>,
    },
    /// Add the clicked status path — or its folder, or its extension — to the
    /// repo-root `.gitignore`.
    ///
    /// `path` is the clicked row only. The multi-selection it may stand for is
    /// re-derived when the dialog opens and consumed only on submit, so
    /// cancelling leaves the selection intact.
    AddToGitignorePrompt {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    /// Staging would mark files resolved that still contain conflict markers.
    /// `paths` is the stage request as issued (empty means everything);
    /// `unresolved` is what the user is being warned about.
    ///
    /// `clear_selection` says whether `paths` came out of the status row
    /// selection. The selection is deliberately left intact while this dialog is
    /// up — cancelling must not cost it — so going ahead is what consumes it.
    StageConflictMarkersConfirm {
        repo_id: RepoId,
        paths: Vec<std::path::PathBuf>,
        unresolved: Vec<std::path::PathBuf>,
        clear_selection: bool,
    },
    PullReconcilePrompt {
        repo_id: RepoId,
    },
    PullPicker,
    PushPicker,
    CommitFileSortMenu {
        list: crate::view::rows::FileListId,
    },
    /// Right-click menu of a changed-file list's layout icon.
    FileListLayoutMenu {
        repo_id: RepoId,
        list: crate::view::rows::FileListId,
    },
    /// Right-click menu of a folder row in a file list's tree view.
    FileListFolderMenu {
        repo_id: RepoId,
        list: crate::view::rows::FileListId,
        /// The folder's path; for a folded chain, its deepest segment.
        key: std::sync::Arc<std::path::Path>,
        chain: std::sync::Arc<[std::sync::Arc<std::path::Path>]>,
        collapsed: bool,
        /// Where "Apply changes" takes the folder's files from; `None` for a
        /// list with no change to apply.
        apply_source: Option<gitcomet_core::domain::ApplyChangeSource>,
    },
    /// Confirms discarding every change under a status tree folder.
    DiscardFolderChangesConfirm {
        repo_id: RepoId,
        section: StatusSection,
        folder: std::sync::Arc<std::path::Path>,
    },
    PreviousCommitMessagesMenu {
        repo_id: RepoId,
    },
    RepoTabMenu {
        repo_id: RepoId,
    },
    RepoTabGroupMenu(Arc<RepoGroupClose>),
    CloseRepoGroupConfirm(Arc<RepoGroupClose>),
    AppMenu,
    AddRepoMenu,
    TerminalShutdownConfirm(TerminalShutdownPrompt),
    UnsavedFileEditsConfirm(UnsavedFileEditsPrompt),
    /// A file operation found an item with the same name at its destination.
    FilesystemConflict(FilesystemConflictPrompt),
    DeletePermanentlyConfirm(DeletePermanentlyPrompt),
    /// A file operation would remove or replace items with unsaved edits.
    FilesystemUnsavedEditsConfirm(FilesystemUnsavedEditsPrompt),
    /// Running Git operations or an extension asked before a close.
    CloseGuardConfirm(CloseGuardPrompt),
    /// Deletes were still running at a close; `close_deletes` holds the rows.
    CloseDeletesConfirm,
    TerminalMenu {
        repo_id: RepoId,
        session_seq: u64,
        context: TerminalMenuContext,
    },
    DiffMenu,
    MergetoolSettingsMenu,
    DiffHunkMenu {
        repo_id: RepoId,
        src_ix: usize,
    },
    /// Actions for a web link clicked in the rendered markdown preview or in a
    /// commit message.
    WebLinkMenu {
        url: SharedString,
        /// Exact remote image URL represented by a linked image, but only
        /// while Ask mode is waiting for approval. Ordinary text links and
        /// images under either other policy leave this empty.
        load_remote_image_url: Option<SharedString>,
    },
    /// "Open in GitComet" for a link in the rendered markdown preview whose
    /// destination is a file inside this repository.
    LocalFileLinkMenu {
        repo_id: RepoId,
        source: LocalFileLinkSource,
        /// Repo-relative, with `.`/`..` folded.
        path: std::path::PathBuf,
        /// The working tree has no such file; the entry is shown greyed out.
        missing: bool,
        /// Same Ask-mode carrier as `WebLinkMenu`: a linked badge can only be
        /// approved through its link menu.
        load_remote_image_url: Option<SharedString>,
    },
    /// Actions for a commit id clicked in a commit message or from a commit
    /// card SHA chip.
    CommitShaLinkMenu {
        repo_id: RepoId,
        commit_id: CommitId,
        /// Offers "Edit commit message": the menu of the commit the details
        /// pane shows, not of a parent or a SHA in its message.
        edit_message: bool,
    },
    DiffStructuralMenu {
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
    },
    DiffEditorMenu {
        context_actions: Vec<gitcomet_extension_api::HostedAction>,
        repo_id: Option<RepoId>,
        area: DiffArea,
        path: Option<std::path::PathBuf>,
        hunk_patch: Option<gitcomet_state::msg::ContentBytes>,
        hunks_count: usize,
        lines_patch: Option<gitcomet_state::msg::ContentBytes>,
        discard_lines_patch: Option<gitcomet_state::msg::ContentBytes>,
        lines_count: usize,
        copy_text: Option<String>,
        copy_target: Option<(usize, DiffTextRegion)>,
    },
    ConflictResolverInputRowMenu {
        line_label: SharedString,
        line_target: ResolverPickTarget,
        chunk_label: SharedString,
        chunk_target: ResolverPickTarget,
    },
    ConflictResolverChunkMenu {
        conflict_ix: usize,
        has_base: bool,
        is_three_way: bool,
        selected_choices: Vec<conflict_resolver::ConflictChoice>,
        output_line_ix: Option<usize>,
        /// Split: row count of a valid split selection in this block, or
        /// `None` when there is no splittable selection (hides the entry).
        split_selection_rows: Option<usize>,
        /// Revision-bound target for joining this chunk with its previous
        /// neighbour, when one exists.
        join_previous_region: Option<ConflictResolverJoinTarget>,
        /// Revision-bound target for joining this chunk with its next
        /// neighbour, when one exists.
        join_next_region: Option<ConflictResolverJoinTarget>,
        /// kdiff3 manual diff help: how many source columns carry a pending
        /// alignment mark. Zero hides the "align" entry.
        alignment_marked_columns: usize,
        /// Whether this file already has pinned alignments to clear.
        has_manual_alignments: bool,
        /// Whether the merged output is the untouched worktree payload rather
        /// than our projection. Every resolution action refuses to run in that
        /// state, so the entries grey out instead of silently doing nothing —
        /// the toolbar already gates the same picks this way.
        output_is_protected: bool,
    },
    ConflictResolverOutputMenu {
        cursor_line: usize,
        selected_text: Option<String>,
        has_source_a: bool,
        has_source_b: bool,
        has_source_c: bool,
        is_three_way: bool,
    },
    CommitMenu {
        repo_id: RepoId,
        commit_id: CommitId,
        refs: CommitMenuRefs,
    },
    StatusFileMenu {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    StatusConflictMenu {
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
    },
    BranchMenu {
        repo_id: RepoId,
        target: BranchMenuTarget,
    },
    BranchSectionMenu {
        repo_id: RepoId,
        section: BranchSection,
    },
    /// Menu for a `/`-prefix group row in the branch tree (`feat/`).
    BranchGroupMenu {
        repo_id: RepoId,
        section: BranchSection,
        collapsed: bool,
        /// The owning remote for a remote group; `None` for a local one.
        remote: Option<String>,
        /// Full slash path with no trailing separator (`feat`, `feat/sub`).
        path: String,
    },
    /// Pinned roots that do not fit in the sidebar's sticky pin budget.
    SidebarPinnedOverflow {
        repo_id: RepoId,
        bottom: bool,
    },
    /// Folder toggles for active paths when the sidebar is too short to stack them.
    SidebarAncestorMenu {
        repo_id: RepoId,
        section: BranchSection,
    },
    /// The header menu of a sidebar section that has no menu of its own,
    /// such as one an extension contributes. `section_key` is its header's.
    SidebarSectionMenu {
        repo_id: RepoId,
        section_key: SharedString,
        title: SharedString,
    },
    /// Confirms deleting every branch in a group. Carries the resolved member
    /// list so the dialog names what it is about to remove, rather than
    /// re-deriving it and risking a different answer than the menu showed.
    DeleteBranchesConfirm {
        repo_id: RepoId,
        section: BranchSection,
        remote: Option<String>,
        group_label: String,
        names: Vec<String>,
    },
    ChangeFileMenu {
        repo_id: RepoId,
        target: DiffTarget,
        kind: gitcomet_core::domain::FileStatusKind,
        is_submodule: bool,
    },
    WorktreeFileMenu {
        repo_id: RepoId,
        worktree_path: std::path::PathBuf,
        target: DiffTarget,
    },
    FileBrowserFileMenu {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    FileBrowserFolderMenu {
        repo_id: RepoId,
        path: std::path::PathBuf,
        is_expanded: bool,
    },
    /// The Files tab's cog: which rows the explorer lists.
    ExplorerSettingsMenu {
        repo_id: RepoId,
    },
    BrowseHistoryMenu {
        repo_id: RepoId,
    },
    /// The places Back or Forward leads to, as they were when it opened.
    NavigationMenu {
        forward: bool,
        rows: std::sync::Arc<[super::nav_timeline::NavigationRow]>,
    },
    SubmoduleInnerDiffMenu {
        repo_id: RepoId,
        submodule_repo_path: std::path::PathBuf,
        target: DiffTarget,
    },
    TagMenu {
        repo_id: RepoId,
        commit_id: CommitId,
        name: Option<String>,
    },
    /// The Tags section header's menu.
    TagSectionMenu {
        repo_id: RepoId,
    },
    HistoryBranchFilter {
        repo_id: RepoId,
    },
    HistoryAuthorFilter {
        repo_id: RepoId,
    },
    /// A chip of the file views' status strip.
    TextFormatMenu {
        section: TextFormatMenuSection,
    },
    ChangeTrackingSettings,
    /// The bottom bar's zoom menu for this window.
    UiScalePicker,
    RebaseOntoConfirm {
        repo_id: RepoId,
        onto: String,
    },
    RebaseReword {
        ix: usize,
        original_action: InteractiveRebaseAction,
        original_message: String,
    },
    InteractiveRebaseActionMenu {
        ix: usize,
        can_squash: bool,
        can_drop: bool,
    },
    InteractiveRebaseAutosquashMenu,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RepoPopoverKind {
    RepositoryModeMenu,
    DisableBareModeConfirm,
    Remote(RemotePopoverKind),
    Worktree(WorktreePopoverKind),
    Submodule(SubmodulePopoverKind),
    Annex(AnnexPopoverKind),
    GitFlow(GitFlowPopoverKind),
}

/// Git Flow's dialogs and the badge's menu.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum GitFlowPopoverKind {
    /// Opens on a branch type with a start point and the name typed so far.
    Start {
        type_id: String,
        start_point: String,
        name: String,
    },
    Finish {
        branch: String,
    },
    /// Update a topic branch from its parent.
    Update {
        branch: String,
    },
    /// Integrate a base branch into its parent.
    Integrate {
        branch: String,
    },
    /// Abort the paused command, or discard its unreadable record.
    AbortConfirm,
    /// Undo the last finish in this worktree.
    UndoConfirm,
    NextActionMenu,
}

impl GitFlowPopoverKind {
    /// The Start dialog on `topic`'s start point with `name` typed.
    pub(crate) fn start(topic: &gitcomet_core::git_flow::config::TopicType, name: String) -> Self {
        Self::Start {
            type_id: topic.id.clone(),
            start_point: topic.start_point.clone(),
            name,
        }
    }
}

/// The git-annex sidebar section's menus and its one text prompt.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum AnnexPopoverKind {
    SectionMenu,
    /// Menu for one repository or special remote, by annex UUID.
    RepositoryMenu {
        uuid: String,
    },
    Prompt(AnnexPrompt),
}

/// What the annex prompt asks for. `ForceDrop` is a confirmation without text.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum AnnexPrompt {
    AddSpecialRemote,
    EnableSpecialRemote {
        name: String,
    },
    Describe {
        repository: String,
        current: String,
    },
    Numcopies {
        current: Option<u32>,
    },
    Trust {
        repository: String,
    },
    ForceDrop {
        paths: Vec<std::path::PathBuf>,
    },
    /// Lists `git annex unused` and drops it.
    Unused,
    /// Explains the assistant before starting the webapp.
    Webapp,
}

/// `OpenInBrowserMenu` picks which remote's web page to open when several
/// remotes have one; its rows are rebuilt from the remotes on every render.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RemotePopoverKind {
    AddPrompt,
    EditUrlPrompt { name: String, kind: RemoteUrlKind },
    RemoveConfirm { name: String },
    Menu { name: String },
    DeleteBranchConfirm { remote: String, branch: String },
    OpenInBrowserMenu,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum WorktreePopoverKind {
    SectionMenu,
    Menu {
        path: std::path::PathBuf,
        branch: Option<String>,
    },
    AddPrompt,
    OpenPicker,
    RemovePicker,
    /// The action bar's worktree badge picker: every worktree including the
    /// current one, plus a create row. Distinct from `OpenPicker`, which hides
    /// the current worktree and has no create affordance.
    BadgePicker,
    RemoveConfirm {
        path: std::path::PathBuf,
        branch: Option<String>,
    },
    /// Every worktree a history row's chips stand for, from its "+N" chip.
    CommitMenu {
        commit_id: CommitId,
    },
}

/// The source chosen for a worktree. A remote's display name is not
/// necessarily a revision, especially with custom fetch refspecs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum WorktreeSource {
    Revision(String),
    Remote(gitcomet_core::domain::Upstream),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WorktreeAddPrefill {
    pub(crate) source: WorktreeSource,
    pub(crate) new_branch: String,
    /// Open the worktree in a tab once git has created it.
    pub(crate) open_after: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SubmodulePopoverKind {
    SectionMenu,
    Menu { path: std::path::PathBuf },
    AddPrompt,
    ChangePointerPrompt { path: std::path::PathBuf },
    TrustConfirm,
    OpenPicker,
    RemovePicker,
    RemoveConfirm { path: std::path::PathBuf },
}

impl PopoverKind {
    pub(crate) fn stash_all() -> Self {
        Self::StashPrompt(StashSeed::All)
    }

    pub(crate) fn upstream_picker(repo_id: RepoId, branch: String) -> Self {
        Self::RemoteBranchPicker(RemoteBranchPickerSpec {
            repo_id,
            branch,
            purpose: RemoteBranchPurpose::SetUpstream,
        })
    }

    pub(crate) fn pull_into_current_picker(repo_id: RepoId, branch: String) -> Self {
        Self::RemoteBranchPicker(RemoteBranchPickerSpec {
            repo_id,
            branch,
            purpose: RemoteBranchPurpose::PullIntoCurrent,
        })
    }

    pub(crate) fn remote(repo_id: RepoId, kind: RemotePopoverKind) -> Self {
        Self::Repo {
            repo_id,
            kind: RepoPopoverKind::Remote(kind),
        }
    }

    pub(crate) fn worktree(repo_id: RepoId, kind: WorktreePopoverKind) -> Self {
        Self::Repo {
            repo_id,
            kind: RepoPopoverKind::Worktree(kind),
        }
    }

    pub(crate) fn submodule(repo_id: RepoId, kind: SubmodulePopoverKind) -> Self {
        Self::Repo {
            repo_id,
            kind: RepoPopoverKind::Submodule(kind),
        }
    }

    pub(crate) fn annex(repo_id: RepoId, kind: AnnexPopoverKind) -> Self {
        Self::Repo {
            repo_id,
            kind: RepoPopoverKind::Annex(kind),
        }
    }

    pub(crate) fn git_flow(repo_id: RepoId, kind: GitFlowPopoverKind) -> Self {
        Self::Repo {
            repo_id,
            kind: RepoPopoverKind::GitFlow(kind),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteRow {
    Header(String),
    Branch { remote: String, name: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiffClickKind {
    Line,
    HunkHeader,
    FileHeader,
}

#[derive(Clone, Debug)]
pub(crate) enum PatchSplitRow {
    Raw {
        src_ix: usize,
        click_kind: DiffClickKind,
    },
    Aligned {
        row: FileDiffRow,
        old_src_ix: Option<usize>,
        new_src_ix: Option<usize>,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GitCometViewMode {
    #[default]
    Normal,
    FocusedMergetool,
    FocusedDiff,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InitialRepositoryLaunchMode {
    #[default]
    RestoreSession,
    OpenExplicitly,
}

#[derive(Clone, Debug, Default)]
pub enum WorkspaceBootstrap {
    /// Compatibility path for focused tools and directly-constructed test
    /// views. Normal application windows always choose Empty or Saved.
    #[default]
    LegacySession,
    Empty,
    Saved(Box<gitcomet_state::session::Workspace>),
}

#[derive(Clone, Debug, Default)]
pub struct GitCometViewConfig {
    pub initial_path: Option<std::path::PathBuf>,
    pub initial_repository_launch_mode: InitialRepositoryLaunchMode,
    pub view_mode: GitCometViewMode,
    pub focused_diff: Option<crate::FocusedDiffConfig>,
    pub focused_mergetool: Option<FocusedMergetoolViewConfig>,
    pub focused_mergetool_exit_code: Option<Arc<AtomicI32>>,
    pub startup_crash_report: Option<StartupCrashReport>,
    pub workspace: WorkspaceBootstrap,
}

impl GitCometViewConfig {
    pub fn normal(startup_crash_report: Option<StartupCrashReport>) -> Self {
        Self {
            initial_path: None,
            initial_repository_launch_mode: InitialRepositoryLaunchMode::RestoreSession,
            view_mode: GitCometViewMode::Normal,
            focused_diff: None,
            focused_mergetool: None,
            focused_mergetool_exit_code: None,
            startup_crash_report,
            workspace: WorkspaceBootstrap::LegacySession,
        }
    }

    pub fn normal_with_initial_repository(
        initial_path: std::path::PathBuf,
        startup_crash_report: Option<StartupCrashReport>,
    ) -> Self {
        Self {
            initial_path: Some(initial_path),
            initial_repository_launch_mode: InitialRepositoryLaunchMode::OpenExplicitly,
            view_mode: GitCometViewMode::Normal,
            focused_diff: None,
            focused_mergetool: None,
            focused_mergetool_exit_code: None,
            startup_crash_report,
            workspace: WorkspaceBootstrap::Empty,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartupCrashReport {
    /// Prefilled issue page; empty when the product has no issue tracker.
    pub issue_url: String,
    pub summary: String,
    pub crash_log_path: std::path::PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedMergetoolLabels {
    pub local: String,
    pub remote: String,
    pub base: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedMergetoolViewConfig {
    pub repo_path: std::path::PathBuf,
    pub conflicted_file_path: std::path::PathBuf,
    pub labels: FocusedMergetoolLabels,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FocusedMergetoolBootstrap {
    pub(crate) repo_path: std::path::PathBuf,
    pub(crate) target_path: std::path::PathBuf,
}

impl FocusedMergetoolBootstrap {
    pub(crate) fn from_view_config(config: FocusedMergetoolViewConfig) -> Self {
        let repo_path = normalize_bootstrap_repo_path(config.repo_path);
        let target_path = focused_mergetool_target_path(&repo_path, &config.conflicted_file_path);
        Self {
            repo_path,
            target_path,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FocusedMergetoolBootstrapAction {
    OpenRepo(std::path::PathBuf),
    SetActiveRepo(RepoId),
    SelectConflictDiff {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    LoadConflictFile {
        repo_id: RepoId,
        path: std::path::PathBuf,
    },
    Complete,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct PendingRepoOpen {
    pub(in crate::view) failure_revision: u64,
    /// External drops own their path immediately, but are saved only after validation.
    pub(in crate::view) persist_in_workspace: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeferredRepoBootstrap {
    RestoreSession {
        open_repos: Vec<std::path::PathBuf>,
        active_repo: Option<std::path::PathBuf>,
    },
    OpenRepos(Vec<std::path::PathBuf>),
}

pub(crate) fn normalize_bootstrap_repo_path(path: std::path::PathBuf) -> std::path::PathBuf {
    let path = if path.is_relative() {
        std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("."))
            .join(path)
    } else {
        path
    };
    canonicalize_path(path)
}

pub(crate) fn normalize_bootstrap_target_path(
    repo_path: &std::path::Path,
    target_path: std::path::PathBuf,
) -> std::path::PathBuf {
    if target_path.is_relative() {
        return target_path;
    }

    if let Ok(relative) = target_path.strip_prefix(repo_path) {
        return relative.to_path_buf();
    }

    canonicalize_path(target_path.clone())
        .strip_prefix(repo_path)
        .map(std::path::Path::to_path_buf)
        .unwrap_or(target_path)
}

pub(crate) fn normalize_bootstrap_diff_target(
    repo_path: &std::path::Path,
    target: DiffTarget,
) -> DiffTarget {
    let old_path = target
        .old_file_path()
        .map(|path| normalize_bootstrap_target_path(repo_path, path.to_path_buf()));
    match target {
        DiffTarget::WorkingTree { path, area, .. } => {
            DiffTarget::working_tree(normalize_bootstrap_target_path(repo_path, path), area)
        }
        DiffTarget::Commit {
            commit_id, path, ..
        } => DiffTarget::commit(commit_id, normalize_bootstrap_target_path(repo_path, path)),
        DiffTarget::CommitRange {
            from_commit_id,
            to_commit_id,
            path,
            ..
        } => DiffTarget::commit_range(
            from_commit_id,
            to_commit_id,
            path.map(|path| normalize_bootstrap_target_path(repo_path, path)),
        ),
    }
    .with_old_path(old_path)
}

pub(crate) fn focused_mergetool_target_path(
    repo_path: &std::path::Path,
    conflicted_file_path: &std::path::Path,
) -> std::path::PathBuf {
    if conflicted_file_path.is_relative() {
        return conflicted_file_path.to_path_buf();
    }

    if let Ok(relative) = conflicted_file_path.strip_prefix(repo_path) {
        return relative.to_path_buf();
    }

    conflicted_file_path.to_path_buf()
}

pub(crate) fn canonicalize_path(path: std::path::PathBuf) -> std::path::PathBuf {
    canonicalize_or_original(path)
}

/// A single terminal (one PTY + alacritty + rendered viewport). A repo can hold
/// several of these as tabs.
pub(crate) struct TerminalInstance {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) pty_sender: Option<gitcomet_ui_terminal::PtySender>,
    pub(crate) child_pid: Option<u32>,
    pub(crate) events_rx:
        Option<smol::channel::Receiver<gitcomet_ui_terminal::TerminalBackendEvent>>,
    pub(crate) connected: bool,
    pub(crate) viewport: Entity<TerminalViewportView>,
    pub(crate) session_seq: u64,
    pub(crate) title: String,
    /// What an extension asked to type once the tab first prints: typed
    /// any earlier, it would race the shell's start.
    pub(crate) pending_input: Option<String>,
}

pub(crate) struct RepoTerminalSession {
    pub(crate) workdir: std::path::PathBuf,
    pub(crate) repo_name: String,
    pub(crate) instances: Vec<TerminalInstance>,
    pub(crate) active_index: usize,
}

impl RepoTerminalSession {
    pub(crate) fn active_instance(&self) -> Option<&TerminalInstance> {
        self.instances.get(self.active_index)
    }

    pub(crate) fn instance_by_seq(&self, seq: u64) -> Option<&TerminalInstance> {
        self.instances.iter().find(|i| i.session_seq == seq)
    }

    pub(crate) fn instance_by_seq_mut(&mut self, seq: u64) -> Option<&mut TerminalInstance> {
        self.instances.iter_mut().find(|i| i.session_seq == seq)
    }

    /// Tab index for a stable session sequence. Backend events and delayed
    /// confirmations resolve through this at close time, never by a stored
    /// index that sibling closings may have shifted.
    pub(crate) fn index_by_seq(&self, seq: u64) -> Option<usize> {
        self.instances
            .iter()
            .position(|instance| instance.session_seq == seq)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct TerminalShutdownSummary {
    pub(crate) terminal_count: usize,
    pub(crate) running_command_count: usize,
    pub(crate) repo_names: Vec<String>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum TerminalShutdownAction {
    CloseRepo {
        repo_id: RepoId,
    },
    CloseRepos {
        repo_ids: Vec<RepoId>,
        activate_after: Option<RepoId>,
        approved_group: Option<std::sync::Arc<RepoGroupClose>>,
    },
    MoveRepo {
        repo_id: RepoId,
        path: std::path::PathBuf,
        target_workspace: Option<gitcomet_state::session::WorkspaceId>,
    },
    CloseTerminalForRepo {
        repo_id: RepoId,
    },
    CloseTerminalTab {
        repo_id: RepoId,
        session_seq: u64,
    },
    CloseWindow,
    /// Closes the window (or empties the last one) and forgets its workspace.
    DeleteWorkspace {
        workspace_id: gitcomet_state::session::WorkspaceId,
    },
    QuitApp,
}

/// A close the Git-operation or extension guards asked about. Confirming it
/// performs the close: every earlier guard has already passed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct CloseGuardPrompt {
    pub(in crate::view) action: TerminalShutdownAction,
    pub(in crate::view) reasons: Vec<SharedString>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct TerminalShutdownPrompt {
    pub(in crate::view) action: TerminalShutdownAction,
    pub(in crate::view) summary: TerminalShutdownSummary,
}

/// What the window was about to do when unsaved edits were found.
///
/// Only the two irreversible ones: switching files keeps the buffer, so it
/// needs no prompt.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum UnsavedFileEditsAction {
    /// Carries the window that asked: the retry can run seconds later, after a
    /// slow write drains, by which time "the active window" may be another one.
    CloseWindow(gpui::WindowId),
    DeleteWorkspace {
        window_id: gpui::WindowId,
        workspace_id: gitcomet_state::session::WorkspaceId,
    },
    QuitApp,
    MoveRepo {
        window_id: gpui::WindowId,
        repo_id: RepoId,
        path: std::path::PathBuf,
        target_workspace: Option<gitcomet_state::session::WorkspaceId>,
    },
}

impl UnsavedFileEditsAction {
    /// A move only concerns its own repository's buffers.
    pub(in crate::view) fn moving_repo(&self) -> Option<RepoId> {
        match self {
            Self::MoveRepo { repo_id, .. } => Some(*repo_id),
            Self::CloseWindow(_) | Self::DeleteWorkspace { .. } | Self::QuitApp => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct UnsavedFileEditsPrompt {
    pub(in crate::view) action: UnsavedFileEditsAction,
    /// Buffers were discarded, but a move still needs outstanding writes to finish.
    pub(in crate::view) waiting_for_writes: bool,
    /// Display labels, repo-qualified when the list spans more than one repo.
    pub(in crate::view) files: Vec<SharedString>,
}

/// Display data for a filesystem dialog; the request it answers stays in the
/// root view, keyed by `prompt_id`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct FilesystemConflictPrompt {
    pub(in crate::view) prompt_id: u64,
    pub(in crate::view) destination: std::path::PathBuf,
    pub(in crate::view) can_merge: bool,
    /// Other queued collisions of the same operation when the dialog opened.
    pub(in crate::view) remaining: usize,
    /// A folder merge is running; more collisions may follow one by one.
    pub(in crate::view) in_directory_merge: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct DeletePermanentlyPrompt {
    pub(in crate::view) prompt_id: u64,
    pub(in crate::view) names: Vec<SharedString>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct FilesystemUnsavedEditsPrompt {
    pub(in crate::view) prompt_id: u64,
    pub(in crate::view) files: Vec<SharedString>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum FilesystemUnsavedEditsChoice {
    Cancel,
    Save,
    Discard,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TerminalPanelResizeState {
    pub(crate) start_y: Pixels,
    pub(crate) start_height: Pixels,
}

/// Which content the bottom panel currently shows for a repository, when more
/// than one of its panels (terminal, reflog, …) is open at once. A tab strip
/// only appears once a second panel is available; with just one open, that
/// panel fills the area exactly like before this switcher existed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BottomPanelTab {
    Terminal,
    Reflog,
    /// An extension's panel, by its index in the registry.
    Extension(usize),
}

pub(crate) fn focused_mergetool_bootstrap_action(
    state: &AppState,
    bootstrap: &FocusedMergetoolBootstrap,
) -> Option<FocusedMergetoolBootstrapAction> {
    let Some(repo) = state
        .repos
        .iter()
        .find(|r| r.spec.workdir == bootstrap.repo_path)
    else {
        return Some(FocusedMergetoolBootstrapAction::OpenRepo(
            bootstrap.repo_path.clone(),
        ));
    };

    if state.active_repo != Some(repo.id) {
        return Some(FocusedMergetoolBootstrapAction::SetActiveRepo(repo.id));
    }

    if !matches!(repo.open, Loadable::Ready(())) {
        return None;
    }

    let target = DiffTarget::working_tree(bootstrap.target_path.clone(), DiffArea::Unstaged);
    if repo.diff_state.diff_target.as_ref() != Some(&target) {
        return Some(FocusedMergetoolBootstrapAction::SelectConflictDiff {
            repo_id: repo.id,
            path: bootstrap.target_path.clone(),
        });
    }

    let has_conflict_file_target =
        repo.conflict_state.conflict_file_path.as_ref() == Some(&bootstrap.target_path);
    if !has_conflict_file_target || matches!(repo.conflict_state.conflict_file, Loadable::NotLoaded)
    {
        return Some(FocusedMergetoolBootstrapAction::LoadConflictFile {
            repo_id: repo.id,
            path: bootstrap.target_path.clone(),
        });
    }

    Some(FocusedMergetoolBootstrapAction::Complete)
}

pub(crate) fn renders_full_chrome(view_mode: GitCometViewMode) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
}

pub(crate) fn show_diff_file_navigation(view_mode: GitCometViewMode) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
}

pub(crate) fn show_titlebar_repo_tabs(view_mode: GitCometViewMode) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
}

pub(crate) fn command_palette_available(view_mode: GitCometViewMode) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
}

pub(crate) fn should_seed_initial_repository_from_session(
    view_mode: GitCometViewMode,
    initial_path: Option<&std::path::Path>,
    initial_repository_launch_mode: InitialRepositoryLaunchMode,
    has_saved_open_repos: bool,
) -> bool {
    matches!(view_mode, GitCometViewMode::Normal)
        && initial_path.is_some()
        && (matches!(
            initial_repository_launch_mode,
            InitialRepositoryLaunchMode::OpenExplicitly
        ) || has_saved_open_repos)
}

pub(crate) fn repository_entry_interstitial_active(
    view_mode: GitCometViewMode,
    has_repo_tabs: bool,
) -> bool {
    matches!(view_mode, GitCometViewMode::Normal) && !has_repo_tabs
}

pub(crate) fn should_show_startup_repository_loading_screen(
    view_mode: GitCometViewMode,
    has_repo_tabs: bool,
    startup_repo_bootstrap_pending: bool,
) -> bool {
    repository_entry_interstitial_active(view_mode, has_repo_tabs) && startup_repo_bootstrap_pending
}

pub(crate) fn should_show_home_screen(
    view_mode: GitCometViewMode,
    has_repo_tabs: bool,
    startup_repo_bootstrap_pending: bool,
) -> bool {
    repository_entry_interstitial_active(view_mode, has_repo_tabs)
        && !startup_repo_bootstrap_pending
}

pub(crate) fn titlebar_repo_tab_actions_enabled(
    view_mode: GitCometViewMode,
    has_repo_tabs: bool,
) -> bool {
    !repository_entry_interstitial_active(view_mode, has_repo_tabs)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum ThemeMode {
    #[default]
    Automatic,
    Named(String),
}

impl ThemeMode {
    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Automatic => "automatic",
            Self::Named(key) => key,
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        Self::parse_key(raw, crate::theme::has_theme_key)
    }

    /// [`Self::from_key`] against an already-read theme list.
    pub(crate) fn from_catalog_key(raw: &str, themes: &crate::theme::ThemeCatalog) -> Option<Self> {
        Self::parse_key(raw, |key| themes.get(key).is_some())
    }

    fn parse_key(raw: &str, known: impl FnOnce(&str) -> bool) -> Option<Self> {
        match raw {
            "automatic" => Some(Self::Automatic),
            "light" => Some(Self::Named(
                crate::theme::DEFAULT_LIGHT_THEME_KEY.to_string(),
            )),
            "dark" => Some(Self::Named(
                crate::theme::DEFAULT_DARK_THEME_KEY.to_string(),
            )),
            _ if known(raw) => Some(Self::Named(raw.to_string())),
            _ => None,
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Automatic => "Automatic".to_string(),
            Self::Named(key) => crate::theme::theme_label(key).unwrap_or_else(|| key.clone()),
        }
    }

    /// [`Self::label`] against an already-read theme list.
    pub(crate) fn catalog_label(&self, themes: &crate::theme::ThemeCatalog) -> String {
        match self {
            Self::Automatic => "Automatic".to_string(),
            Self::Named(key) => themes
                .get(key)
                .map_or_else(|| key.clone(), |option| option.label.clone()),
        }
    }

    pub(crate) fn resolve_theme(&self, appearance: gpui::WindowAppearance) -> AppTheme {
        match self {
            Self::Automatic => AppTheme::default_for_window_appearance(appearance),
            Self::Named(key) => crate::theme::AppTheme::from_key(key)
                .unwrap_or_else(|| AppTheme::default_for_window_appearance(appearance)),
        }
    }

    pub(crate) const fn is_automatic(&self) -> bool {
        matches!(self, Self::Automatic)
    }
}

/// How a changed-file list arranges its files: flat, under folders, or under
/// group headers. The global default is a persisted preference; each list may
/// override it transiently.
pub(crate) type FileListLayout = crate::kit::components::ListLayout;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ChangeTrackingView {
    #[default]
    Combined,
    SplitUntracked,
}

impl ChangeTrackingView {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Combined => "combined",
            Self::SplitUntracked => "split_untracked",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "combined" => Some(Self::Combined),
            "split_untracked" => Some(Self::SplitUntracked),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Combined => "Combined with Unstaged",
            Self::SplitUntracked => "Separate section",
        }
    }

    pub(crate) const fn menu_label(self) -> &'static str {
        match self {
            Self::Combined => "Combine with Unstaged",
            Self::SplitUntracked => "Show separate Untracked block",
        }
    }

    pub(crate) const fn settings_label(self) -> &'static str {
        match self {
            Self::Combined => "Combined",
            Self::SplitUntracked => "Separate section",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum DiffScrollSync {
    Vertical,
    Horizontal,
    None,
    #[default]
    Both,
}

impl DiffScrollSync {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
            Self::None => "none",
            Self::Both => "both",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "vertical" => Some(Self::Vertical),
            "horizontal" => Some(Self::Horizontal),
            "none" => Some(Self::None),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Vertical => "Vertical",
            Self::Horizontal => "Horizontal",
            Self::None => "None",
            Self::Both => "Both",
        }
    }

    pub(crate) const fn includes_vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }

    pub(crate) const fn includes_horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum DiffContentMode {
    #[default]
    Full,
    Collapsed,
}

impl DiffContentMode {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Full => "content",
            Self::Collapsed => "changed_lines_only",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "content" => Some(Self::Full),
            "changed_lines_only" => Some(Self::Collapsed),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Collapsed => "Collapsed",
        }
    }

    pub(crate) const fn settings_label(self) -> &'static str {
        self.label()
    }
}

/// Where an open diff sits relative to History.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum DiffPlacement {
    /// The diff replaces History.
    #[default]
    FullScreen,
    /// The diff above History.
    SplitAbove,
    /// The diff below History.
    SplitBelow,
    Side(session::SidePanelPlacement),
    /// The diff in a window of its own; the main window keeps History.
    ExternalWindow,
}

impl DiffPlacement {
    /// What the menu lists and a saved key may name.
    pub(crate) const ALL: [Self; 8] = [
        Self::FullScreen,
        Self::SplitAbove,
        Self::SplitBelow,
        Self::Side(session::SidePanelPlacement::SplitLeft),
        Self::Side(session::SidePanelPlacement::SplitRight),
        Self::Side(session::SidePanelPlacement::LeftEdge),
        Self::Side(session::SidePanelPlacement::RightEdge),
        Self::ExternalWindow,
    ];

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::FullScreen => "full_screen",
            Self::SplitAbove => "split_above",
            Self::SplitBelow => "split_below",
            Self::Side(session::SidePanelPlacement::SplitLeft) => "split_left",
            Self::Side(session::SidePanelPlacement::SplitRight) => "split_right",
            Self::Side(session::SidePanelPlacement::LeftEdge) => "left_edge",
            Self::Side(session::SidePanelPlacement::RightEdge) => "right_edge",
            Self::ExternalWindow => "external_window",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|placement| placement.key() == raw)
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FullScreen => "Full screen",
            Self::SplitAbove => "Split above",
            Self::SplitBelow => "Split below",
            Self::Side(session::SidePanelPlacement::SplitLeft) => "Split left",
            Self::Side(session::SidePanelPlacement::SplitRight) => "Split right",
            Self::Side(session::SidePanelPlacement::LeftEdge) => "Left edge",
            Self::Side(session::SidePanelPlacement::RightEdge) => "Right edge",
            Self::ExternalWindow => "External window",
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::FullScreen => "icons/panel_full.svg",
            Self::SplitAbove => "icons/panel_bottom.svg",
            Self::SplitBelow => "icons/panel_top.svg",
            Self::Side(session::SidePanelPlacement::SplitLeft) => "icons/panel_split_left.svg",
            Self::Side(session::SidePanelPlacement::SplitRight) => "icons/panel_split_right.svg",
            Self::Side(session::SidePanelPlacement::LeftEdge) => "icons/side_panel_left.svg",
            Self::Side(session::SidePanelPlacement::RightEdge) => "icons/side_panel_right.svg",
            Self::ExternalWindow => "icons/open_external.svg",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum DiffWhitespaceMode {
    #[default]
    Show,
    Ignore,
}

impl DiffWhitespaceMode {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Ignore => "ignore",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "show" => Some(Self::Show),
            "ignore" => Some(Self::Ignore),
            _ => None,
        }
    }

    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Show => Self::Ignore,
            Self::Ignore => Self::Show,
        }
    }
}

/// Whether the diff viewer counts a change of letter case as a change. It is
/// independent of the search box's match-case option.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum DiffCaseMode {
    #[default]
    Sensitive,
    Ignore,
}

impl DiffCaseMode {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Sensitive => "sensitive",
            Self::Ignore => "ignore",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "sensitive" => Some(Self::Sensitive),
            "ignore" => Some(Self::Ignore),
            _ => None,
        }
    }

    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Sensitive => Self::Ignore,
            Self::Ignore => Self::Sensitive,
        }
    }
}

/// Whether the diff viewer counts text that was only laid out again (lines
/// split or joined between tokens, blank lines) as a change (#883).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum DiffLayoutMode {
    #[default]
    Exact,
    Ignore,
}

impl DiffLayoutMode {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Ignore => "ignore",
        }
    }

    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "exact" => Some(Self::Exact),
            "ignore" => Some(Self::Ignore),
            _ => None,
        }
    }

    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Exact => Self::Ignore,
            Self::Ignore => Self::Exact,
        }
    }
}

/// What the diff viewer leaves out when it decides which rows show as
/// changed. It shapes the displayed comparison only: the row plan, the text
/// and the patches Git operations use stay exact.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) struct DiffComparison {
    pub(crate) whitespace: DiffWhitespaceMode,
    pub(crate) case: DiffCaseMode,
    pub(crate) layout: DiffLayoutMode,
}

impl From<DiffWhitespaceMode> for DiffComparison {
    fn from(whitespace: DiffWhitespaceMode) -> Self {
        Self {
            whitespace,
            case: DiffCaseMode::Sensitive,
            layout: DiffLayoutMode::Exact,
        }
    }
}

impl PopoverKind {
    pub(in crate::view) fn survives_gate(&self) -> bool {
        matches!(
            self,
            Self::Hosted { .. } | Self::AppMenu | Self::ErrorDetails { .. }
        ) || crate::view::panels::popover::popover_is_close_confirmation(self)
    }
}
