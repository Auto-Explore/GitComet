//! Hiding whole sections of the branch list. The hidden set is part of the
//! sidebar's section preferences: a section's header menu adds to it, and
//! Settings > Sidebar shows it and takes sections back out.

use super::section_preferences::publish_sidebar_preferences;
use super::{CollapsedSidebarSection, SidebarPaneView};
use crate::view::branch_sidebar::SidebarSection;
use crate::view::branch_sidebar::section_order::{SectionMove, SectionOrder};
use crate::view::{GitCometView, PopoverKind};
use gitcomet_extension_api::SidebarPlacement;
use gitcomet_state::model::{RepoId, RepoState};
use gpui::{App, SharedString};
use std::collections::BTreeSet;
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
    hidden: &BTreeSet<String>,
) -> Vec<HideableSection> {
    let placed: Vec<_> = known
        .iter()
        .filter_map(|section| Some((section, section.placement?)))
        .collect();
    let sections = order.sections();
    let shown: Vec<_> = sections
        .into_iter()
        .filter(|section| !hidden.contains(section.storage_key()))
        .map(SidebarSection::builtin)
        .collect();
    let slots = order.insertions(
        &sections.map(SidebarSection::builtin),
        &shown,
        placed
            .iter()
            .map(|(section, placement)| (section.key.as_ref(), *placement)),
    );
    let mut listed = Vec::with_capacity(sections.len() + placed.len());
    for (ix, slot) in slots.into_iter().enumerate() {
        listed.extend(slot.into_iter().map(|at| placed[at].0.clone()));
        listed.extend(sections.get(ix).map(|section| section.hideable()));
    }
    listed
}

pub(in crate::view) fn move_section(
    order: &SectionOrder,
    key: &str,
    way: SectionMove,
    known: &[HideableSection],
    hidden: &BTreeSet<String>,
) -> SectionOrder {
    let keys = |order: &SectionOrder| {
        ordered_sections(order, known, hidden)
            .into_iter()
            .map(|section| section.key.to_string())
            .collect::<Vec<_>>()
    };
    order.moved(key, way, &keys(order), &keys(&SectionOrder::default()))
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

    /// Shows the section with `key` again in every repository and window.
    pub(in crate::view) fn unhide_section(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let mut preferences = self.latest_sidebar_preferences(cx);
        if Arc::make_mut(&mut preferences.hidden_sections).remove(key) {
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
                        placement: data.is_placed(ix).then_some(section.placement),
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

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_extension_api::BuiltinSection;

    fn extension(key: &str, placement: SidebarPlacement) -> HideableSection {
        HideableSection {
            key: format!("section:extension:test/{key}").into(),
            title: key.to_owned().into(),
            placement: Some(placement),
        }
    }

    fn saved_after_worktrees(key: &str) -> SectionOrder {
        let mut keys: Vec<String> = SidebarSection::DEFAULT_ORDER
            .iter()
            .map(|section| section.storage_key().to_owned())
            .collect();
        keys.insert(1, format!("section:extension:test/{key}"));
        SectionOrder::from_keys(&keys)
    }

    #[test]
    fn a_saved_extension_keeps_its_slot_below_a_hidden_section_when_another_moves() {
        let agents = extension("agents", SidebarPlacement::End);
        let order = saved_after_worktrees("agents");
        let hidden = BTreeSet::from([SidebarSection::Local.storage_key().to_owned()]);
        let known = std::slice::from_ref(&agents);
        assert_eq!(ordered_sections(&order, known, &hidden)[1], agents);
        let tags = SidebarSection::Tags.storage_key();
        let moved = move_section(&order, tags, SectionMove::Up, known, &hidden);
        assert_eq!(moved.keys()[1], agents.key.as_ref());
    }

    #[test]
    fn an_unloaded_extension_keeps_its_slot_when_a_new_one_is_listed_ahead() {
        let order = saved_after_worktrees("gone");
        let fresh = extension("fresh", SidebarPlacement::Before(BuiltinSection::Worktrees));
        let tags = SidebarSection::Tags.storage_key();
        let moved = move_section(&order, tags, SectionMove::Up, &[fresh], &BTreeSet::new());
        let keys = moved.keys();
        let worktrees = SidebarSection::Worktrees.storage_key();
        let after_worktrees = keys.iter().position(|key| key == worktrees).unwrap() + 1;
        assert_eq!(keys[after_worktrees], "section:extension:test/gone");
    }

    #[test]
    fn an_extension_placed_by_a_hidden_section_is_listed_last_like_the_sidebar() {
        let agents = extension("agents", SidebarPlacement::After(BuiltinSection::Worktrees));
        let known = std::slice::from_ref(&agents);
        let order = SectionOrder::default();
        assert_eq!(ordered_sections(&order, known, &BTreeSet::new())[1], agents);
        let hidden = BTreeSet::from([SidebarSection::Worktrees.storage_key().to_owned()]);
        assert_eq!(
            ordered_sections(&order, known, &hidden).last(),
            Some(&agents)
        );
    }
}
