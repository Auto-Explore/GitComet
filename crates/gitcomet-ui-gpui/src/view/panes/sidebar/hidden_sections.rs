//! Hiding whole sections of the branch list. The hidden set is part of the
//! sidebar's section preferences: a section's header menu adds to it, and
//! Settings > Sidebar shows it and takes sections back out.

use super::section_preferences::publish_sidebar_preferences;
use super::{CollapsedSidebarSection, SidebarPaneView};
use crate::view::branch_sidebar::SidebarSection;
use crate::view::branch_sidebar::section_order::SectionOrder;
use crate::view::{GitCometView, PopoverKind};
use gitcomet_extension_api::SidebarPlacement;
use gitcomet_state::model::{RepoId, RepoState};
use gpui::{App, SharedString};
use std::sync::Arc;

/// A section a user may hide: its header's key and its title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct HideableSection {
    pub(in crate::view) key: SharedString,
    pub(in crate::view) title: SharedString,
    pub(in crate::view) placement: Option<SidebarPlacement>,
}

impl SidebarSection {
    /// The section as Settings lists it: its header's key and its title.
    pub(in crate::view) fn hideable(self) -> HideableSection {
        HideableSection {
            key: self.storage_key().into(),
            title: self.rail_item().title,
            placement: None,
        }
    }
}

impl CollapsedSidebarSection {
    /// The section whose header has `key`: a built-in one, or else one an
    /// extension contributes.
    pub(in crate::view) fn for_key(key: &str) -> Self {
        SidebarSection::for_storage_key(key)
            .map_or_else(|| Self::Contributed(key.to_owned().into()), Self::Builtin)
    }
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
            placement: None,
        });
    }
    SidebarSection::DEFAULT_ORDER
        .into_iter()
        .find_map(|section| {
            repos
                .iter()
                .any(|repo| section.menu(repo.id).1 == *menu)
                .then(|| section.hideable())
        })
}

/// The menu entry that hides the section called `title`.
pub(in crate::view) fn hide_section_label(title: &str) -> SharedString {
    format!("Hide {title}").into()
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

pub(in crate::view) fn ordered_sections(
    order: &SectionOrder,
    known: &[HideableSection],
) -> Vec<HideableSection> {
    let sections = order.sections();
    let movable: Vec<_> = known
        .iter()
        .filter_map(|s| Some((s, s.placement?)))
        .collect();
    let slots = order.insertions(
        &sections.map(SidebarSection::builtin),
        movable
            .iter()
            .map(|(section, placement)| (section.key.as_ref(), *placement)),
    );
    let mut listed = Vec::with_capacity(sections.len() + movable.len());
    for (ix, slot) in slots.into_iter().enumerate() {
        listed.extend(slot.into_iter().map(|at| movable[at].0.clone()));
        if let Some(section) = sections.get(ix) {
            listed.push(section.hideable());
        }
    }
    listed
}

impl SidebarPaneView {
    #[cfg(test)]
    pub(in crate::view) fn hidden_sections(&self) -> &Arc<std::collections::BTreeSet<String>> {
        &self.sidebar_preferences.hidden_sections
    }

    /// Hides the section with `key` in every repository and window.
    pub(in crate::view) fn hide_section(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let mut preferences = self.latest_sidebar_preferences(cx);
        if Arc::make_mut(&mut preferences.hidden_sections).insert(key.to_owned()) {
            publish_sidebar_preferences(preferences, cx);
        }
    }

    /// The active repository's contributed sections, hidden ones included.
    pub(in crate::view) fn contributed_hideable_sections(&self) -> Vec<HideableSection> {
        self.contributions
            .as_ref()
            .map(|contributions| {
                let data = contributions.sections();
                data.sections
                    .iter()
                    .enumerate()
                    .map(|(ix, section)| HideableSection {
                        placement: (!data
                            .replacing
                            .iter()
                            .any(|(_, replacement)| *replacement == ix))
                        .then_some(section.placement),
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
