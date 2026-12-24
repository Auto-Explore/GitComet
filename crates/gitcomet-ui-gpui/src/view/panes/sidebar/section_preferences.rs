use super::SidebarPaneView;
use crate::preference_writer::PreferenceWriter;
use crate::view::branch_sidebar::worktree_sort::WorktreeSort;
use crate::view::preference_change::PreferenceChange;
use crate::view::preferences::SidebarPreferences;
use gitcomet_state::session;
use gpui::{App, context::AppContextTask as _};
use std::sync::OnceLock;

/// Newer preferences win when two writes are queued.
fn sidebar_preferences_writer() -> &'static PreferenceWriter {
    static WRITER: OnceLock<PreferenceWriter> = OnceLock::new();
    WRITER.get_or_init(Default::default)
}

/// Window updates and disk writes are asynchronous. New windows and edits
/// made before either completes must see the latest preferences.
struct SidebarSections(SidebarPreferences);
gitcomet_ui_kit::global_state!(SidebarSections);

pub(in crate::view) fn current_sidebar_preferences(cx: &App) -> Option<SidebarPreferences> {
    cx.try_read_global::<SidebarSections>()
        .map(|sections| sections.0.clone())
}

/// Saves `preferences` and applies them to every window.
pub(in crate::view) fn publish_sidebar_preferences(preferences: SidebarPreferences, cx: &mut App) {
    gitcomet_ui_kit::globals::set(cx, SidebarSections(preferences.clone()));
    let writer = sidebar_preferences_writer().clone();
    let sequence = writer.next();
    cx.background_spawn(async move {
        let _ = writer.persist(sequence, || {
            crate::session_writes::persist_ui_settings(settings_patch(&preferences))
        });
    })
    .detach();
    crate::view::preference_sync::apply_to_windows_after_this_update(
        PreferenceChange::SidebarSections,
        cx,
    );
}

fn settings_patch(preferences: &SidebarPreferences) -> session::UiSettings {
    session::UiSettings {
        sidebar_hidden_sections: Some((*preferences.hidden_sections).clone()),
        sidebar_section_order: Some(preferences.section_order.keys()),
        sidebar_worktree_sort: Some(preferences.worktree_sort.key().to_owned()),
        ..session::UiSettings::default()
    }
}

impl SidebarPaneView {
    #[cfg(test)]
    pub(in crate::view) fn sidebar_preferences(&self) -> &SidebarPreferences {
        &self.sidebar_preferences
    }

    /// The preferences a change starts from: the latest published ones,
    /// which this window may not have applied yet.
    pub(in crate::view) fn latest_sidebar_preferences(&self, cx: &App) -> SidebarPreferences {
        current_sidebar_preferences(cx).unwrap_or_else(|| self.shared_sidebar_preferences.clone())
    }

    pub(in crate::view) fn set_worktree_sort(&self, sort: WorktreeSort, cx: &mut App) {
        let mut preferences = self.latest_sidebar_preferences(cx);
        if preferences.worktree_sort != sort {
            preferences.worktree_sort = sort;
            publish_sidebar_preferences(preferences, cx);
        }
    }

    /// Applies the global preferences to this window's list and rail.
    pub(in crate::view) fn set_sidebar_preferences(
        &mut self,
        preferences: SidebarPreferences,
        cx: &mut gpui::Context<Self>,
    ) {
        self.shared_sidebar_preferences = preferences;
        self.apply_section_preferences(cx);
    }

    /// Redraws the list when the shared preferences or the sections the dock
    /// layout gives this pane changed what it shows.
    pub(super) fn apply_section_preferences(&mut self, cx: &mut gpui::Context<Self>) {
        let preferences = self
            .dock
            .section_preferences(&self.shared_sidebar_preferences);
        if self.sidebar_preferences == preferences {
            return;
        }
        let sections_changed = !self.sidebar_preferences.same_sections(&preferences);
        self.sidebar_preferences = preferences;
        self.sticky_context = None;
        self.sidebar_scroll_animation = None;
        self.pending_sidebar_navigation = None;
        if sections_changed {
            self.sidebar_presentation_cache.invalidate_tree();
            self.dispatch_sidebar_data_request_if_needed(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::branch_sidebar::SidebarSection;
    use crate::view::branch_sidebar::section_order::{SectionMove, SectionOrder};
    use std::collections::BTreeSet;

    #[test]
    fn the_saved_patch_holds_hidden_sections_their_order_and_worktree_sort() {
        let mut preferences = SidebarPreferences::hiding(BTreeSet::from(["section:tags".into()]));
        preferences.worktree_sort = WorktreeSort::BranchAscending;
        preferences.section_order = crate::view::panes::hidden_sections::move_section(
            &SectionOrder::default(),
            SidebarSection::Local.storage_key(),
            SectionMove::Up,
            &[],
            &BTreeSet::new(),
        );
        let patch = settings_patch(&preferences);
        assert_eq!(
            patch.sidebar_worktree_sort.as_deref(),
            Some("branch_ascending")
        );
        assert_eq!(
            patch.sidebar_hidden_sections,
            Some(BTreeSet::from(["section:tags".into()]))
        );
        assert_eq!(
            patch.sidebar_section_order.unwrap()[..2],
            ["section:branches/local", "section:worktrees"]
        );
    }

    #[test]
    fn default_preferences_explicitly_reset_sidebar_settings() {
        let patch = settings_patch(&SidebarPreferences::default());
        assert_eq!(patch.sidebar_worktree_sort.as_deref(), Some("git_order"));
        assert_eq!(patch.sidebar_hidden_sections, Some(BTreeSet::new()));
        assert_eq!(patch.sidebar_section_order, Some(Vec::new()));
    }
}
