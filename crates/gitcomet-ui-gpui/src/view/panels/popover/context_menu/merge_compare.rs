//! The versions of a merge that can be compared in a diff.

use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffRenderer};
use crate::view::panels::MergeMenuAction;
use crate::view::panes::diff::ComparedVersions;
use crate::view::panes::diff::merge::NO_BASE;
use gpui::App;

/// Every two versions, with a tick at those on screen.
pub(super) fn model(pane: &DiffRenderer, cx: &App) -> ContextMenuModel {
    let has_base = pane.merge_has_base(cx);
    let entry = |versions: ComparedVersions| ContextMenuItem::Entry {
        label: pane.compared_versions_label(versions, cx),
        icon: (pane.compared_versions() == Some(versions)).then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: (versions.needs_base() && !has_base).then_some(NO_BASE.into()),
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::Compare(versions))),
    };
    ContextMenuModel::new(ComparedVersions::ALL.map(entry).into())
}

/// Nothing to compare before the file is read.
pub(super) fn submenu(pane: &DiffRenderer, cx: &App) -> Option<ContextMenuItem> {
    let icon = "icons/diff_split.svg";
    pane.merge_view()?;
    Some(ContextMenuItem::submenu(
        "Compare two versions",
        icon,
        model(pane, cx),
    ))
}
