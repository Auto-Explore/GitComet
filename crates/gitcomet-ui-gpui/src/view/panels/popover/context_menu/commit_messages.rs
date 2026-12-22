use super::{CommitId, ContextMenuAction, ContextMenuItem, PopoverHost, RepoId, RepoState};
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::sync::Arc;

/// Commits read between two cancellation checks.
const MESSAGES_PER_READ: usize = 256;

/// Copies the messages of the selected commits when the clicked one is among
/// them, otherwise the clicked commit's own.
pub(super) fn entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    commit_id: &CommitId,
) -> ContextMenuItem {
    let selected = repo
        .filter(|repo| super::commit_selection::selected_commits(repo, commit_id).is_some())
        .map(|repo| Arc::clone(&repo.history_state.multi_selection.commits));
    ContextMenuItem::Entry {
        label: match &selected {
            Some(commits) => format!("Copy {} commit messages", commits.len()).into(),
            None => "Copy commit message".into(),
        },
        icon: Some("icons/copy.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::CopyCommitMessages {
            repo_id,
            commit_ids: selected.unwrap_or_else(|| Arc::new(vec![commit_id.clone()])),
        }),
    }
}

fn read_messages(
    repo: &dyn GitRepository,
    commit_ids: &[CommitId],
    cancellation: &CancellationToken,
) -> anyhow::Result<String> {
    let mut messages = Vec::with_capacity(commit_ids.len());
    for ids in commit_ids.chunks(MESSAGES_PER_READ) {
        cancellation.check_cancelled()?;
        messages.extend(repo.commit_messages(ids)?);
    }
    messages.retain(|message| !message.is_empty());
    anyhow::ensure!(!messages.is_empty(), "There is no message to copy.");
    Ok(messages.join("\n\n"))
}

impl PopoverHost {
    pub(super) fn copy_commit_messages(
        &mut self,
        repo_id: RepoId,
        commit_ids: Arc<Vec<CommitId>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            self.warn_repository_gone(cx);
            return;
        };
        let several = commit_ids.len() > 1;
        // File history can name a commit that the history view does not list,
        // so only a selection needs its rows.
        let ordered: Option<Vec<CommitId>> = if several {
            super::commit_selection::rows_oldest_first(repo, &commit_ids)
                .map(|rows| rows.into_iter().map(|(_, id)| id.clone()).collect())
        } else {
            Some(commit_ids.to_vec())
        };
        let (subject, failure) = if several {
            ("Commit messages", "Could not copy the commit messages.")
        } else {
            ("Commit message", "Could not copy the commit message.")
        };
        self.copy_from_commits(
            repo_id,
            subject,
            failure,
            move |repo, token| {
                let ids = ordered.ok_or_else(|| {
                    anyhow::anyhow!("Some selected commits are no longer in history.")
                })?;
                read_messages(repo, &ids, token)
            },
            cx,
        );
    }
}
