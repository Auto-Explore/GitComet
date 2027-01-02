//! Asks before one commit is folded into the one before it, or dropped.

use super::merge_commit_confirm::merge_commit_destination_label;
use super::{
    AppTheme, ConfirmDialog, DIALOG_420_WIDTH, PopoverHost, commit_mainline, components,
    dialog_cancel_button, warning_note,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CheckedOutHead, CommitRewrite};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::Msg;
use gpui::prelude::*;

/// Why the commit cannot be folded or dropped right now.
pub(super) fn disabled_reason(
    repo: &RepoState,
    commit_id: &CommitId,
    rewrite: CommitRewrite,
) -> Option<&'static str> {
    let position = repo.first_parent_position_from_head(commit_id);
    repo.commit_rewrite_disabled_reason(commit_id, rewrite, position)
}

fn commit_label(this: &PopoverHost, repo_id: RepoId, commit_id: &CommitId) -> String {
    let summary = commit_mainline::commit_summary(this, repo_id, commit_id);
    format!("{} {summary}", commit_id.short()).trim_end().into()
}

/// Detached, no branch loses the commit.
fn drop_effect(repo: Option<&RepoState>) -> &'static str {
    if merge_commit_destination_label(repo) == "HEAD" {
        "The commit and its changes are removed from HEAD."
    } else {
        "The commit and its changes are removed from the current branch."
    }
}

/// What happens to the commits after the rewritten one.
fn later_commits_note(later: usize, rewrite: CommitRewrite) -> Option<String> {
    let rewritten = match later {
        0 => return None,
        1 => "1 later commit is rewritten.".to_string(),
        _ => format!("{later} later commits are rewritten."),
    };
    Some(match rewrite {
        CommitRewrite::Fold => rewritten,
        CommitRewrite::Drop => format!(
            "{rewritten} A later commit left with no changes is removed too. \
             If a later commit conflicts, Git stops so you can resolve it."
        ),
    })
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    commit_id: CommitId,
    expected_head: CheckedOutHead,
    rewrite: CommitRewrite,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let disabled_reason = repo.and_then(|repo| disabled_reason(repo, &commit_id, rewrite));
    // Shown while the action is blocked too, so the buttons stay where they are.
    let plan = repo.and_then(|repo| {
        let position = repo.first_parent_position_from_head(&commit_id);
        repo.commit_rewrite_plan(&commit_id, rewrite, position).ok()
    });

    let (title, effect) = match rewrite {
        CommitRewrite::Fold => (
            "Fold into previous commit",
            "Its changes move into the commit before it, which keeps its message and author:",
        ),
        CommitRewrite::Drop => ("Drop commit", drop_effect(repo)),
    };
    let mut dialog = ConfirmDialog::new(title, DIALOG_420_WIDTH)
        .mono_value(theme, commit_label(this, repo_id, &commit_id))
        .text(theme, effect);
    if let Some(plan) = &plan {
        if rewrite == CommitRewrite::Fold {
            dialog = dialog.mono_value(theme, commit_label(this, repo_id, &plan.parent));
        }
        if let Some(note) = later_commits_note(plan.later_commits, rewrite) {
            dialog = dialog.note(theme, note);
        }
        if let Some(upstream) = &plan.published_on {
            let text = format!(
                "{upstream} already has a commit this replaces, so you will need a force push."
            );
            dialog = dialog.section(
                warning_note(theme, crate::ui_scale::UiScale::current(cx), text)
                    .debug_selector(|| "commit_rewrite_published_warning".to_string())
                    .px_2()
                    .pb_1(),
            );
        }
    }
    let submit = match rewrite {
        CommitRewrite::Fold => components::Button::new("commit_rewrite_go", "Fold")
            .focus_handle(this.history_rewrite_submit_focus_handle.clone())
            .separated_end_slot(super::hotkey_hint(theme, "commit_rewrite_go_hint", "Enter"))
            .style(components::ButtonStyle::Filled),
        // No Enter for it, as in the other dialogs that destroy something.
        CommitRewrite::Drop => components::Button::new("commit_rewrite_go", "Drop")
            .style(components::ButtonStyle::Danger),
    };
    dialog.render(
        theme,
        dialog_cancel_button(
            "commit_rewrite_cancel",
            "commit_rewrite_cancel_hint",
            theme,
            cx,
        ),
        submit
            .disabled_reason(disabled_reason)
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.store.dispatch(Msg::RewriteCommit {
                    repo_id,
                    commit_id: commit_id.clone(),
                    expected_head: expected_head.clone(),
                    rewrite,
                });
                this.close_popover_and_restore_focus(window, cx);
            }),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::drop_effect;
    use gitcomet_state::model::{Loadable, RepoId, RepoState};

    #[test]
    fn a_drop_names_the_branch_only_when_one_is_checked_out() {
        let spec = gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/repo-drop-effect".into(),
        };
        let mut repo = RepoState::new_opening(RepoId(1), spec);
        repo.head_branch = Loadable::Ready("main".into());
        assert!(drop_effect(Some(&repo)).ends_with("the current branch."));
        repo.head_branch = Loadable::Ready("HEAD".into());
        assert!(drop_effect(Some(&repo)).ends_with("HEAD."));
    }
}
