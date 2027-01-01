//! How a context menu entry looks: its icon slot and colour.
//!
//! Both come from what the entry is (its icon and its action), never from
//! its label, so the same entry keeps its colour and icon whatever language
//! the label is shown in, and a branch, remote or path whose name happens to
//! read "Delete" or "Push" is not coloured as if it were a command.

use super::panels::{AppMenuAction, ContextMenuAction};
use super::{AnnexPopoverKind, AnnexPrompt, PopoverKind, RepoPopoverKind};
use gitcomet_core::large_files::LargeFileCommand;
use gitcomet_ui_kit::components::{ContextMenuIconSlot, ContextMenuTone};
use gpui::SharedString;

pub(super) fn entry_presentation(
    label: &str,
    icon: Option<SharedString>,
    action: &ContextMenuAction,
    reserve_icon_column: bool,
) -> (ContextMenuIconSlot, ContextMenuTone) {
    let mut path = icon
        .as_deref()
        .and_then(context_menu_icon_path)
        .map(SharedString::from);
    let tone = if is_extension_entry(action) {
        let tone = extension_label_tone(label, path.as_deref());
        if path.is_none() && (icon.is_some() || tone == ContextMenuTone::Danger) {
            path = extension_label_icon(label).map(SharedString::from);
        }
        tone
    } else {
        action_tone(action).unwrap_or_else(|| icon_tone(path.as_deref()))
    };
    let slot = match path {
        Some(path) => ContextMenuIconSlot::Icon(path),
        None if reserve_icon_column || icon.is_some() => ContextMenuIconSlot::Reserved,
        None => ContextMenuIconSlot::None,
    };
    (slot, tone)
}

fn icon_tone(icon_path: Option<&str>) -> ContextMenuTone {
    match icon_path {
        Some("icons/trash.svg" | "icons/repo_tab_close.svg") => ContextMenuTone::Danger,
        Some("icons/warning.svg" | "icons/arrow_down.svg" | "icons/minus.svg") => {
            ContextMenuTone::Warning
        }
        Some("icons/arrow_up.svg" | "icons/plus.svg") => ContextMenuTone::Success,
        _ => ContextMenuTone::Neutral,
    }
}

/// The host actions whose colour is not the one their icon implies.
fn action_tone(action: &ContextMenuAction) -> Option<ContextMenuTone> {
    Some(match action {
        ContextMenuAction::CloseRepo { .. }
        | ContextMenuAction::OpenPopover {
            kind: PopoverKind::CloseRepoGroupConfirm(_),
        } => ContextMenuTone::Neutral,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::ResetPrompt { .. },
        } => ContextMenuTone::Danger,
        // Rewrite published history or drop the last copy of a file: red,
        // though their icon is the warning.
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::ForcePushConfirm { .. },
        }
        | ContextMenuAction::OpenPopover {
            kind:
                PopoverKind::Repo {
                    kind:
                        RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(AnnexPrompt::ForceDrop {
                            ..
                        })),
                    ..
                },
        } => ContextMenuTone::Danger,
        ContextMenuAction::DiscardWorktreeChangesSelectionOrPath { .. }
        | ContextMenuAction::ApplyWorktreePatch { reverse: true, .. }
        | ContextMenuAction::DiscardFileEdits { .. }
        | ContextMenuAction::OpenPopover {
            kind: PopoverKind::DiscardFolderChangesConfirm { .. },
        } => ContextMenuTone::Danger,
        // Publishing, though the icons name what is published.
        ContextMenuAction::PushWithTags { .. }
        | ContextMenuAction::RunLargeFileCommand {
            command: LargeFileCommand::LfsPushAll { .. },
            ..
        } => ContextMenuTone::Success,
        // Creating a worktree reads like the green "Create branch" beside it.
        ContextMenuAction::OpenWorktreeAddPrompt { .. } => ContextMenuTone::Success,
        _ => return None,
    })
}

fn context_menu_icon_path(icon: &str) -> Option<&str> {
    let trimmed = icon.trim();
    if trimmed.starts_with("icons/") || trimmed.starts_with("extensions/") {
        return Some(trimmed);
    }
    match trimmed {
        "link" => Some("icons/link.svg"),
        "unlink" => Some("icons/unlink.svg"),
        _ => None,
    }
}

/// Entries an extension contributes, whose labels the extension supplies.
fn is_extension_entry(action: &ContextMenuAction) -> bool {
    matches!(
        action,
        ContextMenuAction::Hosted(_)
            | ContextMenuAction::RunRefMenuItem { .. }
            | ContextMenuAction::RunExtensionCommand { .. }
            | ContextMenuAction::AppMenu(AppMenuAction::ExtensionCommand { .. })
    )
}

// The extension API has no way yet to give a menu entry its colour, so an
// extension's entries are still coloured from their English labels, as every
// entry was before.

fn is_extension_discard(label: &str) -> bool {
    label.starts_with("Discard ") || label.trim_end_matches(['.', '…']) == "Discard"
}

fn extension_label_tone(label: &str, icon_path: Option<&str>) -> ContextMenuTone {
    if label.starts_with("Force push")
        || is_extension_discard(label)
        || label.contains("Delete")
        || label.contains("Drop")
        || label.contains("Remove")
    {
        return ContextMenuTone::Danger;
    }
    if label.contains("Force") || label.contains("Discard") {
        return ContextMenuTone::Warning;
    }
    if label.starts_with("Push") {
        return ContextMenuTone::Success;
    }
    if label.starts_with("Pull") || label.starts_with("Unstage") {
        return ContextMenuTone::Warning;
    }
    if label.starts_with("Stage") {
        return ContextMenuTone::Success;
    }
    icon_tone(icon_path)
}

fn extension_label_icon(label: &str) -> Option<&'static str> {
    if label.starts_with("Force push") {
        return Some("icons/warning.svg");
    }
    if is_extension_discard(label) {
        return Some("icons/refresh.svg");
    }
    if label.starts_with("Pull") {
        return Some("icons/arrow_down.svg");
    }
    if label.starts_with("Push") {
        return Some("icons/arrow_up.svg");
    }
    if label.contains("Delete") || label.contains("Drop") || label.contains("Remove") {
        return Some("icons/trash.svg");
    }
    if label.contains("Tag") {
        return Some("icons/tag.svg");
    }
    if label.contains("Open") && label.contains("location") {
        return Some("icons/folder.svg");
    }
    if label.contains("Open") {
        return Some("icons/open_external.svg");
    }
    if label.starts_with("Stage") {
        return Some("icons/plus.svg");
    }
    if label.starts_with("Unstage") {
        return Some("icons/minus.svg");
    }
    if label.contains("Squash") {
        return Some("icons/arrow_right.svg");
    }
    if label.contains("Edit") {
        return Some("icons/pencil.svg");
    }
    if label.contains("Reset") {
        return Some("icons/refresh.svg");
    }
    if label.contains("Revert") {
        return Some("icons/undo.svg");
    }
    if label.contains("Copy") {
        return Some("icons/copy.svg");
    }
    None
}

#[cfg(test)]
mod tests;
