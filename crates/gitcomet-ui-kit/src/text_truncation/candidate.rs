use super::path::truncate_path_like;
use super::projection::{
    ProjectionSegment, TruncationProjection, ellipsis_x_for_projection_and_line,
};
use super::{
    TRUNCATION_ELLIPSIS, TextTruncationProfile, compute_highlight_runs, grapheme_boundaries,
};
use gpui::{App, HighlightStyle, Pixels, SharedString, TextStyle, Window, px};
use smallvec::SmallVec;
use std::cmp::Ordering;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Clone, Debug)]
pub(super) struct CandidateLayout {
    pub(super) display_text: SharedString,
    pub(super) display_highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub(super) projection: Arc<TruncationProjection>,
    pub(super) truncated: bool,
}
pub(super) enum SegmentSpec {
    Source(Range<usize>),
    Ellipsis(Range<usize>),
    /// Hidden like [`Self::Ellipsis`], but with nothing drawn in its place.
    Clipped(Range<usize>),
}

#[derive(Clone)]
pub(super) struct MeasuredCandidate {
    pub(super) candidate: CandidateLayout,
    pub(super) width: Pixels,
    pub(super) ellipsis_x: Option<Pixels>,
}

pub(super) struct TruncatedCandidateParams<'a> {
    pub(super) text: &'a SharedString,
    pub(super) max_width: Option<Pixels>,
    pub(super) profile: TextTruncationProfile,
    pub(super) highlights: &'a [(Range<usize>, HighlightStyle)],
    pub(super) normalized_focus_range: Option<Range<usize>>,
    pub(super) path_ellipsis_anchor: Option<Pixels>,
    pub(super) font_size: Pixels,
}

pub(super) fn compare_pixels(lhs: Pixels, rhs: Pixels) -> Ordering {
    f32::from(lhs).total_cmp(&f32::from(rhs))
}

pub(super) fn candidate_visible_source_len(candidate: &CandidateLayout) -> usize {
    candidate
        .projection
        .segments
        .iter()
        .filter_map(|segment| match segment {
            ProjectionSegment::Source { source_range, .. } => {
                Some(source_range.end.saturating_sub(source_range.start))
            }
            ProjectionSegment::Ellipsis { .. } => None,
        })
        .sum()
}

pub(super) fn candidate_edge_visible_lengths(candidate: &CandidateLayout) -> (usize, usize) {
    let mut prefix_visible = 0usize;
    let mut suffix_visible = 0usize;
    let source_len = candidate.projection.source_len;

    for segment in &candidate.projection.segments {
        let ProjectionSegment::Source { source_range, .. } = segment else {
            continue;
        };
        if source_range.start == 0 {
            prefix_visible = source_range.end;
        }
        if source_range.end == source_len {
            suffix_visible = source_len.saturating_sub(source_range.start);
        }
    }

    (prefix_visible, suffix_visible)
}

/// Prefers the cut that keeps the most of its shorter side, so the start and
/// the end both stay readable and the ellipsis holds its place as the width
/// changes; between equals, the wider one.
pub(super) fn compare_middle_measured_candidates(
    boundaries: &[usize],
    candidate: &MeasuredCandidate,
    current: &MeasuredCandidate,
) -> Ordering {
    // Projection offsets are bytes. Rank cuts in the same graphemes as
    // MiddleOrEnd's minimum, reusing the boundaries from the search.
    let lengths = |cut: &CandidateLayout| {
        let (prefix, suffix) = candidate_edge_visible_lengths(cut);
        let last = boundaries.len() - 1;
        let len = boundaries[last];
        if len == last {
            return (prefix, suffix);
        }
        let start = boundaries.partition_point(|&offset| offset < prefix);
        let end = boundaries.partition_point(|&offset| offset < len - suffix);
        (start, last - end)
    };
    let (candidate_prefix, candidate_suffix) = lengths(&candidate.candidate);
    let (current_prefix, current_suffix) = lengths(&current.candidate);

    candidate_prefix
        .min(candidate_suffix)
        .cmp(&current_prefix.min(current_suffix))
        .then_with(|| compare_pixels(candidate.width, current.width))
        .then_with(|| (candidate_prefix + candidate_suffix).cmp(&(current_prefix + current_suffix)))
}

/// Whether a middle cut leaves at least `min_ends` characters at each end.
fn keeps_both_ends(text: &str, candidate: &CandidateLayout, min_ends: usize) -> bool {
    let (prefix, suffix) = candidate_edge_visible_lengths(candidate);
    let letters = |part: &str| part.graphemes(true).take(min_ends).count() >= min_ends;
    letters(&text[..prefix]) && letters(&text[text.len() - suffix..])
}

pub(super) fn compare_focus_measured_candidates(
    candidate: &MeasuredCandidate,
    current: &MeasuredCandidate,
    focus: &Range<usize>,
) -> Ordering {
    let candidate_visible = candidate_visible_source_range(&candidate.candidate);
    let current_visible = candidate_visible_source_range(&current.candidate);
    let candidate_len = candidate_visible
        .as_ref()
        .map_or(0, |range| range.end.saturating_sub(range.start));
    let current_len = current_visible
        .as_ref()
        .map_or(0, |range| range.end.saturating_sub(range.start));
    let focus_center = focus.start + focus.end;
    let candidate_distance = candidate_visible.as_ref().map_or(usize::MAX, |range| {
        (range.start + range.end).abs_diff(focus_center)
    });
    let current_distance = current_visible.as_ref().map_or(usize::MAX, |range| {
        (range.start + range.end).abs_diff(focus_center)
    });
    let candidate_start = candidate_visible
        .as_ref()
        .map_or(usize::MAX, |range| range.start);
    let current_start = current_visible
        .as_ref()
        .map_or(usize::MAX, |range| range.start);

    compare_pixels(candidate.width, current.width)
        .then_with(|| candidate_len.cmp(&current_len))
        .then_with(|| current_distance.cmp(&candidate_distance))
        .then_with(|| current_start.cmp(&candidate_start))
}

pub(super) fn maximize_frontier_candidate<F, C>(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    font_size: Pixels,
    max_width: Pixels,
    left_len: usize,
    right_len: usize,
    mut build_candidate: F,
    mut compare: C,
) -> Option<MeasuredCandidate>
where
    F: FnMut(usize, usize) -> Option<CandidateLayout>,
    C: FnMut(&MeasuredCandidate, &MeasuredCandidate) -> Ordering,
{
    if left_len == 0 || right_len == 0 {
        return None;
    }

    let mut measure = |left_ix, right_ix| {
        let candidate = build_candidate(left_ix, right_ix)?;
        let (width, ellipsis_x) = measure_candidate(window, cx, base_style, font_size, &candidate);
        Some(MeasuredCandidate {
            candidate,
            width,
            ellipsis_x,
        })
    };

    // Find the first point on the fitting frontier without shaping every
    // over-wide suffix. For a search hit near the start of a long repository
    // path, the old character-by-character retreat shaped almost the whole
    // path hundreds of times on every keystroke (quadratic total text work).
    // Like the frontier walk below, this relies on options retaining more
    // text as their index increases; invalid overlapping segments do not fit.
    let mut right_ix = right_len - 1;
    let mut best = measure(0, right_ix).filter(|candidate| candidate.width <= max_width);
    if best.is_none() {
        let mut lo = 0;
        let mut hi = right_ix;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if let Some(candidate) =
                measure(0, mid).filter(|candidate| candidate.width <= max_width)
            {
                best = Some(candidate);
                right_ix = mid;
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
    }
    let mut best = best?;

    'left: for left_ix in 1..left_len {
        loop {
            if let Some(candidate) =
                measure(left_ix, right_ix).filter(|candidate| candidate.width <= max_width)
            {
                if compare(&candidate, &best) == Ordering::Greater {
                    best = candidate;
                }
                break;
            }

            if right_ix == 0 {
                break 'left;
            }
            right_ix -= 1;
        }
    }

    Some(best)
}

fn widest_fitting_monotonic_candidate<F>(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    font_size: Pixels,
    max_width: Pixels,
    option_len: usize,
    mut build_candidate: F,
) -> Option<CandidateLayout>
where
    F: FnMut(usize) -> CandidateLayout,
{
    let mut lo = 0usize;
    let mut hi = option_len;
    let mut best = None;

    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = build_candidate(mid);
        if candidate_width(window, cx, base_style, font_size, &candidate) <= max_width {
            best = Some(candidate);
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }

    best
}

pub(super) fn build_truncated_candidate(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    params: TruncatedCandidateParams<'_>,
) -> CandidateLayout {
    let TruncatedCandidateParams {
        text,
        max_width,
        profile,
        highlights,
        normalized_focus_range,
        path_ellipsis_anchor,
        font_size,
    } = params;

    let Some(max_width) = max_width else {
        return full_candidate(text, highlights);
    };
    if max_width <= px(0.0) {
        return ellipsis_only_candidate(text.len());
    }

    let full = full_candidate(text, highlights);
    if candidate_width(window, cx, base_style, font_size, &full) <= max_width {
        return full;
    }

    if let Some(focus) = normalized_focus_range {
        let focused = truncate_around_focus(
            window, cx, base_style, text, highlights, font_size, max_width, focus,
        );
        if candidate_width(window, cx, base_style, font_size, &focused) <= max_width {
            return focused;
        }
    }

    match profile {
        TextTruncationProfile::End => truncate_from_end(
            window, cx, base_style, text, highlights, font_size, max_width,
        ),
        TextTruncationProfile::Middle => truncate_from_middle(
            window, cx, base_style, text, highlights, font_size, max_width,
        ),
        TextTruncationProfile::MiddleOrEnd { min_ends } => {
            let middle = truncate_from_middle(
                window, cx, base_style, text, highlights, font_size, max_width,
            );
            if keeps_both_ends(text, &middle, usize::from(min_ends)) {
                middle
            } else {
                truncate_from_end(
                    window, cx, base_style, text, highlights, font_size, max_width,
                )
            }
        }
        TextTruncationProfile::Path => truncate_path_like(
            window,
            cx,
            base_style,
            text,
            highlights,
            font_size,
            max_width,
            path_ellipsis_anchor,
        ),
        TextTruncationProfile::RefLeaf => truncate_ref_leaf(
            window, cx, base_style, text, highlights, font_size, max_width,
        ),
    }
}

fn full_candidate(
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> CandidateLayout {
    let projection = Arc::new(TruncationProjection {
        source_len: text.len(),
        display_len: text.len(),
        segments: SmallVec::from_vec(vec![ProjectionSegment::Source {
            source_range: 0..text.len(),
            display_range: 0..text.len(),
        }]),
    });
    CandidateLayout {
        display_text: text.clone(),
        display_highlights: highlights.to_vec(),
        projection,
        truncated: false,
    }
}

fn ellipsis_only_candidate(source_len: usize) -> CandidateLayout {
    let display_text: SharedString = TRUNCATION_ELLIPSIS.into();
    let projection = Arc::new(TruncationProjection {
        source_len,
        display_len: display_text.len(),
        segments: SmallVec::from_vec(vec![ProjectionSegment::Ellipsis {
            hidden_range: 0..source_len,
            display_range: 0..display_text.len(),
        }]),
    });
    CandidateLayout {
        display_text,
        display_highlights: Vec::new(),
        projection,
        truncated: true,
    }
}

pub(super) fn truncate_from_end(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
) -> CandidateLayout {
    let boundaries = grapheme_boundaries(text.as_ref());
    if boundaries.len() <= 2 {
        return ellipsis_only_candidate(text.len());
    }

    widest_fitting_monotonic_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        boundaries.len().saturating_sub(1),
        |option_ix| {
            let prefix_end = boundaries[option_ix + 1];
            candidate_from_segments(
                text,
                &[
                    SegmentSpec::Source(0..prefix_end),
                    SegmentSpec::Ellipsis(prefix_end..text.len()),
                ],
                highlights,
            )
        },
    )
    .unwrap_or_else(|| ellipsis_only_candidate(text.len()))
}

pub(super) fn truncate_from_start(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
) -> CandidateLayout {
    let boundaries = grapheme_boundaries(text.as_ref());
    if boundaries.len() <= 2 {
        return ellipsis_only_candidate(text.len());
    }

    widest_fitting_monotonic_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        boundaries.len().saturating_sub(1),
        |option_ix| {
            let suffix_boundary_ix = boundaries.len().saturating_sub(2 + option_ix);
            let suffix_start = boundaries[suffix_boundary_ix];
            candidate_from_segments(
                text,
                &[
                    SegmentSpec::Ellipsis(0..suffix_start),
                    SegmentSpec::Source(suffix_start..text.len()),
                ],
                highlights,
            )
        },
    )
    .unwrap_or_else(|| ellipsis_only_candidate(text.len()))
}

/// [`TextTruncationProfile::RefLeaf`]. Only called once the whole text is
/// known not to fit.
pub(super) fn truncate_ref_leaf(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
) -> CandidateLayout {
    let leaf_start = text.rfind('/').map_or(0, |slash| slash + 1);
    if leaf_start == 0 || leaf_start == text.len() {
        return truncate_from_end(
            window, cx, base_style, text, highlights, font_size, max_width,
        );
    }
    let boundaries = grapheme_boundaries(text.as_ref());
    // `/` is one byte, so the leaf starts on a boundary.
    let Ok(leaf_ix) = boundaries.binary_search(&leaf_start) else {
        return truncate_from_end(
            window, cx, base_style, text, highlights, font_size, max_width,
        );
    };

    // Clip the start, keeping the leaf whole. Option 0 keeps just the leaf;
    // each later one keeps one more character before it. Keeping everything
    // is not an option: the whole text does not fit.
    let clipped = widest_fitting_monotonic_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        leaf_ix,
        |option_ix| {
            let start = boundaries[leaf_ix - option_ix];
            candidate_from_segments(
                text,
                &[
                    SegmentSpec::Clipped(0..start),
                    SegmentSpec::Source(start..text.len()),
                ],
                highlights,
            )
        },
    );
    if let Some(clipped) = clipped {
        return clipped;
    }

    // The leaf overflows on its own: cut it from its end.
    let leaf_ends = &boundaries[leaf_ix + 1..boundaries.len() - 1];
    widest_fitting_monotonic_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        leaf_ends.len(),
        |option_ix| {
            let end = leaf_ends[option_ix];
            candidate_from_segments(
                text,
                &[
                    SegmentSpec::Clipped(0..leaf_start),
                    SegmentSpec::Source(leaf_start..end),
                    SegmentSpec::Ellipsis(end..text.len()),
                ],
                highlights,
            )
        },
    )
    .unwrap_or_else(|| ellipsis_only_candidate(text.len()))
}

pub(super) fn truncate_from_middle(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
) -> CandidateLayout {
    let boundaries = grapheme_boundaries(text.as_ref());
    if boundaries.len() <= 2 {
        return ellipsis_only_candidate(text.len());
    }

    let cuts = &boundaries[1..boundaries.len() - 1];
    maximize_frontier_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        cuts.len(),
        cuts.len(),
        |left_ix, right_ix| {
            let prefix_end = cuts[left_ix];
            let suffix_start = cuts[cuts.len() - 1 - right_ix];
            (prefix_end < suffix_start).then(|| {
                candidate_from_segments(
                    text,
                    &[
                        SegmentSpec::Source(0..prefix_end),
                        SegmentSpec::Ellipsis(prefix_end..suffix_start),
                        SegmentSpec::Source(suffix_start..text.len()),
                    ],
                    highlights,
                )
            })
        },
        |candidate, best| compare_middle_measured_candidates(&boundaries, candidate, best),
    )
    .map(|best| best.candidate)
    .unwrap_or_else(|| {
        truncate_from_end(
            window, cx, base_style, text, highlights, font_size, max_width,
        )
    })
}

pub(super) fn truncate_around_focus(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
    focus: Range<usize>,
) -> CandidateLayout {
    let boundaries = grapheme_boundaries(text.as_ref());
    let best = candidate_with_focus_window(text, highlights, focus.start, focus.end);

    if candidate_width(window, cx, base_style, font_size, &best) > max_width {
        return truncate_within_focus(
            window,
            cx,
            base_style,
            text,
            highlights,
            font_size,
            max_width,
            &boundaries,
            focus,
        );
    }

    let Ok(focus_start_ix) = boundaries.binary_search(&focus.start) else {
        return best;
    };
    let Ok(focus_end_ix) = boundaries.binary_search(&focus.end) else {
        return best;
    };
    let left_options: Vec<usize> = boundaries[..=focus_start_ix]
        .iter()
        .rev()
        .copied()
        .collect();
    let right_options: Vec<usize> = boundaries[focus_end_ix..].to_vec();

    maximize_frontier_candidate(
        window,
        cx,
        base_style,
        font_size,
        max_width,
        left_options.len(),
        right_options.len(),
        |left_ix, right_ix| {
            let candidate_start = left_options[left_ix];
            let candidate_end = right_options[right_ix];
            (candidate_start < candidate_end).then(|| {
                candidate_with_focus_window(text, highlights, candidate_start, candidate_end)
            })
        },
        |candidate, current| compare_focus_measured_candidates(candidate, current, &focus),
    )
    .map(|best| best.candidate)
    .unwrap_or(best)
}

fn truncate_within_focus(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_size: Pixels,
    max_width: Pixels,
    boundaries: &[usize],
    focus: Range<usize>,
) -> CandidateLayout {
    let Ok(focus_start_ix) = boundaries.binary_search(&focus.start) else {
        return ellipsis_only_candidate(text.len());
    };
    let Ok(focus_end_ix) = boundaries.binary_search(&focus.end) else {
        return ellipsis_only_candidate(text.len());
    };

    let mut best: Option<MeasuredCandidate> = None;
    for (start, end) in centered_focus_seed_windows(boundaries, &focus) {
        let Ok(start_ix) = boundaries.binary_search(&start) else {
            continue;
        };
        let Ok(end_ix) = boundaries.binary_search(&end) else {
            continue;
        };
        let left_options: Vec<usize> = boundaries[focus_start_ix..=start_ix]
            .iter()
            .rev()
            .copied()
            .collect();
        let right_options: Vec<usize> = boundaries[end_ix..=focus_end_ix].to_vec();

        let Some(candidate) = maximize_frontier_candidate(
            window,
            cx,
            base_style,
            font_size,
            max_width,
            left_options.len(),
            right_options.len(),
            |left_ix, right_ix| {
                let candidate_start = left_options[left_ix];
                let candidate_end = right_options[right_ix];
                (candidate_start < candidate_end).then(|| {
                    candidate_with_focus_window(text, highlights, candidate_start, candidate_end)
                })
            },
            |candidate, current| compare_focus_measured_candidates(candidate, current, &focus),
        ) else {
            continue;
        };

        let replace = best.as_ref().is_none_or(|current| {
            compare_focus_measured_candidates(&candidate, current, &focus) == Ordering::Greater
        });
        if replace {
            best = Some(candidate);
        }
    }

    best.map(|candidate| candidate.candidate)
        .unwrap_or_else(|| ellipsis_only_candidate(text.len()))
}

fn centered_focus_seed_windows(
    boundaries: &[usize],
    focus: &Range<usize>,
) -> SmallVec<[(usize, usize); 2]> {
    let Ok(focus_start_ix) = boundaries.binary_search(&focus.start) else {
        return SmallVec::new();
    };
    let Ok(focus_end_ix) = boundaries.binary_search(&focus.end) else {
        return SmallVec::new();
    };
    if focus_start_ix >= focus_end_ix {
        return SmallVec::new();
    }

    let midpoint = focus.start + (focus.end.saturating_sub(focus.start) / 2);
    let mut seeds = SmallVec::<[(usize, usize); 2]>::new();

    if let Ok(mid_ix) = boundaries.binary_search(&midpoint)
        && mid_ix > focus_start_ix
        && mid_ix < focus_end_ix
    {
        seeds.push((boundaries[mid_ix - 1], boundaries[mid_ix]));
        seeds.push((boundaries[mid_ix], boundaries[mid_ix + 1]));
        return seeds;
    }

    let mut right_ix = boundaries.partition_point(|&boundary| boundary <= midpoint);
    right_ix = right_ix.max(focus_start_ix + 1).min(focus_end_ix);
    let left_ix = right_ix.saturating_sub(1).max(focus_start_ix);
    if left_ix < right_ix {
        seeds.push((boundaries[left_ix], boundaries[right_ix]));
    }
    seeds
}

fn candidate_visible_source_range(candidate: &CandidateLayout) -> Option<Range<usize>> {
    let mut start: Option<usize> = None;
    let mut end: Option<usize> = None;
    for segment in &candidate.projection.segments {
        let ProjectionSegment::Source { source_range, .. } = segment else {
            continue;
        };
        start = Some(start.map_or(source_range.start, |current| {
            current.min(source_range.start)
        }));
        end = Some(end.map_or(source_range.end, |current| current.max(source_range.end)));
    }
    Some(start?..end?)
}

pub(super) fn candidate_with_focus_window(
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    start: usize,
    end: usize,
) -> CandidateLayout {
    let mut segments = Vec::with_capacity(3);
    if start > 0 {
        segments.push(SegmentSpec::Ellipsis(0..start));
    }
    segments.push(SegmentSpec::Source(start..end));
    if end < text.len() {
        segments.push(SegmentSpec::Ellipsis(end..text.len()));
    }
    candidate_from_segments(text, &segments, highlights)
}

pub(super) fn candidate_from_segments(
    text: &SharedString,
    segments: &[SegmentSpec],
    highlights: &[(Range<usize>, HighlightStyle)],
) -> CandidateLayout {
    let mut display = String::new();
    let mut projection_segments = SmallVec::<[ProjectionSegment; 4]>::new();
    let mut truncated = false;

    for segment in segments {
        let display_start = display.len();
        match segment {
            SegmentSpec::Source(source_range) => {
                display.push_str(&text[source_range.clone()]);
                projection_segments.push(ProjectionSegment::Source {
                    source_range: source_range.clone(),
                    display_range: display_start..display.len(),
                });
            }
            SegmentSpec::Ellipsis(hidden_range) => {
                truncated = true;
                display.push_str(TRUNCATION_ELLIPSIS);
                projection_segments.push(ProjectionSegment::Ellipsis {
                    hidden_range: hidden_range.clone(),
                    display_range: display_start..display.len(),
                });
            }
            SegmentSpec::Clipped(hidden_range) => {
                truncated = true;
                projection_segments.push(ProjectionSegment::Ellipsis {
                    hidden_range: hidden_range.clone(),
                    display_range: display_start..display_start,
                });
            }
        }
    }

    let projection = Arc::new(TruncationProjection {
        source_len: text.len(),
        display_len: display.len(),
        segments: projection_segments,
    });
    let display_text: SharedString = display.into();
    let display_highlights = remap_highlights(&projection, highlights);

    CandidateLayout {
        display_text,
        display_highlights,
        projection,
        truncated,
    }
}

fn remap_highlights(
    projection: &TruncationProjection,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    if highlights.is_empty() {
        return Vec::new();
    }

    let mut remapped = Vec::new();
    for segment in &projection.segments {
        let ProjectionSegment::Source {
            source_range,
            display_range,
        } = segment
        else {
            continue;
        };
        for (highlight_range, highlight_style) in highlights {
            let start = highlight_range.start.max(source_range.start);
            let end = highlight_range.end.min(source_range.end);
            if start >= end {
                continue;
            }
            remapped.push((
                display_range.start + start.saturating_sub(source_range.start)
                    ..display_range.start + end.saturating_sub(source_range.start),
                *highlight_style,
            ));
        }
    }
    remapped.sort_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    remapped
}

pub(super) fn measure_candidate(
    window: &mut Window,
    _cx: &mut App,
    base_style: &TextStyle,
    font_size: Pixels,
    candidate: &CandidateLayout,
) -> (Pixels, Option<Pixels>) {
    gitcomet_base::history_perf::record(gitcomet_base::history_perf::Work::TextMeasurement);
    #[cfg(any(test, feature = "test-support", feature = "benchmarks"))]
    super::measurement::record_measure_candidate_call();

    let runs = compute_highlight_runs(
        &candidate.display_text,
        base_style,
        &candidate.display_highlights,
    );
    let shaped_line =
        window
            .text_system()
            .shape_line(candidate.display_text.clone(), font_size, &runs, None);
    (
        shaped_line.width,
        ellipsis_x_for_projection_and_line(candidate.projection.as_ref(), &shaped_line),
    )
}

pub(super) fn candidate_width(
    window: &mut Window,
    cx: &mut App,
    base_style: &TextStyle,
    font_size: Pixels,
    candidate: &CandidateLayout,
) -> Pixels {
    measure_candidate(window, cx, base_style, font_size, candidate).0
}
