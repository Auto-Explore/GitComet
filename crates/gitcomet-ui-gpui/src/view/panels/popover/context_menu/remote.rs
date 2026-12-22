use super::*;
use gitcomet_core::permalink;

pub(super) fn model(this: &PopoverHost, repo_id: RepoId, name: &str) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let remote_url = repo
        .and_then(|repo| repo.remotes.ready())
        .and_then(|remotes| remotes.iter().find(|remote| remote.name == name))
        .and_then(|remote| remote.url.as_deref());
    let web_url = remote_url
        .zip(repo)
        .and_then(|(url, repo)| permalink::remote_web_url(url, &repo.ssh_config));

    let mut items = vec![ContextMenuItem::Header("Remote".into())];
    items.push(ContextMenuItem::Label(name.to_owned().into()));
    items.push(ContextMenuItem::Separator);
    for (label, icon, collapsed) in [
        ("Expand all", "icons/chevron_down.svg", false),
        ("Collapse all", "icons/chevron_up.svg", true),
    ] {
        items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some(icon.into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetBranchGroupCollapsedRecursive {
                section: BranchSection::Remote,
                remote: Some(name.to_owned()),
                path: String::new(),
                collapsed,
            }),
        });
    }
    items.push(ContextMenuItem::Separator);
    items.push(super::history_visibility::remote_entry(repo_id, repo, name));
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Fetch".into(),
        icon: Some("icons/arrow_down.svg".into()),
        shortcut: Some("F".into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::FetchRemote {
            repo_id,
            remote: name.to_owned(),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Prune merged branches".into(),
        icon: Some("icons/broom.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::PruneMergedBranches { repo_id }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Prune local tags".into(),
        icon: Some("icons/tag.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::PruneLocalTags { repo_id }),
    });
    items.push(ContextMenuItem::Separator);
    // Focusing a remote seeds the walk from every branch it tracks, so the graph
    // shows that remote's work and nothing else.
    items.push(super::focus::entry(
        this,
        repo_id,
        gitcomet_core::domain::HistoryFocus::remote(name),
    ));
    items.push(ContextMenuItem::Separator);

    let open_in_browser_ix = items.len();
    let open_in_browser_tooltip = match (&web_url, remote_url) {
        (Some(url), _) => url.clone(),
        (None, Some(_)) => "This remote's URL doesn't point to a web page".to_owned(),
        (None, None) => "This remote has no URL".to_owned(),
    };
    items.push(ContextMenuItem::Entry {
        label: "Open in web browser".into(),
        icon: Some("icons/link.svg".into()),
        shortcut: None,
        disabled_reason: web_url
            .is_none()
            .then(|| open_in_browser_tooltip.clone().into()),
        action: Box::new(ContextMenuAction::OpenWebUrl {
            url: web_url.unwrap_or_default(),
        }),
    });

    for (label, kind) in [
        ("Edit fetch URL", RemoteUrlKind::Fetch),
        ("Edit push URL", RemoteUrlKind::Push),
    ] {
        items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/pencil.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::remote(
                    repo_id,
                    RemotePopoverKind::EditUrlPrompt {
                        name: name.to_owned(),
                        kind,
                    },
                ),
            }),
        });
    }

    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Remove remote".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::remote(
                repo_id,
                RemotePopoverKind::RemoveConfirm {
                    name: name.to_owned(),
                },
            ),
        }),
    });

    ContextMenuModel::new(items).with_entry_tooltips(FxHashMap::from_iter([(
        open_in_browser_ix,
        SharedString::from(open_in_browser_tooltip),
    )]))
}
