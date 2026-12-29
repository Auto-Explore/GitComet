use super::{
    AppTheme, CommitId, ConfirmDialog, DIALOG_420_WIDTH, DiffArea, FileStatusKind, Msg,
    OPEN_REPO_REASON, PopoverHost, PopoverKind, RepoId, RepoState, SharedString, Window,
    components, dialog_cancel_button,
};
use crate::view::OPERATION_RUNNING_REASON;
use gitcomet_core::domain::{RestorePathsLosses, RestorePathsTarget};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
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

/// Turns today's name of the one file in `target` into the name the commit has
/// it under, and returns today's name if that is another file. A file the
/// commit has under no name stays, since restoring it deletes it.
fn use_name_at_commit(
    repo: &dyn GitRepository,
    target: &mut RestorePathsTarget,
) -> Result<Option<PathBuf>> {
    let [path] = target.paths.as_mut_slice() else {
        return Ok(None);
    };
    let Some(then) = repo
        .resolve_file_path_at_commit(path, &target.commit_id)?
        .filter(|then| then != path)
    else {
        return Ok(None);
    };
    let now = std::mem::replace(path, then);
    // On a disk that ignores case, both names lead to the same file.
    let one_file = now.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
        && std::fs::symlink_metadata(repo.spec().workdir.join(&*path)).is_ok();
    Ok((!one_file).then_some(now))
}

impl PopoverHost {
    /// Asks before restoring, once Git has said what would be lost.
    /// `follow_renames` says that `paths` is one file by today's name.
    pub(super) fn ask_to_restore_paths(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        paths: Vec<PathBuf>,
        follow_renames: bool,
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
        cx.spawn_in(window, async move |host, cx| {
            let read = request.run(CancellationToken::new(), move |repo, cancellation| {
                let repo = repo.ok_or_else(|| "The repository was closed.".to_string())?;
                let mut asked = RestorePathsTarget {
                    commit_id,
                    paths,
                    agreed: RestorePathsLosses::default(),
                };
                let renamed_to = if follow_renames {
                    use_name_at_commit(repo, &mut asked).map_err(|error| error.to_string())?
                } else {
                    None
                };
                repo.preview_restore_paths(&asked.commit_id, &asked.paths, cancellation)
                    .map(|target| target.map(|target| (target, renamed_to)).ok_or(asked))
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
                    Ok(Err(asked)) => host.push_toast(
                        components::ToastKind::Success,
                        asked.unchanged_notice(),
                        cx,
                    ),
                    // Something else was opened meanwhile; leave it alone.
                    Ok(Ok(_)) if host.is_open() => {}
                    Ok(Ok((target, renamed_to))) => {
                        let kind = PopoverKind::RestorePathsConfirm {
                            repo_id,
                            target,
                            renamed_to,
                        };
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

fn question(target: &RestorePathsTarget, renamed_to: Option<&PathBuf>) -> String {
    let revision = target.commit_id.short();
    let count = target.paths.len();
    if renamed_to.is_some() {
        return format!("Restore this file from {revision}?");
    }
    match (target.only_deletes(), count) {
        (true, 1) => format!("Delete this file? {revision} does not have it."),
        (true, _) => format!("Delete these {count} files? {revision} does not have them."),
        (false, 1) => format!("Replace this with its version from {revision}?"),
        (false, _) => format!("Replace these {count} files with their versions from {revision}?"),
    }
}

/// The files the dialog names. A loss that covers everything selected is told
/// in a sentence about the selected files, so it has no list of its own.
struct FileLists<'a> {
    selected: Option<&'a [PathBuf]>,
    removed: Option<&'a [PathBuf]>,
    overwritten: Option<&'a [PathBuf]>,
}

impl<'a> FileLists<'a> {
    fn of(target: &'a RestorePathsTarget) -> Self {
        let paths = target.paths.as_slice();
        let RestorePathsLosses {
            removed,
            overwritten,
        } = &target.agreed;
        let covered = [removed, overwritten].map(|loss| target.covers_all(loss));
        let part =
            |loss: &'a [PathBuf], covered: bool| (!loss.is_empty() && !covered).then_some(loss);
        let lists = Self {
            selected: None,
            removed: part(removed, covered[0]),
            overwritten: part(overwritten, covered[1]),
        };
        // The question counts the files. Their names give way to a loss's list
        // unless a sentence below is about them.
        let named = paths.len() == 1
            || covered.contains(&true)
            || (lists.removed.is_none() && lists.overwritten.is_none());
        Self {
            selected: named.then_some(paths),
            ..lists
        }
    }

    /// How many rows each list may have.
    fn rows(&self) -> usize {
        let long = [self.selected, self.removed, self.overwritten]
            .into_iter()
            .flatten()
            .filter(|list| list.len() > 1)
            .count();
        ConfirmDialog::MAX_LISTED_FILES / long.max(1)
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    target: RestorePathsTarget,
    renamed_to: Option<PathBuf>,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = busy_reason(this.state.repos.iter().find(|repo| repo.id == repo_id));
    let revision = target.commit_id.short();
    let paths = &target.paths;
    let losses = &target.agreed;
    let deletes = target.only_deletes();
    let lists = FileLists::of(&target);
    let rows = lists.rows();

    let mut dialog = ConfirmDialog::new("Restore to this commit", DIALOG_420_WIDTH)
        .text(theme, question(&target, renamed_to.as_ref()));
    if let Some(selected) = lists.selected {
        dialog = dialog.file_list_capped(theme, &labels(selected), rows);
    }
    if let Some(removed) = lists.removed {
        dialog = dialog
            .text(
                theme,
                format!("Files {revision} does not have will be deleted:"),
            )
            .file_list_capped(theme, &labels(removed), rows);
    }
    if let Some(overwritten) = lists.overwritten {
        dialog = dialog
            .text(theme, "Unstaged changes will be lost in:")
            .file_list_capped(theme, &labels(overwritten), rows);
    } else if !losses.overwritten.is_empty() {
        dialog = dialog.text(
            theme,
            match paths.len() {
                1 => "Its unstaged changes will be lost.".into(),
                count => format!("Unstaged changes in these {count} files will be lost."),
            },
        );
    }
    if let Some(renamed) = renamed_to {
        dialog = dialog
            .text(theme, "The renamed file stays as it is:")
            .file_list_capped(theme, &labels(&[renamed]), rows);
    }
    let loses_nothing = losses.removed.is_empty() && losses.overwritten.is_empty();
    dialog.note(theme, "The restore is not staged.").render(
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
            assert_eq!(question(&target, None), expected);
        }
        let renamed = RestorePathsTarget {
            commit_id: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
            paths: to_paths(&["old"]),
            agreed: RestorePathsLosses::default(),
        };
        assert_eq!(
            question(&renamed, Some(&"new".into())),
            "Restore this file from 0123456?",
            "nothing is replaced"
        );
    }

    #[test]
    fn the_files_a_sentence_is_about_are_always_named() {
        // Selected, absent from the commit, edited; then what is listed and
        // the rows of each list.
        type Case = [&'static str; 3];
        let cases: [(Case, [Option<&str>; 3], usize); 9] = [
            (["a b c", "", ""], [Some("a b c"), None, None], 8),
            (["a b c", "", "c b a"], [Some("a b c"), None, None], 8),
            (["a b c", "c", "a b c"], [Some("a b c"), Some("c"), None], 8),
            (
                ["a b c", "b c", "a b c"],
                [Some("a b c"), Some("b c"), None],
                4,
            ),
            (["a b c", "a b c", "a"], [Some("a b c"), None, Some("a")], 8),
            (["a b c", "b c", ""], [None, Some("b c"), None], 8),
            (["a b c", "", "a b"], [None, None, Some("a b")], 8),
            (["a b c", "a b", "b c"], [None, Some("a b"), Some("b c")], 4),
            (
                ["dir", "dir/a dir/b", "dir/c dir/d"],
                [Some("dir"), Some("dir/a dir/b"), Some("dir/c dir/d")],
                4,
            ),
        ];
        let to_paths =
            |names: &str| -> Vec<PathBuf> { names.split_whitespace().map(PathBuf::from).collect() };
        for ([paths, removed, overwritten], expected, rows) in cases {
            let target = RestorePathsTarget {
                commit_id: CommitId("0123456".into()),
                paths: to_paths(paths),
                agreed: RestorePathsLosses {
                    removed: to_paths(removed),
                    overwritten: to_paths(overwritten),
                },
            };
            let lists = FileLists::of(&target);
            let shown = [lists.selected, lists.removed, lists.overwritten]
                .map(|list| list.map(<[PathBuf]>::to_vec));
            let name = format!("{paths} | {removed} | {overwritten}");
            assert_eq!(shown, expected.map(|list| list.map(to_paths)), "{name}");
            assert_eq!(lists.rows(), rows, "{name}");
        }
    }
}
