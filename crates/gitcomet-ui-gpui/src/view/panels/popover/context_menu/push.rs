use super::*;

pub(super) fn model(this: &PopoverHost) -> ContextMenuModel {
    let repo_id = this.active_repo_id();
    let repo = this.active_repo();
    let push_unavailable = repo.map_or(Some(OPEN_REPO_REASON), |repo| {
        push_request(repo, &this.state.large_file_settings).unavailable_reason()
    });
    let force_push_blocker = repo.map_or(Some(OPEN_REPO_REASON), |repo| {
        (!head_branch_has_live_upstream(repo))
            .then_some("Check out a branch with an existing upstream first.")
    });
    let repo_id = repo_id.unwrap_or(RepoId(0));
    let upstream = super::active_branch_tracking_upstream(this);
    let force_push_label = if this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| repo.pending.force_push_lease.as_ref())
        .is_some()
    {
        "Force push published amend with lease"
    } else {
        "Force push (with lease)"
    };

    let mut model = ContextMenuModel::new(vec![
        ContextMenuItem::Header(super::action_menu_title("Push", upstream).into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Push".into(),
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: None,
            disabled_reason: push_unavailable.map(Into::into),
            action: Box::new(ContextMenuAction::Push { repo_id }),
        },
    ]);
    for mode in gitcomet_core::tag_push::TagPushMode::ALL {
        let request = repo.and_then(|repo| {
            super::super::tag_push::request(repo, mode, &this.state.large_file_settings)
        });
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
        let unavailable = this.push_with_tags_unavailable(mode);
        model.items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/tag.svg".into()),
            shortcut: None,
            disabled_reason: unavailable.map(Into::into),
            action: Box::new(ContextMenuAction::PushWithTags { repo_id, mode }),
        });
        if let Some(request) = request.as_ref() {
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
        disabled_reason: force_push_blocker.map(Into::into),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::ForcePushConfirm { repo_id },
        }),
    });
    model
}
