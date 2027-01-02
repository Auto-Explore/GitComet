//! Shared guards for turning highlight ranges into `gpui` text runs.
//!
//! `gpui` shapes a line by walking the run list and splitting the text at each
//! run length, so every run boundary has to land on a UTF-8 character boundary
//! and the runs have to tile the text in order. A single range that violates
//! that — a syntax token clipped mid-codepoint, an inline span left pointing at
//! a stale offset, a highlight that outlived the text it was computed for —
//! aborts the process inside `str::split_at` rather than merely rendering the
//! wrong colour. Highlight ranges reach the renderer from many producers
//! (tree-sitter and heuristic tokenizers, word diff, search matches, markdown
//! inline spans, truncation projections), so the boundary is enforced here,
//! once, on the way into shaping.

use gpui::{HighlightStyle, Hsla, StrikethroughStyle, TextRun, TextStyle, UnderlineStyle};
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Make a logical row safe for a single-line shaper. Interior CRs occupy one
/// blank cell (and one source byte), rather than creating backend-only lines.
/// Only a complete row may hide its terminal CR. Copy/edit offsets stay in
/// the original source; this transformation preserves every visible offset.
pub fn single_line_display_text(text: &str, complete_row: bool) -> std::borrow::Cow<'_, str> {
    let text = if complete_row {
        text.strip_suffix('\r').unwrap_or(text)
    } else {
        text
    };
    if text.contains('\r') {
        std::borrow::Cow::Owned(text.replace('\r', " "))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// The character that stands for whitespace where people want to see it, and
/// nothing for any other one.
pub fn visible_whitespace(ch: char) -> Option<char> {
    match ch {
        ' ' => Some('\u{00B7}'),
        '\t' => Some('\u{2192}'),
        '\r' => Some('\u{240D}'),
        '\n' => Some('\u{21B5}'),
        _ => ch.is_whitespace().then_some('\u{2420}'),
    }
}

/// Clamp `range` to `text` and widen it onto the surrounding character
/// boundaries. Returns `None` when nothing is left to highlight.
pub fn snap_highlight_range(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let mut start = range.start.min(text.len());
    let mut end = range.end.min(text.len());
    if start >= end {
        return None;
    }

    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }

    (start < end).then_some(start..end)
}

/// True when `highlights` already satisfies the run-builder contract: in
/// bounds, on character boundaries, sorted, and non-overlapping.
pub fn highlights_are_shapeable<S>(text: &str, highlights: &[(Range<usize>, S)]) -> bool {
    let mut prev_end = 0usize;
    for (range, _) in highlights {
        if range.start < prev_end
            || range.start >= range.end
            || range.end > text.len()
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            return false;
        }
        prev_end = range.end;
    }
    true
}

/// Repair `highlights` in place so it satisfies the run-builder contract.
///
/// The common case is already valid, and then this is a single non-allocating
/// scan. Otherwise ranges are clamped, snapped outward to character
/// boundaries, sorted, and trimmed so they no longer overlap; ranges left
/// empty by that are dropped.
pub fn sanitize_highlights<S: Copy>(text: &str, highlights: &mut Vec<(Range<usize>, S)>) {
    if highlights.is_empty() || highlights_are_shapeable(text, highlights) {
        return;
    }

    let mut repaired: Vec<(Range<usize>, S)> = Vec::with_capacity(highlights.len());
    for (range, style) in highlights.iter() {
        if let Some(range) = snap_highlight_range(text, range) {
            repaired.push((range, *style));
        }
    }
    repaired.sort_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));

    highlights.clear();
    let mut prev_end = 0usize;
    for (range, style) in repaired {
        let start = range.start.max(prev_end);
        if start >= range.end {
            continue;
        }
        prev_end = range.end;
        highlights.push((start..range.end, style));
    }
}

/// Build the run list for `text`, tiling it with `default_style` outside the
/// highlighted ranges.
///
/// Ranges that would break the tiling — out of bounds, overlapping a previous
/// run, or off a character boundary — are skipped or trimmed rather than
/// emitted, so the returned runs always sum to `text.len()`.
/// Empty text retains one default run so the backend can style synthetic
/// direction markers without adding characters to the source text.
pub fn text_runs_for_highlights(
    text: &str,
    default_style: &TextStyle,
    highlights: &[(Range<usize>, gpui::HighlightStyle)],
) -> Vec<TextRun> {
    if text.is_empty() || highlights.is_empty() {
        return vec![default_style.to_run(text.len())];
    }

    // The walk below advances a cursor, so an out-of-order range would be
    // skipped outright rather than repaired. Callers reach this directly, so
    // sort here for the same result `sanitize_highlights` produces.
    let sorted;
    let highlights = if highlights_are_shapeable(text, highlights) {
        highlights
    } else {
        let mut repaired = highlights.to_vec();
        sanitize_highlights(text, &mut repaired);
        sorted = repaired;
        &sorted
    };

    let mut runs = Vec::with_capacity(highlights.len() * 2 + 1);
    let mut ix = 0usize;
    for (range, highlight) in highlights {
        let Some(range) = snap_highlight_range(text, range) else {
            continue;
        };
        let start = range.start.max(ix);
        if start >= range.end {
            continue;
        }
        if ix < start {
            runs.push(default_style.clone().to_run(start - ix));
        }
        runs.push(
            default_style
                .clone()
                .highlight(*highlight)
                .to_run(range.end - start),
        );
        ix = range.end;
    }
    if ix < text.len() {
        runs.push(default_style.clone().to_run(text.len() - ix));
    }
    runs
}

/// Feed an [`Hsla`] into `state`.
///
/// `gpui`'s colour and text-style types are `palette` re-exports, and `palette`
/// deliberately does not implement [`Hash`] for them — its floats have no total
/// order and `-0.0`/`NaN` would hash inconsistently with `PartialEq`. Every
/// shaped-line cache in this crate keys on a style, so the hashes are written
/// out by hand here instead: field-for-field over the raw bits, alongside a
/// discriminant byte for each `Option` so `None` can never collide with a
/// `Some` whose fields happen to hash to zero.
///
/// These are cache keys, not identity: two colours that are equal must hash
/// equal, which `to_bits` gives us for every value the UI actually produces.
pub fn hash_hsla<H: Hasher>(color: &Hsla, state: &mut H) {
    color.hue.into_positive_degrees().to_bits().hash(state);
    color.saturation.to_bits().hash(state);
    color.lightness.to_bits().hash(state);
    color.alpha.to_bits().hash(state);
}

fn hash_option<T, H: Hasher>(value: &Option<T>, state: &mut H, hash_some: impl FnOnce(&T, &mut H)) {
    match value {
        Some(value) => {
            1u8.hash(state);
            hash_some(value, state);
        }
        None => 0u8.hash(state),
    }
}

/// Feed an `Option<Hsla>` into `state`. See [`hash_hsla`].
pub fn hash_optional_hsla<H: Hasher>(color: &Option<Hsla>, state: &mut H) {
    hash_option(color, state, hash_hsla);
}

/// Feed an `Option<UnderlineStyle>` into `state`. See [`hash_hsla`].
pub fn hash_optional_underline<H: Hasher>(style: &Option<UnderlineStyle>, state: &mut H) {
    hash_option(style, state, |style, state| {
        f32::from(style.thickness).to_bits().hash(state);
        hash_optional_hsla(&style.color, state);
        style.wavy.hash(state);
    });
}

/// Feed an `Option<StrikethroughStyle>` into `state`. See [`hash_hsla`].
pub fn hash_optional_strikethrough<H: Hasher>(style: &Option<StrikethroughStyle>, state: &mut H) {
    hash_option(style, state, |style, state| {
        f32::from(style.thickness).to_bits().hash(state);
        hash_optional_hsla(&style.color, state);
    });
}

/// Feed a [`HighlightStyle`] into `state`. See [`hash_hsla`].
pub fn hash_highlight_style<H: Hasher>(style: &HighlightStyle, state: &mut H) {
    hash_optional_hsla(&style.color, state);
    hash_option(&style.font_weight, state, |weight, state| {
        weight.0.to_bits().hash(state)
    });
    style.font_style.hash(state);
    hash_optional_hsla(&style.background_color, state);
    hash_optional_underline(&style.underline, state);
    hash_optional_strikethrough(&style.strikethrough, state);
    hash_option(&style.fade_out, state, |fade, state| {
        fade.to_bits().hash(state)
    });
}

/// Wash `overlays` over `highlights`, keeping whatever colour, weight or
/// underline each run has and replacing only its background (and its colour
/// when `style` sets one).
///
/// `highlights` and `overlays` must be sorted and disjoint. The file editor
/// washes its search matches and delimiter pair through here, search first,
/// so the pair affordance stays readable inside a washed match.
pub fn overlay_highlights(
    mut highlights: Vec<(Range<usize>, HighlightStyle)>,
    overlays: &[Range<usize>],
    style: HighlightStyle,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if overlays.is_empty() {
        return highlights;
    }

    let mut out: Vec<(Range<usize>, HighlightStyle)> =
        Vec::with_capacity(highlights.len() + overlays.len() * 2);
    let mut overlay_ix = 0usize;
    for (range, run_style) in highlights.drain(..) {
        let mut cursor = range.start;
        while overlay_ix < overlays.len() && overlays[overlay_ix].end <= cursor {
            overlay_ix += 1;
        }
        let mut probe = overlay_ix;
        while cursor < range.end {
            let Some(overlay) = overlays.get(probe).filter(|o| o.start < range.end) else {
                break;
            };
            if overlay.start > cursor {
                out.push((cursor..overlay.start, run_style));
                cursor = overlay.start;
            }
            let end = overlay.end.min(range.end);
            let mut merged = run_style;
            merged.background_color = style.background_color;
            // Only when the overlay asks for one: the pair wash leaves the
            // grammar's colour alone, while the search wash pins one on light
            // themes, where its background would drown a syntax colour.
            if style.color.is_some() {
                merged.color = style.color;
            }
            out.push((cursor..end, merged));
            cursor = end;
            if overlay.end <= end {
                probe += 1;
            }
        }
        if cursor < range.end {
            out.push((cursor..range.end, run_style));
        }
    }

    // An overlay landing in a stretch the grammar produced no run for (plain
    // punctuation in some grammars, or anything at all in a plain-text buffer)
    // still has to be painted. Coverage can be the union of several syntax
    // runs -- whole tags ordinarily cross punctuation, name and attribute
    // runs -- so add only the gaps instead of appending the whole overlay on
    // top of those already-composed pieces.
    let mut gaps: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut out_ix = 0usize;
    for overlay in overlays {
        let mut cursor = overlay.start;
        while out_ix < out.len() && out[out_ix].0.end <= cursor {
            out_ix += 1;
        }
        let mut probe = out_ix;
        while let Some((range, _)) = out.get(probe) {
            if range.end <= cursor {
                probe += 1;
                continue;
            }
            if range.start >= overlay.end {
                break;
            }
            if range.start > cursor {
                gaps.push((cursor..range.start.min(overlay.end), style));
            }
            cursor = cursor.max(range.end.min(overlay.end));
            if cursor >= overlay.end {
                break;
            }
            probe += 1;
        }
        out_ix = probe;
        if cursor < overlay.end {
            gaps.push((cursor..overlay.end, style));
        }
    }
    out.extend(gaps);
    out.sort_by_key(|(range, _)| range.start);
    out
}

/// `highlights` plus `leaf` over a path's last component, the file or
/// folder it names, so a dimmer base colour is left on the folders before
/// it. `highlights`, such as search matches, keep their own style where they
/// overlap the leaf. A trailing separator still names the component before
/// it; a path without a separator is all leaf.
pub fn path_leaf_highlights(
    path: &str,
    leaf: HighlightStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    let leaf_start = path
        .trim_end_matches(std::path::is_separator)
        .rfind(std::path::is_separator)
        .map_or(0, |separator| separator + 1);
    let mut sorted = highlights.to_vec();
    sorted.sort_by_key(|(range, _)| range.start);
    let mut out = Vec::with_capacity(sorted.len() * 2 + 1);
    let mut cursor = leaf_start;
    for (range, style) in sorted {
        if range.start > cursor {
            out.push((cursor..range.start.min(path.len()), leaf));
        }
        cursor = cursor.max(range.end);
        out.push((range, style));
    }
    if cursor < path.len() {
        out.push((cursor..path.len(), leaf));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::HighlightStyle;

    fn weight(weight: f32) -> HighlightStyle {
        HighlightStyle {
            font_weight: Some(gpui::FontWeight(weight)),
            ..HighlightStyle::default()
        }
    }

    #[test]
    fn path_leaf_highlights_mark_only_the_last_component() {
        let leaf = weight(100.0);
        assert_eq!(
            path_leaf_highlights("/Users/u/GitComet", leaf, &[]),
            vec![(9..17, leaf)]
        );
        assert_eq!(
            path_leaf_highlights("crates/kit/src/lib.rs", leaf, &[]),
            vec![(15..21, leaf)]
        );
        // A trailing separator still names the folder before it.
        assert_eq!(
            path_leaf_highlights("/Users/u/GitComet/", leaf, &[]),
            vec![(9..18, leaf)]
        );
        // Nothing to dim: a bare name, or the root, is all leaf.
        assert_eq!(
            path_leaf_highlights("Cargo.toml", leaf, &[]),
            vec![(0..10, leaf)]
        );
        assert_eq!(path_leaf_highlights("/", leaf, &[]), vec![(0..1, leaf)]);
    }

    #[test]
    fn path_leaf_highlights_keep_other_highlights_over_the_leaf() {
        let leaf = weight(100.0);
        let hit = weight(700.0);
        // "/Users/u/GitComet": a match in the parents, one straddling the
        // leaf's start and one inside it, given out of order.
        let matches = [(12..14, hit), (1..3, hit), (7..10, hit)];
        assert_eq!(
            path_leaf_highlights("/Users/u/GitComet", leaf, &matches),
            vec![
                (1..3, hit),
                (7..10, hit),
                (10..12, leaf),
                (12..14, hit),
                (14..17, leaf),
            ]
        );
    }

    fn style() -> HighlightStyle {
        HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            ..HighlightStyle::default()
        }
    }

    #[test]
    fn snap_widens_ranges_that_split_a_multibyte_char() {
        let text = "—dash";
        assert_eq!(snap_highlight_range(text, &(0..1)), Some(0..3));
        assert_eq!(snap_highlight_range(text, &(1..2)), Some(0..3));
        assert_eq!(snap_highlight_range(text, &(2..5)), Some(0..5));
        assert_eq!(snap_highlight_range(text, &(0..0)), None);
        assert_eq!(snap_highlight_range(text, &(99..120)), None);
    }

    #[test]
    fn sanitize_leaves_valid_highlights_untouched() {
        let text = "— bold —";
        let mut highlights = vec![(0..3, style()), (4..8, style())];
        let expected = highlights.clone();
        sanitize_highlights(text, &mut highlights);
        assert_eq!(highlights, expected);
    }

    #[test]
    fn sanitize_repairs_split_overlapping_and_unsorted_highlights() {
        let text = "—abc—";
        let mut highlights = vec![(4..99, style()), (1..2, style()), (2..5, style())];
        sanitize_highlights(text, &mut highlights);
        assert_eq!(
            highlights,
            vec![(0..3, style()), (3..5, style()), (5..9, style())]
        );
        for (range, _) in &highlights {
            assert!(text.is_char_boundary(range.start));
            assert!(text.is_char_boundary(range.end));
        }
    }

    /// A wash keeps what it lands on, underline included, and paints the
    /// stretches nothing styled.
    #[test]
    fn overlay_washes_runs_and_fills_the_gaps() {
        let link = HighlightStyle {
            color: Some(gpui::red()),
            underline: Some(UnderlineStyle::default()),
            ..HighlightStyle::default()
        };
        let wash = HighlightStyle {
            background_color: Some(gpui::yellow()),
            ..HighlightStyle::default()
        };
        let washed_link = HighlightStyle {
            background_color: wash.background_color,
            ..link
        };
        assert_eq!(
            overlay_highlights(vec![(4..10, link)], &[0..2, 6..12], wash),
            vec![
                (0..2, wash),
                (4..6, link),
                (6..10, washed_link),
                (10..12, wash)
            ]
        );
        assert_eq!(
            overlay_highlights(vec![(4..10, link)], &[], wash),
            vec![(4..10, link)]
        );
    }

    #[test]
    fn empty_text_keeps_a_source_style_when_highlights_are_discarded() {
        let default_style = TextStyle::default();
        for highlights in [vec![], vec![(0..0, style())], vec![(0..8, style())]] {
            let runs = text_runs_for_highlights("", &default_style, &highlights);
            assert_eq!(runs.len(), 1, "synthetic markers need a source style");
            assert_eq!(runs[0].len, 0, "the source must remain empty");
            assert_eq!(runs[0].font, default_style.font());
        }
    }

    #[test]
    fn runs_tile_the_text_even_for_broken_ranges() {
        let text = "—abc—";
        let default_style = TextStyle::default();
        for highlights in [
            vec![(0..1, style())],
            vec![(1..2, style())],
            vec![(4..99, style()), (1..2, style())],
            vec![(0..3, style()), (0..9, style())],
            vec![],
        ] {
            let runs = text_runs_for_highlights(text, &default_style, &highlights);
            let total: usize = runs.iter().map(|run| run.len).sum();
            assert_eq!(
                total,
                text.len(),
                "runs must tile {text:?} for {highlights:?}"
            );

            let mut rest = text;
            for run in &runs {
                assert!(
                    rest.is_char_boundary(run.len),
                    "run boundary splits a char in {text:?} for {highlights:?}"
                );
                rest = &rest[run.len..];
            }
        }
    }
}
