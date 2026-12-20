//! Running a command palette or menu command on the window.

use super::commands::Command;
use super::{
    AnnexPopoverKind, AnnexPrompt, BranchPickerPurpose, CloseWindow, DecreaseUiScale, DiffArea,
    DiffPlacement, DiffViewMode, GitCometView, GitFlowPopoverKind, IncreaseUiScale, Loadable, Msg,
    NewWindow, OpenRepository, PopoverKind, PullMode, PushRequest, RemotePopoverKind, RepoId,
    RepoPopoverKind, ResetUiScale, StashPickerPurpose, SubmodulePopoverKind, ToggleRevealCommit,
    Window, WorktreePopoverKind, command_palette, components, head_branch_has_live_upstream,
    head_is_detached, preference_sync, push_request,
};
use crate::kit::search_keys::OpenActiveViewSearch;
use crate::view::panels::popover::git_flow::availability as git_flow_availability;
use gitcomet_core::large_files::LargeFileCommand;
use gitcomet_state::session;

/// The palette's Git Flow commands, one per palette command.
#[derive(Clone, Copy)]
enum GitFlowCommand {
    SetUp,
    Settings,
    Start,
    NextAction,
    Finish,
    Update,
    Integrate,
    Continue,
    Abort,
    Undo,
}

/// The palette's git-annex commands that run without a dialog, one per
/// palette command, so a new one needs its own arm.
#[derive(Clone, Copy)]
enum AnnexRun {
    Sync,
    Pull,
    Push,
    GetAll,
    Fsck,
    Restage,
    AdjustUnlocked,
    LeaveAdjusted,
    Init,
}

impl GitCometView {
    /// Runs the built-in or extension command with palette id `command_id`.
    pub(super) fn execute_command(
        &mut self,
        command_id: &str,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        match Command::from_id(command_id) {
            Some(command) => self.execute_builtin_command(command, window, cx),
            None => {
                if self.shell_action_allowed(super::shell_policy::ShellAction::Application)
                    && let Some(id) = super::extension_host::command_id_from_palette(command_id)
                {
                    self.run_extension_command(id, cx);
                }
            }
        }
    }

    fn stage_all_from_command(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        let paths: Vec<_> = self
            .active_repo()
            .and_then(|repo| repo.worktree_status_entries())
            .map(|entries| entries.iter().map(|e| e.path.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        if paths.is_empty() {
            return;
        }
        let offer_confirmation = window.is_some();
        let stage = move |this: &mut Self, window: &mut Window, cx: &mut gpui::Context<Self>| {
            crate::view::conflict_markers::check(
                this,
                repo_id,
                paths,
                crate::view::conflict_markers::StageIntent::Command { offer_confirmation },
                window,
                cx,
                move |this, paths, check, window, cx| {
                    if let crate::view::conflict_markers::MarkerCheck::Clear(guard) = check {
                        crate::view::status_actions::stage_checked(
                            &this.store,
                            repo_id,
                            gitcomet_state::msg::StageSelection::Paths(paths.into()),
                            guard,
                        );
                    } else if let crate::view::conflict_markers::MarkerCheck::Marked(unresolved) =
                        check
                        && offer_confirmation
                    {
                        this.open_popover_centered(
                            PopoverKind::StageConflictMarkersConfirm {
                                repo_id,
                                paths,
                                unresolved,
                                clear_selection: false,
                            },
                            window,
                            cx,
                        );
                    }
                },
            );
        };
        if let Some(window) = window {
            stage(self, window, cx);
        } else {
            let window = self.window_handle;
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |view, cx| stage(view, window, cx))
                });
            });
        }
    }

    fn open_git_flow(
        &mut self,
        kind: GitFlowPopoverKind,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let (Some(window), Some(repo_id)) = (window, self.active_repo_id()) {
            self.open_popover_centered(PopoverKind::git_flow(repo_id, kind), window, cx);
        }
    }

    fn git_flow(
        &mut self,
        command: GitFlowCommand,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = match command {
            GitFlowCommand::SetUp | GitFlowCommand::Settings => {
                if let (Some(window), Some(repo)) = (window, self.active_repo()) {
                    let destination = crate::view::settings_window::SettingsDestination::GitFlow(
                        repo.spec.workdir.clone(),
                    );
                    let origin = window.window_handle();
                    cx.defer(move |cx| destination.open(origin, cx));
                }
                return;
            }
            // Start on the type the badge recommends here.
            GitFlowCommand::Start => self
                .active_repo()
                .and_then(git_flow_availability::recommended_start),
            GitFlowCommand::NextAction => Some(GitFlowPopoverKind::NextActionMenu),
            GitFlowCommand::Finish => self
                .active_repo()
                .and_then(git_flow_availability::finishable_branch)
                .map(|branch| GitFlowPopoverKind::Finish {
                    branch: branch.to_owned(),
                }),
            GitFlowCommand::Update => self
                .active_repo()
                .and_then(git_flow_availability::updatable_branch)
                .map(|branch| GitFlowPopoverKind::Update {
                    branch: branch.to_owned(),
                }),
            GitFlowCommand::Integrate => self
                .active_repo()
                .and_then(git_flow_availability::integrable_branch)
                .map(|branch| GitFlowPopoverKind::Integrate {
                    branch: branch.to_owned(),
                }),
            GitFlowCommand::Continue => {
                self.resume_git_flow();
                None
            }
            GitFlowCommand::Abort => Some(GitFlowPopoverKind::AbortConfirm),
            GitFlowCommand::Undo => Some(GitFlowPopoverKind::UndoConfirm),
        };
        if let Some(kind) = kind {
            self.open_git_flow(kind, window, cx);
        }
    }

    /// Continues the paused command, or pushes again when only its push failed.
    fn resume_git_flow(&mut self) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let Some(git_flow_availability::GitFlowPause::Paused {
            resume: Some(resume),
            ..
        }) = git_flow_availability::git_flow_pause(repo)
        else {
            return;
        };
        let repo_id = repo.id;
        self.store.dispatch(Msg::GitFlow(resume.message(repo_id)));
    }

    /// Sends the message for the active repository, if one is open.
    fn dispatch_to_active_repo(&self, message: impl FnOnce(RepoId) -> Msg) {
        if let Some(repo_id) = self.active_repo_id() {
            self.store.dispatch(message(repo_id));
        }
    }

    fn run_large_file_command(&mut self, command: LargeFileCommand) {
        if let Some(repo_id) = self.active_repo_id() {
            self.store
                .dispatch(Msg::RunLargeFileCommand { repo_id, command });
        }
    }

    fn run_annex_command(&mut self, command: AnnexRun) {
        let content = self.state.large_file_settings.annex_sync_content;
        let base = self
            .active_repo()
            .and_then(|repo| repo.annex_adjusted_branch())
            .map(|(base, _)| base.to_string());
        let command = match command {
            AnnexRun::Sync => Some(LargeFileCommand::AnnexSync { content }),
            AnnexRun::Pull => Some(LargeFileCommand::AnnexPull { content }),
            AnnexRun::Push => Some(LargeFileCommand::AnnexPush { content }),
            AnnexRun::GetAll => Some(LargeFileCommand::AnnexGet {
                paths: vec![std::path::PathBuf::from(".")],
                from: None,
            }),
            AnnexRun::Fsck => Some(LargeFileCommand::AnnexFsck),
            AnnexRun::Restage => Some(LargeFileCommand::AnnexRestage),
            AnnexRun::AdjustUnlocked => Some(LargeFileCommand::AnnexAdjust {
                mode: gitcomet_core::large_files::AnnexAdjustMode::Unlock,
            }),
            AnnexRun::LeaveAdjusted => {
                base.map(|base| LargeFileCommand::AnnexLeaveAdjusted { base })
            }
            AnnexRun::Init => Some(LargeFileCommand::AnnexInit),
        };
        if let Some(command) = command {
            self.run_large_file_command(command);
        }
    }

    fn builtin_command_allowed(&mut self, command: Command, cx: &mut gpui::Context<Self>) -> bool {
        let entry = command_palette::COMMANDS
            .iter()
            .find(|entry| entry.id == command.id());
        let action = match command {
            Command::OpenRepository
            | Command::SwitchRepository
            | Command::OpenWorkspace
            | Command::CloneRepository
            | Command::InitializeRepository => super::shell_policy::ShellAction::RepositoryEntry,
            _ if entry.is_some_and(|entry| entry.requires_repo) => {
                super::shell_policy::ShellAction::Repository
            }
            _ => super::shell_policy::ShellAction::Application,
        };
        if !self.shell_action_allowed(action) {
            return false;
        }
        if let Some(entry) = entry
            && let Some(reason) = command_palette::command_unavailable_reason(
                entry,
                &self.command_context(Some(entry.needs), cx),
            )
        {
            self.push_toast(components::ToastKind::Warning, reason.to_owned(), cx);
            return false;
        }
        true
    }

    fn open_branch_picker(
        &mut self,
        purpose: BranchPickerPurpose,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(window) = window {
            self.open_popover_centered(PopoverKind::BranchPicker { purpose }, window, cx);
        }
    }

    fn execute_builtin_command(
        &mut self,
        command: Command,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.builtin_command_allowed(command, cx) {
            return;
        }
        match command {
            Command::KeyboardShortcuts => {
                if let Some(window) = window {
                    // Palette selection is still borrowing the palette view.
                    // Reopen it in help mode after that callback returns.
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.dispatch_action(
                                Box::new(super::command_shortcuts::RunBuiltinCommand {
                                    id: Command::KeyboardShortcuts.id().to_owned(),
                                }),
                                cx,
                            );
                        });
                    });
                }
            }
            Command::NewWindow => cx.defer(|cx| cx.dispatch_action(&NewWindow)),
            Command::OpenSettings => cx.defer(crate::view::open_settings_window),
            Command::Quit => cx.defer(crate::app::quit_app_or_warn),
            Command::MinimizeWindow => cx.defer(|cx| {
                if let Some(win) = cx.active_window() {
                    let _ = win.update(cx, |_root, win, _cx| win.minimize_window());
                }
            }),
            Command::ZoomWindow => cx.defer(|cx| {
                if let Some(win) = cx.active_window() {
                    let _ = win.update(cx, |_root, win, _cx| {
                        crate::kit::window_chrome::toggle_window_zoom(win)
                    });
                }
            }),
            Command::ToggleFullscreen => cx.defer(crate::app::toggle_active_window_fullscreen),
            Command::IncreaseUiScale | Command::DecreaseUiScale | Command::ResetUiScale => {
                let action: Box<dyn gpui::Action> = match command {
                    Command::IncreaseUiScale => Box::new(IncreaseUiScale),
                    Command::DecreaseUiScale => Box::new(DecreaseUiScale),
                    _ => Box::new(ResetUiScale),
                };
                // Zoom is per window: dispatch in the window that ran the command.
                match window {
                    Some(window) => window.dispatch_action(action, cx),
                    None => cx.defer(move |cx| cx.dispatch_action(action.as_ref())),
                }
            }
            Command::CloseWindow => cx.defer(|cx| cx.dispatch_action(&CloseWindow)),
            Command::LocateFileInExplorer => self.locate_open_file_in_explorer(cx),
            Command::OpenRepository => cx.defer(|cx| cx.dispatch_action(&OpenRepository)),
            Command::SwitchRepository => {
                if let Some(window) = window {
                    self.open_repository_switcher_centered(window, cx);
                }
            }
            Command::OpenWorkspace => {
                if let Some(window) = window {
                    self.open_workspace_picker_centered(window, cx);
                }
            }
            Command::CloneRepository => {
                if let Some(window) = window {
                    self.open_popover_centered(PopoverKind::CloneRepo, window, cx);
                }
            }
            Command::CloseRepoTab => {
                self.close_active_repo_tab(cx);
            }
            Command::ReloadRepository => {
                self.dispatch_to_active_repo(|repo_id| Msg::ReloadRepo { repo_id })
            }
            Command::FetchRef => {
                if let Some(window) = window {
                    self.open_fetch_ref(window, cx);
                }
            }
            Command::FetchAll => self.dispatch_to_active_repo(|repo_id| {
                Msg::Fetch(gitcomet_state::msg::FetchMsg::All { repo_id })
            }),
            Command::LfsDownloadAll => {
                self.run_large_file_command(LargeFileCommand::LfsPull { paths: Vec::new() })
            }
            Command::LfsFetchAll => self.run_large_file_command(LargeFileCommand::LfsFetchAll),
            Command::LfsPrune => self.run_large_file_command(LargeFileCommand::LfsPrune),
            Command::LfsFsck => self.run_large_file_command(LargeFileCommand::LfsFsck),
            Command::LfsInstall => self.run_large_file_command(LargeFileCommand::LfsInstall),
            Command::AnnexSync => self.run_annex_command(AnnexRun::Sync),
            Command::AnnexPull => self.run_annex_command(AnnexRun::Pull),
            Command::AnnexPush => self.run_annex_command(AnnexRun::Push),
            Command::AnnexGetAll => self.run_annex_command(AnnexRun::GetAll),
            Command::AnnexFsck => self.run_annex_command(AnnexRun::Fsck),
            Command::AnnexAdjustUnlocked => self.run_annex_command(AnnexRun::AdjustUnlocked),
            Command::AnnexLeaveAdjusted => self.run_annex_command(AnnexRun::LeaveAdjusted),
            Command::AnnexInit => self.run_annex_command(AnnexRun::Init),
            Command::AnnexRestage => self.run_annex_command(AnnexRun::Restage),
            Command::AnnexUnused | Command::AnnexWebapp => {
                let prompt = if command == Command::AnnexUnused {
                    AnnexPrompt::Unused
                } else {
                    AnnexPrompt::Webapp
                };
                if let (Some(window), Some(repo_id)) = (window, self.active_repo_id()) {
                    self.open_popover_centered(
                        PopoverKind::annex(repo_id, AnnexPopoverKind::Prompt(prompt)),
                        window,
                        cx,
                    );
                }
            }
            Command::LfsRefreshLocks => {
                if let Some(repo_id) = self.active_repo_id() {
                    self.store.dispatch(Msg::LoadLfsLocks { repo_id });
                }
            }
            Command::PreviousCommit => self.select_adjacent_commit(-1, cx),
            Command::NextCommit => self.select_adjacent_commit(1, cx),
            Command::PreviousRepoTab => {
                self.activate_previous_repo_tab(cx);
            }
            Command::NextRepoTab => {
                self.activate_next_repo_tab(cx);
            }
            Command::OpenActiveViewSearch => {
                cx.defer(|cx| cx.dispatch_action(&OpenActiveViewSearch))
            }
            // Routed through the action so this takes the same path — and the
            // same availability gate — as the hotkey.
            Command::RevealCommit => cx.defer(|cx| cx.dispatch_action(&ToggleRevealCommit)),
            // The app-level `CheckForUpdates` and `InitializeRepository` actions
            // only have handlers on macOS, so these call what the menus call.
            Command::CheckForUpdates => self.check_for_updates_manually(cx),
            Command::InitializeRepository => {
                if let Some(window) = window
                    && !self.blocks_repository_management_actions()
                {
                    self.prompt_init_repo(window, cx);
                }
            }
            Command::ToggleTerminal => {
                if let Some(window) = window {
                    self.toggle_terminal_for_active_repo(window, cx);
                }
            }
            Command::OpenExternalTerminal => {
                if let (Some(repo_id), Some(window)) = (self.active_repo_id(), window) {
                    self.open_external_terminal_from_menu(repo_id, window, cx);
                }
            }
            Command::OpenInCodeEditor => self.open_active_repo_in_external_code_editor(cx),
            Command::OpenRemoteInBrowser => {
                if let Some(window) = window {
                    self.open_remote_in_browser(window, cx);
                }
            }
            Command::SetUpGitFlow => self.git_flow(GitFlowCommand::SetUp, window, cx),
            Command::GitFlowSettings => self.git_flow(GitFlowCommand::Settings, window, cx),
            Command::StartGitFlowBranch => self.git_flow(GitFlowCommand::Start, window, cx),
            Command::GitFlowNextAction => self.git_flow(GitFlowCommand::NextAction, window, cx),
            Command::FinishGitFlowBranch => self.git_flow(GitFlowCommand::Finish, window, cx),
            Command::UpdateGitFlowBranch => self.git_flow(GitFlowCommand::Update, window, cx),
            Command::IntegrateGitFlowBranch => self.git_flow(GitFlowCommand::Integrate, window, cx),
            Command::ContinueGitFlow => self.git_flow(GitFlowCommand::Continue, window, cx),
            Command::AbortGitFlow => self.git_flow(GitFlowCommand::Abort, window, cx),
            Command::UndoGitFlowFinish => self.git_flow(GitFlowCommand::Undo, window, cx),
            Command::PruneMergedBranches => {
                self.dispatch_to_active_repo(|repo_id| Msg::PruneMergedBranches { repo_id })
            }
            Command::PruneLocalTags => {
                self.dispatch_to_active_repo(|repo_id| Msg::PruneLocalTags { repo_id })
            }
            Command::PushWithAnnotatedTags | Command::PushWithAllTags => {
                let mode = if command == Command::PushWithAllTags {
                    gitcomet_core::tag_push::TagPushMode::All
                } else {
                    gitcomet_core::tag_push::TagPushMode::FollowAnnotated
                };
                if let (Some(repo_id), Some(window)) = (self.active_repo_id(), window) {
                    self.popover_host.update(cx, |host, cx| {
                        host.push_with_tags(repo_id, mode, None, window, cx);
                    });
                }
            }
            // Both abort through the action bar's confirmation.
            Command::AbortMerge | Command::AbortRebase => {
                if let (Some(repo_id), Some(window)) = (self.active_repo_id(), window) {
                    self.open_popover_centered(
                        PopoverKind::MergeAbortConfirm { repo_id },
                        window,
                        cx,
                    );
                }
            }
            Command::ContinueRebase => {
                self.dispatch_to_active_repo(|repo_id| Msg::RebaseContinue { repo_id })
            }
            Command::Hide => cx.defer(|cx| cx.hide()),
            Command::HideOthers => cx.defer(|cx| cx.hide_other_apps()),
            Command::InstallDesktopIntegration => {
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                self.install_linux_desktop_integration(cx);
            }
            Command::ToggleSidebar => self.set_sidebar_collapsed(!self.sidebar_collapsed, cx),
            Command::ToggleDetails => self.set_details_collapsed(!self.details_collapsed, cx),
            Command::DiffPanelFullScreen => self.set_diff_placement(DiffPlacement::FullScreen, cx),
            Command::DiffPanelSplitAbove => self.set_diff_placement(DiffPlacement::SplitAbove, cx),
            Command::DiffPanelSplitBelow => self.set_diff_placement(DiffPlacement::SplitBelow, cx),
            Command::DiffPanelSplitLeft => self.set_diff_placement(
                DiffPlacement::Side(session::SidePanelPlacement::SplitLeft),
                cx,
            ),
            Command::DiffPanelSplitRight => self.set_diff_placement(
                DiffPlacement::Side(session::SidePanelPlacement::SplitRight),
                cx,
            ),
            Command::DiffPanelLeftEdge => self.set_diff_placement(
                DiffPlacement::Side(session::SidePanelPlacement::LeftEdge),
                cx,
            ),
            Command::DiffPanelRightEdge => self.set_diff_placement(
                DiffPlacement::Side(session::SidePanelPlacement::RightEdge),
                cx,
            ),
            Command::DiffPanelExternalWindow => {
                self.set_diff_placement(DiffPlacement::ExternalWindow, cx)
            }
            Command::ToggleDiffView => {
                let next = match self.diff_view_mode {
                    DiffViewMode::Split => DiffViewMode::Inline,
                    DiffViewMode::Inline => DiffViewMode::Split,
                };
                self.set_diff_view_mode(next, cx);
            }
            Command::ToggleDiffWordWrap => self.set_diff_word_wrap(!self.diff_word_wrap, cx),
            Command::ToggleLineNumbers => {
                self.set_diff_show_line_numbers(!self.diff_show_line_numbers, cx)
            }
            Command::ToggleWhitespaceChars => {
                self.set_diff_reveal_whitespace_chars(!self.diff_reveal_whitespace_chars, cx);
            }
            Command::ToggleItalicComments => preference_sync::update_italic_comments(cx, |on| !on),
            Command::CreateBranch => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    let target = self
                        .state
                        .repos
                        .iter()
                        .find(|r| r.id == repo_id)
                        .and_then(|repo| {
                            if let Loadable::Ready(head) = &repo.head_branch {
                                Some(head.clone())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| "HEAD".to_string());
                    self.open_popover_centered(
                        PopoverKind::CreateBranchFromRefPrompt {
                            repo_id,
                            target,
                            source_selectable: true,
                            name_prefix: String::new(),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::CheckoutBranch => {
                self.open_branch_picker(BranchPickerPurpose::Checkout, window, cx)
            }
            Command::FastForwardBranch => {
                self.open_branch_picker(BranchPickerPurpose::FastForward, window, cx)
            }
            Command::PushBranch => self.open_branch_picker(BranchPickerPurpose::Push, window, cx),
            Command::DeleteBranch => {
                self.open_branch_picker(BranchPickerPurpose::Delete, window, cx)
            }
            Command::RenameBranch => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                    && let Some(name) = self
                        .state
                        .repos
                        .iter()
                        .find(|repo| repo.id == repo_id)
                        .and_then(|repo| match &repo.head_branch {
                            Loadable::Ready(name) if name != "HEAD" && !name.is_empty() => {
                                Some(name.clone())
                            }
                            _ => None,
                        })
                {
                    self.open_popover_centered(
                        PopoverKind::RenameBranchPrompt {
                            repo_id,
                            name,
                            is_current_branch: true,
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::Pull => {
                let Some(repo) = self.active_repo() else {
                    return;
                };
                self.store.dispatch(Msg::Pull {
                    repo_id: repo.id,
                    mode: PullMode::Default,
                });
            }
            Command::Push => {
                let Some(repo) = self.active_repo() else {
                    return;
                };
                let repo_id = repo.id;
                match push_request(repo, &self.state.large_file_settings) {
                    PushRequest::Push => self.store.dispatch(Msg::Push { repo_id }),
                    PushRequest::SetUpstream { remote } => {
                        if let Some(window) = window {
                            self.open_popover_centered(
                                PopoverKind::PushSetUpstreamPrompt {
                                    repo_id,
                                    remote: remote.to_owned(),
                                    target: None,
                                },
                                window,
                                cx,
                            );
                        }
                    }
                    PushRequest::NoRemotes | PushRequest::NotReady => {}
                }
            }
            Command::ForcePush => {
                let Some(repo) = self.active_repo() else {
                    return;
                };
                let repo_id = repo.id;
                if !head_branch_has_live_upstream(repo) {
                    let reason = if head_is_detached(repo) {
                        "HEAD is detached"
                    } else {
                        "current branch has no remote upstream"
                    };
                    self.push_toast(
                        components::ToastKind::Error,
                        format!("Cannot force push: {reason}"),
                        cx,
                    );
                    return;
                }
                if let Some(window) = window {
                    self.open_popover_centered(
                        PopoverKind::ForcePushConfirm { repo_id },
                        window,
                        cx,
                    );
                }
            }
            Command::Commit => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(PopoverKind::CommitPrompt { repo_id }, window, cx);
                }
            }
            Command::ApplyPatch => {
                let Some(repo_id) = self.active_repo_id() else {
                    return;
                };
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Select patch file".into()),
                        directory: None,
                    });
                    cx.spawn(async move |cx| {
                        let result = rx.await;
                        let paths = match result {
                            Ok(Ok(Some(paths))) => paths,
                            _ => return,
                        };
                        let Some(patch) = paths.into_iter().next() else {
                            return;
                        };
                        let _ = view.update(cx, |this, _cx| {
                            this.store.dispatch(Msg::ApplyPatch { repo_id, patch });
                        });
                    })
                    .detach();
                });
            }
            Command::StageAll => self.stage_all_from_command(window, cx),
            Command::UnstageAll => {
                // An empty list unstages from the index, like the Unstage all
                // button; the status list omits a staged rename's source path.
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(repo) = self.state.repos.iter().find(|r| r.id == repo_id)
                    && repo
                        .staged_status_entries()
                        .is_some_and(|entries| !entries.is_empty())
                {
                    crate::view::status_actions::stage_or_unstage_paths(
                        &self.store,
                        repo_id,
                        DiffArea::Staged,
                        Vec::new(),
                    );
                }
            }
            Command::Stash => {
                if let Some(window) = window {
                    self.open_popover_centered(PopoverKind::stash_all(), window, cx);
                }
            }
            Command::StashPop | Command::StashApply | Command::StashDrop => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    let purpose = match command {
                        Command::StashPop => StashPickerPurpose::Pop,
                        Command::StashApply => StashPickerPurpose::Apply,
                        _ => StashPickerPurpose::Drop,
                    };
                    self.open_popover_centered(
                        PopoverKind::StashPickerPrompt { repo_id, purpose },
                        window,
                        cx,
                    );
                }
            }
            Command::Rebase => self.open_branch_picker(BranchPickerPurpose::RebaseOnto, window, cx),
            Command::CreateTag => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(
                        PopoverKind::CreateTagPrompt {
                            repo_id,
                            target: "HEAD".into(),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::ShowReflog => {
                self.open_reflog_panel_for_active_repo(cx);
            }
            Command::FileHistory => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(
                        PopoverKind::FileHistoryFilePicker { repo_id },
                        window,
                        cx,
                    );
                }
            }
            Command::AddRemote => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(
                        PopoverKind::Repo {
                            repo_id,
                            kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::AddSubmodule => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(
                        PopoverKind::Repo {
                            repo_id,
                            kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::UpdateSubmodules => {
                if let Some(repo_id) = self.active_repo_id() {
                    self.store.dispatch(Msg::UpdateSubmodules { repo_id });
                }
            }
            Command::AddWorktree => {
                if let Some(repo_id) = self.active_repo_id()
                    && let Some(window) = window
                {
                    self.open_popover_centered(
                        PopoverKind::Repo {
                            repo_id,
                            kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::UpdateWorktreeFromMain | Command::LockWorktree | Command::UnlockWorktree => {
                self.run_worktree_command(command, window, cx);
            }
            Command::Blame => {
                self.set_annotate_enabled(!self.annotate_enabled, cx);
            }
            Command::Back => self.dispatch_global_nav(false, cx),
            Command::Forward => self.dispatch_global_nav(true, cx),
        }
    }
}

impl GitCometView {
    /// The palette's worktree commands act on the tab's own worktree, which
    /// the command's palette row has already found to be a linked one.
    fn run_worktree_command(
        &mut self,
        command: Command,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let (repo_id, path) = (repo.id, repo.spec.workdir.clone());
        let kind = match command {
            Command::UnlockWorktree => {
                self.store.dispatch(Msg::WorktreeOps(
                    gitcomet_state::worktree_ops::WorktreeOpsMsg::Unlock { repo_id, path },
                ));
                return;
            }
            Command::LockWorktree => WorktreePopoverKind::Lock { path },
            _ => WorktreePopoverKind::Update { path },
        };
        if let Some(window) = window {
            self.open_popover_centered(
                PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Worktree(kind),
                },
                window,
                cx,
            );
        }
    }
}
