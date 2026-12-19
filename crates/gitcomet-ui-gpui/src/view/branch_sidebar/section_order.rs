//! The user's order of the branch list's built-in sections.

use super::SidebarSection;

/// Every built-in section once, in the order the branch list and the rail
/// show them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct SectionOrder([SidebarSection; SidebarSection::COUNT]);

/// Which way a section moves among its neighbours.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum SectionMove {
    Up,
    Down,
}

impl Default for SectionOrder {
    fn default() -> Self {
        Self(SidebarSection::DEFAULT_ORDER)
    }
}

impl SectionOrder {
    /// Reads a saved order. Unknown and repeated keys are dropped, and a
    /// section the keys leave out goes back after its default predecessor,
    /// so one added in a later version shows up.
    pub(in crate::view) fn from_keys(keys: &[String]) -> Self {
        let mut saved: Vec<SidebarSection> = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(section) = SidebarSection::for_storage_key(key)
                && !saved.contains(&section)
            {
                saved.push(section);
            }
        }
        // Walking the default order, a missing section ranks just after the
        // last saved one before it, and keeps its default place among others
        // that rank there too.
        let mut ranked = SidebarSection::DEFAULT_ORDER.map(|section| ((None, 0), section));
        let mut anchor = None;
        for (rank, (key, section)) in ranked.iter_mut().enumerate() {
            *key = match saved.iter().position(|seen| seen == section) {
                Some(at) => {
                    anchor = Some(at);
                    (Some(at), 0)
                }
                None => (anchor, rank + 1),
            };
        }
        ranked.sort_by_key(|(key, _)| *key);
        Self(ranked.map(|(_, section)| section))
    }

    /// The keys to save: none for the default order, so a later change to
    /// the default reaches everyone who never chose their own.
    pub(in crate::view) fn keys(self) -> Vec<String> {
        if self.is_default() {
            return Vec::new();
        }
        self.0
            .iter()
            .map(|section| section.storage_key().to_owned())
            .collect()
    }

    pub(in crate::view) fn sections(self) -> [SidebarSection; SidebarSection::COUNT] {
        self.0
    }

    pub(in crate::view) fn is_default(self) -> bool {
        self == Self::default()
    }

    /// Whether `section` has a neighbour to swap with that way.
    pub(in crate::view) fn can_move(self, section: SidebarSection, way: SectionMove) -> bool {
        self.neighbour(section, way).is_some()
    }

    /// The order with `section` swapped with its neighbour that way; the
    /// same order when it is already at that end.
    pub(in crate::view) fn moved(self, section: SidebarSection, way: SectionMove) -> Self {
        let Some((at, to)) = self.neighbour(section, way) else {
            return self;
        };
        let mut order = self.0;
        order.swap(at, to);
        Self(order)
    }

    fn neighbour(self, section: SidebarSection, way: SectionMove) -> Option<(usize, usize)> {
        let at = self.0.iter().position(|candidate| *candidate == section)?;
        let to = match way {
            SectionMove::Up => at.checked_sub(1)?,
            SectionMove::Down => Some(at + 1).filter(|to| *to < self.0.len())?,
        };
        Some((at, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SidebarSection::{Annex, Local, Remote, Stashes, Submodules, Tags, Worktrees};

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
        let saved = [Tags, Stashes, Annex, Submodules, Remote, Local, Worktrees];
        let order = SectionOrder::from_keys(&keys(&saved));
        assert_eq!(order.sections(), saved);
        assert_eq!(order.keys(), keys(&saved));
    }

    #[test]
    fn unknown_and_repeated_keys_are_dropped() {
        let mut saved = keys(&[Tags, Local]);
        saved.insert(1, "section:extension:pro/agents".to_owned());
        saved.push("section:tags".to_owned());
        saved.push("garbage".to_owned());
        let order = SectionOrder::from_keys(&saved);
        assert_eq!(order.sections()[1..3], [Tags, Local]);
    }

    #[test]
    fn a_missing_section_goes_back_after_its_default_predecessor() {
        // Saved before Submodules existed: it returns after Remote.
        let saved = [Tags, Worktrees, Local, Remote, Annex, Stashes];
        assert_eq!(
            SectionOrder::from_keys(&keys(&saved)).sections(),
            [Tags, Worktrees, Local, Remote, Submodules, Annex, Stashes]
        );
        // With no predecessor saved, it goes first.
        assert_eq!(
            SectionOrder::from_keys(&keys(&[Tags, Local])).sections(),
            [Worktrees, Tags, Local, Remote, Submodules, Annex, Stashes]
        );
    }

    #[test]
    fn moving_swaps_a_section_with_its_neighbour() {
        let order = SectionOrder::default().moved(Local, SectionMove::Up);
        assert_eq!(order.sections()[..2], [Local, Worktrees]);
        assert_eq!(
            order.moved(Local, SectionMove::Down),
            SectionOrder::default()
        );
    }

    #[test]
    fn a_section_at_an_end_does_not_move_past_it() {
        let order = SectionOrder::default();
        assert!(!order.can_move(Worktrees, SectionMove::Up));
        assert!(order.can_move(Worktrees, SectionMove::Down));
        assert!(!order.can_move(Tags, SectionMove::Down));
        assert!(order.can_move(Tags, SectionMove::Up));
        assert_eq!(order.moved(Worktrees, SectionMove::Up), order);
        assert_eq!(order.moved(Tags, SectionMove::Down), order);
    }

    #[test]
    fn the_default_order_saves_no_keys() {
        assert!(SectionOrder::default().keys().is_empty());
        let moved_back = SectionOrder::default()
            .moved(Stashes, SectionMove::Down)
            .moved(Stashes, SectionMove::Up);
        assert!(moved_back.keys().is_empty());
        assert!(
            SectionOrder::from_keys(&keys(&SidebarSection::DEFAULT_ORDER))
                .keys()
                .is_empty()
        );
    }
}
