//! Row selection is expressed in visible coordinates for both projections.
//! Only a plain header click needs to walk the following rows.
use super::{DiffClickKind, DiffRenderer, DiffViewMode, PatchSplitRow};

#[derive(Default, Debug, Eq, PartialEq, Clone, Copy)]
struct Selection {
    anchor: Option<usize>,
    range: Option<(usize, usize)>,
}

impl Selection {
    fn click(
        self,
        len: usize,
        row: usize,
        kind: DiffClickKind,
        shift: bool,
        collapsed: bool,
        mut kind_at: impl FnMut(usize) -> Option<DiffClickKind>,
    ) -> Self {
        use DiffClickKind::{FileHeader, HunkHeader, Line};
        let Some(last) = len.checked_sub(1) else {
            return Self::default();
        };
        if collapsed && kind != Line {
            return self;
        }
        let row = row.min(last);
        if shift && let Some(anchor) = self.anchor {
            let anchor = anchor.min(last);
            return Self {
                anchor: Some(anchor),
                range: Some((anchor.min(row), anchor.max(row))),
            };
        }

        // A line places the caret without painting a range over delimiter
        // highlights. Headers select their entire hunk or file.
        let range = (kind != Line).then(|| {
            for next in row + 1..len {
                match kind_at(next) {
                    Some(FileHeader) => return (row, next - 1),
                    Some(HunkHeader) if kind == HunkHeader => return (row, next - 1),
                    None => break,
                    _ => {}
                }
            }
            (row, last)
        });
        Self {
            anchor: Some(row),
            range,
        }
    }
}

impl DiffRenderer {
    pub(in crate::view) fn handle_patch_row_click(
        &mut self,
        clicked_visible_ix: usize,
        kind: DiffClickKind,
        shift: bool,
    ) {
        if !self.store.policy.select_lines {
            return;
        }
        // A mouse selection replaces the block navigation outlined, and the
        // lines the last right-click menu acted on.
        self.diff_focused_change_block = None;
        self.diff_editor_menu_column = None;
        self.diff_stage_advance = None;
        if self.select_hosted_row(clicked_visible_ix, shift) {
            return;
        }
        let current = Selection {
            anchor: self.diff_selection_anchor,
            range: self.diff_selection_range,
        };
        let kind = if self.is_file_diff_view_active() {
            DiffClickKind::Line
        } else {
            kind
        };
        let next = current.click(
            self.diff_visible_len(),
            clicked_visible_ix,
            kind,
            shift,
            self.is_collapsed_diff_projection_active(),
            |visible_ix| {
                let ix = self.diff_mapped_ix_for_visible_ix(visible_ix)?;
                match self.diff_view {
                    DiffViewMode::Inline => self.diff_click_kinds.get(ix).copied(),
                    DiffViewMode::Split => match self.patch_diff_split_row(ix)? {
                        PatchSplitRow::Raw { click_kind, .. } => Some(click_kind),
                        PatchSplitRow::Aligned { .. } => Some(DiffClickKind::Line),
                    },
                }
            },
        );
        self.diff_selection_anchor = next.anchor;
        self.diff_selection_range = next.range;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DiffClickKind::{self, *},
        Selection,
    };

    fn unexpected(row: usize) -> Option<DiffClickKind> {
        panic!("unexpected row lookup at {row}")
    }

    #[test]
    fn line_clicks_clamp_both_ends_and_shift_keeps_the_anchor() {
        let start = Selection::default();
        let anchored = Selection {
            anchor: Some(5),
            range: None,
        };
        assert_eq!(
            start.click(6, usize::MAX, Line, true, false, unexpected),
            anchored
        );
        let shifted = anchored.click(4, 1, HunkHeader, true, false, unexpected);
        assert_eq!(
            shifted,
            Selection {
                anchor: Some(3),
                range: Some((1, 3))
            }
        );
        let extended = shifted.click(10, 9, Line, true, true, unexpected);
        assert_eq!(extended.range, Some((3, 9)));
        assert_eq!(
            extended.click(10, 5, Line, false, false, unexpected),
            anchored
        );
        assert_eq!(
            shifted.click(0, 0, FileHeader, false, false, unexpected),
            start
        );
        for kind in [FileHeader, HunkHeader] {
            for shift in [false, true] {
                assert_eq!(shifted.click(10, 3, kind, shift, true, unexpected), shifted);
            }
        }
    }

    #[test]
    fn a_header_stops_before_the_next_hunk_or_file() {
        let rows = [
            FileHeader, HunkHeader, Line, HunkHeader, Line, FileHeader, HunkHeader, Line,
        ];
        for (row, end, visits) in [(0, 4, 5), (1, 2, 2), (3, 4, 2), (5, 7, 2), (6, 7, 1)] {
            let mut scanned = 0;
            let selected =
                Selection::default().click(rows.len(), row, rows[row], false, false, |ix| {
                    scanned += 1;
                    rows.get(ix).copied()
                });
            assert_eq!(
                selected,
                Selection {
                    anchor: Some(row),
                    range: Some((row, end))
                }
            );
            assert_eq!(scanned, visits);
        }
    }
}
