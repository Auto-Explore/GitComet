use crate::kit::click::PointerClickExt as _;
use crate::kit::focus_order::{TabScope, TabScopeExt as _};
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::panels::popover::git_flow::availability as git_flow_availability;
use gpui::prelude::*;
use gpui::{
    AnyElement, Entity, FocusHandle, FontWeight, MouseButton, MouseDownEvent, ScrollStrategy,
    SharedString, UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};
use palette::IntoColor;

use super::commands::Command;
use super::tooltip::GitCometTooltipExt;
use super::{GitCometView, components, restrict_scroll_to_vertical_axis};
use crate::kit::components::Shortcut;
use gitcomet_core::tag_push::TagPushMode;

pub(crate) struct CommandEntry {
    pub(crate) id: &'static str,
    /// Read through [`CommandEntry::label`], which names the product for `{app}`.
    pub(crate) label: &'static str,
    pub(crate) shortcut: Shortcut,
    pub(crate) category: &'static str,
    pub(crate) requires_repo: bool,
    /// Extra search terms, matched after the label so wording the user
    /// remembers still finds a command the label no longer spells out.
    pub(crate) keywords: &'static str,
    /// What the command needs beyond a repository. Unlike `requires_repo`,
    /// which hides the command, an unmet need leaves it listed but disabled.
    pub(crate) needs: Needs,
}

impl CommandEntry {
    /// The label as shown and matched, naming the product for `{app}`.
    pub(crate) fn label(&self) -> std::borrow::Cow<'static, str> {
        if self.label.contains("{app}") {
            std::borrow::Cow::Owned(self.label.replace("{app}", crate::view::product_name()))
        } else {
            std::borrow::Cow::Borrowed(self.label)
        }
    }
}

/// A precondition a command can be listed without. The palette shows such a
/// command disabled, with the reason as its tooltip, so it stays discoverable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Needs {
    Nothing,
    WorkingTree,
    ExternalEditor,
    Merge,
    /// A rebase, apply, cherry-pick, or revert in progress.
    Sequencer,
    /// A sequencer operation with every conflict resolved.
    SequencerResolved,
    PushWithTags(TagPushMode),
    /// Pull's own reason, from `pull_unavailable_reason`.
    Pull,
    /// Push's own reason, from `PushRequest::unavailable_reason`.
    Push,
    /// A remote whose URL points at a web page.
    RemoteWebPage,
    /// "Check for updates" has a check to run.
    UpdateCheck,
    MacOs,
    Linux,
    /// Git can run `git lfs`.
    GitLfsTool,
    /// Git can run `git lfs` and the repository uses it.
    GitLfsRepo,
    /// Git can run `git annex` and the repository uses git-annex.
    GitAnnexRepo,
    /// As `GitAnnexRepo`, and this clone has run `git annex init`.
    GitAnnexInitialized,
    /// As `GitAnnexInitialized`, on an adjusted branch.
    GitAnnexAdjusted,
    /// The repository has a commit to start Git Flow's branches from.
    FirstCommit,
    /// The repository is set up for Git Flow.
    GitFlow,
    GitFlowFinish,
    GitFlowUpdate,
    /// The checked-out branch is a base branch with a parent.
    GitFlowIntegrate,
    /// A readable Git Flow command is paused.
    GitFlowContinue,
    /// A Git Flow command, or its unreadable record, is paused.
    GitFlowAbort,
    /// The last Git Flow finish here can be undone.
    GitFlowUndo,
    /// The tab is a linked worktree that can be updated from the main one.
    WorktreeUpdate,
    /// The tab is a linked worktree that is not locked.
    WorktreeUnlocked,
    /// The tab is a locked linked worktree.
    WorktreeLocked,
}

/// The app state commands are enabled against, taken from the root view.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PaletteContext {
    pub(crate) has_active_repo: bool,
    pub(crate) is_bare: bool,
    pub(crate) external_editor: bool,
    pub(crate) merging: bool,
    pub(crate) sequencer: bool,
    /// A sequencer command is running, so Continue/Abort would be refused.
    pub(crate) sequencer_busy: bool,
    pub(crate) unresolved_conflicts: bool,
    /// Why each tag-push mode is unavailable, indexed by `TagPushMode::index`.
    /// Computed by the push menu's own logic so the two cannot disagree.
    pub(crate) push_with_tags_unavailable: [Option<&'static str>; 2],
    /// Why Pull is unavailable, from `pull_unavailable_reason` like its button.
    pub(crate) pull_unavailable: Option<&'static str>,
    /// Why Push is unavailable, from `PushRequest::unavailable_reason` like its button.
    pub(crate) push_unavailable: Option<&'static str>,
    /// Why no remote can be opened in a browser, from `remote_web_request`.
    pub(crate) remote_web_page_unavailable: Option<&'static str>,
    /// Git cannot run `git lfs`.
    pub(crate) git_lfs_missing: bool,
    /// The active repository tracks or stores Git LFS files.
    pub(crate) repo_uses_lfs: bool,
    /// Git cannot run `git annex`.
    pub(crate) git_annex_missing: bool,
    pub(crate) repo_uses_annex: bool,
    pub(crate) annex_initialized: bool,
    pub(crate) annex_adjusted: bool,
    pub(crate) update_check_unavailable: Option<&'static str>,
    pub(crate) has_commits: bool,
    pub(crate) uses_git_flow: bool,
    /// Why Finish Current Branch and Update From Parent, Integrate Into
    /// Parent, Continue and Abort are off, from the availability the menus
    /// use.
    pub(crate) git_flow_finish_unavailable: Option<&'static str>,
    pub(crate) git_flow_update_unavailable: Option<&'static str>,
    pub(crate) git_flow_integrate_unavailable: Option<&'static str>,
    pub(crate) git_flow_continue_unavailable: Option<&'static str>,
    pub(crate) git_flow_abort_unavailable: Option<&'static str>,
    /// Why Undo Finish is off.
    pub(crate) git_flow_undo_unavailable: Option<&'static str>,
    /// Why the tab is no linked worktree, or cannot update from the main one.
    pub(crate) worktree_unavailable: Option<&'static str>,
    pub(crate) worktree_update_unavailable: Option<&'static str>,
    pub(crate) worktree_locked: bool,
}

const GIT_LFS_MISSING: &str = "Install Git LFS where Git can find it first";

/// Why a command with `needs` cannot run under `ctx`, or `None` when it can.
pub(crate) fn unavailable_reason(needs: Needs, ctx: &PaletteContext) -> Option<&'static str> {
    const NOT_SEQUENCING: &str =
        "Only available while a rebase, cherry-pick, or revert is in progress";
    // Same wording as the action bar's disabled Continue/Abort.
    const SEQUENCER_BUSY: &str = "Wait for the running Git operation to finish";
    match needs {
        Needs::Nothing => None,
        Needs::WorkingTree => ctx
            .is_bare
            .then_some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE),
        Needs::ExternalEditor => (!ctx.external_editor)
            .then_some("Choose an external code editor in Global Settings first"),
        Needs::Merge => (!ctx.merging).then_some("Only available while a merge is in progress"),
        Needs::Sequencer => {
            if !ctx.sequencer {
                Some(NOT_SEQUENCING)
            } else if ctx.sequencer_busy {
                Some(SEQUENCER_BUSY)
            } else {
                None
            }
        }
        Needs::SequencerResolved => {
            if !ctx.sequencer {
                Some(NOT_SEQUENCING)
            } else if ctx.sequencer_busy {
                Some(SEQUENCER_BUSY)
            } else if ctx.unresolved_conflicts {
                // Same wording as the action bar's Continue button.
                Some("Resolve all conflicts before continuing")
            } else {
                None
            }
        }
        Needs::PushWithTags(mode) => ctx.push_with_tags_unavailable[mode.index()],
        Needs::Pull => ctx.pull_unavailable,
        Needs::Push => ctx.push_unavailable,
        Needs::RemoteWebPage => ctx.remote_web_page_unavailable,
        Needs::UpdateCheck => ctx.update_check_unavailable,
        Needs::MacOs => (!cfg!(target_os = "macos")).then_some("Only available on macOS"),
        Needs::Linux => (!cfg!(any(target_os = "linux", target_os = "freebsd")))
            .then_some("Only available on Linux"),
        Needs::GitLfsTool => ctx.git_lfs_missing.then_some(GIT_LFS_MISSING),
        Needs::GitAnnexRepo | Needs::GitAnnexInitialized | Needs::GitAnnexAdjusted => {
            if ctx.git_annex_missing {
                Some("Install git-annex where Git can find it first")
            } else if !ctx.repo_uses_annex {
                Some("This repository does not use git-annex")
            } else if needs != Needs::GitAnnexRepo && !ctx.annex_initialized {
                Some("Initialize git-annex in this clone first")
            } else if needs == Needs::GitAnnexAdjusted && !ctx.annex_adjusted {
                Some("Only available on a git-annex adjusted branch")
            } else {
                None
            }
        }
        Needs::FirstCommit => (!ctx.has_commits).then_some(git_flow_availability::NO_COMMITS),
        Needs::GitFlow => (!ctx.uses_git_flow).then_some(git_flow_availability::NOT_SET_UP),
        Needs::GitFlowFinish => ctx.git_flow_finish_unavailable,
        Needs::GitFlowUpdate => ctx.git_flow_update_unavailable,
        Needs::GitFlowIntegrate => ctx.git_flow_integrate_unavailable,
        Needs::GitFlowContinue => ctx.git_flow_continue_unavailable,
        Needs::GitFlowAbort => ctx.git_flow_abort_unavailable,
        Needs::GitFlowUndo => ctx.git_flow_undo_unavailable,
        Needs::WorktreeUpdate => ctx.worktree_update_unavailable,
        Needs::WorktreeUnlocked => ctx.worktree_unavailable.or(ctx
            .worktree_locked
            .then_some("This worktree is already locked")),
        Needs::WorktreeLocked => ctx
            .worktree_unavailable
            .or((!ctx.worktree_locked).then_some("This worktree is not locked")),
        Needs::GitLfsRepo => {
            if ctx.git_lfs_missing {
                Some(GIT_LFS_MISSING)
            } else {
                (!ctx.repo_uses_lfs).then_some("This repository does not use Git LFS")
            }
        }
    }
}

pub(crate) fn command_unavailable_reason(
    command: &CommandEntry,
    ctx: &PaletteContext,
) -> Option<&'static str> {
    if ctx.is_bare
        && Command::from_id(command.id)
            .is_some_and(|command| command.repository_requirement().needs_working_tree())
    {
        return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
    }
    unavailable_reason(command.needs, ctx)
}

pub(in crate::view) fn shortcut_label(command: Command) -> Option<String> {
    COMMANDS
        .iter()
        .find(|entry| entry.id == command.id())?
        .shortcut
        .label()
}

pub(crate) const COMMANDS: &[CommandEntry] = &[
    CommandEntry {
        id: Command::Commit.id(),
        label: "Commit Changes",
        shortcut: Shortcut::Keystrokes("secondary-alt-enter"),
        category: "Commit",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::StageAll.id(),
        label: "Stage All Changes",
        shortcut: Shortcut::Keystrokes("secondary-alt-s"),
        category: "Working Copy",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::UnstageAll.id(),
        label: "Unstage All Changes",
        shortcut: Shortcut::Keystrokes("secondary-alt-u"),
        category: "Working Copy",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CreateBranch.id(),
        label: "Create Branch",
        shortcut: Shortcut::Keystrokes("secondary-alt-n"),
        category: "Branch",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CheckoutBranch.id(),
        label: "Checkout Branch",
        shortcut: Shortcut::Keystrokes("secondary-alt-c"),
        category: "Branch",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DeleteBranch.id(),
        label: "Delete Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::FastForwardBranch.id(),
        label: "Fetch and Fast-Forward Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "update pull without checkout upstream",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PushBranch.id(),
        label: "Push Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "publish without checkout other",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::RenameBranch.id(),
        label: "Rename Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::Rebase.id(),
        label: "Rebase Onto",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "rebase onto history rewrite",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PruneMergedBranches.id(),
        label: "Prune Merged Branches",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "delete cleanup merged local branches",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::SetUpGitFlow.id(),
        label: "Set Up Git Flow",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow init initialize feature release hotfix develop",
        requires_repo: true,
        needs: Needs::FirstCommit,
    },
    CommandEntry {
        id: Command::GitFlowSettings.id(),
        label: "Git Flow Settings",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow prefixes branch types configure",
        requires_repo: true,
        needs: Needs::GitFlow,
    },
    CommandEntry {
        id: Command::StartGitFlowBranch.id(),
        label: "Start Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow start feature release hotfix bugfix",
        requires_repo: true,
        needs: Needs::GitFlow,
    },
    CommandEntry {
        id: Command::GitFlowNextAction.id(),
        label: "Git Flow: Next Action",
        shortcut: if cfg!(target_os = "macos") {
            Shortcut::Keystrokes("cmd-alt-f")
        } else {
            Shortcut::Keystrokes("shift-alt-f")
        },
        category: "Branch",
        keywords: "git flow gitflow menu start finish",
        requires_repo: true,
        needs: Needs::GitFlow,
    },
    CommandEntry {
        id: Command::FinishGitFlowBranch.id(),
        label: "Finish Current Branch",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow finish merge feature release hotfix tag",
        requires_repo: true,
        needs: Needs::GitFlowFinish,
    },
    CommandEntry {
        id: Command::UpdateGitFlowBranch.id(),
        label: "Update From Parent",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow update merge rebase feature develop parent",
        requires_repo: true,
        needs: Needs::GitFlowUpdate,
    },
    CommandEntry {
        id: Command::IntegrateGitFlowBranch.id(),
        label: "Integrate Into Parent",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow integrate merge promote base staging production",
        requires_repo: true,
        needs: Needs::GitFlowIntegrate,
    },
    CommandEntry {
        id: Command::ContinueGitFlow.id(),
        label: "Git Flow: Continue",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow continue finish retry push resume",
        requires_repo: true,
        needs: Needs::GitFlowContinue,
    },
    CommandEntry {
        id: Command::AbortGitFlow.id(),
        label: "Git Flow: Abort",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow abort finish cancel discard",
        requires_repo: true,
        needs: Needs::GitFlowAbort,
    },
    CommandEntry {
        id: Command::UndoGitFlowFinish.id(),
        label: "Undo Finish",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "git flow gitflow undo finish revert restore branch",
        requires_repo: true,
        needs: Needs::GitFlowUndo,
    },
    CommandEntry {
        id: Command::AbortMerge.id(),
        label: "Abort Merge",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "cancel merge conflict",
        requires_repo: true,
        needs: Needs::Merge,
    },
    CommandEntry {
        id: Command::ContinueRebase.id(),
        label: "Continue Rebase, Cherry-Pick, or Revert",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "continue resume rebase cherry pick revert apply am sequencer",
        requires_repo: true,
        needs: Needs::SequencerResolved,
    },
    CommandEntry {
        id: Command::AbortRebase.id(),
        label: "Abort Rebase, Cherry-Pick, or Revert",
        shortcut: Shortcut::None,
        category: "Branch",
        keywords: "abort cancel rebase cherry pick revert apply am sequencer",
        requires_repo: true,
        needs: Needs::Sequencer,
    },
    CommandEntry {
        id: Command::Pull.id(),
        label: "Pull",
        shortcut: if cfg!(target_os = "macos") {
            Shortcut::Keystrokes("cmd-alt-down")
        } else {
            Shortcut::None
        },
        category: "Sync",
        keywords: "",
        requires_repo: true,
        needs: Needs::Pull,
    },
    CommandEntry {
        id: Command::Push.id(),
        label: "Push",
        shortcut: if cfg!(target_os = "macos") {
            Shortcut::Keystrokes("cmd-alt-up")
        } else {
            Shortcut::None
        },
        category: "Sync",
        keywords: "",
        requires_repo: true,
        needs: Needs::Push,
    },
    CommandEntry {
        id: Command::ForcePush.id(),
        label: "Force Push",
        shortcut: Shortcut::None,
        category: "Sync",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PushWithAnnotatedTags.id(),
        label: "Push with Annotated Tags",
        shortcut: Shortcut::None,
        category: "Sync",
        keywords: "push tags follow-tags annotated",
        requires_repo: true,
        needs: Needs::PushWithTags(TagPushMode::FollowAnnotated),
    },
    CommandEntry {
        id: Command::PushWithAllTags.id(),
        label: "Push with All Tags",
        shortcut: Shortcut::None,
        category: "Sync",
        keywords: "push tags all",
        requires_repo: true,
        needs: Needs::PushWithTags(TagPushMode::All),
    },
    CommandEntry {
        id: Command::Stash.id(),
        label: "Stash Changes",
        shortcut: Shortcut::Keystrokes("secondary-shift-s"),
        category: "Stash",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::StashPop.id(),
        label: "Pop Stash",
        shortcut: Shortcut::None,
        category: "Stash",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::StashApply.id(),
        label: "Apply Stash",
        shortcut: Shortcut::None,
        category: "Stash",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::StashDrop.id(),
        label: "Drop Stash",
        shortcut: Shortcut::None,
        category: "Stash",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenRepository.id(),
        label: "Open Repository",
        shortcut: Shortcut::Secondary("O"),
        category: "Repository",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::SwitchRepository.id(),
        label: crate::menu_labels::SWITCH_REPOSITORY,
        shortcut: Shortcut::Platform {
            macos: "Option+Cmd+O",
            other: "Ctrl+Shift+O",
        },
        category: "Repository",
        keywords: "recent reopen",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CloneRepository.id(),
        label: "Clone Repository",
        shortcut: Shortcut::None,
        category: "Repository",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::InitializeRepository.id(),
        label: crate::menu_labels::INITIALIZE_REPOSITORY,
        shortcut: Shortcut::None,
        category: "Repository",
        keywords: "init new create empty",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CloseRepoTab.id(),
        label: "Close Repository Tab",
        shortcut: Shortcut::Secondary("W"),
        category: "Repository",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ReloadRepository.id(),
        label: "Reload Repository",
        shortcut: Shortcut::Keystrokes("secondary-r"),
        category: "Repository",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::FetchRef.id(),
        label: "Fetch ref",
        shortcut: Shortcut::None,
        category: "Repository",
        keywords: "fetch refspec branch tag change",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::FetchAll.id(),
        label: "Fetch All",
        shortcut: Shortcut::Keystrokes("secondary-shift-f"),
        category: "Repository",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ApplyPatch.id(),
        label: crate::menu_labels::APPLY_PATCH,
        shortcut: Shortcut::None,
        category: "Repository",
        keywords: "patch diff apply import",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenInCodeEditor.id(),
        label: crate::menu_labels::OPEN_IN_CODE_EDITOR,
        shortcut: Shortcut::Secondary("Shift+E"),
        category: "Repository",
        keywords: "editor ide vscode external",
        requires_repo: true,
        needs: Needs::ExternalEditor,
    },
    CommandEntry {
        id: Command::OpenExternalTerminal.id(),
        label: "Open in External Terminal",
        shortcut: if cfg!(target_os = "macos") {
            Shortcut::Keystrokes("cmd-alt-t")
        } else {
            Shortcut::None
        },
        category: "Repository",
        keywords: "terminal shell console external",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleSidebar.id(),
        label: "Toggle Sidebar",
        shortcut: Shortcut::Keystrokes("secondary-b"),
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleDetails.id(),
        label: "Toggle Details Pane",
        shortcut: Shortcut::Keystrokes("secondary-alt-b"),
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelFullScreen.id(),
        label: "Diff Panel: Full Screen",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelSplitAbove.id(),
        label: "Diff Panel: Split Above",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelSplitBelow.id(),
        label: "Diff Panel: Split Below",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelSplitLeft.id(),
        label: "Diff Panel: Split Left",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel side vertical history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelSplitRight.id(),
        label: "Diff Panel: Split Right",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel side vertical history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelLeftEdge.id(),
        label: "Diff Panel: Left Edge",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel side vertical history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelRightEdge.id(),
        label: "Diff Panel: Right Edge",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "split panel side vertical history log graph layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DiffPanelExternalWindow.id(),
        label: "Diff Panel: External Window",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "pop out second screen monitor separate window layout placement",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleDiffView.id(),
        label: "Toggle Diff View (Split/Inline)",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleDiffWordWrap.id(),
        label: "Toggle Diff Word Wrap",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleLineNumbers.id(),
        label: "Toggle Diff Line Numbers",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleWhitespaceChars.id(),
        label: "Toggle Whitespace Characters",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleItalicComments.id(),
        label: "Toggle Italic Comments",
        shortcut: Shortcut::None,
        category: "View",
        keywords: "render comments italic font style upright",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleTerminal.id(),
        label: "Toggle Terminal",
        shortcut: Shortcut::Keystrokes("secondary-j"),
        category: "View",
        keywords: "terminal shell console show hide panel",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PreviousRepoTab.id(),
        label: "Previous Repository Tab",
        shortcut: Shortcut::Platform {
            macos: "Cmd+Shift+[",
            other: "Ctrl+Shift+Tab",
        },
        category: "Navigation",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::NextRepoTab.id(),
        label: "Next Repository Tab",
        shortcut: Shortcut::Platform {
            macos: "Cmd+Shift+]",
            other: "Ctrl+Tab",
        },
        category: "Navigation",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::LocateFileInExplorer.id(),
        label: crate::menu_labels::OPEN_IN_FILE_EXPLORER,
        shortcut: Shortcut::Secondary("Shift+L"),
        category: "Navigation",
        keywords: "show locate reveal find sidebar tree folder current",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::RevealCommit.id(),
        label: "Go to",
        shortcut: Shortcut::Secondary("G"),
        category: "Navigation",
        // "reveal commit" keeps the previous label findable.
        keywords: "reveal commit sha hash jump find locate revision branch tag head",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PreviousCommit.id(),
        label: "Previous Commit",
        shortcut: Shortcut::Keystrokes("alt-shift-up"),
        category: "Navigation",
        keywords: "history step up newer row commit details diff",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::NextCommit.id(),
        label: "Next Commit",
        shortcut: Shortcut::Keystrokes("alt-shift-down"),
        category: "Navigation",
        keywords: "history step down older row commit details diff",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenActiveViewSearch.id(),
        label: "Search in Current View",
        shortcut: Shortcut::Secondary("F"),
        category: "Navigation",
        keywords: "find commit history sha diff file",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::Back.id(),
        label: "Navigate Back",
        shortcut: Shortcut::Alt("Left"),
        category: "Navigation",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::Forward.id(),
        label: "Navigate Forward",
        shortcut: Shortcut::Alt("Right"),
        category: "Navigation",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CreateTag.id(),
        label: "Create Tag",
        shortcut: Shortcut::None,
        category: "Tags",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::PruneLocalTags.id(),
        label: "Prune Local Tags",
        shortcut: Shortcut::None,
        category: "Tags",
        keywords: "delete cleanup tags",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::NewWindow.id(),
        label: "New Window",
        shortcut: Shortcut::Secondary("N"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenWorkspace.id(),
        label: crate::menu_labels::OPEN_WORKSPACE,
        shortcut: Shortcut::Secondary("Shift+R"),
        category: "Window",
        keywords: "workspace switch window restore saved",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenSettings.id(),
        label: crate::menu_labels::OPEN_GLOBAL_SETTINGS,
        shortcut: Shortcut::Secondary(","),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::Quit.id(),
        label: "Quit {app}",
        shortcut: Shortcut::Secondary("Q"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::MinimizeWindow.id(),
        label: "Minimize Window",
        shortcut: Shortcut::MacOs("Cmd+M"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::Hide.id(),
        label: "Hide {app}",
        shortcut: Shortcut::MacOs("Cmd+H"),
        category: "Window",
        keywords: "hide application",
        requires_repo: false,
        needs: Needs::MacOs,
    },
    CommandEntry {
        id: Command::HideOthers.id(),
        label: "Hide Others",
        shortcut: Shortcut::MacOs("Option+Cmd+H"),
        category: "Window",
        keywords: "hide other applications",
        requires_repo: false,
        needs: Needs::MacOs,
    },
    CommandEntry {
        id: Command::ZoomWindow.id(),
        label: "Zoom Window",
        shortcut: Shortcut::None,
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ToggleFullscreen.id(),
        label: "Toggle Full Screen",
        shortcut: Shortcut::Platform {
            macos: "Ctrl+Cmd+F",
            other: "F11",
        },
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::IncreaseUiScale.id(),
        label: "Increase UI Scale",
        shortcut: Shortcut::Secondary("="),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::DecreaseUiScale.id(),
        label: "Decrease UI Scale",
        shortcut: Shortcut::Secondary("-"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ResetUiScale.id(),
        label: "Reset UI Scale",
        shortcut: Shortcut::Secondary("0"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CloseWindow.id(),
        label: "Close Window",
        shortcut: Shortcut::Secondary("Shift+W"),
        category: "Window",
        keywords: "",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::CheckForUpdates.id(),
        label: crate::menu_labels::CHECK_FOR_UPDATES,
        shortcut: Shortcut::None,
        category: "Window",
        keywords: "update upgrade version release",
        requires_repo: false,
        needs: Needs::UpdateCheck,
    },
    CommandEntry {
        id: Command::InstallDesktopIntegration.id(),
        label: "Install Desktop Integration",
        shortcut: Shortcut::None,
        category: "Window",
        keywords: "desktop launcher menu icon linux",
        requires_repo: false,
        needs: Needs::Linux,
    },
    CommandEntry {
        id: Command::AddRemote.id(),
        label: "Add Remote",
        shortcut: Shortcut::None,
        category: "Remotes",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::OpenRemoteInBrowser.id(),
        label: crate::menu_labels::OPEN_REMOTE_IN_BROWSER,
        shortcut: Shortcut::Secondary("K"),
        category: "Remotes",
        keywords: "github gitlab bitbucket forge website url view page issues",
        requires_repo: true,
        needs: Needs::RemoteWebPage,
    },
    CommandEntry {
        id: Command::AddSubmodule.id(),
        label: "Add Submodule",
        shortcut: Shortcut::None,
        category: "Submodules",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::UpdateSubmodules.id(),
        label: "Update Submodules",
        shortcut: Shortcut::None,
        category: "Submodules",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::AddWorktree.id(),
        label: "Add Worktree",
        shortcut: Shortcut::None,
        category: "Worktrees",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::UpdateWorktreeFromMain.id(),
        label: "Update Worktree from Main Worktree",
        shortcut: Shortcut::None,
        category: "Worktrees",
        keywords: "rebase merge fast-forward behind compare",
        requires_repo: true,
        needs: Needs::WorktreeUpdate,
    },
    CommandEntry {
        id: Command::LockWorktree.id(),
        label: "Lock Worktree",
        shortcut: Shortcut::None,
        category: "Worktrees",
        keywords: "protect prune",
        requires_repo: true,
        needs: Needs::WorktreeUnlocked,
    },
    CommandEntry {
        id: Command::UnlockWorktree.id(),
        label: "Unlock Worktree",
        shortcut: Shortcut::None,
        category: "Worktrees",
        keywords: "",
        requires_repo: true,
        needs: Needs::WorktreeLocked,
    },
    CommandEntry {
        id: Command::Blame.id(),
        label: "Blame / Annotate",
        shortcut: Shortcut::Alt("B"),
        category: "History",
        keywords: "",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::ShowReflog.id(),
        label: "Show Reflog",
        shortcut: Shortcut::None,
        category: "History",
        keywords: "reflog log restore reset recover",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    CommandEntry {
        id: Command::FileHistory.id(),
        label: "File History",
        shortcut: Shortcut::Platform {
            macos: "Ctrl+H",
            other: "Ctrl+H",
        },
        category: "History",
        keywords: "file history log commits changes renames",
        requires_repo: true,
        needs: Needs::Nothing,
    },
    // TODO: "undo"              - Undo (Edit)
    // TODO: "redo"              - Redo (Edit)
    CommandEntry {
        id: Command::KeyboardShortcuts.id(),
        label: "Keyboard Shortcuts",
        shortcut: Shortcut::Keystrokes("secondary-/"),
        category: "Help",
        keywords: "cheat sheet keybindings hotkeys reference keyboard help",
        requires_repo: false,
        needs: Needs::Nothing,
    },
    // TODO: "search-commits"   - Search Commits (Navigation)
    // TODO: "checkout-remote-branch" - Checkout Remote Branch
    // TODO: "delete-remote-branch"   - Delete Remote Branch
    // TODO: "merge"                  - Merge Branch/Ref
    // TODO: "delete-tag"             - Delete Tag
    // TODO: "remove-remote"          - Remove Remote
    // TODO: "edit-remote-url"        - Edit Remote URL
    // TODO: "remove-submodule"       - Remove Submodule
    // TODO: "remove-worktree"        - Remove Worktree
    // TODO: "discard-all"        - Discard All Changes (Working Copy)
    CommandEntry {
        id: Command::LfsDownloadAll.id(),
        label: "Download All LFS Content",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs pull large files smudge",
        requires_repo: true,
        needs: Needs::GitLfsRepo,
    },
    CommandEntry {
        id: Command::LfsFetchAll.id(),
        label: "Fetch LFS Objects for All Refs",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs fetch large files",
        requires_repo: true,
        needs: Needs::GitLfsRepo,
    },
    CommandEntry {
        id: Command::LfsPrune.id(),
        label: "Prune Old LFS Objects",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs prune cleanup disk space",
        requires_repo: true,
        needs: Needs::GitLfsRepo,
    },
    CommandEntry {
        id: Command::LfsFsck.id(),
        label: "Check LFS Objects",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs fsck verify integrity",
        requires_repo: true,
        needs: Needs::GitLfsRepo,
    },
    CommandEntry {
        id: Command::LfsRefreshLocks.id(),
        label: "Refresh LFS Locks",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs locks lockable",
        requires_repo: true,
        needs: Needs::GitLfsRepo,
    },
    CommandEntry {
        id: Command::LfsInstall.id(),
        label: "Enable Git LFS in This Repository",
        shortcut: Shortcut::None,
        category: "Git LFS",
        keywords: "lfs install setup hooks filters",
        requires_repo: true,
        needs: Needs::GitLfsTool,
    },
    CommandEntry {
        id: Command::AnnexSync.id(),
        label: "Sync with git-annex Remotes",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex sync pull push remotes",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexPull.id(),
        label: "Pull with git-annex",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex pull fetch merge",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexPush.id(),
        label: "Push with git-annex",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex push upload",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexGetAll.id(),
        label: "Get All Annexed Content",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex get download content",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexFsck.id(),
        label: "Check Annexed Content",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex fsck verify integrity",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexAdjustUnlocked.id(),
        label: "Switch to Adjusted Branch (Unlocked)",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex adjust unlock editable",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexLeaveAdjusted.id(),
        label: "Leave git-annex Adjusted Branch",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex adjusted base branch",
        requires_repo: true,
        needs: Needs::GitAnnexAdjusted,
    },
    CommandEntry {
        id: Command::AnnexUnused.id(),
        label: "Find Unused Annexed Content",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex unused dropunused clean old versions disk space",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexWebapp.id(),
        label: "Open git-annex Webapp",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex webapp assistant browser",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexRestage.id(),
        label: "Refresh Annexed Files Left Stale",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex restage refresh index modified interrupted",
        requires_repo: true,
        needs: Needs::GitAnnexInitialized,
    },
    CommandEntry {
        id: Command::AnnexInit.id(),
        label: "Initialize git-annex in This Clone",
        shortcut: Shortcut::None,
        category: "git-annex",
        keywords: "annex init setup",
        requires_repo: true,
        needs: Needs::GitAnnexRepo,
    },
];

/// A palette entry that survived filtering, plus the label byte positions the
/// query matched (for highlighting). Derefs to the entry so callers keep using
/// `cmd.label` / `cmd.id` / `cmd.category` directly.
#[derive(Clone)]
pub(crate) struct CommandMatch {
    pub(crate) entry: &'static CommandEntry,
    pub(crate) positions: Vec<usize>,
}

impl std::ops::Deref for CommandMatch {
    type Target = CommandEntry;

    fn deref(&self) -> &CommandEntry {
        self.entry
    }
}

/// Keeps keyword matches below every label match in the ranking, whatever the
/// two raw scores are.
const KEYWORD_MATCH_PENALTY: i32 = 100_000;

#[cfg(test)]
pub(crate) fn filtered_commands(has_active_repo: bool, query: &str) -> Vec<CommandMatch> {
    filtered_commands_with(&[], has_active_repo, query)
}

/// The built-in commands followed by `extensions`, filtered and ranked.
pub(crate) fn filtered_commands_with(
    extensions: &'static [CommandEntry],
    has_active_repo: bool,
    query: &str,
) -> Vec<CommandMatch> {
    let available = COMMANDS
        .iter()
        .chain(extensions)
        .filter(|cmd| !cmd.requires_repo || has_active_repo);

    if query.is_empty() {
        return available
            .map(|entry| CommandMatch {
                entry,
                positions: Vec::new(),
            })
            .collect();
    }

    let mut out: Vec<(i32, usize, CommandMatch)> = available
        .enumerate()
        .filter_map(|(order, entry)| {
            fuzzy_subsequence_match(&entry.label(), query)
                .map(|(score, positions)| (score, order, CommandMatch { entry, positions }))
                .or_else(|| {
                    // Keyword hits carry no highlight positions and sort behind
                    // every label hit.
                    fuzzy_subsequence_match(entry.keywords, query).map(|(score, _)| {
                        (
                            score + KEYWORD_MATCH_PENALTY,
                            order,
                            CommandMatch {
                                entry,
                                positions: Vec::new(),
                            },
                        )
                    })
                })
        })
        .collect();

    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.2.label().len().cmp(&b.2.label().len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    out.into_iter().map(|(_, _, m)| m).collect()
}

/// Translate a selected command index to its visual list index. The unfiltered
/// palette inserts a header for each category, while search results share one
/// compact "Results" header.
#[cfg(test)]
pub(crate) fn command_list_item_index(
    commands: &[CommandMatch],
    selected_index: usize,
    is_searching: bool,
) -> usize {
    if is_searching {
        return selected_index + 1;
    }

    let mut headers_before = 0usize;
    let mut current_category = None;
    for command in commands.iter().take(selected_index.saturating_add(1)) {
        if current_category != Some(command.category) {
            current_category = Some(command.category);
            headers_before += 1;
        }
    }
    selected_index + headers_before
}

#[derive(Clone, Copy)]
enum PaletteRow {
    Header(&'static str),
    Command(usize),
}

pub(crate) struct CommandPaletteView {
    pub(crate) query_input: Entity<components::TextInput>,
    tab_scope: TabScope,
    pub(crate) restore_focus: Option<FocusHandle>,
    fallback_focus: Option<FocusHandle>,
    root_view: WeakEntity<GitCometView>,
    /// Extension commands, fixed when the window is built.
    extension_commands: &'static [CommandEntry],
    context: PaletteContext,
    open: bool,
    query: SharedString,
    matches: Vec<CommandMatch>,
    rows: Vec<PaletteRow>,
    command_row_indices: Vec<usize>,
    selected_index: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    _input_subscription: gpui::Subscription,
}

impl CommandPaletteView {
    pub(crate) fn new(
        has_active_repo: bool,
        root_view: WeakEntity<GitCometView>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let query_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Search commands…".into(),
                    chrome: components::TextInputChrome::None,
                    // Tab walks the command list.
                    tab: components::TextInputTab::Report,
                    ..Default::default()
                },
                cx,
            )
        });
        let input_subscription = cx.observe_in(&query_input, window, |this, input, window, cx| {
            this.handle_input_notification(input, window, cx);
        });

        Self {
            query_input,
            tab_scope: TabScope::modal(cx),
            restore_focus: None,
            fallback_focus: None,
            root_view,
            extension_commands: super::extension_host::palette_entries(cx),
            context: PaletteContext {
                has_active_repo,
                ..PaletteContext::default()
            },
            open: false,
            query: SharedString::default(),
            matches: Vec::new(),
            rows: Vec::new(),
            command_row_indices: Vec::new(),
            selected_index: None,
            scroll_handle: UniformListScrollHandle::default(),
            _input_subscription: input_subscription,
        }
    }

    /// Refresh what commands are enabled against. Only a repository change
    /// alters which commands are listed; the rest only greys rows out.
    pub(crate) fn set_context(&mut self, context: PaletteContext, cx: &mut gpui::Context<Self>) {
        if self.context == context {
            return;
        }
        let relist = self.context.has_active_repo != context.has_active_repo;
        self.context = context;
        if self.open {
            if relist {
                self.rebuild_cached_results();
                self.clamp_selection();
            }
            cx.notify();
        }
    }

    /// Why `command` cannot run right now, if it cannot.
    fn unavailable(&self, command: &CommandEntry) -> Option<&'static str> {
        command_unavailable_reason(command, &self.context)
    }

    pub(crate) fn open(
        &mut self,
        restore_focus: Option<FocusHandle>,
        fallback_focus: FocusHandle,
        context: PaletteContext,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open = true;
        self.restore_focus = restore_focus;
        self.fallback_focus = Some(fallback_focus);
        self.context = context;
        self.query = SharedString::default();
        self.selected_index = None;
        self.rebuild_cached_results();
        if !self.rows.is_empty() {
            self.scroll_handle
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        self.query_input
            .update(cx, |input, cx| input.set_text("", cx));
        let focus = self
            .query_input
            .read_with(cx, |input, _| input.focus_handle());
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        let palette_focus = self
            .query_input
            .read_with(cx, |input, _| input.focus_handle());
        let mut restore_focus = self.restore_focus.take();
        if restore_focus.as_ref() == Some(&palette_focus) {
            restore_focus = None;
        }
        let focus = restore_focus.or_else(|| self.fallback_focus.take());
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn rebuild_cached_results(&mut self) {
        self.matches = filtered_commands_with(
            self.extension_commands,
            self.context.has_active_repo,
            self.query.as_ref(),
        );
        self.rows.clear();
        self.command_row_indices.clear();

        if !self.query.is_empty() {
            if !self.matches.is_empty() {
                self.rows.push(PaletteRow::Header("Results"));
            }
            for command_index in 0..self.matches.len() {
                self.command_row_indices.push(self.rows.len());
                self.rows.push(PaletteRow::Command(command_index));
            }
            return;
        }

        let mut current_category = None;
        for (command_index, command) in self.matches.iter().enumerate() {
            if current_category != Some(command.category) {
                current_category = Some(command.category);
                self.rows.push(PaletteRow::Header(command.category));
            }
            self.command_row_indices.push(self.rows.len());
            self.rows.push(PaletteRow::Command(command_index));
        }
    }

    fn clamp_selection(&mut self) {
        self.selected_index = match (self.selected_index, self.matches.len()) {
            (_, 0) => None,
            (Some(index), len) => Some(index.min(len - 1)),
            (None, _) => None,
        };
    }

    fn scroll_to_selected(&self) {
        if let Some(row_index) = self
            .selected_index
            .and_then(|index| self.command_row_indices.get(index))
        {
            self.scroll_handle
                .scroll_to_item(*row_index, ScrollStrategy::Center);
        }
    }

    fn handle_input_notification(
        &mut self,
        input: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (escape_pressed, arrow_up, shift_tab, arrow_down, tab, enter_pressed) =
            input.update(cx, |input, _| {
                (
                    input.take_escape_pressed(),
                    input.take_arrow_up_pressed(),
                    input.take_shift_tab_pressed(),
                    input.take_arrow_down_pressed(),
                    input.take_tab_pressed(),
                    input.take_enter_pressed(),
                )
            });

        if !self.open {
            return;
        }
        if escape_pressed {
            self.close_and_notify_root(None, window, cx);
            return;
        }

        let query_changed =
            input.read_with(cx, |input, _| input.text().trim() != self.query.as_ref());

        // TextInput also notifies for cursor blinking, selection movement, and
        // focus bookkeeping. Those notifications do not affect palette state.
        if !query_changed && !arrow_up && !shift_tab && !arrow_down && !tab && !enter_pressed {
            return;
        }

        if query_changed {
            self.query = input.read_with(cx, |input, _| {
                SharedString::from(input.text().trim().to_owned())
            });
            self.rebuild_cached_results();
            self.selected_index = (!self.matches.is_empty()).then_some(0);
            if !self.rows.is_empty() {
                self.scroll_handle
                    .scroll_to_item_strict(0, ScrollStrategy::Top);
            }
        }

        if arrow_up || shift_tab {
            self.selected_index = match (self.selected_index, self.matches.len()) {
                (_, 0) => None,
                (Some(index), _) if index > 0 => Some(index - 1),
                (_, len) => Some(len - 1),
            };
            self.scroll_to_selected();
            cx.notify();
            return;
        }

        if arrow_down || tab {
            self.selected_index = match (self.selected_index, self.matches.len()) {
                (_, 0) => None,
                (Some(index), len) if index + 1 < len => Some(index + 1),
                _ => Some(0),
            };
            self.scroll_to_selected();
            cx.notify();
            return;
        }

        if enter_pressed {
            // A selected but disabled command does nothing — falling through to
            // another match would run something the user did not pick.
            let command = match self.selected_index {
                Some(index) => self.matches.get(index),
                None => self
                    .matches
                    .iter()
                    .find(|command| self.unavailable(command).is_none()),
            }
            .filter(|command| self.unavailable(command).is_none())
            .map(|command| SharedString::from(command.id));
            if let Some(command) = command {
                self.close_and_notify_root(Some(command), window, cx);
            }
            return;
        }

        cx.notify();
    }

    fn close_and_notify_root(
        &mut self,
        command: Option<SharedString>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close(window, cx);
        let root_view = self.root_view.clone();
        let _ = root_view.update(cx, |root, root_cx| {
            root.command_palette_did_close(command.as_deref(), window, root_cx);
        });
    }

    fn render_label(
        &self,
        label: &str,
        positions: &[usize],
        color: gpui::Rgba,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let highlight = gpui::HighlightStyle {
            color: Some(theme.colors.accent.foreground.into_color()),
            font_weight: Some(FontWeight::BOLD),
            ..gpui::HighlightStyle::default()
        };
        let mut ranges: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = Vec::new();
        for &position in positions {
            match ranges.last_mut() {
                Some((range, _)) if range.end == position => range.end = position + 1,
                _ => ranges.push((position..position + 1, highlight)),
            }
        }
        let focus_range = ranges.first().map(|(range, _)| range.clone());
        let mut text = components::TruncatedText::new(label.to_owned(), theme.ui_text(14.0))
            .profile(components::TextTruncationProfile::End)
            .text_color(color);
        if let Some(focus_range) = focus_range {
            text = text.focus_range(Some(focus_range));
        }
        if !ranges.is_empty() {
            text = text.highlights(ranges);
        }
        text.render(cx).into_any_element()
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = AppTheme::current(cx);
        let ui_scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale);
        let row_height = scaled_px(36.0);
        let selected_overlay = theme.active_overlay();

        range
            .filter_map(|row_index| {
                let row = *self.rows.get(row_index)?;
                let (element, selected) = match row {
                    PaletteRow::Header(title) => (
                        div()
                            .h(row_height)
                            .w_full()
                            .flex()
                            .items_center()
                            .px(scaled_px(14.0))
                            .text_size(theme.ui_text(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.colors.foreground.secondary)
                            .child(title)
                            .into_any_element(),
                        false,
                    ),
                    PaletteRow::Command(command_index) => {
                        let command = self.matches.get(command_index)?;
                        let command_id: SharedString = command.id.into();
                        let command_id_for_click = command_id.clone();
                        let selected = self.selected_index == Some(command_index);
                        let unavailable = self.unavailable(command);
                        let command_row = div()
                            // Without an id gpui never repaints on mouse-move,
                            // so the hover fill below would be computed and
                            // dropped every frame. The tooltip needs it too.
                            .id(("command_palette_row", command_index))
                            .h(row_height)
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(scaled_px(12.0))
                            .px(scaled_px(10.0))
                            .rounded(px(theme.radii.row))
                            .control_interaction(
                                controls::InteractionStyle::new(theme),
                                controls::InteractionState::default()
                                    .selected(selected, selected_overlay)
                                    .disabled(unavailable.is_some()),
                            );
                        let command_row = match unavailable {
                            None => command_row.on_activate(
                                false,
                                controls::ControlActivation::Composite,
                                cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                                    this.close_and_notify_root(
                                        Some(command_id_for_click.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                            Some(reason) => command_row
                                .debug_selector(move || {
                                    format!("command_palette_disabled_{command_id}")
                                })
                                .gitcomet_disabled_tooltip(theme, reason),
                        };

                        let label_color = if unavailable.is_some() {
                            theme.colors.foreground.disabled
                        } else {
                            theme.colors.foreground.primary
                        };
                        let display_label =
                            if self.context.is_bare && command.id == Command::AnnexGetAll.id() {
                                format!("{} (all versions)", command.label())
                            } else {
                                command.label().into_owned()
                            };
                        let label = div()
                            .flex()
                            .items_center()
                            .gap(scaled_px(4.0))
                            .overflow_hidden()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.render_label(
                                &display_label,
                                &command.positions,
                                label_color,
                                cx,
                            ));

                        let mut content = command_row.child(label);
                        match unavailable {
                            // The palette is keyboard-first and a hover tooltip
                            // never shows for an arrow-key selection, so the
                            // selected disabled row spells out why in place.
                            Some(reason) if selected => {
                                content = content.child(
                                    div()
                                        .debug_selector(|| {
                                            "command_palette_unavailable_reason".to_string()
                                        })
                                        .flex_none()
                                        .text_size(theme.ui_text(12.0))
                                        .text_color(theme.colors.foreground.secondary)
                                        .child(reason),
                                );
                            }
                            Some(_) => {}
                            None => {
                                if let Some(shortcut_text) = command.shortcut.label() {
                                    content = content.child(components::shortcut_keys_compact(
                                        &shortcut_text,
                                        theme.colors.foreground.secondary,
                                        ui_scale,
                                    ));
                                }
                            }
                        }

                        (content.into_any_element(), selected)
                    }
                };
                Some(
                    div()
                        .relative()
                        .h(row_height)
                        .w_full()
                        .when(selected, |row| {
                            row.rounded_tr(px(theme.radii.row))
                                .rounded_br(px(theme.radii.row))
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(scaled_px(3.0))
                                        .rounded_tr(px(theme.radii.row))
                                        .rounded_br(px(theme.radii.row))
                                        .bg(theme.colors.accent.foreground),
                                )
                        })
                        .px(scaled_px(6.0))
                        .child(element)
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for CommandPaletteView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let theme = AppTheme::current(cx);
        let ui_scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale);
        let palette_width = scaled_px(620.0);
        let top_offset = scaled_px(56.0);
        let input_height = scaled_px(48.0);
        let row_height = scaled_px(36.0);
        let list_height = if self.rows.is_empty() {
            scaled_px(72.0)
        } else {
            row_height * self.rows.len().min(10) as f32
        };

        let list_body = if self.rows.is_empty() {
            div()
                .h(list_height)
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .px(scaled_px(12.0))
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child("No matching commands")
                .into_any_element()
        } else {
            let scrollbar_gutter =
                Scrollbar::visible_gutter(&self.scroll_handle, ScrollbarAxis::Vertical);
            let list = uniform_list(
                "command_palette_list",
                self.rows.len(),
                cx.processor(Self::render_rows),
            )
            .h(list_height)
            .pr(scrollbar_gutter)
            .track_scroll(&self.scroll_handle);
            let list = restrict_scroll_to_vertical_axis(list);
            let scrollbar = Scrollbar::new("command_palette_scrollbar", self.scroll_handle.clone())
                .render(theme);
            div()
                .id("command_palette_list_container")
                .relative()
                .w_full()
                .h(list_height)
                .min_w(px(0.0))
                .child(list)
                .child(scrollbar)
                .into_any_element()
        };

        let palette_body = components::modal_surface(theme)
            .tab_scope(&self.tab_scope)
            .child(
                div()
                    .w_full()
                    .h(input_height)
                    .flex()
                    .items_center()
                    .px(scaled_px(14.0))
                    .border_b_1()
                    .border_color(theme.colors.stroke.subtle)
                    .child(self.query_input.clone()),
            )
            .child(list_body);

        let scrim = components::modal_scrim(theme)
            .id("command_palette_scrim")
            .on_pointer_click(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.close_and_notify_root(None, window, cx);
                }),
            );

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(scrim)
            .child(
                div()
                    .absolute()
                    .top(top_offset)
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w(palette_width)
                            .max_w(palette_width)
                            .child(palette_body),
                    ),
            )
            .into_any_element()
    }
}

/// Case-insensitive subsequence match of `query` inside `label` (both ASCII).
/// Returns `(score, matched byte positions)`; lower scores are better.
/// Contiguous matches beat gapped ones, word-boundary hits beat mid-word hits,
/// and earlier matches beat later ones — so "push" ranks "Push" over
/// "Force Push", and "cb" still finds "Create Branch".
fn fuzzy_subsequence_match(label: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    let label_bytes = label.as_bytes();
    let mut positions = Vec::with_capacity(query.len());
    let mut gaps: i32 = 0;
    let mut boundary_hits: i32 = 0;
    let mut search_from = 0usize;

    for query_byte in query.bytes() {
        let target = query_byte.to_ascii_lowercase();
        let found = label_bytes
            .iter()
            .enumerate()
            .skip(search_from)
            .find(|(_, label_byte)| label_byte.to_ascii_lowercase() == target)
            .map(|(ix, _)| ix)?;

        if positions.last().is_some_and(|&prev| found > prev + 1) {
            gaps += 1;
        }
        if found == 0 || !label_bytes[found - 1].is_ascii_alphanumeric() {
            boundary_hits += 1;
        }
        positions.push(found);
        search_from = found + 1;
    }

    let first = positions.first().copied().unwrap_or(0) as i32;
    Some((gaps * 100 - boundary_hits * 20 + first, positions))
}

#[cfg(test)]
mod tests {

    #[test]
    fn git_annex_commands_explain_each_missing_precondition() {
        let base = PaletteContext {
            has_active_repo: true,
            repo_uses_annex: true,
            annex_initialized: true,
            ..Default::default()
        };
        assert_eq!(unavailable_reason(Needs::GitAnnexInitialized, &base), None);
        assert_eq!(
            unavailable_reason(Needs::GitAnnexAdjusted, &base),
            Some("Only available on a git-annex adjusted branch")
        );
        let uninitialized = PaletteContext {
            annex_initialized: false,
            ..base.clone()
        };
        assert_eq!(
            unavailable_reason(Needs::GitAnnexRepo, &uninitialized),
            None
        );
        assert!(unavailable_reason(Needs::GitAnnexInitialized, &uninitialized).is_some());
        let missing = PaletteContext {
            git_annex_missing: true,
            ..base
        };
        assert!(
            unavailable_reason(Needs::GitAnnexRepo, &missing)
                .unwrap()
                .contains("Install git-annex")
        );
    }

    #[test]
    fn annex_restage_needs_an_initialized_annex() {
        let entry = COMMANDS
            .iter()
            .find(|entry| entry.id == "annex-restage")
            .expect("palette lists the restage command");
        assert!(matches!(entry.needs, Needs::GitAnnexInitialized));
        assert!(entry.requires_repo);
    }

    #[test]
    fn git_lfs_commands_explain_missing_tool_and_unused_repo() {
        let ctx = PaletteContext {
            has_active_repo: true,
            git_lfs_missing: true,
            ..Default::default()
        };
        assert!(
            unavailable_reason(Needs::GitLfsTool, &ctx)
                .unwrap()
                .contains("Install Git LFS")
        );
        let ctx = PaletteContext {
            has_active_repo: true,
            ..Default::default()
        };
        assert_eq!(unavailable_reason(Needs::GitLfsTool, &ctx), None);
        assert_eq!(
            unavailable_reason(Needs::GitLfsRepo, &ctx),
            Some("This repository does not use Git LFS")
        );
        let ctx = PaletteContext {
            repo_uses_lfs: true,
            ..ctx
        };
        assert_eq!(unavailable_reason(Needs::GitLfsRepo, &ctx), None);
    }
    use super::*;

    #[test]
    fn sequencer_commands_are_unavailable_while_one_is_running() {
        let ctx = PaletteContext {
            has_active_repo: true,
            sequencer: true,
            sequencer_busy: true,
            ..PaletteContext::default()
        };

        for needs in [Needs::Sequencer, Needs::SequencerResolved] {
            assert_eq!(
                unavailable_reason(needs, &ctx),
                Some("Wait for the running Git operation to finish"),
                "the action bar disables these; the palette must agree"
            );
        }

        let idle = PaletteContext {
            sequencer_busy: false,
            ..ctx
        };
        assert_eq!(unavailable_reason(Needs::Sequencer, &idle), None);
    }

    #[test]
    fn global_settings_is_findable_with_or_without_the_scope() {
        for query in ["global settings", "open settings"] {
            let matches = filtered_commands(false, query);
            let command = matches
                .first()
                .expect("expected the global settings command");
            assert_eq!(command.id, Command::OpenSettings.id());
            assert_eq!(command.label(), "Open Global Settings");
        }
    }

    #[test]
    fn keyword_matches_find_commands_their_label_no_longer_spells_out() {
        let matches = filtered_commands(true, "recent");

        let ids = matches.iter().map(|m| m.id).collect::<Vec<_>>();
        assert!(
            ids.contains(&"switch-repository"),
            "expected the repository switcher to stay reachable by its old wording, got {ids:?}"
        );
        let switcher = matches
            .iter()
            .find(|m| m.id == "switch-repository")
            .expect("switcher match");
        assert!(
            switcher.positions.is_empty(),
            "keyword hits must not highlight unrelated label bytes"
        );
    }

    #[test]
    fn label_matches_outrank_keyword_matches() {
        let matches = filtered_commands(true, "re");
        let first = matches.first().expect("at least one match");

        assert!(
            !first.positions.is_empty(),
            "expected a label match to lead, got the keyword hit {}",
            first.label
        );
    }

    #[test]
    fn fuzzy_match_finds_subsequences_across_words() {
        let (_, positions) = fuzzy_subsequence_match("Create Branch", "cb").expect("match");
        assert_eq!(positions, vec![0, 7]);
        assert!(fuzzy_subsequence_match("Create Branch", "xq").is_none());
    }

    #[test]
    fn contiguous_matches_rank_above_gapped_ones() {
        let (push_score, _) = fuzzy_subsequence_match("Push", "push").expect("match");
        let (pull_stash_score, _) = fuzzy_subsequence_match("Pull Stash", "push").expect("match");
        assert!(
            push_score < pull_stash_score,
            "exact word must outrank scattered letters ({push_score} vs {pull_stash_score})"
        );
    }

    #[test]
    fn filtered_commands_ranks_prefix_hits_first_and_keeps_positions() {
        let matches = filtered_commands(true, "push");
        let first = matches.first().expect("at least one match");
        assert_eq!(first.label, "Push");
        assert_eq!(first.positions, vec![0, 1, 2, 3]);
        assert!(
            matches.iter().any(|m| m.label == "Force Push"),
            "substring hits elsewhere in the label must still be included"
        );
    }

    #[test]
    fn filtered_commands_without_query_lists_everything_available() {
        let with_repo = filtered_commands(true, "");
        let without_repo = filtered_commands(false, "");
        assert_eq!(with_repo.len(), COMMANDS.len());
        assert!(without_repo.len() < with_repo.len());
        assert!(with_repo.iter().all(|m| m.positions.is_empty()));
    }

    #[test]
    fn visual_list_index_accounts_for_grouped_and_search_headers() {
        let grouped = filtered_commands(true, "");
        let branch_index = grouped
            .iter()
            .position(|command| command.id == "create-branch")
            .expect("Create Branch command");
        assert_eq!(
            command_list_item_index(&grouped, branch_index, false),
            branch_index + 3,
            "Commit, Working Copy, and Branch headers precede Create Branch"
        );

        let results = filtered_commands(true, "branch");
        assert_eq!(
            command_list_item_index(&results, 0, true),
            1,
            "search results have one shared header"
        );
    }

    #[test]
    fn locate_file_in_explorer_is_a_repository_command() {
        assert_eq!(
            filtered_commands(true, "open in file explorer")
                .first()
                .map(|command| command.id),
            Some("locate-file-in-explorer")
        );
        // Keep the previous label and common synonyms searchable.
        assert!(
            filtered_commands(true, "show")
                .iter()
                .any(|command| command.id == "locate-file-in-explorer")
        );
        assert!(
            filtered_commands(false, "open in file explorer").is_empty(),
            "there is no file to open without a repository"
        );
    }

    /// The unfiltered palette prints a header each time the category changes,
    /// so a category split across the table shows its header twice. That had
    /// happened to Navigation before this test existed.
    #[test]
    fn every_category_is_one_contiguous_run() {
        let mut seen: Vec<&str> = Vec::new();
        for command in COMMANDS {
            if seen.last() != Some(&command.category) {
                assert!(
                    !seen.contains(&command.category),
                    "{:?} is split: its entries must sit together in COMMANDS",
                    command.category
                );
                seen.push(command.category);
            }
        }
    }

    #[test]
    fn worktree_commands_need_a_linked_worktree_tab() {
        let main = PaletteContext {
            has_active_repo: true,
            worktree_unavailable: Some("This is the main worktree."),
            worktree_update_unavailable: Some("This is the main worktree."),
            ..PaletteContext::default()
        };
        for needs in [
            Needs::WorktreeUpdate,
            Needs::WorktreeUnlocked,
            Needs::WorktreeLocked,
        ] {
            assert_eq!(
                unavailable_reason(needs, &main),
                Some("This is the main worktree.")
            );
        }
        let linked = PaletteContext {
            has_active_repo: true,
            worktree_locked: true,
            ..PaletteContext::default()
        };
        assert_eq!(unavailable_reason(Needs::WorktreeLocked, &linked), None);
        assert_eq!(
            unavailable_reason(Needs::WorktreeUnlocked, &linked),
            Some("This worktree is already locked")
        );
    }

    #[test]
    fn unavailable_reasons_follow_the_state_they_depend_on() {
        let ctx = PaletteContext {
            has_active_repo: true,
            update_check_unavailable: Some("GITCOMET_NO_UPDATE_CHECK disables update checks."),
            ..PaletteContext::default()
        };
        assert_eq!(
            unavailable_reason(Needs::UpdateCheck, &ctx),
            ctx.update_check_unavailable
        );
        assert_eq!(unavailable_reason(Needs::Nothing, &ctx), None);
        for (needs, met) in [
            (
                Needs::ExternalEditor,
                PaletteContext {
                    external_editor: true,
                    ..ctx.clone()
                },
            ),
            (
                Needs::Merge,
                PaletteContext {
                    merging: true,
                    ..ctx.clone()
                },
            ),
            (
                Needs::Sequencer,
                PaletteContext {
                    sequencer: true,
                    ..ctx.clone()
                },
            ),
            (
                Needs::UpdateCheck,
                PaletteContext {
                    update_check_unavailable: None,
                    ..ctx.clone()
                },
            ),
        ] {
            assert!(
                unavailable_reason(needs, &ctx).is_some(),
                "{needs:?} should be disabled without its state"
            );
            assert_eq!(
                unavailable_reason(needs, &met),
                None,
                "{needs:?} should be enabled once its state holds"
            );
        }
    }

    /// Continue has a second way to be unavailable, mirroring the action bar.
    #[test]
    fn continue_stays_disabled_while_conflicts_remain() {
        let sequencing = PaletteContext {
            sequencer: true,
            ..PaletteContext::default()
        };
        assert_eq!(
            unavailable_reason(Needs::SequencerResolved, &sequencing),
            None
        );
        assert_eq!(
            unavailable_reason(
                Needs::SequencerResolved,
                &PaletteContext {
                    unresolved_conflicts: true,
                    ..sequencing
                }
            ),
            Some("Resolve all conflicts before continuing")
        );
        assert!(unavailable_reason(Needs::SequencerResolved, &PaletteContext::default()).is_some());
    }

    #[test]
    fn each_tag_push_mode_has_its_own_availability() {
        let mut ctx = PaletteContext::default();
        ctx.push_with_tags_unavailable[TagPushMode::All.index()] = Some("no remote");
        assert_eq!(
            unavailable_reason(Needs::PushWithTags(TagPushMode::All), &ctx),
            Some("no remote")
        );
        assert_eq!(
            unavailable_reason(Needs::PushWithTags(TagPushMode::FollowAnnotated), &ctx),
            None
        );
    }

    /// Asked for explicitly: platform-only commands are listed everywhere and
    /// greyed out where they cannot run, not hidden.
    #[test]
    fn platform_commands_are_listed_everywhere_and_disabled_elsewhere() {
        let ctx = PaletteContext::default();
        assert_eq!(
            unavailable_reason(Needs::MacOs, &ctx).is_none(),
            cfg!(target_os = "macos")
        );
        assert_eq!(
            unavailable_reason(Needs::Linux, &ctx).is_none(),
            cfg!(any(target_os = "linux", target_os = "freebsd"))
        );
        let listed = filtered_commands(true, "")
            .iter()
            .map(|command| command.id)
            .collect::<Vec<_>>();
        for id in ["hide", "hide-others", "install-desktop-integration"] {
            assert!(
                listed.contains(&id),
                "{id} should be listed on every platform"
            );
        }
    }

    #[test]
    fn go_to_is_findable_by_its_label_and_by_its_old_reveal_wording() {
        assert_eq!(
            filtered_commands(true, "go to")
                .first()
                .map(|command| command.id),
            Some("reveal-commit")
        );
        for query in ["reveal", "sha", "revision"] {
            assert!(
                filtered_commands(true, query)
                    .iter()
                    .any(|command| command.id == "reveal-commit"),
                "{query:?} should still find Go to"
            );
        }
        assert!(
            filtered_commands(false, "go to").is_empty(),
            "there is nothing to go to without a repository"
        );
    }

    #[test]
    fn open_remote_in_browser_is_findable_by_forge_words() {
        assert_eq!(
            filtered_commands(true, "open remote")
                .first()
                .map(|command| command.id),
            Some("open-remote-in-browser")
        );
        for query in ["browser", "github", "gitlab", "web"] {
            assert!(
                filtered_commands(true, query)
                    .iter()
                    .any(|command| command.id == "open-remote-in-browser"),
                "{query:?} should find Open remote in web browser"
            );
        }
        assert!(
            !filtered_commands(false, "open remote")
                .iter()
                .any(|command| command.id == "open-remote-in-browser"),
            "there is no remote without a repository"
        );
    }

    #[test]
    fn open_remote_in_browser_shows_the_chord_it_is_bound_to() {
        let entry = COMMANDS
            .iter()
            .find(|command| command.id == "open-remote-in-browser")
            .expect("the palette offers Open remote in web browser");
        // `bind_app_keys` binds `secondary-k`; the label is kept in sync by hand.
        assert_eq!(entry.shortcut, Shortcut::Secondary("K"));
        let expected = if cfg!(target_os = "macos") {
            "Cmd+K"
        } else {
            "Ctrl+K"
        };
        assert_eq!(entry.shortcut.label().as_deref(), Some(expected));
        assert_eq!(entry.label, crate::menu_labels::OPEN_REMOTE_IN_BROWSER);
        assert_eq!(entry.category, "Remotes");
        assert!(entry.requires_repo);
        assert_eq!(entry.needs, Needs::RemoteWebPage);
    }

    #[test]
    fn remote_web_page_need_reports_its_context_reason() {
        let mut ctx = PaletteContext::default();
        assert_eq!(unavailable_reason(Needs::RemoteWebPage, &ctx), None);
        ctx.remote_web_page_unavailable = Some("Add a remote first");
        assert_eq!(
            unavailable_reason(Needs::RemoteWebPage, &ctx),
            Some("Add a remote first")
        );
    }

    #[test]
    fn rename_branch_is_available_for_repository_commands() {
        let matches = filtered_commands(true, "rename branch");
        assert_eq!(
            matches.first().map(|command| command.id),
            Some("rename-branch")
        );
        assert!(
            filtered_commands(false, "rename branch").is_empty(),
            "Rename Branch requires an active repository"
        );
    }

    #[test]
    fn rebase_onto_is_available_for_repository_commands() {
        let matches = filtered_commands(true, "rebase onto");
        assert_eq!(matches.first().map(|command| command.id), Some("rebase"));
        assert!(
            filtered_commands(false, "rebase onto").is_empty(),
            "Rebase Onto requires an active repository"
        );
    }
}
