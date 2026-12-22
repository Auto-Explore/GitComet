use super::{CommitId, RepoState};
use crate::view::panes::HistoryView;
use rustc_hash::FxHashMap;
use std::cmp::Reverse;

pub(super) fn selected_commits<'a>(
    repo: &'a RepoState,
    clicked: &CommitId,
) -> Option<&'a [CommitId]> {
    let selection = &repo.history_state.multi_selection;
    (selection.is_multi() && selection.contains(clicked)).then_some(selection.commits.as_slice())
}

/// The history rows of `commits`, oldest first, or `None` when the history on
/// screen does not list all of them.
pub(super) fn rows_oldest_first<'a>(
    repo: &RepoState,
    commits: &'a [CommitId],
) -> Option<Vec<(usize, &'a CommitId)>> {
    let history = &repo.history_state;
    let mut rows = if let Some(index) = &history.indexed.range_index {
        commits
            .iter()
            .map(|id| Some((index.position(id.as_ref())?, id)))
            .collect::<Option<Vec<_>>>()?
    } else {
        // The page the pane shows, which stays up while history reloads.
        let page = HistoryView::display_log_page_for_repo(repo)?;
        let positions: FxHashMap<&CommitId, usize> = page
            .commits
            .iter()
            .enumerate()
            .map(|(row, commit)| (&commit.id, row))
            .collect();
        commits
            .iter()
            .map(|id| Some((*positions.get(id)?, id)))
            .collect::<Option<Vec<_>>>()?
    };
    rows.sort_unstable_by_key(|(row, _)| Reverse(*row));
    Some(rows)
}
