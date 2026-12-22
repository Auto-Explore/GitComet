use super::*;

use crate::kit::components::Shortcut;
use crate::view::commands::Command;

/// One way to add a repository, as the "+" menu and the app menu both list it.
pub(super) struct AddRepoEntry {
    /// Ends the row's debug selector in either menu.
    pub(super) id: &'static str,
    icon: &'static str,
    pub(super) label: &'static str,
    pub(super) shortcut: Shortcut,
    action: AddRepoMenuAction,
    /// The same action as an app command, which asks the window's policy.
    pub(super) command: Command,
}

pub(super) const ENTRIES: [AddRepoEntry; 3] = [
    AddRepoEntry {
        id: "open",
        icon: "icons/disk.svg",
        label: crate::menu_labels::OPEN_REPOSITORY,
        shortcut: Shortcut::Secondary("O"),
        action: AddRepoMenuAction::Open,
        command: Command::OpenRepository,
    },
    AddRepoEntry {
        id: "clone",
        icon: "icons/cloud.svg",
        label: crate::menu_labels::CLONE_REPOSITORY,
        shortcut: Shortcut::None,
        action: AddRepoMenuAction::Clone,
        command: Command::CloneRepository,
    },
    AddRepoEntry {
        id: "init",
        icon: "icons/git_branch.svg",
        label: crate::menu_labels::INITIALIZE_REPOSITORY,
        shortcut: Shortcut::None,
        action: AddRepoMenuAction::Initialize,
        command: Command::InitializeRepository,
    },
];

/// Menu behind the "+" button after the repository tabs: open, clone, or
/// initialize a repository.
pub(super) fn model() -> ContextMenuModel {
    let mut items = Vec::with_capacity(ENTRIES.len());
    let mut debug_selectors =
        FxHashMap::with_capacity_and_hasher(ENTRIES.len(), Default::default());
    for entry in ENTRIES {
        debug_selectors.insert(items.len(), format!("add_repo_menu_{}", entry.id).into());
        items.push(ContextMenuItem::Entry {
            label: entry.label.into(),
            icon: Some(entry.icon.into()),
            shortcut: entry.shortcut.label().map(SharedString::from),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::AddRepoMenu(entry.action)),
        });
    }

    ContextMenuModel::new(items).with_entry_debug_selectors(debug_selectors)
}

pub(super) fn activate(
    this: &mut PopoverHost,
    action: AddRepoMenuAction,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match action {
        AddRepoMenuAction::Open => {
            this.close_popover_and_restore_focus(window, cx);
            let _ = this
                .root_view
                .request(RootRequest::PromptOpenRepo, Some(window), cx);
        }
        AddRepoMenuAction::Clone => {
            let Some(anchor) = this.popover_anchor.clone() else {
                this.close_popover_and_restore_focus(window, cx);
                return;
            };
            this.open_popover(PopoverKind::CloneRepo, anchor, window, cx);
        }
        AddRepoMenuAction::Initialize => {
            this.close_popover_and_restore_focus(window, cx);
            let _ = this
                .root_view
                .request(RootRequest::PromptInitRepo, Some(window), cx);
        }
    }
}
