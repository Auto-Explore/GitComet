use super::*;

pub(super) fn model(this: &PopoverHost) -> ContextMenuModel {
    let repo_id = this.active_repo_id();
    let repo = this.active_repo();
    let actions =
        repo.map(|repo| crate::view::BranchActions::new(repo, &this.state.large_file_settings));
    let push_unavailable = actions
        .as_ref()
        .and_then(|actions| actions.push().unavailable_reason());
    let push_disabled = repo.is_none() || push_unavailable.is_some();
    let force_push_disabled = actions
        .as_ref()
        .is_none_or(|actions| !actions.has_live_upstream());
    let repo_id = repo_id.unwrap_or(RepoId(0));
    let upstream = actions.as_ref().and_then(|actions| actions.upstream());
    let unavailable = actions
        .as_ref()
        .map_or(Some("No repository is open"), |actions| {
            actions.tag_push_unavailable()
        });
    let force_push_label = if this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.pending.force_push_lease.as_ref())
        .is_some()
    {
        "Force push published amend with lease…"
    } else {
        "Force push (with lease)…"
    };

    let mut model = ContextMenuModel::new(vec![
        ContextMenuItem::Header(super::action_menu_title("Push", upstream).into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Push".into(),
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: None,
            disabled: push_disabled,
            action: Box::new(ContextMenuAction::Push { repo_id }),
        },
    ]);
    if let Some(reason) = push_unavailable {
        model
            .entry_tooltips
            .insert(model.items.len() - 1, reason.into());
    }
    for mode in gitcomet_core::tag_push::TagPushMode::ALL {
        let request = actions
            .as_ref()
            .and_then(|actions| actions.tag_request(mode));
        let preview = repo
            .zip(request.as_ref())
            .and_then(|(repo, request)| super::super::tag_push::preview(repo, request));
        let label = if request.is_some() {
            format!(
                "{} · {}",
                mode.label(),
                super::super::tag_push::summary(preview)
            )
        } else {
            mode.label().to_string()
        };
        let ix = model.items.len();
        model.items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/tag.svg".into()),
            shortcut: None,
            disabled: request.is_none() || push_disabled,
            action: Box::new(ContextMenuAction::PushWithTags { repo_id, mode }),
        });
        if let Some(reason) = unavailable {
            model.entry_tooltips.insert(ix, reason.into());
        } else if let Some(request) = request.as_ref() {
            model
                .entry_tooltips
                .insert(ix, super::super::tag_push::tooltip(request, preview).into());
        }
    }
    model.items.extend(super::large_file::push_items(
        &this.state,
        repo,
        upstream.map(|upstream| upstream.remote.as_str()),
    ));
    model
        .items
        .extend(super::annex::push_items(&this.state, repo));
    // Last, and fenced off: the one entry here that rewrites published history
    // should not sit under a cursor aimed at the ordinary pushes above it.
    model.items.push(ContextMenuItem::Separator);
    model.items.push(ContextMenuItem::Entry {
        label: force_push_label.into(),
        icon: Some("icons/warning.svg".into()),
        shortcut: Some("F".into()),
        disabled: force_push_disabled,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::ForcePushConfirm { repo_id },
        }),
    });
    model
}
