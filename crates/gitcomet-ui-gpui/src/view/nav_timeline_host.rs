//! The root view's side of the window's Back/Forward timeline: it records
//! the place the window shows when the user gets there, and opens the place
//! Back or Forward leads to.

use super::extension_panels::repo_key;
use super::nav_timeline::{Destination, Entry, Opens};
use super::repository_views::RoutedArea;
use super::*;
use gitcomet_state::model::ViewNavDir;

impl GitCometView {
    /// The place the active repository shows: its selected view, or the
    /// current entry of its own history. A document or a canvas overlay over
    /// it is not a place.
    pub(in crate::view) fn shown_place(&self) -> Option<Entry> {
        let repo = self.active_repo()?;
        let view = self
            .repository_views
            .as_ref()
            .and_then(|router| router.selected_id(repo));
        Some(Entry {
            repo: repo_key(repo),
            destination: match view {
                Some(id) => Destination::View { id: id.clone() },
                None => Destination::History(repo.navigation.main_history.current_id()),
            },
        })
    }

    /// The user chose what the active repository shows.
    pub(in crate::view) fn record_shown_place(&mut self) {
        if let Some(place) = self.shown_place() {
            self.nav_timeline.record(place);
        }
    }

    /// Takes what a state publication says of the place shown: entering a
    /// repository's tab and a step of History are steps, any other change of
    /// History's entry is the same place, and a closed tab's places go.
    pub(in crate::view) fn observe_published_place(
        &mut self,
        previous: &AppState,
        cx: &mut gpui::Context<Self>,
    ) {
        let state = &self.state;
        self.nav_timeline
            .retain_repos(|key| state.repos.iter().any(|repo| repo_key(repo) == key));
        if let Some(place) = self.shown_place() {
            let before = previous
                .active_repo
                .and_then(|id| previous.repos.iter().find(|repo| repo.id == id))
                .filter(|repo| repo_key(repo) == place.repo)
                .map(|repo| &repo.navigation);
            let now = self.active_repo().map(|repo| &repo.navigation);
            match (before, now, &place.destination) {
                (Some(before), Some(now), Destination::History(entry))
                    if self.nav_timeline.current().is_some() =>
                {
                    if before.steps != now.steps {
                        self.nav_timeline.record(place);
                    } else if before.main_history.current_id() != *entry {
                        self.nav_timeline.rewrite_current(place);
                    }
                }
                (Some(_), _, Destination::View { .. }) if self.nav_timeline.current().is_some() => {
                }
                _ => self.nav_timeline.record(place),
            }
        }
        self.nav_timeline.acknowledge(self.state.nav_ack);
        self.sync_timeline_navigation(cx);
    }

    /// What `entry` opens today; `None` when its repository's tab is closed
    /// or its view is no longer registered.
    fn place_opens(&self, entry: &Entry) -> Option<Opens> {
        let repo = self
            .state
            .repos
            .iter()
            .find(|repo| repo_key(repo) == entry.repo)?;
        Some(match &entry.destination {
            Destination::History(id) => {
                let history = &repo.navigation.main_history;
                Opens::History {
                    repo: entry.repo,
                    entry: id
                        .filter(|id| history.get(*id).is_some())
                        .or(history.current_id()),
                }
            }
            Destination::View { id } => {
                self.repository_view_index(id)?;
                Opens::View {
                    repo: entry.repo,
                    id: id.clone(),
                }
            }
        })
    }

    /// The entry Back or Forward leads to, and what it opens.
    pub(in crate::view) fn timeline_step(&self, dir: ViewNavDir) -> Option<(usize, Opens)> {
        self.nav_timeline
            .steps(dir, |entry| self.place_opens(entry))
            .next()
    }

    /// Tells the action bar which of Back and Forward lead somewhere.
    pub(in crate::view) fn sync_timeline_navigation(&self, cx: &mut gpui::Context<Self>) {
        let available =
            [ViewNavDir::Back, ViewNavDir::Forward].map(|dir| self.timeline_step(dir).is_some());
        self.action_bar
            .update(cx, |bar, cx| bar.set_timeline_navigation(available, cx));
    }

    pub(in crate::view) fn step_timeline(
        &mut self,
        dir: ViewNavDir,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some((index, opens)) = self.timeline_step(dir) {
            self.open_timeline_entry(index, opens, window, cx);
        }
    }

    /// Moves the timeline to entry `index` and shows what it opens: the
    /// repository's tab, its view, and for History the entry itself. The
    /// store acknowledges once it has handled the messages, and what they
    /// change until then is this entry's place.
    fn open_timeline_entry(
        &mut self,
        index: usize,
        opens: Opens,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (key, view, entry) = match opens {
            Opens::History { repo, entry } => (repo, None, entry),
            Opens::View { repo, id } => match self.repository_view_index(&id) {
                Some(view) => (repo, Some(view), None),
                None => return,
            },
        };
        let Some(repo) = self
            .state
            .repos
            .iter()
            .find(|repo| repo_key(repo) == key)
            .cloned()
        else {
            return;
        };
        let Some(request) = self.nav_timeline.go_to(index) else {
            return;
        };
        if self.documents_active {
            self.show_repository_canvas(cx);
        }
        let repo_id = repo.id;
        let active = self
            .active_repo()
            .is_some_and(|active| repo_key(active) == key);
        let shown = repo.navigation.main_history.current_id();
        self.select_routed_for_repo(repo, RoutedArea::Main, view, window, cx);
        if !active {
            // A tab shown for its view keeps its History as it was left.
            self.store.dispatch(Msg::SetActiveRepo {
                repo_id,
                at: entry.or(shown),
            });
        } else if let Some(entry) = entry.filter(|entry| Some(*entry) != shown) {
            self.store.dispatch(Msg::GlobalNavSeek { repo_id, entry });
        }
        self.store.dispatch(Msg::AcknowledgeNavigation { request });
        self.sync_timeline_navigation(cx);
        cx.notify();
    }

    /// Opens an act for a move the host makes to `repo_id`'s History through
    /// several messages, such as revealing a commit from another view or
    /// repository: one step, however many changes it takes. The caller
    /// sends the messages, then [`Self::finish_history_jump`].
    pub(in crate::view) fn begin_history_jump(
        &mut self,
        repo_id: RepoId,
    ) -> Option<gitcomet_state::model::NavRequestId> {
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        Some(self.nav_timeline.jump_to(Entry {
            repo: repo_key(repo),
            destination: Destination::History(repo.navigation.main_history.current_id()),
        }))
    }

    pub(in crate::view) fn finish_history_jump(
        &self,
        request: Option<gitcomet_state::model::NavRequestId>,
    ) {
        if let Some(request) = request {
            self.store.dispatch(Msg::AcknowledgeNavigation { request });
        }
    }
}
