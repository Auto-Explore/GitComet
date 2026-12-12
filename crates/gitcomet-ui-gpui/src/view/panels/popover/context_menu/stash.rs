use super::*;

/// A stash's menu: its title, where and when it was made, then using it
/// (apply, pop, a branch from it), comparing and copying it, and dropping it.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    index: usize,
    message: &str,
) -> ContextMenuModel {
    let parsed = gitcomet_core::domain::StashMessage::parse(message);
    let entry = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.stashes.ready())
        .and_then(|stashes| stashes.iter().find(|stash| stash.index == index));
    let reference = format!("stash@{{{index}}}");
    let mut facts = vec![reference.clone()];
    facts.push(match parsed.branch {
        Some(branch) => format!("on {branch}"),
        None => "detached".to_owned(),
    });
    if let Some(at) = entry.and_then(|entry| entry.created_at) {
        let secs = at
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        facts.push(crate::view::date_time::format_relative_time(
            secs,
            std::time::SystemTime::now(),
        ));
    }

    let mut items = vec![
        ContextMenuItem::Header("Stash".into()),
        ContextMenuItem::Label(components::ContextMenuText::new(parsed.title()).max_lines(2)),
        ContextMenuItem::Description(facts.join(" · ").into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Apply stash".into(),
            icon: Some("icons/refresh.svg".into()),
            shortcut: Some("A".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::ApplyStash { repo_id, index }),
        },
        ContextMenuItem::Entry {
            label: "Pop stash".into(),
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: Some("P".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::PopStash { repo_id, index }),
        },
    ];
    if let Some(entry) = entry {
        items.push(ContextMenuItem::Entry {
            label: "Create branch from stash…".into(),
            icon: Some("icons/git_branch.svg".into()),
            shortcut: Some("B".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashBranchPrompt {
                    repo_id,
                    stash: entry.id.clone(),
                    message: message.to_owned(),
                },
            }),
        });
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Entry {
            label: "Compare with working tree".into(),
            icon: Some("icons/git_compare.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::CompareWithWorkingTree {
                repo_id,
                commit_id: entry.id.clone(),
                label: reference.clone(),
            }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Copy stash SHA".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::CopyCommitSha {
                commit_id: entry.id.clone(),
            }),
        });
    } else {
        items.push(ContextMenuItem::Separator);
    }
    items.push(ContextMenuItem::Entry {
        label: "Copy message".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: None,
        disabled: message.is_empty(),
        action: Box::new(ContextMenuAction::CopyText {
            text: message.to_owned(),
        }),
    });
    let extension_slot = items.len();
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Drop stash…".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::DropStashConfirm {
            repo_id,
            index,
            message: message.to_owned(),
        }),
    });

    ContextMenuModel::new(items).with_extension_slot(extension_slot)
}
