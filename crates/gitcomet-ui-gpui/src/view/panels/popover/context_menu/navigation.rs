use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel};
use crate::view::nav_timeline::NavigationRow;

/// The places Back or Forward leads to, nearest first: each row's label is
/// the place, with its repository and view on a second line under it.
pub(super) fn model(forward: bool, rows: &[NavigationRow]) -> ContextMenuModel {
    let items = std::iter::once(ContextMenuItem::Header(
        if forward { "Forward to" } else { "Back to" }.into(),
    ))
    .chain(rows.iter().map(|row| ContextMenuItem::Entry {
        label: row.label.clone(),
        icon: None,
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::NavigateTo {
            forward,
            row: row.clone(),
        }),
    }))
    .collect();
    let by_entry = |text: fn(&NavigationRow) -> &gpui::SharedString| {
        rows.iter()
            .enumerate()
            .map(|(row, place)| (row + 1, text(place).clone()))
            .collect()
    };
    ContextMenuModel::new(items)
        .with_entry_details(by_entry(|row| &row.context))
        .with_entry_tooltips(by_entry(|row| &row.label))
}
