//! Jumps between a repository's views: History, or one of the extensions'
//! repository views. An extension's `WindowHost::navigate` that changes the
//! view the window shows records one; choosing a view's tab does not. Back
//! crosses the newest jump from the place it landed on, and Forward crosses
//! it again from the place it left.

use gitcomet_extension_api::{AtJumpEnd, JumpEnd, JumpId, RepositoryViewContext};
use gitcomet_state::model::{NAV_HISTORY_CAP, NavEntryId, RepoState, ViewNavDir};
use gpui::App;

/// One end of a jump: History at one entry of its own trail, or a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum JumpSide {
    /// The entry History's trail was on; `None` while the trail was empty.
    History(Option<NavEntryId>),
    /// The view's position among the registered views.
    View(usize),
}

impl JumpSide {
    /// The selection that shows this side: `None` is History.
    pub(in crate::view) fn selection(self) -> Option<usize> {
        match self {
            Self::History(_) => None,
            Self::View(index) => Some(index),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) struct Jump {
    pub(in crate::view) id: JumpId,
    pub(in crate::view) from: JumpSide,
    pub(in crate::view) to: JumpSide,
}

/// Where Back or Forward would cross: from `here`, while it is at `end` of
/// `jump`, to `there`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) struct Crossing {
    pub(in crate::view) jump: JumpId,
    pub(in crate::view) end: JumpEnd,
    pub(in crate::view) here: JumpSide,
    pub(in crate::view) there: JumpSide,
}

/// Whether the view the window shows is at the end a crossing starts from.
#[derive(Clone)]
pub(in crate::view) enum JumpProbe {
    /// A view without navigation of its own is one place.
    OnePlace,
    /// History, while its trail is on this entry.
    History(Option<NavEntryId>),
    /// A view with a trail, asked about the place it shows.
    View {
        context: RepositoryViewContext,
        at: AtJumpEnd,
        jump: JumpId,
        end: JumpEnd,
    },
}

impl JumpProbe {
    pub(in crate::view) fn holds(&self, repo: &RepoState, cx: &App) -> bool {
        match self {
            Self::OnePlace => true,
            Self::History(entry) => repo.navigation.main_history.current_id() == *entry,
            Self::View {
                context,
                at,
                jump,
                end,
            } => at(context, *jump, *end, cx),
        }
    }
}

/// One repository's jumps, oldest first; `cursor` counts those not undone.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct ViewJumps {
    jumps: Vec<Jump>,
    cursor: usize,
}

impl ViewJumps {
    /// A new jump drops the ones Back undid, as a trail drops its forward
    /// places, and the oldest go once the list is full.
    pub(in crate::view) fn record(&mut self, jump: Jump) {
        self.jumps.truncate(self.cursor);
        self.jumps.push(jump);
        if self.jumps.len() > NAV_HISTORY_CAP {
            let overflow = self.jumps.len() - NAV_HISTORY_CAP;
            self.jumps.drain(0..overflow);
        }
        self.cursor = self.jumps.len();
    }

    pub(in crate::view) fn crossing(&self, dir: ViewNavDir) -> Option<Crossing> {
        match dir {
            ViewNavDir::Back => {
                let jump = self.jumps.get(self.cursor.checked_sub(1)?)?;
                Some(Crossing {
                    jump: jump.id,
                    end: JumpEnd::Entry,
                    here: jump.to,
                    there: jump.from,
                })
            }
            ViewNavDir::Forward => {
                let jump = self.jumps.get(self.cursor)?;
                Some(Crossing {
                    jump: jump.id,
                    end: JumpEnd::Exit,
                    here: jump.from,
                    there: jump.to,
                })
            }
        }
    }

    /// The crossing [`Self::crossing`] gave for `dir` was made.
    pub(in crate::view) fn crossed(&mut self, dir: ViewNavDir) {
        match dir {
            ViewNavDir::Back => self.cursor = self.cursor.saturating_sub(1),
            ViewNavDir::Forward => self.cursor = (self.cursor + 1).min(self.jumps.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jump(id: u64, from: JumpSide, to: JumpSide) -> Jump {
        Jump {
            id: JumpId::new(id),
            from,
            to,
        }
    }

    const HISTORY: JumpSide = JumpSide::History(None);
    const EXPLORE: JumpSide = JumpSide::View(0);
    const REVIEW: JumpSide = JumpSide::View(1);

    #[test]
    fn back_crosses_the_newest_jump_and_forward_crosses_it_again() {
        let mut jumps = ViewJumps::default();
        assert_eq!(jumps.crossing(ViewNavDir::Back), None);
        assert_eq!(jumps.crossing(ViewNavDir::Forward), None);

        jumps.record(jump(1, HISTORY, EXPLORE));
        jumps.record(jump(2, EXPLORE, REVIEW));
        assert_eq!(jumps.crossing(ViewNavDir::Forward), None);
        assert_eq!(
            jumps.crossing(ViewNavDir::Back),
            Some(Crossing {
                jump: JumpId::new(2),
                end: JumpEnd::Entry,
                here: REVIEW,
                there: EXPLORE,
            })
        );

        jumps.crossed(ViewNavDir::Back);
        assert_eq!(
            jumps.crossing(ViewNavDir::Back),
            Some(Crossing {
                jump: JumpId::new(1),
                end: JumpEnd::Entry,
                here: EXPLORE,
                there: HISTORY,
            })
        );
        assert_eq!(
            jumps.crossing(ViewNavDir::Forward),
            Some(Crossing {
                jump: JumpId::new(2),
                end: JumpEnd::Exit,
                here: EXPLORE,
                there: REVIEW,
            })
        );
    }

    #[test]
    fn a_new_jump_drops_the_ones_back_undid() {
        let mut jumps = ViewJumps::default();
        jumps.record(jump(1, HISTORY, EXPLORE));
        jumps.record(jump(2, EXPLORE, REVIEW));
        jumps.crossed(ViewNavDir::Back);
        jumps.record(jump(3, EXPLORE, HISTORY));

        assert_eq!(jumps.crossing(ViewNavDir::Forward), None);
        assert_eq!(
            jumps
                .crossing(ViewNavDir::Back)
                .map(|crossing| crossing.jump),
            Some(JumpId::new(3))
        );
        jumps.crossed(ViewNavDir::Back);
        assert_eq!(
            jumps
                .crossing(ViewNavDir::Back)
                .map(|crossing| crossing.jump),
            Some(JumpId::new(1))
        );
    }

    #[test]
    fn the_list_keeps_the_newest_jumps_once_full() {
        let mut jumps = ViewJumps::default();
        for id in 0..=NAV_HISTORY_CAP as u64 {
            jumps.record(jump(id, HISTORY, EXPLORE));
        }
        let mut crossed = Vec::new();
        while let Some(crossing) = jumps.crossing(ViewNavDir::Back) {
            crossed.push(crossing.jump);
            jumps.crossed(ViewNavDir::Back);
        }
        assert_eq!(crossed.len(), NAV_HISTORY_CAP);
        assert_eq!(crossed.first(), Some(&JumpId::new(NAV_HISTORY_CAP as u64)));
        assert_eq!(crossed.last(), Some(&JumpId::new(1)));
    }
}
