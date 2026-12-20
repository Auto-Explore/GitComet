use super::*;
use crate::view::shell_policy::{ActionDisposition, ShellAction, ShellPolicy, action_disposition};
use gitcomet_core::domain::{FileSource, WORKING_TREE_REQUIRED_MESSAGE};
use gitcomet_core::process::GitExecutableAvailability;

/// The diff reads this repository's working tree.
fn reads_own_working_tree(target: &DiffTarget) -> bool {
    match target {
        DiffTarget::WorkingTree { worktree: None, .. }
        | DiffTarget::CommitRange {
            to_commit_id: None, ..
        } => true,
        DiffTarget::WorkingTree {
            worktree: Some(_), ..
        }
        | DiffTarget::Commit { .. }
        | DiffTarget::CommitRange {
            to_commit_id: Some(_),
            ..
        } => false,
    }
}

fn reads_working_tree_file(source: &FileSource) -> bool {
    match source {
        FileSource::WorkingDirectory => true,
        FileSource::Commit(_) | FileSource::Branch(_) => false,
    }
}

impl PopoverKind {
    pub(in crate::view) fn working_tree_repository(
        &self,
        active: Option<RepoId>,
    ) -> Option<RepoId> {
        match self {
            Self::CheckoutRemoteBranchPrompt { repo_id, .. }
            | Self::CommitPrompt { repo_id }
            | Self::StashDropConfirm { repo_id, .. }
            | Self::StashPickerPrompt { repo_id, .. }
            | Self::StashBranchPrompt { repo_id, .. }
            | Self::CherryPickCommitConfirm { repo_id, .. }
            | Self::InteractiveCherryPickConfirm { repo_id, .. }
            | Self::RevertCommitConfirm { repo_id, .. }
            | Self::ApplyFileChangeConfirm { repo_id, .. }
            | Self::MergeCommitConfirm { repo_id, .. }
            | Self::MergeAbortConfirm { repo_id }
            | Self::TrashFilesConfirm { repo_id, .. }
            | Self::DiscardChangesConfirm { repo_id, .. }
            | Self::AddToGitignorePrompt { repo_id, .. }
            | Self::StageConflictMarkersConfirm { repo_id, .. }
            | Self::PullReconcilePrompt { repo_id, .. }
            | Self::DiscardFolderChangesConfirm { repo_id, .. }
            | Self::RebaseOntoConfirm { repo_id, .. } => Some(*repo_id),
            Self::BranchPicker {
                purpose: BranchPickerPurpose::Checkout | BranchPickerPurpose::RebaseOnto,
            }
            | Self::RebaseReword { .. } => active,
            Self::RemoteBranchPicker(picker) => match picker.purpose {
                RemoteBranchPurpose::SetUpstream => None,
                RemoteBranchPurpose::PullIntoCurrent => Some(picker.repo_id),
            },
            Self::StashPrompt(seed) => seed.repository(active),
            Self::ResetPrompt { repo_id, mode, .. } => match mode {
                ResetMode::Soft => None,
                ResetMode::Mixed | ResetMode::Hard => Some(*repo_id),
            },
            Self::BranchExistsPrompt {
                repo_id, operation, ..
            } => match operation {
                BranchExistsPromptOperation::CreateBranch
                | BranchExistsPromptOperation::CheckoutRemoteBranch { .. } => Some(*repo_id),
                BranchExistsPromptOperation::RenameBranch { .. } => None,
            },
            Self::Repo { repo_id, kind } => {
                repo_popover_needs_working_tree(kind).then_some(*repo_id)
            }
            Self::Hosted { .. }
            | Self::HookActivity { .. }
            | Self::ErrorDetails { .. }
            | Self::KeyboardShortcuts
            | Self::RepoPicker { .. }
            | Self::BranchPicker {
                purpose:
                    BranchPickerPurpose::Delete
                    | BranchPickerPurpose::FastForward
                    | BranchPickerPurpose::Push,
            }
            | Self::CreateBranchFromRefPrompt { .. }
            | Self::RenameBranchPrompt { .. }
            | Self::FileHistoryFilePicker { .. }
            | Self::StashMenu { .. }
            | Self::StashSectionMenu { .. }
            | Self::TagSectionMenu { .. }
            | Self::CloneRepo
            | Self::SquashPrompt { .. }
            | Self::CreateTagPrompt { .. }
            | Self::ReflogEntryMenu { .. }
            | Self::FileHistoryCommitMenu { .. }
            | Self::PushSetUpstreamPrompt { .. }
            | Self::ForcePushConfirm { .. }
            | Self::UnpushedSubmodulesConfirm(_)
            | Self::LinkedPushConfirm(_)
            | Self::SubmoduleCheckoutConfirm(_)
            | Self::SubmoduleLeaveBehindConfirm(_)
            | Self::PullPicker
            | Self::PushPicker
            | Self::CommitFileSortMenu { .. }
            | Self::FileListLayoutMenu { .. }
            | Self::FileListFolderMenu { .. }
            | Self::PreviousCommitMessagesMenu { .. }
            | Self::RepoTabMenu { .. }
            | Self::RepoTabGroupMenu(_)
            | Self::CloseRepoGroupConfirm(_)
            | Self::AppMenu
            | Self::AddRepoMenu
            | Self::TerminalShutdownConfirm(_)
            | Self::UnsavedFileEditsConfirm(_)
            | Self::FilesystemConflict(_)
            | Self::DeletePermanentlyConfirm(_)
            | Self::FilesystemUnsavedEditsConfirm(_)
            | Self::CloseGuardConfirm(_)
            | Self::CloseDeletesConfirm
            | Self::TerminalMenu { .. }
            | Self::DiffMenu
            | Self::MergetoolSettingsMenu
            | Self::DiffHunkMenu { .. }
            | Self::WebLinkMenu { .. }
            | Self::LocalFileLinkMenu { .. }
            | Self::CommitShaLinkMenu { .. }
            | Self::DiffStructuralMenu { .. }
            | Self::DiffEditorMenu { .. }
            | Self::ConflictResolverInputRowMenu { .. }
            | Self::ConflictResolverChunkMenu { .. }
            | Self::ConflictResolverOutputMenu { .. }
            | Self::CommitMenu { .. }
            | Self::StatusFileMenu { .. }
            | Self::StatusConflictMenu { .. }
            | Self::BranchMenu { .. }
            | Self::BranchSectionMenu { .. }
            | Self::BranchGroupMenu { .. }
            | Self::SidebarPinnedOverflow { .. }
            | Self::SidebarAncestorMenu { .. }
            | Self::SidebarSectionMenu { .. }
            | Self::DeleteBranchesConfirm { .. }
            | Self::ChangeFileMenu { .. }
            | Self::WorktreeFileMenu { .. }
            | Self::FileBrowserFileMenu { .. }
            | Self::FileBrowserFolderMenu { .. }
            | Self::ExplorerSettingsMenu { .. }
            | Self::BrowseHistoryMenu { .. }
            | Self::SubmoduleInnerDiffMenu { .. }
            | Self::TagMenu { .. }
            | Self::HistoryBranchFilter { .. }
            | Self::HistoryAuthorFilter { .. }
            | Self::TextFormatMenu { .. }
            | Self::ChangeTrackingSettings
            | Self::UiScalePicker
            | Self::InteractiveRebaseActionMenu { .. }
            | Self::NavigationMenu { .. }
            | Self::InteractiveRebaseAutosquashMenu => None,
        }
    }
}

impl PopoverHost {
    pub(super) fn popover_unavailable_reason(&self, kind: &PopoverKind) -> Option<&'static str> {
        if let Some(reason) = self.stash_prompt_reason(kind) {
            return Some(reason);
        }
        let repo_id = kind.working_tree_repository(self.active_repo_id())?;
        self.repository_is_bare(repo_id)
            .then_some(WORKING_TREE_REQUIRED_MESSAGE)
    }

    pub(super) fn explain_unavailable(&self, message: &'static str, cx: &mut gpui::Context<Self>) {
        let root = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root.request(
                RootRequest::Toast(components::ToastKind::Warning, message.to_owned()),
                None,
                cx,
            );
        });
    }

    pub(super) fn close_working_tree_prompt_in_bare_mode(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(repo_id) = self
            .popover
            .as_ref()
            .and_then(|kind| kind.working_tree_repository(self.active_repo_id()))
        else {
            return;
        };
        if self.repository_is_bare(repo_id) {
            self.close_popover(cx);
            self.explain_unavailable(WORKING_TREE_REQUIRED_MESSAGE, cx);
        }
    }

    fn app_menu_working_tree_repository(&self, action: &AppMenuAction) -> Option<RepoId> {
        match action {
            AppMenuAction::ApplyPatch { repo_id } => *repo_id,
            AppMenuAction::ExtensionCommand { id } => self
                .extension_app_menu
                .iter()
                .find(|entry| entry.id == *id)
                .filter(|entry| entry.repository_requirement.needs_working_tree())
                .and(self.active_repo_id()),
            AppMenuAction::Command(_)
            | AppMenuAction::CommandPalette
            | AppMenuAction::LocateFileInExplorer
            | AppMenuAction::OpenRemoteInBrowser
            | AppMenuAction::Settings
            | AppMenuAction::RepositorySettings { .. }
            | AppMenuAction::OpenWorkspace
            | AppMenuAction::ZoomIn
            | AppMenuAction::ZoomOut
            | AppMenuAction::ResetZoom
            | AppMenuAction::OpenInCodeEditor { .. }
            | AppMenuAction::CheckForUpdates
            | AppMenuAction::ShowReflog { .. }
            | AppMenuAction::Quit
            | AppMenuAction::CloseWindow => None,
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            AppMenuAction::InstallDesktopIntegration => None,
        }
    }

    /// Why this window cannot open, clone or create a repository now.
    pub(in crate::view) fn repository_entry_blocked_reason(&self) -> Option<&'static str> {
        let git = &self.state.git_runtime;
        let policy = ShellPolicy {
            gated: self.window_gated,
            repository_window: self.root_view_mode == GitCometViewMode::Normal,
            git_available: git.is_available(),
            has_repository: self.active_repo_id().is_some(),
        };
        match action_disposition(policy, ShellAction::RepositoryEntry) {
            ActionDisposition::Allow => None,
            ActionDisposition::Block => Some(match git.availability {
                GitExecutableAvailability::Unavailable { .. } => {
                    "Choose a Git executable in Global Settings first."
                }
                GitExecutableAvailability::Checking => "Checking Git. Try again in a moment.",
                GitExecutableAvailability::Available { .. } => {
                    "Finish what this window asks for first."
                }
            }),
        }
    }

    pub(in crate::view) fn bare_action_reason(
        &self,
        action: &ContextMenuAction,
    ) -> Option<&'static str> {
        let repo_id = match action {
            ContextMenuAction::Explorer { repo_id, .. }
            | ContextMenuAction::SelectConflictDiff { repo_id, .. }
            | ContextMenuAction::OpenFile { repo_id, .. }
            | ContextMenuAction::OpenFileLocation { repo_id, .. }
            | ContextMenuAction::EditFile { repo_id, .. }
            | ContextMenuAction::DiscardFileEdits { repo_id, .. }
            | ContextMenuAction::CompareWithWorkingTree { repo_id, .. }
            | ContextMenuAction::CheckoutCommit { repo_id, .. }
            | ContextMenuAction::CherryPickCommit { repo_id, .. }
            | ContextMenuAction::Shelf(ShelfMenuAction::Unshelve { repo_id, .. })
            | ContextMenuAction::RevertCommit { repo_id, .. }
            | ContextMenuAction::EditCommitMessage { repo_id, .. }
            | ContextMenuAction::StageStatusFolder { repo_id, .. }
            | ContextMenuAction::ApplyFileChange { repo_id, .. }
            | ContextMenuAction::CheckoutBranch { repo_id, .. }
            | ContextMenuAction::StageSelectionOrPath { repo_id, .. }
            | ContextMenuAction::UnstageSelectionOrPath { repo_id, .. }
            | ContextMenuAction::DiscardWorktreeChangesSelectionOrPath { repo_id, .. }
            | ContextMenuAction::AddExplorerToGitignore { repo_id, .. }
            | ContextMenuAction::AddToGitignoreSelectionOrPath { repo_id, .. }
            | ContextMenuAction::CheckoutConflictSideSelectionOrPath { repo_id, .. }
            | ContextMenuAction::LaunchMergetool { repo_id, .. }
            | ContextMenuAction::UpdateSubmodules { repo_id }
            | ContextMenuAction::LoadSubmodule { repo_id, .. }
            | ContextMenuAction::UpdateSubmoduleToRecorded { repo_id, .. }
            | ContextMenuAction::PullBranch { repo_id, .. }
            | ContextMenuAction::MergeRef { repo_id, .. }
            | ContextMenuAction::SquashRef { repo_id, .. }
            | ContextMenuAction::LoadInteractiveRebaseSetup { repo_id, .. }
            | ContextMenuAction::OpenInteractiveCherryPickSetup { repo_id, .. }
            | ContextMenuAction::ApplyIndexPatch { repo_id, .. }
            | ContextMenuAction::ApplyWorktreePatch { repo_id, .. }
            | ContextMenuAction::StageHunk { repo_id, .. }
            | ContextMenuAction::UnstageHunk { repo_id, .. }
            | ContextMenuAction::GitFlow { repo_id, .. } => Some(*repo_id),
            ContextMenuAction::SelectDiff { repo_id, target }
            | ContextMenuAction::LaunchDifftool { repo_id, target, .. } => {
                reads_own_working_tree(target).then_some(*repo_id)
            }
            ContextMenuAction::OpenFileContent {
                repo_id, source, ..
            } => reads_working_tree_file(source).then_some(*repo_id),
            ContextMenuAction::RunLargeFileCommand { repo_id, command } => {
                command.repository_requirement().needs_working_tree().then_some(*repo_id)
            }
            ContextMenuAction::Stash { repo_id, .. } => return self.stash_repository(*repo_id).err(),
            ContextMenuAction::OpenPopover { kind } => return self.popover_unavailable_reason(kind),
            ContextMenuAction::RunExtensionCommand { id, repo_id } => self
                .extension_repo_tab_menu
                .iter()
                .find(|entry| entry.id == *id)
                .filter(|entry| entry.repository_requirement.needs_working_tree())
                .map(|_| *repo_id),
            // An extension entry needs nothing of the working tree to run;
            // the extension checks what it goes on to do.
            ContextMenuAction::RunRefMenuItem { .. } => None,
            ContextMenuAction::AppMenu(action) => self.app_menu_working_tree_repository(action),
            ContextMenuAction::AddGitattributesRule { .. }
            | ContextMenuAction::UseCommitMessage { .. }
            | ContextMenuAction::SetInteractiveRebaseAction { .. }
            | ContextMenuAction::SetInteractiveRebaseAutosquashMode { .. }
            | ContextMenuAction::ConflictResolverPick { .. }
            | ContextMenuAction::ConflictResolverUnresolve { .. }
            | ContextMenuAction::ConflictResolverSplitSelection
            | ContextMenuAction::ConflictResolverAlignManually
            | ContextMenuAction::ConflictResolverClearManualAlignments
            | ContextMenuAction::ConflictResolverJoinRegions { .. }
            | ContextMenuAction::ConflictResolverOutputCut { .. }
            | ContextMenuAction::ConflictResolverOutputPaste => self.active_repo_id(),
            ContextMenuAction::PreviewDisableBareMode { .. }
            | ContextMenuAction::NavigateTo { .. }
            | ContextMenuAction::Hosted(_)
            | ContextMenuAction::SetImageSampling(_)
            | ContextMenuAction::ImageZoom { .. }
            | ContextMenuAction::SetTextEncoding { .. }
            | ContextMenuAction::ConvertLineEndings { .. }
            | ContextMenuAction::SaveWithEncoding { .. }
            | ContextMenuAction::SetTabSize { .. }
            | ContextMenuAction::ToggleHistoryRefGroup { .. }
            | ContextMenuAction::AddRepoMenu(_)
            | ContextMenuAction::OpenWorktreeDiff { .. }
            | ContextMenuAction::OpenWorktreeFile { .. }
            | ContextMenuAction::OpenWorktreeFileLocation { .. }
            | ContextMenuAction::OpenRepositoryLocation { .. }
            | ContextMenuAction::OpenInCodeEditor { .. }
            | ContextMenuAction::ToggleFileBrowserDir { .. }
            | ContextMenuAction::SetSidebarCollapseKey { .. }
            | ContextMenuAction::HideSidebarSection { .. }
            | ContextMenuAction::SetBranchGroupCollapsedRecursive { .. }
            | ContextMenuAction::UnpinAllBranches { .. }
            | ContextMenuAction::ConfirmDeleteBranchGroup { .. }
            | ContextMenuAction::SetFileBrowserDirExpandedRecursive { .. }
            | ContextMenuAction::RevealHistoryCommit { .. }
            | ContextMenuAction::ShowFileChangesAtCommit { .. }
            | ContextMenuAction::OpenFileAtCommit { .. }
            | ContextMenuAction::OpenFileAtCommitParent { .. }
            | ContextMenuAction::BrowseRepositoryAtCommit { .. }
            | ContextMenuAction::ResetBrowseToLive { .. }
            | ContextMenuAction::OpenRepo { .. }
            | ContextMenuAction::OpenWorktreeAddPrompt { .. }
            | ContextMenuAction::ActivateRepo { .. }
            | ContextMenuAction::CloseRepo { .. }
            | ContextMenuAction::CloseRepos { .. }
            | ContextMenuAction::MoveRepoToWorkspace { .. }
            | ContextMenuAction::ActivateWorkspace { .. }
            | ContextMenuAction::DeleteWorkspace { .. }
            | ContextMenuAction::OpenSettings(_)
            | ContextMenuAction::PinRepository { .. }
            | ContextMenuAction::UnpinRepository { .. }
            | ContextMenuAction::ForgetRecentRepository { .. }
            | ContextMenuAction::OpenSubmoduleDiffInTab { .. }
            | ContextMenuAction::ExportPatch { .. }
            | ContextMenuAction::CopyCommitChanges { .. }
            | ContextMenuAction::CopyCommitMessages { .. }
            | ContextMenuAction::MarkForComparison { .. }
            | ContextMenuAction::CompareWithMarked { .. }
            | ContextMenuAction::CompareWithMergeBase { .. }
            | ContextMenuAction::ClearComparisonMark { .. }
            | ContextMenuAction::SetFileListFolderCollapsed { .. }
            | ContextMenuAction::SquashSelectedCommits { .. }
            | ContextMenuAction::DeleteBranch { .. }
            | ContextMenuAction::ToggleSidebarPin { .. }
            | ContextMenuAction::HistoryFilter(..)
            | ContextMenuAction::SetBranchGroupFocus { .. }
            | ContextMenuAction::SetRemoteHistoryVisibility { .. }
            | ContextMenuAction::SetCommitFileSort { .. }
            | ContextMenuAction::SetFileListLayout { .. }
            | ContextMenuAction::SetDiffViewMode { .. }
            | ContextMenuAction::SetDiffContentMode { .. }
            | ContextMenuAction::SetDiffPlacement { .. }
            | ContextMenuAction::SetDiffWhitespaceMode { .. }
            | ContextMenuAction::SetDiffCaseMode { .. }
            | ContextMenuAction::SetDiffEngineOverride { .. }
            | ContextMenuAction::SetDiffRevealWhitespaceChars { .. }
            | ContextMenuAction::SetDiffWordWrap { .. }
            | ContextMenuAction::SetDiffShowLineNumbers { .. }
            | ContextMenuAction::SetShowMarkerMap { .. }
            | ContextMenuAction::SetItalicComments { .. }
            | ContextMenuAction::SetExplorerVisibility { .. }
            | ContextMenuAction::SetChangeTrackingView { .. }
            | ContextMenuAction::SetUiScale { .. }
            | ContextMenuAction::LoadLfsLocks { .. }
            | ContextMenuAction::FetchAll { .. }
            | ContextMenuAction::FetchRemote { .. }
            | ContextMenuAction::PruneMergedBranches { .. }
            | ContextMenuAction::PruneLocalTags { .. }
            | ContextMenuAction::FetchTags { .. }
            | ContextMenuAction::LoadStashes { .. }
            | ContextMenuAction::Shelf(ShelfMenuAction::Refresh { .. })
            | ContextMenuAction::LoadWorktrees { .. }
            | ContextMenuAction::PushWithTags { .. }
            | ContextMenuAction::Push { .. }
            | ContextMenuAction::OpenFileHistory { .. }
            | ContextMenuAction::SetMergetoolAutoAdvance { .. }
            | ContextMenuAction::ToggleMergetoolCollapseUnchanged
            | ContextMenuAction::SetMergetoolOutputScrollSync { .. }
            | ContextMenuAction::SetMergetoolShowLineNumbers { .. }
            | ContextMenuAction::SetMergetoolThreeWayView { .. }
            | ContextMenuAction::CopyText { .. }
            | ContextMenuAction::CopyCommitSha { .. }
            | ContextMenuAction::LoadRemoteMarkdownImage { .. }
            | ContextMenuAction::OpenWebUrl { .. }
            | ContextMenuAction::CopyDiffSelection { .. }
            | ContextMenuAction::CopyDiffText { .. }
            | ContextMenuAction::TerminalCommand { .. }
            | ContextMenuAction::TerminalOpenExternal { .. }
            | ContextMenuAction::DeleteTag { .. }
            | ContextMenuAction::PushTag { .. }
            | ContextMenuAction::BranchOp { .. }
            | ContextMenuAction::DeleteRemoteTag { .. }
            // `pull_unavailable_reason` covers bare repositories and annex takeover.
            | ContextMenuAction::Pull { .. } => None,
        }?;
        self.repository_is_bare(repo_id)
            .then_some(WORKING_TREE_REQUIRED_MESSAGE)
    }

    pub(super) fn repository_is_bare(&self, repo_id: RepoId) -> bool {
        self.state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .is_some_and(RepoState::is_bare)
    }

    pub(super) fn gate_bare_menu(&self, mut model: ContextMenuModel) -> ContextMenuModel {
        self.gate_bare_entries(&mut model);
        model
    }

    fn gate_bare_entries(&self, model: &mut ContextMenuModel) {
        for item in &mut model.items {
            if let ContextMenuItem::Submenu { menu, .. } = item {
                self.gate_bare_entries(Rc::make_mut(menu));
            }
            if let ContextMenuItem::Entry { label, action, .. } = item
                && let ContextMenuAction::RunLargeFileCommand { repo_id, command } = action.as_ref()
                && self.repository_is_bare(*repo_id)
                && matches!(command,
                    gitcomet_core::large_files::LargeFileCommand::AnnexGet { paths, .. }
                    | gitcomet_core::large_files::LargeFileCommand::AnnexDrop { paths, .. }
                    | gitcomet_core::large_files::LargeFileCommand::AnnexCopy { paths, .. }
                    | gitcomet_core::large_files::LargeFileCommand::AnnexMove { paths, .. } if paths.is_empty())
            {
                *label = format!("{label} (all versions)").into();
            }
            if let ContextMenuItem::Entry {
                disabled_reason,
                action,
                ..
            } = item
                && let Some(reason) = self.bare_action_reason(action)
            {
                *disabled_reason = Some(reason.into());
            }
        }
    }
}

/// Whether the repository popover acts on files in a working tree.
fn repo_popover_needs_working_tree(kind: &RepoPopoverKind) -> bool {
    match kind {
        RepoPopoverKind::Submodule(
            SubmodulePopoverKind::AddPrompt
            | SubmodulePopoverKind::ChangePointerPrompt { .. }
            | SubmodulePopoverKind::TrustConfirm
            | SubmodulePopoverKind::OpenPicker
            | SubmodulePopoverKind::RemovePicker
            | SubmodulePopoverKind::RemoveConfirm { .. },
        ) => true,
        RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(AnnexPrompt::Webapp))
        | RepoPopoverKind::GitFlow(_)
        | RepoPopoverKind::Shelf(ShelfPopoverKind::Shelve | ShelfPopoverKind::Entry { .. }) => true,
        RepoPopoverKind::Shelf(
            ShelfPopoverKind::Menu { .. }
            | ShelfPopoverKind::SectionMenu
            | ShelfPopoverKind::DeleteConfirm { .. },
        ) => false,
        RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(AnnexPrompt::ForceDrop { paths })) => {
            !paths.is_empty()
        }
        RepoPopoverKind::RepositoryModeMenu
        | RepoPopoverKind::DisableBareModeConfirm
        | RepoPopoverKind::Remote(_)
        | RepoPopoverKind::Worktree(_)
        | RepoPopoverKind::Submodule(
            SubmodulePopoverKind::SectionMenu | SubmodulePopoverKind::Menu { .. },
        )
        | RepoPopoverKind::Annex(
            AnnexPopoverKind::SectionMenu
            | AnnexPopoverKind::RepositoryMenu { .. }
            | AnnexPopoverKind::Prompt(
                AnnexPrompt::AddSpecialRemote
                | AnnexPrompt::EnableSpecialRemote { .. }
                | AnnexPrompt::Describe { .. }
                | AnnexPrompt::Numcopies { .. }
                | AnnexPrompt::Trust { .. }
                | AnnexPrompt::Unused,
            ),
        ) => false,
    }
}
