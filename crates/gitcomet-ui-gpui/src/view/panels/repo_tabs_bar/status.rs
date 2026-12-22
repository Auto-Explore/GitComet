//! What extensions say goes on in each open repository, for the status slot
//! of its tab.

use crate::view::extension_host;
use gitcomet_extension_api::{
    ContributionId, RepositoryTabDecorator, RepositoryTabStatus, RepositoryViewContext,
    SidebarTone, WindowHost,
};
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gitcomet_ui_kit::theme::AppTheme;
use gpui::App;
use rustc_hash::FxHashMap;

pub(super) struct TabStatuses {
    decorators: Vec<(ContributionId, RepositoryTabDecorator)>,
    revisions: Vec<u64>,
    repositories: Vec<(RepoId, u64)>,
    statuses: FxHashMap<RepoId, RepositoryTabStatus>,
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
    /// repositories moved. Of several that answer for a repository, the one
    /// registered last wins.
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
            let status = self.decorators.iter().rev().find_map(|(_, decorator)| {
                crate::view::perf::extension_dispatch();
                (decorator.status)(&context, cx)
            });
            if let Some(status) = status {
                self.statuses.insert(repo.id, status);
            }
        }
    }

    /// What `repo`'s tab draws in place of its own status. A repository
    /// that is missing on disk has none: its warning stays.
    pub(super) fn of(&self, repo: &RepoState) -> Option<&RepositoryTabStatus> {
        if repo.feedback.missing_on_disk {
            return None;
        }
        self.statuses.get(&repo.id)
    }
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
