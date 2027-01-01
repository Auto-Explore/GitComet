use super::{
    ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffPlacement, DiffRenderer,
    GitCometViewMode,
};

pub(super) fn submenu(pane: &DiffRenderer) -> Option<ContextMenuItem> {
    if pane.hosted_decor.is_some()
        || pane.store.binding.is_some()
        || pane.view_mode != GitCometViewMode::Normal
    {
        return None;
    }
    let current = pane.placement();
    Some(ContextMenuItem::submenu(
        "Panel position",
        current.icon(),
        model_for(current),
    ))
}

fn model_for(current: DiffPlacement) -> ContextMenuModel {
    let items = DiffPlacement::ALL
        .into_iter()
        .map(|placement| ContextMenuItem::Entry {
            label: placement.label().into(),
            icon: (placement == current).then_some("icons/check.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffPlacement { placement }),
        })
        .collect();
    ContextMenuModel::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_lists_every_placement_and_ticks_the_current_one() {
        let model = model_for(DiffPlacement::SplitAbove);
        let entries: Vec<_> = model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { label, icon, .. } => {
                    Some((label.to_string(), icon.is_some()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("Full screen".to_string(), false),
                ("Split above".to_string(), true),
                ("Split below".to_string(), false),
                ("Split left".to_string(), false),
                ("Split right".to_string(), false),
                ("Left edge".to_string(), false),
                ("Right edge".to_string(), false),
                ("External window".to_string(), false),
            ]
        );
    }
}
