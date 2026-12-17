use crate::view::caches::short_commit_sha;
use crate::view::extension_panels::{RepoKey, repo_key};
use crate::view::nav_timeline::{Destination, Entry, NavigationRow, Opens};
use crate::view::path_display::repo_path_name;
use crate::view::{App, AppState, DiffTarget, GitCometView, SharedString};
use gitcomet_core::domain::{Commit, CommitId};
use gitcomet_state::model::{MainViewSnapshot, ViewNavDir};
use rustc_hash::FxHashMap;

enum PlaceLabel<'a> {
    Text(SharedString),
    Commit(&'a CommitId),
}

fn history_place_label<'a>(shown: &'a MainViewSnapshot, root: &'static str) -> PlaceLabel<'a> {
    let path = shown.diff_target.as_ref().and_then(|target| match target {
        DiffTarget::WorkingTree { path, .. } | DiffTarget::Commit { path, .. } => Some(path),
        DiffTarget::CommitRange { path, .. } => path.as_ref(),
    });
    if let Some(path) = path {
        return PlaceLabel::Text(path.display().to_string().into());
    }
    if let Some(range) = &shown.range_selection {
        return PlaceLabel::Text(format!("{} → {}", range.from_label, range.to_label).into());
    }
    if let Some(commit) = &shown.selected_commit {
        return PlaceLabel::Commit(commit);
    }
    PlaceLabel::Text(match &shown.worktree_selection {
        Some(worktree) => repo_path_name(worktree),
        None => root.into(),
    })
}

type CommitRows<'a> = FxHashMap<&'a CommitId, Vec<usize>>;

fn fill_commit_labels<'a>(
    rows: &mut [NavigationRow],
    mut requested: CommitRows<'_>,
    commits: impl Iterator<Item = &'a Commit>,
) {
    for commit in commits {
        let Some(indices) = requested.remove(&commit.id) else {
            continue;
        };
        let summary = commit.summary.trim();
        if !summary.is_empty() {
            let short = short_commit_sha(commit.id.as_ref());
            let label: SharedString = format!("{short}  {summary}").into();
            for index in indices {
                rows[index].label = label.clone();
            }
        }
        if requested.is_empty() {
            break;
        }
    }
}

impl GitCometView {
    pub(super) fn navigation_rows_in(
        &self,
        state: &AppState,
        forward: bool,
        cx: &App,
    ) -> Vec<NavigationRow> {
        let dir = if forward {
            ViewNavDir::Forward
        } else {
            ViewNavDir::Back
        };
        let timeline = &self.repositories.navigation.timeline;
        let mut rows = Vec::new();
        let mut requested = FxHashMap::<RepoKey, CommitRows>::default();
        let names_history = crate::view::extension_host::registry(cx)
            .is_some_and(|registry| registry.names_history_places());
        for (visit, opens) in timeline.steps(dir, |entry| self.place_opens(state, entry, cx)) {
            let Some(entry) = timeline.entry(visit) else {
                continue;
            };
            let Some((label, context)) = self.place_name(state, &opens, entry, names_history)
            else {
                continue;
            };
            let label = match label {
                PlaceLabel::Text(label) => label,
                PlaceLabel::Commit(id) => {
                    requested
                        .entry(entry.repo)
                        .or_default()
                        .entry(id)
                        .or_default()
                        .push(rows.len());
                    short_commit_sha(id.as_ref()).to_owned().into()
                }
            };
            rows.push(NavigationRow {
                entry: visit,
                label,
                context,
            });
        }
        for repo in &state.repos {
            if let Some(commits) = requested.remove(&repo_key(repo))
                && let Some(page) = repo.history_state.log.ready()
            {
                fill_commit_labels(&mut rows, commits, page.commits.iter());
            }
        }
        rows
    }

    fn place_name<'a>(
        &self,
        state: &'a AppState,
        opens: &Opens,
        entry: &Entry,
        names_history: bool,
    ) -> Option<(PlaceLabel<'a>, SharedString)> {
        let repo = state
            .repos
            .iter()
            .find(|repo| repo_key(repo) == entry.repo)?;
        let repo_name = crate::view::repository_names::display_name(repo);
        let (label, view): (_, Option<SharedString>) = match (opens, &entry.destination) {
            (Opens::History { entry, .. }, _) => {
                let root = if repo.is_bare() {
                    "History"
                } else {
                    "Working tree"
                };
                let label = entry
                    .and_then(|id| repo.navigation.main_history.get(id))
                    .map_or(PlaceLabel::Text(root.into()), |shown| {
                        history_place_label(shown, root)
                    });
                (label, names_history.then(|| "History".into()))
            }
            (Opens::View { id, .. }, Destination::View { place, .. }) => {
                let title = self.repository_view_title(self.repository_view_index(id)?)?;
                let label = place
                    .as_ref()
                    .map_or_else(|| title.clone(), |place| place.label.clone());
                (PlaceLabel::Text(label), Some(title))
            }
            (Opens::View { .. }, Destination::History(_)) => return None,
        };
        let context = match view {
            Some(view) => format!("{repo_name} · {view}").into(),
            None => repo_name,
        };
        Some((label, context))
    }
}

#[cfg(test)]
mod tests {
    use super::{Commit, CommitId, CommitRows, NavigationRow, fill_commit_labels};
    use crate::view::nav_timeline::VisitId;

    fn commit(id: &str, summary: &str) -> Commit {
        Commit {
            id: CommitId(id.into()),
            parent_ids: Default::default(),
            summary: summary.into(),
            author: "".into(),
            time: std::time::SystemTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn one_pass_fills_repeated_rows_and_stops_after_the_last_requested_commit() {
        let page = [
            commit("deadbeef01", "  Fix navigation  "),
            commit("1234567890", " "),
            commit("deadbeef01", "Duplicate log entry"),
        ];
        let mut rows =
            ["deadbeef", "12345678", "deadbeef", "abcdef01"].map(|label| NavigationRow {
                entry: VisitId(1),
                label: label.into(),
                context: "project · History".into(),
            });
        let mut requested = CommitRows::default();
        requested.insert(&page[0].id, vec![0, 2]);
        requested.insert(&page[1].id, vec![1]);
        let mut scanned = 0;
        fill_commit_labels(&mut rows, requested, page.iter().inspect(|_| scanned += 1));
        assert_eq!(scanned, 2);
        assert_eq!(
            rows.each_ref().map(|row| row.label.as_ref()),
            [
                "deadbeef  Fix navigation",
                "12345678",
                "deadbeef  Fix navigation",
                "abcdef01",
            ]
        );
        let missing = CommitId("abcdef0123".into());
        let mut requested = CommitRows::default();
        requested.insert(&missing, vec![3]);
        fill_commit_labels(&mut rows, requested, page.iter());
        assert_eq!(rows[3].label.as_ref(), "abcdef01");
    }
}
