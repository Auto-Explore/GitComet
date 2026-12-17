use super::*;

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    section: BranchSection,
) -> ContextMenuModel {
    let pins = this.pinned_branch_count(repo_id, section);
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let git_flow = repo
        .filter(|_| section == BranchSection::Local)
        .map(super::git_flow::section_entry);
    model_for_section(repo_id, section, pins, git_flow)
}

/// `git_flow` is the Local section's Git Flow entry and its off reason.
fn model_for_section(
    repo_id: RepoId,
    section: BranchSection,
    pins: usize,
    git_flow: Option<(ContextMenuItem, Option<SharedString>)>,
) -> ContextMenuModel {
    let header: SharedString = match section {
        BranchSection::Local => "Local".into(),
        BranchSection::Remote => "Remote".into(),
    };
    let mut items = vec![ContextMenuItem::Header(header.into())];
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Switch branch".into(),
        icon: Some("icons/git_branch.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::BranchPicker {
                purpose: BranchPickerPurpose::Checkout,
            },
        }),
    });

    if section == BranchSection::Remote {
        items.push(ContextMenuItem::Entry {
            label: "Add remote…".into(),
            icon: Some("icons/plus.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::remote(repo_id, RemotePopoverKind::AddPrompt),
            }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Fetch all".into(),
            icon: Some("icons/arrow_down.svg".into()),
            shortcut: Some("F".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::FetchAll { repo_id }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Prune merged branches".into(),
            icon: Some("icons/broom.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::PruneMergedBranches { repo_id }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Prune local tags".into(),
            icon: Some("icons/tag.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::PruneLocalTags { repo_id }),
        });
    }

    let mut tooltips = FxHashMap::default();
    if let Some((entry, reason)) = git_flow {
        items.push(ContextMenuItem::Separator);
        items.push(entry);
        if let Some(reason) = reason {
            tooltips.insert(items.len() - 1, reason);
        }
    }

    items.push(ContextMenuItem::Separator);
    let section_name = match section {
        BranchSection::Local => "local",
        BranchSection::Remote => "remote",
    };
    items.push(ContextMenuItem::Entry {
        label: format!("Unpin all {section_name} ({pins})").into(),
        icon: Some("icons/pin.svg".into()),
        shortcut: None,
        disabled: pins == 0,
        action: Box::new(ContextMenuAction::UnpinAllBranches { repo_id, section }),
    });
    ContextMenuModel::new(items).with_entry_tooltips(tooltips)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_section_header_omits_remote_specific_actions() {
        let repo_id = RepoId(7);
        let model = super::model_for_section(repo_id, BranchSection::Remote, 0, None);

        let labels: Vec<&str> = model.entry_labels().into_iter().collect();

        assert!(!labels.contains(&"Edit fetch URL…"));
        assert!(!labels.contains(&"Edit push URL…"));
        assert!(!labels.contains(&"Remove remote…"));
        assert!(!labels.contains(&"Delete remote branch…"));
    }
}
