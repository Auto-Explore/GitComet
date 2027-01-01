use super::*;

/// The Tags header's menu: tag HEAD, fetch every remote's tags, and prune the
/// local tags no remote has.
pub(super) fn model(this: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let remotes_state = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .map(|repo| &repo.remotes);
    let remotes: Vec<String> = remotes_state
        .and_then(|remotes| remotes.ready())
        .map(|remotes| remotes.iter().map(|remote| remote.name.clone()).collect())
        .unwrap_or_default();
    let mut items = vec![
        ContextMenuItem::Header("Tags".into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Create tag on HEAD".into(),
            icon: Some("icons/tag.svg".into()),
            shortcut: Some("T".into()),
            disabled_reason: None,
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
            disabled_reason: Some(
                match remotes_state {
                    None => OPEN_REPO_REASON,
                    Some(Loadable::Ready(_)) => "No remotes",
                    Some(Loadable::Error(_)) => {
                        "Remotes could not be loaded. Refresh the repository."
                    }
                    _ => "Remotes are still loading",
                }
                .into(),
            ),
            action: Box::new(ContextMenuAction::FetchTags {
                repo_id,
                remote: String::new(),
            }),
        });
    } else {
        // One remote keeps the mnemonic; several each get their own entry.
        let single = remotes.len() == 1;
        for remote in remotes {
            items.push(ContextMenuItem::Entry {
                label: format!("Fetch tags from {remote}").into(),
                icon: Some("icons/arrow_down.svg".into()),
                shortcut: single.then(|| "F".into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchTags { repo_id, remote }),
            });
        }
    }
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Prune local tags".into(),
        icon: Some("icons/broom.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::PruneLocalTags { repo_id }),
    });

    ContextMenuModel::new(items)
}
