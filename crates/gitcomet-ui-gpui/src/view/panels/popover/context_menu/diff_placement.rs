use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffPlacement, PopoverHost};
use gpui::App;

pub(super) fn model(host: &PopoverHost, cx: &App) -> ContextMenuModel {
    model_for(host.primary_diff_renderer.read(cx).placement())
}

fn model_for(current: DiffPlacement) -> ContextMenuModel {
    let mut items = vec![
        ContextMenuItem::Header("Diff panel".into()),
        ContextMenuItem::Separator,
    ];
    items.extend(
        DiffPlacement::ALL
            .into_iter()
            .map(|placement| ContextMenuItem::Entry {
                label: placement.label().into(),
                icon: (placement == current).then_some("icons/check.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::SetDiffPlacement { placement }),
            }),
    );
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
