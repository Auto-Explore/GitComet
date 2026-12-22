use super::*;
use gitcomet_core::domain::HistorySubject;

pub(in super::super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
    subject: &HistorySubject,
) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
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
    if let HistorySubject::File(path) = subject {
        push_file_entries(&mut items, repo_id, commit_id, commit, path);
    }
    items.push(entry(
        "Reveal in history",
        "icons/history.svg",
        None,
        ContextMenuAction::RevealHistoryCommit {
            repo_id,
            commit_id: commit_id.clone(),
        },
    ));
    items.push(entry(
        "Copy SHA",
        "icons/copy.svg",
        None,
        ShaKind::Commit.action(commit_id.clone()),
    ));
    items.push(ContextMenuItem::Separator);
    if let HistorySubject::File(path) = subject
        && !is_submodule(this, repo, commit_id, path)
    {
        items.push(super::commit_file::apply_change_entry(
            this,
            repo_id,
            gitcomet_core::domain::ApplyChangeTarget::commit(commit_id.clone(), path.clone()),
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

fn is_submodule(
    this: &PopoverHost,
    repo: Option<&RepoState>,
    commit_id: &CommitId,
    path: &std::path::Path,
) -> bool {
    repo.is_some_and(|repo| {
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
    })
}

fn entry(
    label: &str,
    icon: &'static str,
    disabled_reason: Option<SharedString>,
    action: ContextMenuAction,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: label.to_owned().into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled_reason,
        action: Box::new(action),
    }
}

fn push_file_entries(
    items: &mut Vec<ContextMenuItem>,
    repo_id: RepoId,
    commit_id: &CommitId,
    commit: Option<&gitcomet_core::domain::Commit>,
    path: &std::path::Path,
) {
    items.push(entry(
        "Open file at this commit",
        "icons/file.svg",
        None,
        ContextMenuAction::OpenFileAtCommit {
            repo_id,
            commit_id: commit_id.clone(),
            path: path.to_path_buf(),
        },
    ));
    items.push(entry(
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
    ));
    items.push(entry(
        "Show changes to this file",
        "icons/open_external.svg",
        None,
        ContextMenuAction::ShowFileChangesAtCommit {
            repo_id,
            commit_id: commit_id.clone(),
            path: path.to_path_buf(),
        },
    ));
}
