//! The ways to arrange the texts of a merge.

use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffRenderer, merge_compare};
use crate::view::panels::MergeMenuAction;
use crate::view::panes::diff::merge::MergeLayout;
use crate::view::preferences::patch::MergeSetting;

/// The layouts to choose from, with a tick at the one people chose, and the
/// diffs that can take the place of all of them.
pub(super) fn model(pane: &DiffRenderer, cx: &gpui::App) -> ContextMenuModel {
    let mut model = model_for(pane.merge_tool.layout);
    if let Some(compare) = merge_compare::submenu(pane, cx) {
        model.items.extend([ContextMenuItem::Separator, compare]);
    }
    model
}

pub(super) fn submenu(pane: &DiffRenderer) -> ContextMenuItem {
    let chosen = pane.merge_tool.layout;
    let icon = chosen.unwrap_or_default().icon();
    ContextMenuItem::submenu("Layout", icon, model_for(chosen))
}

fn model_for(chosen: Option<MergeLayout>) -> ContextMenuModel {
    let layouts = MergeLayout::ALL.map(Some);
    let entry = |layout: Option<MergeLayout>| ContextMenuItem::Entry {
        label: layout.map_or("Fit to window", MergeLayout::label).into(),
        icon: (layout == chosen).then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::Set(
            MergeSetting::Layout(layout),
        ))),
    };
    ContextMenuModel::new([None].into_iter().chain(layouts).map(entry).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_is_listed_and_the_chosen_one_has_the_tick() {
        for (chosen, ticked) in [
            (None, "Fit to window"),
            (Some(MergeLayout::Columns), "Three columns"),
            (Some(MergeLayout::Stacked), "Result below"),
            (Some(MergeLayout::Cards), "One column"),
        ] {
            let model = model_for(chosen);
            let entries = model.items.iter().filter_map(|item| match item {
                ContextMenuItem::Entry { label, icon, .. } => Some((label.to_string(), icon)),
                _ => None,
            });
            let ticks: Vec<_> = entries
                .filter(|(_, icon)| icon.is_some())
                .map(|(label, _)| label)
                .collect();
            assert_eq!(ticks, [ticked]);
            assert_eq!(model.items.len(), MergeLayout::ALL.len() + 1);
        }
    }
}
