use super::*;

pub(super) fn model(
    repo_id: RepoId,
    selector: &SharedString,
    target: &CommitId,
) -> ContextMenuModel {
    let sha = target.as_ref().to_string();
    let short: SharedString = sha.get(0..8).unwrap_or(&sha).to_string().into();

    ContextMenuModel::new(vec![
        ContextMenuItem::Header(components::ContextMenuText::new(selector.clone())),
        ContextMenuItem::Label(components::ContextMenuText::new(format!("commit {short}"))),
        ContextMenuItem::Separator,
        super::reset_submenu(repo_id, &sha),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_offers_the_three_reset_modes() {
        let commit_id = CommitId("deadbeefcafe".into());
        let selector: SharedString = "HEAD@{2}".into();
        let model = model(RepoId(1), &selector, &commit_id);

        assert_eq!(model.entry_labels(), ["Reset"]);
        assert_eq!(
            model.submenu("Reset").entry_labels(),
            ["Reset soft", "Reset mixed", "Reset hard"]
        );
    }

    #[test]
    fn reset_and_each_mode_have_red_icons() {
        let reset = super::super::reset_submenu(RepoId(1), "deadbeef");
        let ContextMenuItem::Submenu { tone, menu, .. } = reset else {
            panic!("expected Reset submenu");
        };
        assert_eq!(tone, components::ContextMenuTone::Danger);
        for item in &menu.items {
            let ContextMenuItem::Entry {
                label,
                icon,
                action,
                ..
            } = item
            else {
                panic!("expected reset mode");
            };
            let (slot, tone) = crate::view::menu_presentation::entry_presentation(
                label,
                icon.clone(),
                action,
                false,
            );
            assert!(
                matches!(slot, components::ContextMenuIconSlot::Icon(_)),
                "{label}"
            );
            assert_eq!(tone, components::ContextMenuTone::Danger, "{label}");
        }
    }

    #[test]
    fn each_entry_targets_the_reflog_entrys_commit() {
        let commit_id = CommitId("deadbeefcafe".into());
        let selector: SharedString = "HEAD@{2}".into();
        let model = model(RepoId(1), &selector, &commit_id);

        let modes: Vec<ResetMode> = model
            .submenu("Reset")
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { action, .. } => match action.as_ref() {
                    ContextMenuAction::OpenPopover {
                        kind:
                            PopoverKind::ResetPrompt {
                                repo_id,
                                target,
                                mode,
                            },
                    } => {
                        assert_eq!(*repo_id, RepoId(1));
                        assert_eq!(target, "deadbeefcafe");
                        Some(*mode)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            modes,
            vec![ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard]
        );
    }
}
