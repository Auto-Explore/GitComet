//! What the text editors share to keep their colours up to date.

use super::*;
use crate::kit::rope::Rope;

/// Heuristic highlights for the rows overlapping `byte_range`.
///
/// Windowing this is *exact*, not an approximation: the heuristic tokenizer is
/// line-local, so a row's tokens do not depend on anything above it. (A
/// tree-sitter query is the opposite — it needs the enclosing tree, which is why
/// that path queries a range of a whole-document parse instead.)
///
/// Reading rows through the rope keeps the cost proportional to the viewport,
/// which matters most here: the largest buffers are the ones without a tree.
pub(in crate::view) fn line_highlights_in_range(
    theme: AppTheme,
    text: &Rope,
    language: rows::DiffSyntaxLanguage,
    byte_range: Range<usize>,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    let len = text.len();
    let start = byte_range.start.min(len);
    let end = byte_range.end.min(len).max(start);
    if start == end {
        return Vec::new();
    }

    let first_row = text.offset_to_point(start).row;
    let last_row = text.offset_to_point(end).row;
    let mut highlights = Vec::new();
    for row in first_row..=last_row {
        let line_range = text.line_range(row);
        if line_range.start >= len && row > first_row {
            break;
        }
        let line = text.line_text(row);
        for (range, style) in rows::syntax_highlights_for_line(
            theme,
            &line,
            language,
            rows::DiffSyntaxMode::HeuristicOnly,
        ) {
            highlights.push((
                (line_range.start + range.start)..(line_range.start + range.end),
                style,
            ));
        }
    }
    highlights
}

/// Fold a batch of edits into the single `(replaced, inserted)` span that covers
/// them all, in the coordinates `LiveSyntaxDocument::sync` expects.
///
/// Each delta is expressed against the buffer as it stood when that delta was
/// applied, and only the final line starts survive to this point, so translating
/// them individually would compute positions against the wrong text. One wider
/// edit is always sound — it just reparses a little more than strictly needed —
/// and GPUI coalesces notifications, so in practice the batch is one delta.
///
/// Mirrors the union arithmetic in `HighlightInterpolation::record_edit`.
pub(in crate::view::panes::diff) fn coalesce_edit_deltas(
    deltas: &[(Range<usize>, Range<usize>)],
) -> Option<(Range<usize>, Range<usize>)> {
    let mut folded: Option<(usize, usize, usize)> = None; // (start, old_len, new_len)
    for (replaced, inserted) in deltas {
        folded = Some(match folded {
            None => (
                replaced.start,
                replaced.end.saturating_sub(replaced.start),
                inserted.end.saturating_sub(inserted.start),
            ),
            Some((start, old_len, new_len)) => {
                let union_start = start.min(replaced.start);
                let union_right = start.saturating_add(new_len).max(replaced.end);
                let source_right = union_right - new_len + old_len;
                let live_right =
                    union_right - (replaced.end - replaced.start) + (inserted.end - inserted.start);
                (
                    union_start,
                    source_right.saturating_sub(union_start),
                    live_right.saturating_sub(union_start),
                )
            }
        });
    }
    folded.map(|(start, old_len, new_len)| (start..start + old_len, start..start + new_len))
}
