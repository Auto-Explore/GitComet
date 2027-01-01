use super::{App, AppState, Destination, GitCometView, VisitId, Window, repo_key};
use crate::view::panes::diff::DiffViewport;
use gitcomet_core::domain::DiffTarget;
use rustc_hash::FxHashMap;

/// Two visits to one history entry can show different parts of its diff.
#[derive(Default)]
pub(super) struct DiffVisits {
    /// Input can advance the timeline ahead of the published view.
    shown: Option<VisitId>,
    saved: FxHashMap<VisitId, DiffViewport>,
}

impl DiffVisits {
    pub(super) fn stream_file(&self, visit: VisitId) -> Option<Box<DiffTarget>> {
        self.saved.get(&visit)?.stream_file().cloned().map(Box::new)
    }
}

impl GitCometView {
    fn visit_shows_diff(&self, visit: VisitId) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        self.repositories
            .navigation
            .timeline
            .entry(visit)
            .is_some_and(|entry| {
                entry.repo == repo_key(repo)
                    && entry.destination == Destination::History(repo.navigation.history_entry())
            })
    }

    /// The pane still has the outgoing input while the root is handling the
    /// publication. A stream's own reports aren't departures.
    pub(in crate::view) fn save_departing_viewport(&mut self, next: &AppState, cx: &App) {
        if self.state.active_repo == next.active_repo
            && self.state.nav_visit_seq == next.nav_visit_seq
            && self.state.nav_result == next.nav_result
        {
            return;
        }
        // The store may already have rewritten the entry after a scroll.
        // The visit bound at the last publication still owns the drawn pane.
        let Some(visit) = self.repositories.navigation.diff_visits.shown else {
            return;
        };
        let pane = self.diff_renderer.read(cx);
        if pane.active_repo().map(repo_key) == self.active_repo().map(repo_key)
            && let Some(viewport) = pane.capture_diff_viewport(cx)
        {
            self.repositories
                .navigation
                .diff_visits
                .saved
                .insert(visit, viewport);
        }
    }

    pub(in crate::view) fn bind_diff_visit(&mut self, previous: &AppState) {
        let current = self
            .repositories
            .navigation
            .timeline
            .current_id()
            .filter(|&id| self.visit_shows_diff(id));
        let nav = &mut self.repositories.navigation;
        if nav.diff_visits.shown != current || self.state.repos.len() != previous.repos.len() {
            nav.diff_visits
                .saved
                .retain(|id, _| nav.timeline.entry(*id).is_some());
        }
        nav.diff_visits.shown = current;
    }

    pub(super) fn restore_diff_visit(
        &self,
        visit: VisitId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self
            .repositories
            .navigation
            .diff_visits
            .saved
            .contains_key(&visit)
        {
            return;
        }
        // The pane and stream receive the same publication in their own observers.
        cx.defer_in(window, move |root, _, cx| {
            let navigation = &root.repositories.navigation;
            if navigation.timeline.current_id() == Some(visit)
                && navigation.timeline.pending().is_none()
                && root.visit_shows_diff(visit)
                && let Some(saved) = navigation.diff_visits.saved.get(&visit).cloned()
            {
                root.diff_renderer
                    .update(cx, |pane, cx| pane.restore_diff_viewport(saved, cx));
            }
        });
    }
}
