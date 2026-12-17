use super::*;
use futures::future::Either;
use std::sync::Arc;

const SELECT_COMMITS: &str =
    "Select at least two commits in history, then right-click one of them.";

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
        icon: Some("icons/arrow_down.svg".into()),
        shortcut: None,
        disabled: multiple && !can_export_series,
        action: Box::new(ContextMenuAction::ExportPatch {
            repo_id,
            commit_id: commit_id.clone(),
            multiple,
        }),
    };
    let mut menu = ContextMenuModel::new(vec![
        patch("Patch…", false),
        patch("Patch multiple commits…", true),
    ]);
    if !can_export_series {
        menu.entry_tooltips.insert(1, SELECT_COMMITS.into());
    }
    ContextMenuItem::submenu("Export", "icons/arrow_down.svg", menu)
}

impl PopoverHost {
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
