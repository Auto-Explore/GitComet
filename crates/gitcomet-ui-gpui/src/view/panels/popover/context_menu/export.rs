use super::{
    CommitId, ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffTarget, Msg, PopoverHost,
    RepoId, RepoState, Window, components,
};
use futures::future::Either;
use gitcomet_core::domain::empty_tree_id_like;
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::sync::Arc;

const SELECT_COMMITS: &str =
    "Select at least two commits in history, then right-click one of them.";

struct PendingCommitCopy {
    cancellation: CancellationToken,
    _on_close: gpui::Subscription,
}

impl gpui::Global for PendingCommitCopy {}

impl Drop for PendingCommitCopy {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

fn selected_commits<'a>(repo: &'a RepoState, clicked: &CommitId) -> Option<&'a [CommitId]> {
    let selection = &repo.history_state.multi_selection;
    (selection.is_multi() && selection.contains(clicked)).then_some(selection.commits.as_slice())
}

pub(super) fn submenu(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    commit_id: &CommitId,
) -> ContextMenuItem {
    let can_export_series = repo
        .and_then(|repo| selected_commits(repo, commit_id))
        .is_some();
    let patch = |label: &'static str, multiple: bool| ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(
            if multiple {
                "icons/file_plus.svg"
            } else {
                "icons/file.svg"
            }
            .into(),
        ),
        shortcut: None,
        disabled_reason: (multiple && !can_export_series).then_some(SELECT_COMMITS.into()),
        action: Box::new(ContextMenuAction::ExportPatch {
            repo_id,
            commit_id: commit_id.clone(),
            multiple,
        }),
    };
    let menu = ContextMenuModel::new(vec![
        patch("Patch", false),
        patch("Patch multiple commits", true),
        ContextMenuItem::Entry {
            label: "Copy changes to clipboard".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::CopyCommitChanges {
                repo_id,
                commit_id: commit_id.clone(),
            }),
        },
    ]);
    ContextMenuItem::submenu("Export", "icons/arrow_down_to_line.svg", menu)
}

fn read_changes(
    repo: &dyn GitRepository,
    commit_id: &CommitId,
    cancellation: &CancellationToken,
) -> anyhow::Result<String> {
    cancellation.check_cancelled()?;
    let commit = repo.resolve_commit(commit_id)?;
    let base = commit
        .parent_ids
        .first()
        .cloned()
        .or_else(|| empty_tree_id_like(&commit.id))
        .ok_or_else(|| anyhow::anyhow!("The commit has no comparison base."))?;
    let target = DiffTarget::commit_range(base, Some(commit.id), None);
    let diff = repo.diff_parsed(&target, None, cancellation)?;
    gitcomet_core::diff::changed_lines_text(&diff).map_err(anyhow::Error::msg)
}

impl PopoverHost {
    pub(super) fn copy_commit_changes(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            self.warn_repository_gone(cx);
            return;
        };
        let lifetime = repo.lifetime();
        let store = self.store.clone();
        let cancellation = CancellationToken::new();
        let on_close = cx.on_release(|_, cx| {
            cx.remove_global::<PendingCommitCopy>();
        });
        cx.set_global(PendingCommitCopy {
            cancellation: cancellation.clone(),
            _on_close: on_close,
        });
        let clipboard_before = crate::clipboard::snapshot(cx);
        cx.spawn(async move |host, cx| {
            let worker = cancellation.clone();
            let read = move || {
                let repo = store
                    .repository(repo_id, lifetime)
                    .ok_or_else(|| anyhow::anyhow!("The repository was closed."))?;
                read_changes(repo.as_ref(), &commit_id, &worker)
            };
            let result = if crate::ui_runtime::current().uses_background_compute() {
                smol::unblock(read).await
            } else {
                read()
            };
            let _ = host.update(cx, |host, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                cx.remove_global::<PendingCommitCopy>();
                if !host
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
                {
                    return;
                }
                match result {
                    Ok(text) => clipboard_before.copy_text_if_unchanged(
                        host.window_id,
                        text,
                        crate::clipboard::CopySource::ContextMenu,
                        "Commit changes",
                        cx,
                    ),
                    Err(error) if clipboard_before.is_current(cx) => host.push_toast(
                        components::ToastKind::Error,
                        format!("Could not copy changes. {error}"),
                        cx,
                    ),
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    pub(super) fn prompt_export_patch(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        multiple: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            self.warn_repository_gone(cx);
            return;
        };
        let lifetime = repo.lifetime();
        let sha = commit_id.as_ref();
        let short = sha.get(..8).unwrap_or(sha);
        let commit_ids: Arc<[CommitId]>;
        let prompt = if multiple {
            let Some(ids) = selected_commits(repo, &commit_id) else {
                self.push_toast(
                    components::ToastKind::Warning,
                    SELECT_COMMITS.to_owned(),
                    cx,
                );
                return;
            };
            commit_ids = ids.into();
            let name = format!("commits-{short}.patch");
            Either::Left(cx.prompt_for_new_path(&repo.spec.workdir, Some(&name)))
        } else {
            let name = format!("commit-{short}.patch");
            commit_ids = [commit_id].into();
            let folder = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Export patch to folder".into()),
                directory: None,
            });
            Either::Right(async move {
                folder.await.map(|result| {
                    result.map(|paths| {
                        paths
                            .and_then(|paths| paths.into_iter().next())
                            .map(|dir| dir.join(name))
                    })
                })
            })
        };
        cx.spawn_in(window, async move |host, cx| {
            let result = prompt.await;
            let _ = host.update_in(cx, |host, _, cx| {
                let dest = match result {
                    Ok(Ok(Some(dest))) => dest,
                    Ok(Ok(None)) => return,
                    Ok(Err(_)) | Err(_) => {
                        host.push_toast(
                            components::ToastKind::Error,
                            "Could not open the patch save dialog.".to_owned(),
                            cx,
                        );
                        return;
                    }
                };
                if !host
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
                {
                    host.warn_repository_gone(cx);
                    return;
                }
                host.store.dispatch(Msg::ExportPatch {
                    repo_id,
                    commit_ids,
                    dest,
                });
            });
        })
        .detach();
    }
}
