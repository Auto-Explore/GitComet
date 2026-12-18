use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffContentMode};

pub(super) fn model(mode: DiffContentMode, stream: Option<bool>) -> ContextMenuModel {
    let check = |enabled: bool| enabled.then_some("icons/check.svg".into());

    let mut items = vec![
        ContextMenuItem::Header("Diff mode".into()),
        ContextMenuItem::Description(
            "Collapsed hides unchanged sections. Full shows the entire file.".into(),
        ),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: DiffContentMode::Collapsed.label().into(),
            icon: check(mode == DiffContentMode::Collapsed),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffContentMode {
                mode: DiffContentMode::Collapsed,
            }),
        },
        ContextMenuItem::Entry {
            label: DiffContentMode::Full.label().into(),
            icon: check(mode == DiffContentMode::Full),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffContentMode {
                mode: DiffContentMode::Full,
            }),
        },
    ];
    if let Some(stream) = stream {
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Entry {
            label: "Scroll through all files".into(),
            icon: check(stream),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffStream { on: !stream }),
        });
    }
    ContextMenuModel::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_marks_current_mode() {
        let model = super::model(DiffContentMode::Collapsed, Some(false));

        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry { label, icon, .. }
                    if label.as_ref() == DiffContentMode::Collapsed.label()
                        && icon
                            .as_ref()
                            .is_some_and(|icon| icon.as_ref() == "icons/check.svg")
            )
        }));
    }
}
