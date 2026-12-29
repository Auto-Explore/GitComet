use super::*;

pub(in super::super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
    path: &std::path::Path,
) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let is_submodule = repo.is_some_and(|repo| {
        repo.head_gitlink_paths.contains(path)
            || this.bound_diff_state(repo).is_some_and(|diff| {
                diff.submodule_summary
                    .ready()
                    .is_some_and(|summary| summary.path == path)
            })
            || repo
                .submodules
                .ready()
                .is_some_and(|modules| modules.iter().any(|module| module.path == path))
            || repo
                .history_state
                .commit_details
                .ready()
                .is_some_and(|details| {
                    details.id == *commit_id
                        && details
                            .files
                            .iter()
                            .any(|file| file.path == path && file.is_submodule)
                })
    });
    let commit = repo
        .and_then(|repo| repo.history_state.file_history.ready())
        .and_then(|page| page.commits.iter().find(|commit| commit.id == *commit_id));
    let sha = commit_id.as_ref();
    let mut items = vec![ContextMenuItem::Header(
        format!("Commit {}", sha.get(..8).unwrap_or(sha)).into(),
    )];
    if let Some(commit) = commit {
        items.push(ContextMenuItem::Label(
            components::ContextMenuText::new(format!("{} — {}", commit.author, commit.summary))
                .max_lines(4),
        ));
    }
    items.push(ContextMenuItem::Separator);
    let mut entry = |label: &str,
                     icon: &'static str,
                     disabled_reason: Option<SharedString>,
                     action: ContextMenuAction| {
        items.push(ContextMenuItem::Entry {
            label: label.to_owned().into(),
            icon: Some(icon.into()),
            shortcut: None,
            disabled_reason,
            action: Box::new(action),
        });
    };
    entry(
        "Open file at this commit",
        "icons/file.svg",
        None,
        ContextMenuAction::OpenFileAtCommit {
            repo_id,
            commit_id: commit_id.clone(),
            path: path.to_path_buf(),
        },
    );
    entry(
        "Open file at parent",
        "icons/file.svg",
        match commit {
            None => Some("Parent information for this commit is unavailable.".into()),
            Some(commit) if commit.parent_ids.is_empty() => {
                Some("This commit has no parent.".into())
            }
            _ => None,
        },
        ContextMenuAction::OpenFileAtCommitParent {
            repo_id,
            commit_id: commit_id.clone(),
            path: path.to_path_buf(),
        },
    );
    entry(
        "Show changes to this file",
        "icons/open_external.svg",
        None,
        ContextMenuAction::ShowFileChangesAtCommit {
            repo_id,
            commit_id: commit_id.clone(),
            path: path.to_path_buf(),
        },
    );
    entry(
        "Reveal in history",
        "icons/history.svg",
        None,
        ContextMenuAction::RevealHistoryCommit {
            repo_id,
            commit_id: commit_id.clone(),
        },
    );
    entry(
        "Copy SHA",
        "icons/copy.svg",
        None,
        ShaKind::Commit.action(commit_id.clone()),
    );
    items.push(ContextMenuItem::Separator);
    if !is_submodule {
        let change =
            gitcomet_core::domain::ApplyChangeTarget::commit(commit_id.clone(), path.to_path_buf());
        items.push(super::commit_file::apply_change_entry(
            this, repo_id, change,
        ));
        items.push(super::commit_file::restore_followed_file_entry(
            this, repo_id, commit_id, path,
        ));
        items.push(ContextMenuItem::Separator);
    }
    let actions = super::commit::action_items(this, repo_id, commit_id);
    let offset = items.len();
    items.extend(actions.items);
    ContextMenuModel::new(items).with_entry_tooltips(
        actions
            .entry_tooltips
            .into_iter()
            .map(|(ix, text)| (ix + offset, text))
            .collect(),
    )
}
