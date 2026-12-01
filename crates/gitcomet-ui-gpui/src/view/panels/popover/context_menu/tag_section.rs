use super::*;

/// The Tags header's menu: tag HEAD, fetch every remote's tags, and prune the
/// local tags no remote has.
pub(super) fn model(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let loaded = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.remotes.ready());
    let remotes: Vec<String> = loaded
        .map(|remotes| remotes.iter().map(|remote| remote.name.clone()).collect())
        .unwrap_or_default();
    let mut tooltips = FxHashMap::default();
    let mut items = vec![
        ContextMenuItem::Header("Tags".into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Create tag on HEAD…".into(),
            icon: Some("icons/tag.svg".into()),
            shortcut: Some("T".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateTagPrompt {
                    repo_id,
                    target: "HEAD".into(),
                },
            }),
        },
    ];
    if remotes.is_empty() {
        items.push(ContextMenuItem::Entry {
            label: "Fetch tags".into(),
            icon: Some("icons/arrow_down.svg".into()),
            shortcut: None,
            disabled: true,
            action: Box::new(ContextMenuAction::FetchTags {
                repo_id,
                remote: String::new(),
            }),
        });
        tooltips.insert(
            items.len() - 1,
            if loaded.is_some() {
                "No remotes"
            } else {
                "Remotes are still loading"
            }
            .into(),
        );
    } else {
        // One remote keeps the mnemonic; several each get their own entry.
        let single = remotes.len() == 1;
        for remote in remotes {
            items.push(ContextMenuItem::Entry {
                label: format!("Fetch tags from {remote}").into(),
                icon: Some("icons/arrow_down.svg".into()),
                shortcut: single.then(|| "F".into()),
                disabled: false,
                action: Box::new(ContextMenuAction::FetchTags { repo_id, remote }),
            });
        }
    }
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Prune local tags".into(),
        icon: Some("icons/broom.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::PruneLocalTags { repo_id }),
    });

    ContextMenuModel::new(items).with_entry_tooltips(tooltips)
}
