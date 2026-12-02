use super::*;

pub(super) fn model(host: &PopoverHost) -> ContextMenuModel {
    let stream = host.state.diff_selection_mode == gitcomet_state::model::DiffSelectionMode::Stream;
    model_for_mode(host.diff_content_mode, stream)
}

fn model_for_mode(mode: DiffContentMode, stream: bool) -> ContextMenuModel {
    let check = |enabled: bool| enabled.then_some("icons/check.svg".into());

    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Diff mode".into()),
        ContextMenuItem::Description(
            "Collapsed hides unchanged sections. Full shows the entire file.".into(),
        ),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: DiffContentMode::Collapsed.label().into(),
            icon: check(mode == DiffContentMode::Collapsed),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffContentMode {
                mode: DiffContentMode::Collapsed,
            }),
        },
        ContextMenuItem::Entry {
            label: DiffContentMode::Full.label().into(),
            icon: check(mode == DiffContentMode::Full),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffContentMode {
                mode: DiffContentMode::Full,
            }),
        },
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Scroll through all files".into(),
            icon: check(stream),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffStream { on: !stream }),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_marks_current_mode() {
        let model = super::model_for_mode(DiffContentMode::Collapsed, false);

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
