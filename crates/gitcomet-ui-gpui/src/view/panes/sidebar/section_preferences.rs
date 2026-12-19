//! The sidebar's section preferences, which sections are hidden and the
//! order of the built-in ones, as one global preference: every main window
//! and the settings window show the same value.

use super::SidebarPaneView;
use crate::preference_writer::PreferenceWriter;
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

/// The session settings `preferences` save: both fields, whole, so a
/// shown-again section and the default order are written too.
fn settings_patch(preferences: &SidebarPreferences) -> session::UiSettings {
    session::UiSettings {
        sidebar_hidden_sections: Some((*preferences.hidden_sections).clone()),
        sidebar_section_order: Some(preferences.section_order.keys()),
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
    pub(super) fn latest_sidebar_preferences(&self, cx: &App) -> SidebarPreferences {
        current_sidebar_preferences(cx).unwrap_or_else(|| self.sidebar_preferences.clone())
    }

    /// Applies the global preferences to this window's list and rail.
    pub(in crate::view) fn set_sidebar_preferences(
        &mut self,
        preferences: SidebarPreferences,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.sidebar_preferences == preferences {
            return;
        }
        self.sidebar_preferences = preferences;
        self.sidebar_presentation_cache.invalidate_tree();
        self.sticky_context = None;
        self.sidebar_scroll_animation = None;
        self.pending_sidebar_navigation = None;
        self.dispatch_sidebar_data_request_if_needed(cx);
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
    fn the_saved_patch_holds_the_hidden_set_and_the_order() {
        let mut preferences = SidebarPreferences::hiding(BTreeSet::from(["section:tags".into()]));
        preferences.section_order =
            SectionOrder::default().moved(SidebarSection::Local, SectionMove::Up);
        let patch = settings_patch(&preferences);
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
    fn the_default_preferences_save_as_empty_not_unchanged() {
        let patch = settings_patch(&SidebarPreferences::default());
        assert_eq!(patch.sidebar_hidden_sections, Some(BTreeSet::new()));
        assert_eq!(patch.sidebar_section_order, Some(Vec::new()));
    }
}
