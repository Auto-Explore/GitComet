use super::{
    AppTheme, CommitId, ConfirmDialog, DIALOG_420_WIDTH, DiffArea, FileStatusKind, Msg,
    OPEN_REPO_REASON, PopoverHost, PopoverKind, RepoId, RepoState, SharedString, Window,
    components, dialog_cancel_button,
};
use crate::view::OPERATION_RUNNING_REASON;
use gitcomet_core::domain::{RestorePathsLosses, RestorePathsTarget};
use gitcomet_core::services::CancellationToken;
use gpui::InteractiveElement as _;
use std::path::PathBuf;

fn busy_reason(repo: Option<&RepoState>) -> Option<&'static str> {
    match repo {
        None => Some(OPEN_REPO_REASON),
        Some(repo) => (repo.local_actions_in_flight > 0).then_some(OPERATION_RUNNING_REASON),
    }
}

pub(super) fn disabled_reason(repo: Option<&RepoState>, paths: &[PathBuf]) -> Option<&'static str> {
    busy_reason(repo).or_else(|| {
        let conflicted = repo?
            .status_entries_for_area(DiffArea::Unstaged)?
            .iter()
            .filter(|entry| entry.kind == FileStatusKind::Conflicted)
            .any(|entry| paths.iter().any(|path| entry.path.starts_with(path)));
        conflicted.then_some("Resolve the conflicts here before restoring.")
    })
}

fn labels(paths: &[PathBuf]) -> Vec<SharedString> {
    paths
        .iter()
        .map(|path| path.display().to_string().into())
        .collect()
}

/// Whether a loss covers exactly the restored paths, which the dialog has
/// already listed.
fn covers_all(loss: &[PathBuf], paths: &[PathBuf]) -> bool {
    loss.len() == paths.len() && paths.iter().all(|path| loss.contains(path))
}

impl PopoverHost {
    /// Asks before restoring, once Git has said what would be lost.
    pub(super) fn ask_to_restore_paths(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            self.warn_repository_gone(cx);
            return;
        };
        let lifetime = repo.lifetime();
        let request = self.store.repository_read(repo_id, lifetime);
        let anchor = self.popover_anchor_point();
        let asked = RestorePathsTarget {
            commit_id,
            paths,
            agreed: RestorePathsLosses::default(),
        };
        let (commit_id, paths) = (asked.commit_id.clone(), asked.paths.clone());
        cx.spawn_in(window, async move |host, cx| {
            let read = request.run(CancellationToken::new(), move |repo, cancellation| {
                let repo = repo.ok_or_else(|| "The repository was closed.".to_string())?;
                repo.preview_restore_paths(&commit_id, &paths, cancellation)
                    .map_err(|error| error.to_string())
            });
            let Some(result) = read.await else {
                return;
            };
            let _ = host.update_in(cx, |host, window, cx| {
                // The dialog names no repository, so it may only open over its own.
                let shown = host.state.active_repo == Some(repo_id)
                    && host
                        .state
                        .repos
                        .iter()
                        .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime);
                if !shown {
                    return;
                }
                match result {
                    Ok(None) => host.push_toast(
                        components::ToastKind::Success,
                        asked.unchanged_notice(),
                        cx,
                    ),
                    // Something else was opened meanwhile; leave it alone.
                    Ok(Some(_)) if host.is_open() => {}
                    Ok(Some(target)) => {
                        let kind = PopoverKind::RestorePathsConfirm { repo_id, target };
                        host.open_popover_at(kind, anchor, window, cx);
                    }
                    Err(error) => host.push_toast(
                        components::ToastKind::Error,
                        format!("Could not restore files. {error}"),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}

/// The commit has none of the paths, so restoring only deletes.
fn only_deletes(target: &RestorePathsTarget) -> bool {
    covers_all(&target.agreed.removed, &target.paths)
}

fn question(target: &RestorePathsTarget) -> String {
    let revision = target.commit_id.short();
    let count = target.paths.len();
    match (only_deletes(target), count) {
        (true, 1) => format!("Delete this file? {revision} does not have it."),
        (true, _) => format!("Delete these {count} files? {revision} does not have them."),
        (false, 1) => format!("Replace this with its version from {revision}?"),
        (false, _) => format!("Replace these {count} files with their versions from {revision}?"),
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    target: RestorePathsTarget,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = busy_reason(this.state.repos.iter().find(|repo| repo.id == repo_id));
    let revision = target.commit_id.short();
    let paths = &target.paths;
    let losses = &target.agreed;
    let one = paths.len() == 1;
    let deletes = only_deletes(&target);
    let list_removed = !deletes && !losses.removed.is_empty();
    let overwrites_all = covers_all(&losses.overwritten, paths);
    let list_overwritten = !overwrites_all && !losses.overwritten.is_empty();
    // Two full lists would push the buttons out of the smallest window.
    let rows = if list_removed && list_overwritten {
        4
    } else {
        8
    };

    let mut dialog = ConfirmDialog::new("Restore to this commit", DIALOG_420_WIDTH)
        .text(theme, question(&target));
    // The question counts the files; what they lose matters more than all their
    // names.
    if one || !(list_removed || list_overwritten) {
        dialog = dialog.file_list(theme, &labels(paths));
    }
    if list_removed {
        dialog = dialog
            .text(
                theme,
                format!("Files {revision} does not have will be deleted:"),
            )
            .file_list_capped(theme, &labels(&losses.removed), rows);
    }
    if overwrites_all {
        dialog = dialog.text(
            theme,
            if one {
                "Its unstaged changes will be lost.".into()
            } else {
                format!(
                    "Unstaged changes in these {} files will be lost.",
                    paths.len()
                )
            },
        );
    } else if list_overwritten {
        dialog = dialog
            .text(theme, "Unstaged changes will be lost in:")
            .file_list_capped(theme, &labels(&losses.overwritten), rows);
    }
    let loses_nothing = losses.removed.is_empty() && losses.overwritten.is_empty();
    dialog.note(theme, "Nothing is staged.").render(
        theme,
        dialog_cancel_button(
            "restore_paths_cancel",
            "restore_paths_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new(
            "restore_paths_go",
            if deletes { "Delete" } else { "Restore" },
        )
        .style(if loses_nothing {
            components::ButtonStyle::Filled
        } else {
            components::ButtonStyle::Danger
        })
        .disabled_reason(disabled_reason)
        .on_click(theme, cx, move |this, _e, window, cx| {
            this.store.dispatch(Msg::RestorePaths {
                repo_id,
                target: target.clone(),
            });
            if target.paths.len() > 1 {
                this.details_pane.update(cx, |pane, cx| {
                    pane.clear_commit_list_selections(repo_id);
                    cx.notify();
                });
            }
            this.close_popover_and_restore_focus(window, cx);
        })
        .debug_selector(|| "restore_paths_go".to_string()),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_says_when_files_are_deleted() {
        let to_paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        for (paths, removed, expected) in [
            (
                vec!["a"],
                vec!["a"],
                "Delete this file? 0123456 does not have it.",
            ),
            (
                vec!["a", "b"],
                vec!["b", "a"],
                "Delete these 2 files? 0123456 does not have them.",
            ),
            (
                vec!["a", "b"],
                vec!["b"],
                "Replace these 2 files with their versions from 0123456?",
            ),
            (
                vec!["dir"],
                vec!["dir/a"],
                "Replace this with its version from 0123456?",
            ),
        ] {
            let target = RestorePathsTarget {
                commit_id: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
                paths: to_paths(&paths),
                agreed: RestorePathsLosses {
                    removed: to_paths(&removed),
                    overwritten: Vec::new(),
                },
            };
            assert_eq!(question(&target), expected);
        }
    }
}
