//! What extensions say goes on in each open repository, for the two edges
//! of its tab.

use crate::view::extension_host;
use gitcomet_extension_api::{
    ContributionId, RepositoryTabDecorator, RepositoryTabEdge, RepositoryTabStatus,
    RepositoryViewContext, SidebarTone, WindowHost,
};
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gitcomet_ui_kit::icons::{svg_icon, svg_pulse};
use gitcomet_ui_kit::theme::AppTheme;
use gpui::{App, InteractiveElement, IntoElement, ParentElement, px};
use rustc_hash::FxHashMap;

pub(super) struct TabStatuses {
    decorators: Vec<(ContributionId, RepositoryTabDecorator)>,
    revisions: Vec<u64>,
    repositories: Vec<(RepoId, u64)>,
    statuses: FxHashMap<(RepoId, RepositoryTabEdge), RepositoryTabStatus>,
}

impl TabStatuses {
    /// `None` when no extension decorates tabs: the bar then keeps nothing.
    pub(super) fn new(cx: &App) -> Option<Self> {
        let registry = extension_host::registry(cx)?;
        let decorators = registry.repository_tab_decorators();
        if decorators.is_empty() {
            return None;
        }
        Some(Self {
            decorators: decorators.to_vec(),
            revisions: Vec::new(),
            repositories: Vec::new(),
            statuses: FxHashMap::default(),
        })
    }

    /// Asks the decorators again when a signal's revision or the open
    /// repositories moved. Of several of one edge that answer for a
    /// repository, the one registered last wins.
    pub(super) fn sync(&mut self, state: &AppState, host: &WindowHost, cx: &App) {
        let revisions: Vec<u64> = self
            .decorators
            .iter()
            .map(|(_, decorator)| decorator.signal.revision())
            .collect();
        let repositories: Vec<(RepoId, u64)> = state
            .repos
            .iter()
            .map(|repo| (repo.id, repo.lifetime()))
            .collect();
        if revisions == self.revisions && repositories == self.repositories {
            return;
        }
        self.revisions = revisions;
        self.repositories = repositories;
        self.statuses.clear();
        for repo in &state.repos {
            let context = RepositoryViewContext {
                window: host.clone(),
                repository: extension_host::repository_handle(host.id(), repo),
            };
            for edge in [RepositoryTabEdge::Leading, RepositoryTabEdge::Trailing] {
                let status = self
                    .decorators
                    .iter()
                    .rev()
                    .filter(|(_, decorator)| decorator.edge == edge)
                    .find_map(|(_, decorator)| {
                        crate::view::perf::extension_dispatch();
                        (decorator.status)(&context, cx)
                    });
                if let Some(status) = status {
                    self.statuses.insert((repo.id, edge), status);
                }
            }
        }
    }

    /// What `repo`'s tab draws at `edge` for its extensions. A repository
    /// that is missing on disk has none: its warning stays.
    pub(super) fn of(
        &self,
        repo: &RepoState,
        edge: RepositoryTabEdge,
    ) -> Option<&RepositoryTabStatus> {
        if repo.feedback.missing_on_disk {
            return None;
        }
        self.statuses.get(&(repo.id, edge))
    }
}

/// `status`'s icon inside `slot`, the box `repo`'s tab keeps for it at
/// `edge`: in its tone's colour, fading in and out when it pulses.
pub(super) fn drawn_in(
    slot: gpui::Div,
    status: &RepositoryTabStatus,
    repo: RepoId,
    edge: RepositoryTabEdge,
    theme: AppTheme,
) -> gpui::Div {
    let (selector, pulse) = match edge {
        RepositoryTabEdge::Leading => ("repo_tab_status", "repo_tab_status_pulse"),
        RepositoryTabEdge::Trailing => {
            ("repo_tab_trailing_status", "repo_tab_trailing_status_pulse")
        }
    };
    let color = tone_color(theme, status.tone);
    let size = px(super::REPO_TAB_STATUS_ICON_SIZE_PX);
    let icon = if status.pulses {
        svg_pulse((pulse, repo.0), status.icon.clone(), color, size).into_any_element()
    } else {
        svg_icon(status.icon.clone(), color, size).into_any_element()
    };
    slot.debug_selector(move || format!("{selector}_{}", repo.0))
        .child(icon)
}

/// A status's colour on the tab strip, from the window's theme.
pub(super) fn tone_color(theme: AppTheme, tone: SidebarTone) -> gpui::Rgba {
    match tone {
        SidebarTone::Secondary => theme.colors.foreground.secondary,
        SidebarTone::Muted => theme.colors.foreground.disabled,
        SidebarTone::Accent => theme.colors.accent.foreground,
        SidebarTone::Success => theme.colors.status.success.foreground,
        SidebarTone::Warning => theme.colors.status.warning.foreground,
        SidebarTone::Danger => theme.colors.status.danger.foreground,
        _ => theme.colors.foreground.primary,
    }
}
