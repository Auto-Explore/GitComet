//! Who wrote the lines that the sides bring to the open conflict.

use super::{Loadable, Shared};
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::services::{BlameLine, ConflictSide};

/// One entry for every line of a text.
type BlamedLines = Loadable<Shared<Vec<BlameLine>>>;

fn text_of(session: &ConflictSession, side: ConflictSide) -> &ConflictPayload {
    match side {
        ConflictSide::Ours => &session.ours,
        ConflictSide::Theirs => &session.theirs,
    }
}

#[derive(Clone, Debug)]
struct SideBlame {
    lines: BlamedLines,
    /// The text that the lines belong to. `None` while they are being loaded
    /// for one that the side no longer has.
    text: Option<ConflictPayload>,
}

impl Default for SideBlame {
    fn default() -> Self {
        Self {
            lines: Loadable::NotLoaded,
            text: None,
        }
    }
}

/// The blame of both sides of the open conflict. That of a side stays for as
/// long as its text does, so reading the file again does not blank it.
#[derive(Clone, Debug, Default)]
pub struct ConflictBlame {
    ours: SideBlame,
    theirs: SideBlame,
    rev: u64,
}

impl ConflictBlame {
    pub fn lines(&self, side: ConflictSide) -> &BlamedLines {
        &self.side(side).lines
    }

    /// Another number after every change.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    fn side(&self, side: ConflictSide) -> &SideBlame {
        match side {
            ConflictSide::Ours => &self.ours,
            ConflictSide::Theirs => &self.theirs,
        }
    }

    fn change(&mut self, side: ConflictSide) -> &mut SideBlame {
        self.rev = self.rev.wrapping_add(1);
        match side {
            ConflictSide::Ours => &mut self.ours,
            ConflictSide::Theirs => &mut self.theirs,
        }
    }

    /// Note that the lines of a side are being loaded. `false` if they already
    /// are, for this text or for an earlier one.
    pub(crate) fn start(&mut self, session: &ConflictSession, side: ConflictSide) -> bool {
        if self.lines(side).is_loading() {
            return false;
        }
        *self.change(side) = SideBlame {
            lines: Loadable::Loading,
            text: Some(text_of(session, side).clone()),
        };
        true
    }

    /// Take the lines that were loaded, unless the side has another text now.
    pub(crate) fn finish(&mut self, side: ConflictSide, lines: BlamedLines) {
        if self.lines(side).is_loading() {
            let blame = self.change(side);
            blame.lines = match blame.text {
                Some(_) => lines,
                None => Loadable::NotLoaded,
            };
        }
    }

    /// Forget the lines of a side that has another text in `session`.
    pub(crate) fn follow(&mut self, session: &ConflictSession) {
        for side in [ConflictSide::Ours, ConflictSide::Theirs] {
            let own = self.side(side).text.as_ref();
            if own.is_some_and(|own| own != text_of(session, side)) {
                let blame = self.change(side);
                blame.text = None;
                // What is being loaded still comes, and is dropped then.
                if !blame.lines.is_loading() {
                    blame.lines = Loadable::NotLoaded;
                }
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Self {
            rev: self.rev.wrapping_add(1),
            ..Self::default()
        };
    }
}
