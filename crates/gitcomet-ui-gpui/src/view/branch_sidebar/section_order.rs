use super::{EXTENSION_SECTION_KEY_PREFIX, SidebarSection};
use gitcomet_extension_api::{BuiltinSection, SidebarPlacement};
use std::sync::Arc;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct SectionOrder {
    builtins: [SidebarSection; SidebarSection::COUNT],
    extensions: Arc<[(usize, String)]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum SectionMove {
    Up,
    Down,
}

impl SectionMove {
    pub(in crate::view) fn neighbour(self, at: usize, len: usize) -> Option<usize> {
        match self {
            Self::Up => at.checked_sub(1),
            Self::Down => (at + 1 < len).then_some(at + 1),
        }
    }
}

impl Default for SectionOrder {
    fn default() -> Self {
        Self {
            builtins: SidebarSection::DEFAULT_ORDER,
            extensions: Arc::default(),
        }
    }
}

impl SectionOrder {
    pub(in crate::view) fn from_keys(keys: &[String]) -> Self {
        let mut builtins = Vec::new();
        let mut extensions = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for key in keys {
            if !seen.insert(key) {
                continue;
            }
            if let Some(section) = SidebarSection::for_storage_key(key) {
                builtins.push(section);
            } else if key.starts_with(EXTENSION_SECTION_KEY_PREFIX) {
                extensions.push((builtins.len(), key.clone()));
            }
        }
        let mut next = 0;
        for section in SidebarSection::DEFAULT_ORDER {
            if let Some(at) = builtins.iter().position(|saved| *saved == section) {
                next = at + 1;
            } else {
                builtins.insert(next, section);
                for (slot, _) in &mut extensions {
                    if *slot >= next {
                        *slot += 1;
                    }
                }
                next += 1;
            }
        }
        Self {
            builtins: builtins
                .try_into()
                .expect("each built-in section occurs once"),
            extensions: extensions.into(),
        }
    }

    pub(in crate::view) fn sections(&self) -> [SidebarSection; SidebarSection::COUNT] {
        self.builtins
    }

    pub(in crate::view) fn is_default(&self) -> bool {
        self.extensions.is_empty() && self.builtins == SidebarSection::DEFAULT_ORDER
    }

    pub(in crate::view) fn keys(&self) -> Vec<String> {
        if self.is_default() {
            return Vec::new();
        }
        self.all_keys()
    }

    fn all_keys(&self) -> Vec<String> {
        let mut keys: Vec<_> = self
            .builtins
            .iter()
            .map(|s| s.storage_key().to_owned())
            .collect();
        for (slot, key) in self.extensions.iter().rev() {
            keys.insert(*slot, key.clone());
        }
        keys
    }

    pub(in crate::view) fn insertions<'a>(
        &self,
        visible: &[BuiltinSection],
        anchors: &[BuiltinSection],
        sections: impl Iterator<Item = (&'a str, SidebarPlacement)>,
    ) -> Vec<Vec<usize>> {
        let mut inserts = vec![Vec::new(); visible.len() + 1];
        let index = |wanted| {
            anchors
                .contains(&wanted)
                .then(|| visible.iter().position(|section| *section == wanted))
                .flatten()
        };
        for (ix, (key, placement)) in sections.enumerate() {
            let (slot, rank) = match self
                .extensions
                .iter()
                .enumerate()
                .find(|(_, (_, id))| id == key)
            {
                Some((rank, (slot, _))) => {
                    let before = self.builtins[..*slot]
                        .iter()
                        .filter(|section| visible.contains(&section.builtin()))
                        .count();
                    (before, rank)
                }
                None => {
                    let slot = match placement {
                        SidebarPlacement::Before(section) => index(section),
                        SidebarPlacement::After(section) => index(section).map(|at| at + 1),
                        _ => None,
                    };
                    (slot.unwrap_or(visible.len()), self.extensions.len())
                }
            };
            inserts[slot].push((rank, ix));
        }
        inserts
            .into_iter()
            .map(|mut slot| {
                slot.sort_by_key(|&(rank, _)| rank);
                slot.into_iter().map(|(_, ix)| ix).collect()
            })
            .collect()
    }

    pub(in crate::view) fn moved(
        &self,
        key: &str,
        way: SectionMove,
        visible: &[String],
        defaults: &[String],
    ) -> Self {
        let Some(at) = visible.iter().position(|candidate| candidate == key) else {
            return self.clone();
        };
        let Some(to) = way.neighbour(at, visible.len()) else {
            return self.clone();
        };
        let mut keys = visible.to_vec();
        keys.swap(at, to);
        let saved = self.all_keys();
        for (ix, key) in saved.iter().enumerate() {
            if keys.contains(key) {
                continue;
            }
            let after = saved[..ix]
                .iter()
                .rev()
                .find_map(|before| keys.iter().position(|key| key == before))
                .map_or(0, |at| at + 1);
            keys.insert(after, key.clone());
        }
        if keys == defaults {
            return Self::default();
        }
        Self::from_keys(&keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::panes::hidden_sections::move_section;
    use SidebarSection::{Annex, Local, Remote, Shelf, Stashes, Submodules, Tags, Worktrees};

    fn moved(order: &SectionOrder, section: SidebarSection, way: SectionMove) -> SectionOrder {
        move_section(order, section.storage_key(), way, &[], &Default::default())
    }

    fn keys(sections: &[SidebarSection]) -> Vec<String> {
        sections
            .iter()
            .map(|section| section.storage_key().to_owned())
            .collect()
    }

    #[test]
    fn no_saved_keys_read_as_the_default_order() {
        assert_eq!(SectionOrder::from_keys(&[]), SectionOrder::default());
        assert_eq!(
            SectionOrder::default().sections(),
            SidebarSection::DEFAULT_ORDER
        );
    }

    #[test]
    fn a_saved_order_reads_back_as_saved() {
        let saved = [
            Tags, Shelf, Stashes, Annex, Submodules, Remote, Local, Worktrees,
        ];
        let order = SectionOrder::from_keys(&keys(&saved));
        assert_eq!(order.sections(), saved);
        assert_eq!(order.keys(), keys(&saved));
    }

    #[test]
    fn extension_keys_survive_while_unknown_and_repeated_keys_are_dropped() {
        let mut saved = keys(&[Tags, Local]);
        saved.insert(1, "section:extension:pro/agents".to_owned());
        saved.push("section:tags".to_owned());
        saved.push("garbage".to_owned());
        let order = SectionOrder::from_keys(&saved);
        assert_eq!(order.sections()[1..3], [Tags, Local]);
        assert_eq!(order.keys()[2], "section:extension:pro/agents");
    }

    #[test]
    fn a_missing_section_goes_back_after_its_default_predecessor() {
        // Saved before Submodules and the Shelf existed: they return after
        // Remote and Stashes.
        let saved = [Tags, Worktrees, Local, Remote, Annex, Stashes];
        assert_eq!(
            SectionOrder::from_keys(&keys(&saved)).sections(),
            [
                Tags, Worktrees, Local, Remote, Submodules, Annex, Stashes, Shelf
            ]
        );
        // With no predecessor saved, it goes first.
        assert_eq!(
            SectionOrder::from_keys(&keys(&[Tags, Local])).sections(),
            [
                Worktrees, Tags, Local, Remote, Submodules, Annex, Stashes, Shelf
            ]
        );
    }

    #[test]
    fn unavailable_extensions_keep_their_places_when_other_sections_move() {
        let defaults = keys(&SidebarSection::DEFAULT_ORDER);
        let mut saved = defaults.clone();
        saved.insert(1, "section:extension:test/first".into());
        saved.insert(2, "section:extension:test/second".into());
        let order = SectionOrder::from_keys(&saved);
        let moved = order.moved(Tags.storage_key(), SectionMove::Up, &defaults, &defaults);
        saved.swap(8, 9);
        assert_eq!(moved.keys(), saved);
        let shown = [
            BuiltinSection::LocalBranches,
            BuiltinSection::RemoteBranches,
        ];
        let slots = moved.insertions(
            &shown,
            &shown,
            [
                ("section:extension:test/second", SidebarPlacement::End),
                ("section:extension:test/first", SidebarPlacement::End),
            ]
            .into_iter(),
        );
        assert_eq!(slots[0], [1, 0]);
    }

    #[test]
    fn moving_swaps_a_section_with_its_neighbour() {
        let order = moved(&SectionOrder::default(), Local, SectionMove::Up);
        assert_eq!(order.sections()[..2], [Local, Worktrees]);
        assert_eq!(
            moved(&order, Local, SectionMove::Down),
            SectionOrder::default()
        );
    }

    #[test]
    fn a_section_at_an_end_does_not_move_past_it() {
        let order = SectionOrder::default();
        assert_eq!(moved(&order, Worktrees, SectionMove::Up), order);
        assert_eq!(moved(&order, Tags, SectionMove::Down), order);
    }

    #[test]
    fn the_default_order_saves_no_keys() {
        assert!(SectionOrder::default().keys().is_empty());
        let down = moved(&SectionOrder::default(), Stashes, SectionMove::Down);
        let moved_back = moved(&down, Stashes, SectionMove::Up);
        assert!(moved_back.keys().is_empty());
        assert!(
            SectionOrder::from_keys(&keys(&SidebarSection::DEFAULT_ORDER))
                .keys()
                .is_empty()
        );
    }
}
