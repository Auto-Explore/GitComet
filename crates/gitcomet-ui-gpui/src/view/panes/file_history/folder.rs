//! The tab for a folder: a row's commit is selected in History, which marks it
//! here too, and the first file it changed inside the folder is shown.
use super::FileHistoryPaneView;
use crate::view::panes::history::HistoryPrimarySelection;
use gitcomet_core::domain::{CommitId, DiffTarget, is_below};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::msg::Msg;
use gpui::App;

impl FileHistoryPaneView {
    /// The commit History marks, its own unanswered picks included, so that
    /// both lists always mark the same one.
    pub(super) fn selected_in_history(&self, cx: &App) -> Option<CommitId> {
        let (repo_id, _) = self.target.as_ref()?;
        let selection = self
            .history_view
            .upgrade()?
            .read(cx)
            .history_navigation_selection(self.repo(*repo_id)?)?;
        match selection {
            HistoryPrimarySelection::Commit(commit_id) => Some(commit_id),
            HistoryPrimarySelection::WorkingTree | HistoryPrimarySelection::Worktree(_) => None,
        }
    }

    /// What opening the tab shows: nothing new over a working-tree diff in the
    /// folder, else the listed commit already looked at, else the newest.
    pub(super) fn first_folder_pick(
        &self,
        repo: &RepoState,
        folder: &std::path::Path,
        page: &gitcomet_core::domain::LogPage,
        cx: &App,
    ) -> Option<CommitId> {
        let shown = match &repo.diff_state.diff_target {
            Some(DiffTarget::WorkingTree { path, .. }) if is_below(path, folder) => return None,
            Some(DiffTarget::Commit { commit_id, .. }) => Some(commit_id.clone()),
            _ => None,
        };
        [self.selected_in_history(cx), shown]
            .into_iter()
            .flatten()
            .find(|id| page.commits.iter().any(|commit| commit.id == *id))
            .or_else(|| page.commits.first().map(|commit| commit.id.clone()))
    }

    pub(super) fn request_folder(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        folder: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.selected_in_history(cx).as_ref() == Some(&commit_id)
            && self
                .repo(repo_id)
                .is_some_and(|repo| shows_change_inside(repo, &commit_id, &folder))
        {
            return;
        }
        let request_id = self
            .history_view
            .update(cx, |history, cx| {
                cx.notify();
                history.note_history_selection(
                    repo_id,
                    HistoryPrimarySelection::Commit(commit_id.clone()),
                )
            })
            .ok();
        self.send(Msg::ShowFolderChangesAtCommit {
            request_id,
            repo_id,
            commit_id,
            folder,
        });
    }
}

/// Whether the main diff shows what `commit` changed inside `folder`.
fn shows_change_inside(repo: &RepoState, commit: &CommitId, folder: &std::path::Path) -> bool {
    let shown = match &repo.diff_state.diff_target {
        Some(DiffTarget::Commit {
            commit_id,
            path,
            old_path,
            ..
        }) if commit_id == commit => (path, old_path),
        _ => return false,
    };
    !repo.diff_state.content_preview
        && repo
            .history_state
            .commit_details
            .ready()
            .filter(|details| details.id == *commit)
            .and_then(|details| {
                details
                    .files
                    .iter()
                    .find(|file| (&file.path, &file.old_path) == shown)
            })
            .is_some_and(|file| file.is_inside(folder))
}
