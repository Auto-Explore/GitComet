use super::*;

/// The Stashes header's menu: stash the working tree's changes, pick a stash
/// to apply, pop or drop, and reload the list. Each entry that cannot run says
/// why.
pub(super) fn model(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    // Unknown until loaded, and then not worth blocking on.
    let has_changes = repo
        .and_then(|repo| repo.status.ready())
        .is_none_or(|status| !status.staged.is_empty() || !status.unstaged.is_empty());
    let has_stashes = repo
        .and_then(|repo| repo.stashes.ready())
        .is_none_or(|stashes| !stashes.is_empty());
    let picker =
        |label: &str, icon: &str, shortcut: Option<&str>, purpose| ContextMenuItem::Entry {
            label: label.to_owned().into(),
            icon: Some(icon.to_owned().into()),
            shortcut: shortcut.map(|key| key.to_owned().into()),
            disabled: !has_stashes,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPickerPrompt { repo_id, purpose },
            }),
        };
    let mut tooltips = FxHashMap::default();
    let mut items = vec![
        ContextMenuItem::Header("Stashes".into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Stash changes…".into(),
            icon: Some("icons/plus.svg".into()),
            shortcut: Some("S".into()),
            disabled: !has_changes,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPrompt,
            }),
        },
    ];
    if !has_changes {
        tooltips.insert(items.len() - 1, "No changes to stash".into());
    }
    for (label, icon, shortcut, purpose) in [
        (
            "Apply stash…",
            "icons/refresh.svg",
            Some("A"),
            StashPickerPurpose::Apply,
        ),
        (
            "Pop stash…",
            "icons/arrow_up.svg",
            Some("P"),
            StashPickerPurpose::Pop,
        ),
    ] {
        items.push(picker(label, icon, shortcut, purpose));
        if !has_stashes {
            tooltips.insert(items.len() - 1, "No stashes".into());
        }
    }
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Refresh stashes".into(),
        icon: Some("icons/refresh.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::LoadStashes { repo_id }),
    });
    items.push(ContextMenuItem::Separator);
    items.push(picker(
        "Drop stash…",
        "icons/trash.svg",
        None,
        StashPickerPurpose::Drop,
    ));
    if !has_stashes {
        tooltips.insert(items.len() - 1, "No stashes".into());
    }

    ContextMenuModel::new(items).with_entry_tooltips(tooltips)
}
