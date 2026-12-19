//! Hiding whole sections of the branch list. The hidden set is one global
//! preference: a section's header menu adds to it, and Settings > Sidebar
//! shows it and takes sections back out.

use super::{CollapsedSidebarSection, SidebarPaneView};
use crate::preference_writer::PreferenceWriter;
use crate::view::preference_change::PreferenceChange;
use crate::view::{GitCometView, PopoverKind};
use gitcomet_state::model::{RepoId, RepoState};
use gitcomet_state::session;
use gpui::{App, SharedString, context::AppContextTask as _};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::OnceLock;

/// A section a user may hide: its header's key and its title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HideableSection {
    pub(in crate::view) key: SharedString,
    pub(in crate::view) title: SharedString,
}

impl CollapsedSidebarSection {
    /// A built-in section of the branch list as a section to hide; `None`
    /// for Files, which is a tab, and for a contributed section.
    fn hideable(&self) -> Option<HideableSection> {
        Some(HideableSection {
            key: self.storage_key()?.to_owned().into(),
            title: self.builtin_item()?.title,
        })
    }

    /// The section whose header has `key`: a built-in one, or else one an
    /// extension contributes.
    pub(in crate::view) fn for_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|section| section.storage_key() == Some(key))
            .unwrap_or_else(|| Self::Contributed(key.to_owned().into()))
    }
}

/// The built-in sections of the branch list, in its order.
pub(in crate::view) fn builtin_hideable_sections() -> Vec<HideableSection> {
    CollapsedSidebarSection::ALL
        .iter()
        .filter_map(CollapsedSidebarSection::hideable)
        .collect()
}

/// The section whose header menu `menu` is, in one of `repos`. Read back
/// from the menus the sections declare, so a new section is named once.
pub(in crate::view) fn section_of_menu(
    menu: &PopoverKind,
    repos: &[RepoState],
) -> Option<HideableSection> {
    if let PopoverKind::SidebarSectionMenu {
        section_key, title, ..
    } = menu
    {
        return Some(HideableSection {
            key: section_key.clone(),
            title: title.clone(),
        });
    }
    CollapsedSidebarSection::ALL.iter().find_map(|section| {
        let hideable = section.hideable()?;
        repos
            .iter()
            .any(|repo| {
                section
                    .builtin_menu(repo.id)
                    .is_some_and(|(_, kind)| kind == *menu)
            })
            .then_some(hideable)
    })
}

/// The menu entry that hides the section called `title`.
pub(in crate::view) fn hide_section_label(title: &str) -> SharedString {
    format!("Hide {title}").into()
}

/// Newer sets win when two writes are queued.
fn hidden_sections_writer() -> &'static PreferenceWriter {
    static WRITER: OnceLock<PreferenceWriter> = OnceLock::new();
    WRITER.get_or_init(Default::default)
}

/// Window updates and disk writes are asynchronous. New windows and edits
/// made before either completes must see the latest selection.
struct HiddenSections(Arc<BTreeSet<String>>);
gitcomet_ui_kit::global_state!(HiddenSections);

pub(in crate::view) fn current_hidden_sections(cx: &App) -> Option<Arc<BTreeSet<String>>> {
    cx.try_read_global::<HiddenSections>()
        .map(|hidden| Arc::clone(&hidden.0))
}

pub(in crate::view) fn publish_hidden_sections(hidden: Arc<BTreeSet<String>>, cx: &mut App) {
    gitcomet_ui_kit::globals::set(cx, HiddenSections(Arc::clone(&hidden)));
    let writer = hidden_sections_writer().clone();
    let sequence = writer.next();
    cx.background_spawn(async move {
        let _ = writer.persist(sequence, || {
            crate::session_writes::persist_ui_settings(session::UiSettings {
                sidebar_hidden_sections: Some((*hidden).clone()),
                ..session::UiSettings::default()
            })
        });
    })
    .detach();
    crate::view::preference_sync::apply_to_windows_after_this_update(
        PreferenceChange::SidebarHiddenSections,
        cx,
    );
}

/// The contributed sections the open main windows know, for Settings to
/// name: a section's title lives with its extension, not with its key.
pub(in crate::view) fn known_contributed_sections(cx: &App) -> Vec<HideableSection> {
    let mut known: Vec<HideableSection> = Vec::new();
    for window in cx.windows() {
        let Some(root) = window
            .downcast::<GitCometView>()
            .and_then(|window| window.read(cx).ok())
        else {
            continue;
        };
        for section in root.sidebar_pane.read(cx).contributed_hideable_sections() {
            if !known.iter().any(|seen| seen.key == section.key) {
                known.push(section);
            }
        }
    }
    known
}

impl SidebarPaneView {
    #[cfg(test)]
    pub(in crate::view) fn hidden_sections(&self) -> &Arc<BTreeSet<String>> {
        &self.hidden_sections
    }

    /// Applies the global hidden set to this window's list and rail.
    pub(in crate::view) fn set_hidden_sections(
        &mut self,
        hidden: Arc<BTreeSet<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.hidden_sections == hidden {
            return;
        }
        self.hidden_sections = hidden;
        self.sidebar_presentation_cache.invalidate_tree();
        self.sticky_context = None;
        self.sidebar_scroll_animation = None;
        self.pending_sidebar_navigation = None;
        self.dispatch_sidebar_data_request_if_needed(cx);
        cx.notify();
    }

    /// Hides the section with `key` in every repository and window.
    pub(in crate::view) fn hide_section(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let mut hidden =
            current_hidden_sections(cx).unwrap_or_else(|| Arc::clone(&self.hidden_sections));
        if Arc::make_mut(&mut hidden).insert(key.to_owned()) {
            publish_hidden_sections(hidden, cx);
        }
    }

    /// The active repository's contributed sections, hidden ones included.
    pub(in crate::view) fn contributed_hideable_sections(&self) -> Vec<HideableSection> {
        self.contributions
            .as_ref()
            .map(|contributions| {
                contributions
                    .sections()
                    .sections
                    .iter()
                    .map(|section| HideableSection {
                        key: section.id.clone(),
                        title: section.title.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The menu of `section`: what its header's right-click and "⋮" open,
    /// and the rail's flyout offers. A contributed section's only hides it,
    /// and there is none once its extension no longer has the section.
    pub(in crate::view) fn section_header_menu(
        &self,
        section: &CollapsedSidebarSection,
        repo_id: RepoId,
    ) -> Option<(SharedString, PopoverKind)> {
        let CollapsedSidebarSection::Contributed(section_key) = section else {
            return section.builtin_menu(repo_id);
        };
        // The menu is built while this pane is being updated, so it carries
        // the title instead of asking for it.
        let title = self
            .contributed_hideable_sections()
            .into_iter()
            .find(|known| known.key == *section_key)?
            .title;
        Some((
            format!("sidebar_section_menu_{}_{section_key}", repo_id.0).into(),
            PopoverKind::SidebarSectionMenu {
                repo_id,
                section_key: section_key.clone(),
                title,
            },
        ))
    }
}
