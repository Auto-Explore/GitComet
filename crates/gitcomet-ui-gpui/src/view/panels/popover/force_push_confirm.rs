use super::*;
use gitcomet_core::services::ForcePushLease;
use gitcomet_state::model::{AppState, RepoLifetime, RepoState};

fn warned_opening(repo: &RepoState, lease: &ForcePushLease) -> Option<RepoLifetime> {
    repo.warns_on_default_branch_push(&lease.local_branch, &lease.remote, &lease.branch)
        .then(|| repo.lifetime_id())
}

fn confirmed_lease(
    state: &AppState,
    repo_id: RepoId,
    mut lease: ForcePushLease,
    warning: Option<RepoLifetime>,
) -> Option<ForcePushLease> {
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    if state.active_repo != Some(repo_id) || warned_opening(repo, &lease) != warning {
        return None;
    }
    if warning.is_some() {
        let local = repo.current_local_branch()?;
        let target = local.configured_upstream()?;
        if local.name != lease.local_branch
            || local.target != lease.local_head
            || target.remote != lease.remote
            || target.branch != lease.branch
            || repo.push_destinations.get(&lease.remote).copied() != lease.expected_destinations
        {
            return None;
        }
    }
    lease.check_default_branch = warning.is_none()
        && repo.default_branch_warning_enabled()
        && lease.local_branch != lease.branch;
    Some(lease)
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let lease = this.force_push_lease.clone();
    let warning = lease.as_ref().and_then(|lease| {
        this.state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| warned_opening(repo, lease))
    });
    let dialog = ConfirmDialog::new("Force push", DIALOG_420_WIDTH);
    let dialog = if let Some(lease) = lease.as_ref() {
        let dialog = if warning.is_some() {
            dialog.section(
                div()
                    .debug_selector(|| "force_push_default_branch_warning".to_string())
                    .px_2()
                    .py_1()
                    .text_size(theme.ui_text(14.0))
                    .text_color(theme.colors.status.warning.foreground)
                    .child(format!(
                        "You are about to force push from ‘{}’ to ‘{}/{}’, the default branch of ‘{}’.",
                        lease.local_branch, lease.remote, lease.branch, lease.remote
                    )),
            )
        } else {
            dialog
        };
        dialog
            .text(
                theme,
                format!(
                    "This will update {}/{} only if it still points at {} and {} is still checked out at {}.",
                    lease.remote, lease.branch, lease.expected, lease.local_branch, lease.local_head
                ),
            )
            .command(
                theme,
                format!(
                    "git push --force-with-lease=refs/heads/{}:{} {} {}^{{commit}}:refs/heads/{}",
                    lease.branch, lease.expected, lease.remote, lease.local_head, lease.branch
                ),
            )
    } else {
        dialog.text(
            theme,
            "The upstream branch's tip has not loaded, so there is nothing to check the push against.",
        )
    };
    dialog.render(
        theme,
        dialog_cancel_button("force_push_cancel", "force_push_cancel_hint", theme, cx),
        components::Button::new("force_push_go", "Force push with lease")
            .style(components::ButtonStyle::Danger)
            .disabled_when(
                lease.is_none(),
                "Fetch the upstream branch and reopen this dialog to check its tip.",
            )
            .on_click(theme, cx, move |this, _e, _w, cx| {
                let Some(lease) = lease.clone() else {
                    return;
                };
                this.close_popover(cx);
                let current = this
                    .store
                    .snapshot()
                    .and_then(|state| confirmed_lease(&state, repo_id, lease, warning));
                if let Some(lease) = current {
                    this.store
                        .dispatch(Msg::ForcePushWithLease { repo_id, lease });
                } else {
                    this.push_toast(
                        components::ToastKind::Warning,
                        "The branch or destination changed. Review the force push and try again."
                            .into(),
                        cx,
                    );
                }
            }),
        cx,
    )
}
