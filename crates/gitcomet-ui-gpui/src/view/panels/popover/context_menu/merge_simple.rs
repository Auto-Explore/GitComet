//! The rules that resolve the simple conflicts of a merge, each with how many
//! it can resolve now.

use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffRenderer};
use crate::view::conflict_resolver::document::SimpleRule;
use crate::view::panels::MergeMenuAction;
use crate::view::panes::diff::merge::SimpleCounts;

pub(super) fn model(pane: &DiffRenderer, cx: &gpui::App) -> ContextMenuModel {
    let merge = pane.merge_view();
    model_for(merge.map_or_else(SimpleCounts::default, |merge| {
        merge.read(cx).simple_counts()
    }))
}

fn model_for(counts: SimpleCounts) -> ContextMenuModel {
    let entry = |(rule, count): (SimpleRule, usize)| {
        let (label, icon) = match rule {
            SimpleRule::Words => ("Edits to different words", "icons/pencil.svg"),
            SimpleRule::Whitespace => ("Only whitespace differs: use Local", "icons/computer.svg"),
            SimpleRule::List => ("Entries added to a list", "icons/list_groups.svg"),
        };
        let nothing = "No conflict that is left is like this.";
        ContextMenuItem::Entry {
            label: format!("{label} ({count})").into(),
            icon: Some(icon.into()),
            shortcut: None,
            disabled_reason: (count == 0).then_some(nothing.into()),
            action: Box::new(ContextMenuAction::Merge(MergeMenuAction::MergeSimple(rule))),
        }
    };
    let title = ContextMenuItem::Header("Merge simple conflicts".into());
    let entries = SimpleRule::ALL.into_iter().zip(counts).map(entry);
    ContextMenuModel::new([title].into_iter().chain(entries).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_without_a_conflict_cannot_be_chosen() {
        let model = model_for([3, 0, 1]);
        let entries: Vec<_> = model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    ..
                } => Some((label.to_string(), disabled_reason.is_none())),
                _ => None,
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("Edits to different words (3)".to_string(), true),
                ("Only whitespace differs: use Local (0)".to_string(), false),
                ("Entries added to a list (1)".to_string(), true),
            ]
        );
    }
}
