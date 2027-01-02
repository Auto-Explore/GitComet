//! The colours of the changes: green for added, blue for changed, grey for
//! removed, and red for a conflict that is still open.

use super::paint::result_background;
use crate::theme::{AppTheme, composite_over, contrast_ratio, with_alpha};
use crate::view::conflict_resolver::document::{ChangeKind, MergeChange, MergeDocument};
use gpui::Rgba;

/// How strong the tints can be, and how faint they get at most.
const STRENGTHS: [f32; 8] = [1.0, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3];
const FAINTEST: f32 = 0.3;

/// The contrast that text keeps on every tint, of the `plain` one it has
/// without: enough to be read easily, or most of it where that is little.
/// Half of it stays in any case, for comments and the like that start with
/// less.
pub(super) fn least_contrast(plain: f32) -> f32 {
    const READABLE: f32 = 4.5;
    READABLE.min(plain * 0.8).max(plain * 0.5)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view::panes::diff) enum Tone {
    Added,
    Modified,
    Removed,
    Conflict,
}

impl Tone {
    #[cfg(test)]
    pub(in crate::view::panes::diff) const ALL: [Self; 4] =
        [Self::Added, Self::Modified, Self::Removed, Self::Conflict];

    /// The tone of a change as it is decided now.
    pub(super) fn of(document: &MergeDocument, index: usize) -> Option<Self> {
        let change = document.change(index)?;
        Some(Self::of_change(change, document.is_open_conflict(index)))
    }

    pub(super) fn of_change(change: &MergeChange, is_open_conflict: bool) -> Self {
        if is_open_conflict {
            return Self::Conflict;
        }
        match change.kind() {
            ChangeKind::Added => Self::Added,
            ChangeKind::Modified => Self::Modified,
            ChangeKind::Removed => Self::Removed,
        }
    }

    /// The outline of the change and its mark on the marker map.
    pub(in crate::view::panes::diff) fn line(self, theme: AppTheme) -> Rgba {
        let colors = &theme.colors;
        match self {
            Self::Added => colors.diff.added.foreground,
            Self::Modified => colors.status.info.foreground,
            Self::Removed => colors.foreground.secondary,
            Self::Conflict => colors.status.danger.foreground,
        }
    }

    /// The rows of a change that still needs a decision.
    pub(super) fn row(self, theme: AppTheme) -> Rgba {
        self.tints(theme).0
    }

    /// The words that make the change, on top of its rows or without them.
    pub(super) fn word(self, theme: AppTheme) -> Rgba {
        self.tints(theme).1
    }

    /// The tints of the rows and of the words. They are as strong as the text
    /// on both of them allows: a theme whose text stands out less gets
    /// fainter ones.
    fn tints(self, theme: AppTheme) -> (Rgba, Rgba) {
        let (row, word) = if theme.is_dark {
            (0.16, 0.26)
        } else {
            (0.11, 0.17)
        };
        let line = self.line(theme);
        let editor = &theme.colors.editor;
        let least = least_contrast(contrast_ratio(editor.foreground, editor.background));
        let ground = result_background(theme);
        let at = |strength: f32| {
            (
                with_alpha(line, row * strength),
                with_alpha(line, word * strength),
            )
        };
        let is_readable = |(row, word): &(Rgba, Rgba)| {
            let below = composite_over(composite_over(ground, *row), *word);
            contrast_ratio(editor.foreground, below) >= least
        };
        STRENGTHS
            .into_iter()
            .map(at)
            .find(is_readable)
            .unwrap_or_else(|| at(FAINTEST))
    }
}
