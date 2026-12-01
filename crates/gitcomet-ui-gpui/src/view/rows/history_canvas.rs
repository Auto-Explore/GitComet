use super::*;
use crate::kit::interaction_paint::InteractionPaint;
use crate::view::caches::{HistoryBranchSync, HistoryNodeWorktree};
use crate::view::panes::HistoryRowHoverArea;
use gitcomet_extension_api::{MarkEdge, MarkTarget, RowGlyph, RowMark};
use gitcomet_state::msg::CommitSelectMode;
use gitcomet_ui_kit::text_layout::TextLayoutExt as _;
use gpui::{
    Bounds, ContentMask, CursorStyle, DispatchPhase, MouseButton, PaintQuad, TruncateFrom, point,
    px, size,
};
use palette::IntoColor;
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::cell::RefCell;

const HISTORY_TAG_CHIP_HEIGHT_PX: f32 = 18.0;
const HISTORY_TAG_CHIP_PADDING_X_PX: f32 = 6.0;
/// Comfortable raises the history row; the ref chip and its padding follow so
/// the badge keeps its proportion.
const HISTORY_TAG_CHIP_COMFORTABLE_HEIGHT_PX: f32 = 24.0;
const HISTORY_TAG_CHIP_COMFORTABLE_PADDING_X_PX: f32 = 8.0;
const HISTORY_TAG_CHIP_GAP_PX: f32 = 4.0;
const HISTORY_BRANCH_CHIP_ICON_PX: f32 = 11.0;
const HISTORY_BRANCH_CHIP_COMBINED_ICON_PX: f32 = 16.0;
const HISTORY_BRANCH_CHIP_TEXT_ICON_GAP_PX: f32 = 3.0;
const HISTORY_BRANCH_CHIP_ICON_GAP_PX: f32 = 2.0;
/// Between a sync arrow and its count.
const HISTORY_BRANCH_CHIP_COUNT_GAP_PX: f32 = 1.0;
const HISTORY_REF_CONNECTOR_DOT_PX: f32 = 1.5;
const HISTORY_REF_CONNECTOR_PITCH_PX: f32 = 4.0;
const COMPARISON_MARK_CHIP_TEXT: &str = "Compare base";
const COMPARISON_MARK_CHIP_ICON: &str = "icons/git_compare.svg";
// The chip never takes more than half the message cell from the subject: the
// labelled chip (~105px) fits a default cell (~330px), else only its icon shows.
const COMPARISON_MARK_CHIP_MAX_CELL_FRACTION: f32 = 0.5;

const HISTORY_TEXT_LAYOUT_CACHE_MAX_ENTRIES: usize = 8_192;

#[derive(Clone, Copy, Debug, PartialEq)]
struct HistoryCanvasColumnWidths {
    branch: Pixels,
    graph: Pixels,
    author: Pixels,
    date: Pixels,
    sha: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HistoryCanvasColumnVisibility {
    graph: bool,
    author: bool,
    date: bool,
    sha: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HistoryCanvasColumnLayout {
    branch: Bounds<Pixels>,
    graph: Bounds<Pixels>,
    summary: Bounds<Pixels>,
    author: Bounds<Pixels>,
    date: Bounds<Pixels>,
    sha: Bounds<Pixels>,
}

/// Resolves the canvas's hand-built column layout the same way GPUI resolves the
/// header and flex-row lengths: each padding/width is snapped independently to
/// the current display's device-pixel grid before the column edges accumulate.
///
/// Keeping this at paint time leaves the stored drag widths in logical pixels,
/// while ensuring fractional pointer positions cannot move the graph inside a
/// device pixel that the surrounding layout still treats as stationary.
fn history_canvas_column_layout(
    bounds: Bounds<Pixels>,
    horizontal_pad: Pixels,
    widths: HistoryCanvasColumnWidths,
    visibility: HistoryCanvasColumnVisibility,
    pixel_snap: impl Fn(Pixels) -> Pixels,
) -> HistoryCanvasColumnLayout {
    let snap_non_negative = |value: Pixels| pixel_snap(value.max(px(0.0)));
    let horizontal_pad = snap_non_negative(horizontal_pad);
    let widths = HistoryCanvasColumnWidths {
        branch: snap_non_negative(widths.branch),
        graph: snap_non_negative(widths.graph),
        author: snap_non_negative(widths.author),
        date: snap_non_negative(widths.date),
        sha: snap_non_negative(widths.sha),
    };
    let inner = Bounds::new(
        point(bounds.left() + horizontal_pad, bounds.top()),
        size(
            (bounds.size.width - horizontal_pad * 2.0).max(px(0.0)),
            bounds.size.height,
        ),
    );

    let mut x = inner.left();
    let branch = Bounds::new(
        point(x, bounds.top()),
        size(widths.branch, bounds.size.height),
    );
    x += widths.branch;
    let graph_width = if visibility.graph {
        widths.graph
    } else {
        px(0.0)
    };
    let graph = Bounds::new(
        point(x, bounds.top()),
        size(graph_width, bounds.size.height),
    );
    x += graph_width;

    let mut right_x = inner.right();
    let sha = if visibility.sha {
        right_x -= widths.sha;
        Bounds::new(
            point(right_x, bounds.top()),
            size(widths.sha, bounds.size.height),
        )
    } else {
        Bounds::new(
            point(right_x, bounds.top()),
            size(px(0.0), bounds.size.height),
        )
    };
    let date = if visibility.date {
        right_x -= widths.date;
        Bounds::new(
            point(right_x, bounds.top()),
            size(widths.date, bounds.size.height),
        )
    } else {
        Bounds::new(
            point(right_x, bounds.top()),
            size(px(0.0), bounds.size.height),
        )
    };
    let author = if visibility.author {
        right_x -= widths.author;
        Bounds::new(
            point(right_x, bounds.top()),
            size(widths.author, bounds.size.height),
        )
    } else {
        Bounds::new(
            point(right_x, bounds.top()),
            size(px(0.0), bounds.size.height),
        )
    };

    let summary_right = right_x.max(x);
    let summary = Bounds::new(
        point(x, bounds.top()),
        size((summary_right - x).max(px(0.0)), bounds.size.height),
    );

    HistoryCanvasColumnLayout {
        branch,
        graph,
        summary,
        author,
        date,
        sha,
    }
}

thread_local! {
    static HISTORY_TEXT_LAYOUT_CACHE: RefCell<FxLruCache<u64, gpui::ShapedLine>> =
        crate::bundled_fonts::layout_cache(new_fx_lru_cache(HISTORY_TEXT_LAYOUT_CACHE_MAX_ENTRIES),
            || HISTORY_TEXT_LAYOUT_CACHE.with_borrow_mut(FxLruCache::clear));
}

/// Which part of a line that overflows its width gives way.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum LineCut {
    Start,
    End,
    /// A ref name keeps its leaf, the part after the last `/`: the path
    /// before it gives way first, from the start, and only a leaf that
    /// overflows on its own is cut, from its end. `feat/new-component`
    /// narrows through `eat/new-component` and `new-component` to
    /// `new-compone`.
    RefLeaf,
}

fn shape_truncated_line_cached(
    window: &mut Window,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    text: &SharedString,
    text_hash: u64,
    max_width: Pixels,
    color: gpui::Rgba,
    font_family: Option<&'static str>,
) -> gpui::ShapedLine {
    shape_truncated_line_cached_from(
        window,
        base_style,
        font_size,
        text,
        text_hash,
        max_width,
        color,
        font_family,
        LineCut::End,
    )
}

#[allow(clippy::too_many_arguments)]
fn shape_truncated_line_cached_from(
    window: &mut Window,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    text: &SharedString,
    text_hash: u64,
    max_width: Pixels,
    color: gpui::Rgba,
    font_family: Option<&'static str>,
    cut: LineCut,
) -> gpui::ShapedLine {
    shape_truncated_line_cached_from_with_affix(
        window,
        base_style,
        font_size,
        text,
        text_hash,
        max_width,
        color,
        font_family,
        cut,
        "…",
        &[],
    )
}

/// [`shape_truncated_line_cached`] with find matches drawn in `highlights`.
#[allow(clippy::too_many_arguments)]
fn shape_highlighted_line_cached(
    window: &mut Window,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    text: &SharedString,
    text_hash: u64,
    max_width: Pixels,
    color: gpui::Rgba,
    font_family: Option<&'static str>,
    highlights: &[(std::ops::Range<usize>, gpui::HighlightStyle)],
) -> gpui::ShapedLine {
    shape_truncated_line_cached_from_with_affix(
        window,
        base_style,
        font_size,
        text,
        text_hash,
        max_width,
        color,
        font_family,
        LineCut::End,
        "…",
        highlights,
    )
}

/// A ref chip's label. It is clipped without an ellipsis so the chip spends
/// its width on the name, and cut with [`LineCut::RefLeaf`] so the name after
/// the last `/` is the part that stays readable.
#[allow(clippy::too_many_arguments)]
fn shape_chip_label_cached(
    window: &mut Window,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    text: &SharedString,
    text_hash: u64,
    max_width: Pixels,
    color: gpui::Rgba,
    font_family: Option<&'static str>,
) -> gpui::ShapedLine {
    shape_truncated_line_cached_from_with_affix(
        window,
        base_style,
        font_size,
        text,
        text_hash,
        max_width,
        color,
        font_family,
        LineCut::RefLeaf,
        "",
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn shape_truncated_line_cached_from_with_affix(
    window: &mut Window,
    base_style: &gpui::TextStyle,
    font_size: Pixels,
    text: &SharedString,
    text_hash: u64,
    max_width: Pixels,
    color: gpui::Rgba,
    font_family: Option<&'static str>,
    cut: LineCut,
    truncation_affix: &'static str,
    highlights: &[(std::ops::Range<usize>, gpui::HighlightStyle)],
) -> gpui::ShapedLine {
    use std::hash::{Hash, Hasher};

    let key = {
        let mut hasher = FxHasher::default();
        text_hash.hash(&mut hasher);
        max_width.hash(&mut hasher);
        font_size.hash(&mut hasher);
        base_style.font_weight.hash(&mut hasher);
        font_family
            .unwrap_or_else(|| base_style.font_family.as_ref())
            .hash(&mut hasher);
        color.red.to_bits().hash(&mut hasher);
        color.green.to_bits().hash(&mut hasher);
        color.blue.to_bits().hash(&mut hasher);
        color.alpha.to_bits().hash(&mut hasher);
        cut.hash(&mut hasher);
        truncation_affix.hash(&mut hasher);
        highlights.len().hash(&mut hasher);
        for (range, style) in highlights {
            range.hash(&mut hasher);
            crate::text_runs::hash_highlight_style(style, &mut hasher);
        }
        hasher.finish()
    };

    if let Some(shaped) =
        HISTORY_TEXT_LAYOUT_CACHE.with(|cache| cache.borrow_mut().get(&key).cloned())
    {
        return shaped;
    }

    let mut style = base_style.clone();
    style.color = color.into_color();
    if let Some(family) = font_family {
        style.font_family = family.into();
    }
    let runs = crate::text_runs::text_runs_for_highlights(text, &style, highlights);
    let text_system = Arc::clone(window.text_system());
    let shaped = if highlights.is_empty() || cut != LineCut::End {
        let max_width = max_width.max(px(0.0));
        let (truncated, runs) = match cut {
            LineCut::Start | LineCut::End => gpui::TextLayout::truncate_line(
                text.clone(),
                font_size,
                max_width,
                truncation_affix,
                &runs,
                if cut == LineCut::Start {
                    TruncateFrom::Start
                } else {
                    TruncateFrom::End
                },
                window,
            ),
            LineCut::RefLeaf => {
                truncate_ref_leaf(text, font_size, max_width, truncation_affix, &runs, window)
            }
        };
        text_system.shape_line(truncated, font_size, runs.as_ref())
    } else {
        // The wrapper cuts by base-font widths, so bold matches would
        // overflow and be clipped mid-glyph; cut the shaped line instead.
        let full = text_system.shape_line(text.clone(), font_size, &runs);
        let affix = || {
            text_system
                .shape_line(
                    truncation_affix.into(),
                    font_size,
                    &[style.to_run(truncation_affix.len())],
                )
                .width
        };
        match highlighted_cut(full.width, max_width, affix, |x| full.index_for_x(x)) {
            None => full,
            Some(cut) => {
                // Like the wrapper, drop trailing blanks and punctuation.
                let prefix = text[..cut]
                    .trim_end_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation());
                let kept: Vec<_> = highlights
                    .iter()
                    .filter_map(|(range, highlight)| {
                        let end = range.end.min(prefix.len());
                        (range.start < end).then_some((range.start..end, *highlight))
                    })
                    .collect();
                let mut runs = crate::text_runs::text_runs_for_highlights(prefix, &style, &kept);
                runs.push(style.to_run(truncation_affix.len()));
                text_system.shape_line(
                    format!("{prefix}{truncation_affix}").into(),
                    font_size,
                    &runs,
                )
            }
        }
    };

    HISTORY_TEXT_LAYOUT_CACHE.with(|cache| {
        cache.borrow_mut().put(key, shaped.clone());
    });

    shaped
}

/// [`LineCut::RefLeaf`] on top of [`gpui::TextLayout::truncate_line`].
fn truncate_ref_leaf<'runs>(
    text: &SharedString,
    font_size: Pixels,
    max_width: Pixels,
    affix: &str,
    runs: &'runs [gpui::TextRun],
    window: &mut Window,
) -> (SharedString, std::borrow::Cow<'runs, [gpui::TextRun]>) {
    let leaf_start = text.rfind('/').map_or(0, |slash| slash + 1);
    if leaf_start == 0 {
        return gpui::TextLayout::truncate_line(
            text.clone(),
            font_size,
            max_width,
            affix,
            runs,
            TruncateFrom::End,
            window,
        );
    }
    let (cut, cut_runs) = gpui::TextLayout::truncate_line(
        text.clone(),
        font_size,
        max_width,
        affix,
        runs,
        TruncateFrom::Start,
        window,
    );
    // A start cut is the affix and a suffix of the text; it kept the whole
    // leaf when that suffix starts at or before it.
    let kept_from = if cut == *text {
        0
    } else {
        (text.len() + affix.len()).saturating_sub(cut.len())
    };
    if kept_from <= leaf_start {
        return (cut, cut_runs);
    }

    let mut skip = leaf_start;
    let leaf_runs: Vec<gpui::TextRun> = runs
        .iter()
        .filter_map(|run| {
            let len = run.len.saturating_sub(skip);
            skip = skip.saturating_sub(run.len);
            (len > 0).then(|| gpui::TextRun { len, ..run.clone() })
        })
        .collect();
    let (leaf, leaf_runs) = gpui::TextLayout::truncate_line(
        SharedString::from(text[leaf_start..].to_owned()),
        font_size,
        max_width,
        affix,
        &leaf_runs,
        TruncateFrom::End,
        window,
    );
    (leaf, std::borrow::Cow::Owned(leaf_runs.into_owned()))
}

/// Where to cut a highlighted line so its shaped width, with the affix,
/// fits `max_width`; `None` when the whole line fits. `index_for_x` is the
/// shaped line's: the glyph under `x`, whose start is at or before it.
fn highlighted_cut(
    width: Pixels,
    max_width: Pixels,
    affix_width: impl FnOnce() -> Pixels,
    index_for_x: impl FnOnce(Pixels) -> Option<usize>,
) -> Option<usize> {
    if width <= max_width {
        return None;
    }
    let room = (max_width - affix_width()).max(px(0.0));
    Some(index_for_x(room).unwrap_or(0))
}

/// Ref identity is independent of lane/row selection and the menu-open state.
#[derive(Clone, Copy)]
enum HistoryChipStyleKind {
    Tag,
    Head { selected: bool },
    Branch { selected: bool },
}

struct HistoryChipVisual {
    border: gpui::Rgba,
    bg: gpui::Rgba,
    text: gpui::Rgba,
    /// Location and check icons, in the lane colour like a worktree chip's.
    icon: gpui::Rgba,
    /// Push arrows and counts, green like the sidebar's.
    ahead: gpui::Rgba,
    /// Pull arrows and counts, orange like the sidebar's.
    behind: gpui::Rgba,
    /// Arrows and counts with no upstream behind them, grey.
    unpushed: gpui::Rgba,
}

fn relative_luminance(color: gpui::Rgba) -> f32 {
    let linear_channel = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };

    0.2126 * linear_channel(color.red)
        + 0.7152 * linear_channel(color.green)
        + 0.0722 * linear_channel(color.blue)
}

fn contrast_ratio(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
    let a = relative_luminance(a);
    let b = relative_luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Keeps the semantic foreground when it is readable on the actual chip fill.
/// A custom theme can provide valid solid/selection pairs that stop being valid
/// after the accent is reduced to a wash, so fall back to its strongest body
/// foreground instead of assuming either semantic token still fits.
fn readable_chip_foreground(
    theme: AppTheme,
    rendered_bg: gpui::Rgba,
    preferred: gpui::Rgba,
) -> gpui::Rgba {
    const MIN_TEXT_CONTRAST: f32 = 4.5;

    if contrast_ratio(preferred, rendered_bg) >= MIN_TEXT_CONTRAST {
        return preferred;
    }

    [
        theme.colors.foreground.primary,
        theme.colors.foreground.emphasis,
        theme.colors.accent.foreground,
        theme.colors.accent.on_solid,
        gpui::rgba(0x000000ff),
        gpui::rgba(0xffffffff),
    ]
    .into_iter()
    .max_by(|a, b| contrast_ratio(*a, rendered_bg).total_cmp(&contrast_ratio(*b, rendered_bg)))
    .unwrap_or(preferred)
}

/// Shared by chip fills, graph nodes, and their decorative connectors. The
/// selected lane is resolved once by the history view, including its lifetime;
/// a recycled palette colour on an unrelated row must not activate that row.
#[derive(Clone, Copy, Debug)]
pub(super) struct HistoryRowVisual {
    pub(super) lane: gpui::Rgba,
    pub(super) background: gpui::Rgba,
    related_to_selection: Option<bool>,
}

impl HistoryRowVisual {
    pub(super) fn new(
        theme: AppTheme,
        row: &history_graph::GraphRow,
        row_ix: usize,
        selected_lane: Option<super::history_graph_paint::SelectedLane>,
        background: gpui::Rgba,
    ) -> Self {
        Self {
            lane: super::history_graph_paint::lane_wash_color(
                theme,
                row.node_color_ix,
                row_ix,
                selected_lane,
            ),
            background,
            related_to_selection: selected_lane
                .map(|lane| lane.covers(theme, row_ix, row.node_color_ix)),
        }
    }
}

fn history_chip_visual(
    theme: AppTheme,
    row: HistoryRowVisual,
    kind: HistoryChipStyleKind,
    context_menu_open: bool,
) -> HistoryChipVisual {
    let selected = matches!(
        kind,
        HistoryChipStyleKind::Head { selected: true }
            | HistoryChipStyleKind::Branch { selected: true }
    );
    // The worktree chip's look on one solid theme surface, never lane-filled;
    // selection and an open menu take a stronger lane border.
    let bg = crate::view::rows::sidebar::chip_surface(theme);
    // The label fades with the commit message beside it.
    let text = history_summary_color(theme, selected, row.related_to_selection);
    let lane_chip = crate::view::lane_colors::LaneChipColors::new(row.lane);
    HistoryChipVisual {
        border: if context_menu_open {
            crate::theme::mix_colors(text, row.lane, 0.35)
        } else if selected {
            lane_chip.strong_border
        } else {
            crate::theme::composite_over(row.background, lane_chip.border)
        },
        bg,
        text,
        icon: lane_chip.icon,
        ahead: theme.colors.status.success.foreground,
        behind: theme.colors.status.warning.foreground,
        unpushed: theme.colors.foreground.secondary,
    }
}

/// Paint an opaque disc above the lane strokes, with cached, cap-height centred
/// initials. Case expansion can produce more than two glyphs (e.g. SSE); fit
/// those glyphs instead of replacing the author's identity with an ellipsis.
pub(super) fn paint_history_author_node(
    theme: AppTheme,
    bounds: Bounds<Pixels>,
    row: HistoryRowVisual,
    author: &HistoryAuthorVm,
    initials_reveal: f32,
    // On no remote branch: its dot is a ring, where a pushed commit's is solid.
    local_only: bool,
    window: &mut Window,
) {
    let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
    let disc = crate::theme::composite_over(row.background, with_alpha(row.lane, 0.12));
    // The dot grows into the initials disc: a solid dot fades its fill and
    // gains its ring as it grows; a ring keeps both throughout.
    let outline = if local_only { 1.0 } else { initials_reveal };
    let background = crate::theme::mix_colors(row.lane, disc, outline);
    let foreground = readable_chip_foreground(theme, background, theme.colors.foreground.primary);
    super::history_shapes::paint_rounded_rect(
        bounds,
        bounds.size.width * 0.5,
        background,
        super::history_node::ring_width(scale, window.scale_factor()) * outline,
        row.lane,
        window,
    );
    let text_opacity = ((initials_reveal - 0.5) * 2.0).clamp(0.0, 1.0);
    if text_opacity == 0.0 {
        return;
    }
    paint_author_initials(
        bounds,
        author,
        scale.ui_text(9.0),
        scale.ui_text(16.0),
        foreground,
        text_opacity,
        window,
    );
}

fn paint_author_initials(
    bounds: Bounds<Pixels>,
    author: &HistoryAuthorVm,
    mut font: Pixels,
    available: Pixels,
    foreground: gpui::Rgba,
    opacity: f32,
    window: &mut Window,
) {
    let mut style = window.text_style();
    style.font_weight = gpui::FontWeight::SEMIBOLD;
    // Shape at full opacity: animation must not add a cache entry per frame.
    let mut shaped = shape_truncated_line_cached(
        window,
        &style,
        font,
        author.initials.shared(),
        author.initials.text_hash(),
        font * 16.0,
        gpui::rgba(0xffffffff),
        None,
    );
    // Keep glyph metrics stable while the dot expands beneath the text.
    if shaped.width > available && shaped.width > px(0.0) {
        font *= available / shaped.width;
        shaped = shape_truncated_line_cached(
            window,
            &style,
            font,
            author.initials.shared(),
            author.initials.text_hash(),
            font * 16.0,
            gpui::rgba(0xffffffff),
            None,
        );
    }
    let cap_height = shaped
        .paint_fragments
        .first()
        .map(|run| window.text_system().cap_height(run.font_id, font))
        .unwrap_or(font * 0.7);
    // Glyph positions stay cached; color and opacity are paint-only state.
    // These single-line initials have no decorations or inline elements.
    let origin = point(
        bounds.left() + (bounds.size.width - shaped.width).max(px(0.0)) * 0.5,
        bounds.center().y + cap_height * 0.5,
    );
    let color = with_alpha(foreground, opacity).into_color();
    for fragment in &shaped.paint_fragments {
        for glyph in &*fragment.glyphs {
            let position = origin + glyph.position;
            let _ = if glyph.is_emoji {
                window.paint_emoji_with_color(
                    position,
                    fragment.font_id,
                    glyph.id,
                    fragment.font_size,
                    color,
                )
            } else {
                window.paint_glyph(
                    position,
                    fragment.font_id,
                    glyph.id,
                    fragment.font_size,
                    color,
                )
            };
        }
    }
}

/// Whether one rendered ref is the branch selected in the sidebar. Comparison
/// is on ref identity, not the chip's label: a local and a remote branch of the
/// same name are different refs that can share a row, and label matching cannot
/// tell them apart. The checked-out branch matches through its attached-HEAD
/// ref item, whose visible label is now just the branch name.
fn history_ref_is_selected_branch(
    kind: &HistoryRefListItemKind,
    selected_branch: Option<&SelectedHistoryBranch>,
) -> bool {
    let Some(selected) = selected_branch else {
        return false;
    };
    match kind {
        HistoryRefListItemKind::AttachedHead { branch }
        | HistoryRefListItemKind::LocalBranch { name: branch } => {
            selected.target == BranchMenuTarget::local(branch)
        }
        HistoryRefListItemKind::RemoteBranch { remote, branch, .. } => {
            selected.target == BranchMenuTarget::remote(remote, branch)
        }
        HistoryRefListItemKind::Tag { .. } | HistoryRefListItemKind::DetachedHead => false,
    }
}

/// Whether this row is the tip of the branch selected in the sidebar.
///
/// Deliberately derived from the row's own refs rather than from
/// `selected_branch.is_some()`: the sidebar's pick outlives the reveal, so
/// after picking a branch and then clicking some other commit, the newly
/// selected row would otherwise claim the branch too.
fn history_row_is_selected_branch_tip(
    ref_items: &[HistoryRefListItem],
    selected_branch: Option<&SelectedHistoryBranch>,
) -> bool {
    ref_items
        .iter()
        .any(|item| history_ref_is_selected_branch(&item.kind, selected_branch))
}

/// The commit summary carries the history's own selection.
///
/// `related_to_selection` is `None` when no single commit is selected, and only
/// then does the row render as ordinary body text. While a commit *is* selected
/// the column splits in two: every row the selected commit's own graph lane runs
/// through goes to the theme's emphasis foreground, and everything else drops to
/// muted -- so that lane reads as a continuous run down the list.
///
/// A lane, not an ancestry walk: a merge's second parent lives on a lane of its
/// own and washes out with the rest, even though the commit is genuinely an
/// ancestor. That is what the graph draws, so it is what the highlight follows.
///
/// A row background tint was tried first and was far too intrusive: it washed
/// most of the list and fought with the table's own shading for selection, HEAD
/// and hover. Moving only the message text leaves all of that legible underneath.
///
/// The revealed branch tip keeps its branch colour when nothing is selected, so
/// it still reads while the relation cache has not caught up.
fn history_summary_color(
    theme: AppTheme,
    is_selected_branch_tip: bool,
    related_to_selection: Option<bool>,
) -> gpui::Rgba {
    match related_to_selection {
        Some(true) => full_contrast_text(theme),
        // All the way to muted: against pure white/black on the related rows,
        // anything short of this left the two too close to separate at a glance.
        Some(false) => theme.colors.foreground.secondary,
        None if is_selected_branch_tip => full_contrast_text(theme),
        None => theme.colors.foreground.primary,
    }
}

/// Summary colour for a row, given only its relation to the selection. The
/// working-tree summary row has no refs, so it needs the relation rule without
/// the branch-tip case.
pub(super) fn selection_related_summary_color(
    theme: AppTheme,
    related_to_selection: Option<bool>,
) -> gpui::Rgba {
    history_summary_color(theme, false, related_to_selection)
}

/// The theme's highest-contrast text against the list background.
///
/// This is what `foreground.emphasis` already means, and the bundled themes set
/// it to exactly the pure white / pure black this used to hardcode -- so the
/// built-in themes render identically, while a custom theme that deliberately
/// softens its emphasis colour is no longer overridden here.
fn full_contrast_text(theme: AppTheme) -> gpui::Rgba {
    theme.colors.foreground.emphasis
}

fn history_branch_chip_style_kind(
    chip: &HistoryBranchChipVm,
    selected_branch: Option<&SelectedHistoryBranch>,
) -> HistoryChipStyleKind {
    match &chip.kind {
        HistoryBranchChipKind::DetachedHead => HistoryChipStyleKind::Head { selected: false },
        HistoryBranchChipKind::Branch {
            targets, is_head, ..
        } => {
            let selected = selected_branch
                .is_some_and(|selected| targets.iter().any(|target| target == &selected.target));
            if *is_head {
                HistoryChipStyleKind::Head { selected }
            } else {
                HistoryChipStyleKind::Branch { selected }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryBranchChipIcon {
    Local,
    Remote,
    LocalRemote,
    Tag,
    /// Commits to push, drawn as an arrow and its count.
    Ahead(usize),
    /// Commits to pull, drawn as an arrow and its count.
    Behind(usize),
    /// Commits on no remote, for a branch with no upstream to push to: a grey
    /// arrow and count.
    Unpushed(usize),
    UpstreamGone,
}

/// Counts past this show as "99+", so a pill keeps a bounded width.
const HISTORY_BRANCH_CHIP_COUNT_MAX: usize = 99;
/// How faint the upstream-gone icon sits against the pill's text colour.
const HISTORY_BRANCH_CHIP_MUTED_ALPHA: f32 = 0.55;

type HistoryBranchChipIcons = SmallVec<[HistoryBranchChipIcon; 3]>;

impl HistoryBranchChipIcon {
    fn path(self) -> &'static str {
        match self {
            Self::Local => "icons/computer.svg",
            Self::Remote => "icons/cloud.svg",
            Self::LocalRemote => "icons/computer-cloud-background.svg",
            Self::Tag => "icons/tag.svg",
            Self::Ahead(_) | Self::Unpushed(_) => "icons/arrow_up.svg",
            Self::Behind(_) => "icons/arrow_down.svg",
            Self::UpstreamGone => "icons/cloud_off.svg",
        }
    }

    fn foreground_path(self) -> Option<&'static str> {
        match self {
            Self::LocalRemote => Some("icons/computer-cloud-foreground.svg"),
            Self::Local
            | Self::Remote
            | Self::Tag
            | Self::Ahead(_)
            | Self::Behind(_)
            | Self::Unpushed(_)
            | Self::UpstreamGone => None,
        }
    }

    fn size(self, icon_size: Pixels, combined_icon_size: Pixels) -> Pixels {
        match self {
            Self::Local
            | Self::Remote
            | Self::Tag
            | Self::Ahead(_)
            | Self::Behind(_)
            | Self::Unpushed(_)
            | Self::UpstreamGone => icon_size,
            Self::LocalRemote => combined_icon_size,
        }
    }

    /// The text drawn after an arrow.
    fn count_label(self) -> Option<SharedString> {
        let (Self::Ahead(count) | Self::Behind(count) | Self::Unpushed(count)) = self else {
            return None;
        };
        // Built once: chips lay out on every paint, so no label allocates.
        static LABELS: std::sync::LazyLock<Vec<SharedString>> = std::sync::LazyLock::new(|| {
            (0..=HISTORY_BRANCH_CHIP_COUNT_MAX)
                .map(|count| SharedString::from(count.to_string()))
                .chain([SharedString::from(format!(
                    "{HISTORY_BRANCH_CHIP_COUNT_MAX}+"
                ))])
                .collect()
        });
        Some(LABELS[count.min(HISTORY_BRANCH_CHIP_COUNT_MAX + 1)].clone())
    }

    fn color(self, visual: &HistoryChipVisual) -> gpui::Rgba {
        match self {
            Self::Ahead(_) => visual.ahead,
            Self::Behind(_) => visual.behind,
            Self::Unpushed(_) => visual.unpushed,
            Self::UpstreamGone => with_alpha(visual.icon, HISTORY_BRANCH_CHIP_MUTED_ALPHA),
            Self::Local | Self::Remote | Self::LocalRemote | Self::Tag => visual.icon,
        }
    }
}

fn history_branch_chip_icons(chip: &HistoryBranchChipVm) -> HistoryBranchChipIcons {
    // The current branch is marked by its row and lane, not its chip.
    let HistoryBranchChipKind::Branch { targets, sync, .. } = &chip.kind else {
        return SmallVec::new();
    };
    let has_local = targets
        .iter()
        .any(|target| target.section() == BranchSection::Local);
    let has_remote = targets
        .iter()
        .any(|target| target.section() == BranchSection::Remote);
    let mut icons = SmallVec::new();
    match *sync {
        HistoryBranchSync::Settled => {}
        HistoryBranchSync::Tracking { ahead, behind } => {
            if ahead > 0 {
                icons.push(HistoryBranchChipIcon::Ahead(ahead));
            }
            if behind > 0 {
                icons.push(HistoryBranchChipIcon::Behind(behind));
            }
            return icons;
        }
        HistoryBranchSync::Unpushed { commits } => {
            icons.push(HistoryBranchChipIcon::Unpushed(commits));
            return icons;
        }
        HistoryBranchSync::UpstreamGone => {
            icons.push(HistoryBranchChipIcon::UpstreamGone);
            return icons;
        }
    }
    if has_local && has_remote {
        icons.push(HistoryBranchChipIcon::LocalRemote);
    } else if has_local {
        icons.push(HistoryBranchChipIcon::Local);
    } else if has_remote {
        icons.push(HistoryBranchChipIcon::Remote);
    }
    icons
}

fn history_branch_chip_icon_width(
    icons: &[HistoryBranchChipIcon],
    icon_size: Pixels,
    combined_icon_size: Pixels,
    text_icon_gap: Pixels,
    icon_gap: Pixels,
) -> Pixels {
    if icons.is_empty() {
        return px(0.0);
    }
    text_icon_gap
        + icons
            .iter()
            .map(|icon| icon.size(icon_size, combined_icon_size))
            .fold(px(0.0), |width, icon_width| width + icon_width)
        + icon_gap * icons.len().saturating_sub(1) as f32
}

/// A mark shaped for its row: its glyph's icon and the text drawn after it.
struct LaidMark {
    icon: Option<SharedString>,
    icon_width: Pixels,
    text: Option<gpui::ShapedLine>,
    color: gpui::Rgba,
}

impl LaidMark {
    fn content(&self) -> Pixels {
        self.icon_width + self.text.as_ref().map_or(px(0.0), |text| text.width)
    }
}

/// Sizes shared by a row's mark chips.
struct MarkChipStyle {
    icon_size: Pixels,
    // Between an icon and the text after it.
    icon_gap: Pixels,
    pad: Pixels,
    // Between a leading chip and the subject after it.
    gap: Pixels,
    height: Pixels,
    radius: Pixels,
    border_width: Pixels,
    font_size: Pixels,
    line_height: Pixels,
}

impl MarkChipStyle {
    fn width(&self, mark: &LaidMark) -> Pixels {
        mark.content() + self.pad * 2.0
    }

    /// The chip for `mark` starting at `x`, centred in `row`.
    fn bounds(&self, mark: &LaidMark, x: Pixels, row: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            point(x, row.top() + (row.size.height - self.height) * 0.5),
            size(self.width(mark), self.height),
        )
    }

    /// The outline of a chip whose menu is not open.
    fn paint_closed_outline(&self, chip: Bounds<Pixels>, color: gpui::Rgba, window: &mut Window) {
        self.paint_outline(
            chip,
            gpui::rgba(0x00000000),
            with_alpha(color, 0.45),
            window,
        );
    }

    fn paint_outline(
        &self,
        chip: Bounds<Pixels>,
        fill: gpui::Rgba,
        border: gpui::Rgba,
        window: &mut Window,
    ) {
        super::history_shapes::paint_rounded_rect(
            chip,
            self.radius,
            fill,
            self.border_width,
            border,
            window,
        );
    }

    /// The icon, then the text, from `x` and centred in `row`.
    fn paint_content(
        &self,
        mark: &LaidMark,
        x: Pixels,
        row: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let center_y = |height: Pixels| super::canvas_text::center_text_y(row, height);
        let content_x = x + self.pad;
        if let Some(path) = &mark.icon {
            super::diff_canvas::paint_centered_svg_icon(
                path.clone(),
                Bounds::new(
                    point(content_x, center_y(self.icon_size)),
                    size(self.icon_size, self.icon_size),
                ),
                self.icon_size,
                mark.color,
                window,
                cx,
            );
        }
        if let Some(text) = &mark.text {
            let _ = text.paint(
                point(content_x + mark.icon_width, center_y(self.line_height)),
                self.line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

/// Paints the comparison mark's chip at the start of a message cell `cell_width`
/// wide; `None` when even its icon and gap would take more than half the cell.
fn paint_comparison_mark_chip(
    theme: AppTheme,
    style: &MarkChipStyle,
    base_style: &gpui::TextStyle,
    x: Pixels,
    cell_width: Pixels,
    row: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Bounds<Pixels>> {
    let color = theme.colors.accent.foreground;
    let text = shape_truncated_line_cached(
        window,
        base_style,
        style.font_size,
        &SharedString::new_static(COMPARISON_MARK_CHIP_TEXT),
        fx_hash_str(COMPARISON_MARK_CHIP_TEXT),
        Pixels::MAX,
        color,
        None,
    );
    let mut mark = LaidMark {
        icon: Some(COMPARISON_MARK_CHIP_ICON.into()),
        icon_width: style.icon_size + style.icon_gap,
        text: Some(text),
        color,
    };
    let budget = cell_width * COMPARISON_MARK_CHIP_MAX_CELL_FRACTION;
    let fits = |mark: &LaidMark| style.width(mark) + style.gap <= budget;
    if !fits(&mark) {
        mark.text = None;
        mark.icon_width = style.icon_size;
    }
    if !fits(&mark) {
        return None;
    }
    let chip = style.bounds(&mark, x, row);
    style.paint_closed_outline(chip, color, window);
    style.paint_content(&mark, chip.left(), row, window, cx);
    Some(chip)
}

fn comparison_mark_tooltip(label: &str) -> SharedString {
    format!(
        "{label} is marked for comparison. Right-click another commit, branch or tag \
         and choose \"{}\".",
        crate::view::panels::compare_with_mark_label(label)
    )
    .into()
}

/// A mark's icon, and its text: a text glyph shapes with the label.
fn mark_content(mark: &RowMark) -> (Option<SharedString>, Option<SharedString>) {
    match &mark.glyph {
        Some(RowGlyph::Icon(path)) => (Some(path.clone()), mark.label.clone()),
        Some(RowGlyph::Text(glyph)) => (
            None,
            Some(match &mark.label {
                Some(label) => format!("{glyph} {label}").into(),
                None => glyph.clone(),
            }),
        ),
        _ => (None, mark.label.clone()),
    }
}

/// Which chip a mark target is drawn as: by its edge and its marks' keys
/// when they all have one, so a chip keeps showing its menu open while the
/// marks move; else by its edge and the marks' places.
pub(in crate::view) fn history_mark_chip(target: &MarkTarget) -> u64 {
    let mut hasher = FxHasher::default();
    target.edge.hash(&mut hasher);
    if !target.keys.is_empty() && target.keys.len() == target.marks.len() {
        target.keys.hash(&mut hasher);
    } else {
        target.marks.hash(&mut hasher);
    }
    hasher.finish()
}

/// The invoker of the menu a History row's marks opened: the row, and which
/// of its chips, so that chip shows its menu open.
pub(in crate::view) fn history_mark_menu_invoker(
    repo_id: RepoId,
    commit_id: &CommitId,
    target: &MarkTarget,
) -> SharedString {
    format!(
        "history_mark_menu_{}_{}_{:016x}",
        repo_id.0,
        commit_id.as_ref(),
        history_mark_chip(target)
    )
    .into()
}

/// Whether the menu `invoker` opened is `repo_id`'s `commit_id` row's: the
/// commit's own, or one its marks opened.
pub(in crate::view) fn history_row_menu_is_open(
    invoker: &str,
    repo_id: RepoId,
    commit_id: &str,
) -> bool {
    // Compared without formatting: this runs once per visible commit per
    // frame just to find the one row whose menu is open.
    invoker
        .strip_prefix("history_commit_menu_")
        .and_then(|rest| rest.split_once('_'))
        .is_some_and(|(repo, commit)| repo.parse::<u64>() == Ok(repo_id.0) && commit == commit_id)
        || history_mark_menu_chip(invoker, repo_id, commit_id).is_some()
}

/// The chip on `repo_id`'s `commit_id` row whose menu `invoker` opened.
pub(in crate::view) fn history_mark_menu_chip(
    invoker: &str,
    repo_id: RepoId,
    commit_id: &str,
) -> Option<u64> {
    let (repo, rest) = invoker
        .strip_prefix("history_mark_menu_")?
        .split_once('_')?;
    if repo.parse::<u64>() != Ok(repo_id.0) {
        return None;
    }
    let chip = rest.strip_prefix(commit_id)?.strip_prefix('_')?;
    u64::from_str_radix(chip, 16).ok()
}

#[allow(clippy::too_many_arguments)]
fn paint_history_chip(
    window: &mut Window,
    cx: &mut gpui::App,
    chip_bounds: Bounds<Pixels>,
    visual: &HistoryChipVisual,
    shaped: &gpui::ShapedLine,
    radius: Pixels,
    border_w: Pixels,
    pad_x: Pixels,
    line_height: Pixels,
    icons: &[HistoryBranchChipIcon],
    counts: &[gpui::ShapedLine],
    icon_size: Pixels,
    combined_icon_size: Pixels,
    text_icon_gap: Pixels,
    icon_gap: Pixels,
    count_gap: Pixels,
) {
    super::history_shapes::paint_rounded_rect(
        chip_bounds,
        radius,
        visual.bg,
        border_w,
        visual.border,
        window,
    );

    // Labels and counts centre their capitals on the chip, as the icons centre
    // on it; centring the line box left the glyphs low.
    let text_y = cap_centered_line_top(shaped, line_height, chip_bounds.center().y, window);
    let _ = shaped.paint(
        point(chip_bounds.left() + pad_x, text_y),
        line_height,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );

    let mut icon_x = chip_bounds.left() + pad_x + shaped.width;
    if !icons.is_empty() {
        icon_x += text_icon_gap;
    }
    let mut counts = counts.iter();
    for (ix, icon) in icons.iter().enumerate() {
        if ix > 0 {
            icon_x += icon_gap;
        }
        let painted_icon_size = icon.size(icon_size, combined_icon_size);
        let cell = Bounds::new(
            point(icon_x, chip_bounds.top()),
            size(painted_icon_size, chip_bounds.size.height),
        );
        super::diff_canvas::paint_centered_svg_icon(
            icon.path(),
            cell,
            painted_icon_size,
            icon.color(visual),
            window,
            cx,
        );
        if icon.count_label().is_some()
            && let Some(count) = counts.next()
        {
            icon_x += painted_icon_size + count_gap;
            let _ = count.paint(
                point(
                    icon_x,
                    cap_centered_line_top(count, line_height, chip_bounds.center().y, window),
                ),
                line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            icon_x += count.width;
            continue;
        }
        if let Some(foreground_path) = icon.foreground_path() {
            super::diff_canvas::paint_centered_svg_icon(
                foreground_path,
                cell,
                painted_icon_size,
                visual.icon,
                window,
                cx,
            );
        }
        icon_x += painted_icon_size;
    }
}

/// The top to paint `shaped` at, in a `line_height` box, so its cap height is
/// centred on `center_y`: a capital or digit then sits exactly as high above
/// the centre as below it, where centring the line box would leave it low.
fn cap_centered_line_top(
    shaped: &gpui::ShapedLine,
    line_height: Pixels,
    center_y: Pixels,
    window: &mut Window,
) -> Pixels {
    let Some(fragment) = shaped.paint_fragments.first() else {
        return center_y - line_height * 0.5;
    };
    let cap_height = window
        .text_system()
        .cap_height(fragment.font_id, fragment.font_size);
    // `ShapedLine::paint` puts the baseline this far below the top it is given.
    let baseline_offset = (line_height - shaped.ascent - shaped.descent) * 0.5 + shaped.ascent;
    let scale = window.scale_factor();
    let baseline = px((f32::from(center_y + cap_height * 0.5) * scale).round() / scale);
    baseline - baseline_offset
}

fn fx_hash_str(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    hasher.finish()
}

fn history_tag_chip_menu_invoker(
    repo_id: RepoId,
    commit_id: &CommitId,
    tag_name: &str,
) -> SharedString {
    format!(
        "history_tag_chip_menu_{}_{}_{}",
        repo_id.0,
        commit_id.as_ref(),
        tag_name
    )
    .into()
}

fn history_branch_chip_menu_invoker(
    repo_id: RepoId,
    commit_id: &CommitId,
    chip: &HistoryBranchChipVm,
) -> SharedString {
    format!(
        "history_branch_chip_menu_{}_{}_{}",
        repo_id.0,
        commit_id.as_ref(),
        chip.text.as_ref()
    )
    .into()
}

struct HistoryRefChipPaint {
    bounds: Bounds<Pixels>,
    visual: HistoryChipVisual,
    shaped: gpui::ShapedLine,
    icons: HistoryBranchChipIcons,
    /// One count per arrow in `icons`, in order.
    counts: SmallVec<[gpui::ShapedLine; 2]>,
}

#[derive(Default)]
struct HistoryChipMetrics {
    radius: Pixels,
    border: Pixels,
    pad_x: Pixels,
    line_height: Pixels,
    icon_size: Pixels,
    combined_icon_size: Pixels,
    text_icon_gap: Pixels,
    icon_gap: Pixels,
    count_gap: Pixels,
}

struct HistoryRefsPaintLayout {
    bounds: Bounds<Pixels>,
    content_bounds: Bounds<Pixels>,
    chips: SmallVec<[HistoryRefChipPaint; 4]>,
    metrics: HistoryChipMetrics,
    #[cfg(test)]
    shown: usize,
    #[cfg(test)]
    hidden: usize,
}

// Includes every chip and overflow badge; the caller reserves the final gap.
fn history_inline_refs_max_width(message_width: Pixels, gap: Pixels) -> Pixels {
    (message_width / 3.0 - gap).max(px(0.0))
}

fn history_message_after_inline_refs(
    content: Bounds<Pixels>,
    refs_width: Pixels,
    gap: Pixels,
) -> Bounds<Pixels> {
    let prefix = if refs_width > px(0.0) {
        (refs_width + gap).min(content.size.width / 3.0)
    } else {
        px(0.0)
    };
    Bounds::new(
        point(content.left() + prefix, content.top()),
        size(
            (content.size.width - prefix).max(px(0.0)),
            content.size.height,
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_history_ref_chips(
    theme: AppTheme,
    row_visual: HistoryRowVisual,
    content_bounds: Bounds<Pixels>,
    repo_id: RepoId,
    commit_id: &CommitId,
    tag_names: &[HistoryTextVm],
    branch_chips: &[HistoryBranchChipVm],
    selected_branch: Option<&SelectedHistoryBranch>,
    active_context_menu_invoker: Option<&SharedString>,
    base_style: &gpui::TextStyle,
    xxs_font: Pixels,
    xxs_line_height: Pixels,
    window: &mut Window,
) -> HistoryRefsPaintLayout {
    if tag_names.is_empty() && branch_chips.is_empty() {
        return HistoryRefsPaintLayout {
            bounds: Bounds::new(
                content_bounds.origin,
                size(px(0.0), content_bounds.size.height),
            ),
            chips: SmallVec::new(),
            content_bounds,
            metrics: HistoryChipMetrics::default(),
            #[cfg(test)]
            shown: 0,
            #[cfg(test)]
            hidden: 0,
        };
    }
    let scaled_px = ui_scale::scaler(ui_scale::UiScale::from_window(window));
    let chip_height = scaled_px(theme.metrics.row_height(
        HISTORY_TAG_CHIP_HEIGHT_PX,
        HISTORY_TAG_CHIP_COMFORTABLE_HEIGHT_PX,
    ));
    let chip_pad_x = scaled_px(theme.metrics.ramp(
        HISTORY_TAG_CHIP_PADDING_X_PX,
        HISTORY_TAG_CHIP_COMFORTABLE_PADDING_X_PX,
    ));
    let chip_gap = scaled_px(HISTORY_TAG_CHIP_GAP_PX);
    // paint_quad has no layout-level radius clamping, so a
    // pill radius (999) must be capped to half the height.
    let chip_radius = px(theme.radii.control).min(chip_height * 0.5);
    let chip_border_w = scaled_px(1.0);
    // An icon whose height differs from the chip's by an odd number of device
    // pixels centres on a half pixel and rasterizes a pixel off; match parity.
    let branch_icon_size = {
        let scale = window.scale_factor();
        let chip = (f32::from(chip_height) * scale).round();
        let mut icon = (f32::from(scaled_px(HISTORY_BRANCH_CHIP_ICON_PX)) * scale).round();
        // Grow rather than shrink: a thinner raster dims the stroke.
        if (chip - icon) % 2.0 != 0.0 {
            icon += 1.0;
        }
        px(icon / scale)
    };
    let branch_combined_icon_size = scaled_px(HISTORY_BRANCH_CHIP_COMBINED_ICON_PX);
    let branch_text_icon_gap = scaled_px(HISTORY_BRANCH_CHIP_TEXT_ICON_GAP_PX);
    let branch_icon_gap = scaled_px(HISTORY_BRANCH_CHIP_ICON_GAP_PX);
    let branch_count_gap = scaled_px(HISTORY_BRANCH_CHIP_COUNT_GAP_PX);
    let chip_y =
        content_bounds.top() + (content_bounds.size.height - chip_height).max(px(0.0)) * 0.5;
    let min_text_w = scaled_px(12.0);
    let total_chips = tag_names.len() + branch_chips.len();

    // Reserved width for a trailing "+N" chip; sized for the
    // worst-case count so mid-loop reservations never come up short.
    let overflow_reserve = if total_chips > 1 {
        let probe: SharedString = format!("+{}", total_chips - 1).into();
        let shaped = shape_truncated_line_cached(
            window,
            base_style,
            xxs_font,
            &probe,
            fx_hash_str(probe.as_ref()),
            content_bounds.size.width,
            theme.colors.foreground.secondary,
            None,
        );
        shaped.width + chip_pad_x * 2.0 + chip_gap
    } else {
        px(0.0)
    };

    let mut chips = SmallVec::new();
    let mut count_style = None;
    let mut x = content_bounds.left();
    let mut shown = 0usize;

    enum ChipEntry<'a> {
        Tag(&'a HistoryTextVm),
        Branch(&'a HistoryBranchChipVm),
    }
    // HEAD first (the strongest signal), then tags, then
    // plain branches; overflow beyond the column collapses
    // into a "+N" chip resolved by the refs hover menu.
    let head_entries = branch_chips
        .iter()
        .filter(|item| {
            matches!(
                item.kind,
                HistoryBranchChipKind::Branch { is_head: true, .. }
                    | HistoryBranchChipKind::DetachedHead
            )
        })
        .map(ChipEntry::Branch);
    let branch_entries = branch_chips
        .iter()
        .filter(|item| {
            matches!(
                item.kind,
                HistoryBranchChipKind::Branch { is_head: false, .. }
            )
        })
        .map(ChipEntry::Branch);
    let entries = head_entries
        .chain(tag_names.iter().map(ChipEntry::Tag))
        .chain(branch_entries);

    for entry in entries {
        let pending_after = total_chips - shown - 1;
        let reserve = if pending_after > 0 {
            overflow_reserve
        } else {
            px(0.0)
        };
        let icons = match &entry {
            ChipEntry::Tag(_) => smallvec::smallvec![HistoryBranchChipIcon::Tag],
            ChipEntry::Branch(chip) => history_branch_chip_icons(chip),
        };
        let style_kind = match &entry {
            ChipEntry::Tag(_) => HistoryChipStyleKind::Tag,
            ChipEntry::Branch(chip) => history_branch_chip_style_kind(chip, selected_branch),
        };
        let context_menu_open = active_context_menu_invoker.is_some_and(|active| match &entry {
            ChipEntry::Tag(name) => {
                active == &history_tag_chip_menu_invoker(repo_id, commit_id, name.as_ref())
            }
            ChipEntry::Branch(chip) => {
                active == &history_branch_chip_menu_invoker(repo_id, commit_id, chip)
            }
        });
        let visual = history_chip_visual(theme, row_visual, style_kind, context_menu_open);
        // Counts take their room before the name truncates.
        let counts: SmallVec<[gpui::ShapedLine; 2]> = icons
            .iter()
            .filter_map(|icon| Some((icon.count_label()?, icon.color(&visual))))
            .map(|(label, color)| {
                shape_chip_label_cached(
                    window,
                    count_style.get_or_insert_with(|| {
                        let mut style = base_style.clone();
                        style.font_weight = gpui::FontWeight::SEMIBOLD;
                        style
                    }),
                    xxs_font,
                    &label,
                    fx_hash_str(label.as_ref()),
                    content_bounds.size.width,
                    color,
                    None,
                )
            })
            .collect();
        let icons_width = history_branch_chip_icon_width(
            icons.as_slice(),
            branch_icon_size,
            branch_combined_icon_size,
            branch_text_icon_gap,
            branch_icon_gap,
        ) + counts
            .iter()
            .map(|count| count.width + branch_count_gap)
            .fold(px(0.0), |width, count_width| width + count_width);
        let max_text_w = content_bounds.right() - x - reserve - chip_pad_x * 2.0 - icons_width;
        // Later chips need enough room to be legible;
        // otherwise fold the remainder into the "+N" chip
        // instead of painting an "…x" stub.
        let needed_text_w = if shown == 0 {
            min_text_w
        } else {
            scaled_px(28.0)
        };
        if max_text_w < needed_text_w {
            break;
        }

        let shaped = match &entry {
            ChipEntry::Tag(name) => shape_chip_label_cached(
                window,
                base_style,
                xxs_font,
                name.shared(),
                name.text_hash(),
                max_text_w,
                visual.text,
                None,
            ),
            ChipEntry::Branch(chip) => shape_chip_label_cached(
                window,
                base_style,
                xxs_font,
                chip.text.shared(),
                chip.text.text_hash(),
                max_text_w,
                visual.text,
                None,
            ),
        };

        let chip_w = shaped.width + icons_width + chip_pad_x * 2.0;
        let chip_bounds = Bounds::new(point(x, chip_y), size(chip_w, chip_height));
        chips.push(HistoryRefChipPaint {
            bounds: chip_bounds,
            visual,
            shaped,
            icons,
            counts,
        });
        shown += 1;
        x += chip_w + chip_gap;
    }

    let hidden = total_chips - shown;
    let mut occupied_right = (x - chip_gap).max(content_bounds.left());
    // Shown chips reserve room for it. Without any, a clipped "+N" is still
    // the row's only refs marker and its inline hover target.
    if hidden > 0 {
        let visual = history_chip_visual(
            theme,
            row_visual,
            HistoryChipStyleKind::Branch { selected: false },
            false,
        );
        let label: SharedString = format!("+{hidden}").into();
        let shaped = shape_truncated_line_cached(
            window,
            base_style,
            xxs_font,
            &label,
            fx_hash_str(label.as_ref()),
            (content_bounds.right() - x - chip_pad_x * 2.0).max(px(0.0)),
            visual.text,
            None,
        );
        let chip_bounds = Bounds::new(
            point(x, chip_y),
            size(shaped.width + chip_pad_x * 2.0, chip_height),
        );
        occupied_right = chip_bounds.right();

        chips.push(HistoryRefChipPaint {
            bounds: chip_bounds,
            visual,
            shaped,
            icons: SmallVec::new(),
            counts: SmallVec::new(),
        });
    }
    HistoryRefsPaintLayout {
        content_bounds,
        chips,
        metrics: HistoryChipMetrics {
            radius: chip_radius,
            border: chip_border_w,
            pad_x: chip_pad_x,
            line_height: xxs_line_height,
            icon_size: branch_icon_size,
            combined_icon_size: branch_combined_icon_size,
            text_icon_gap: branch_text_icon_gap,
            icon_gap: branch_icon_gap,
            count_gap: branch_count_gap,
        },
        bounds: Bounds::new(
            content_bounds.origin,
            size(
                (occupied_right.min(content_bounds.right()) - content_bounds.left()).max(px(0.0)),
                content_bounds.size.height,
            ),
        ),
        #[cfg(test)]
        shown,
        #[cfg(test)]
        hidden,
    }
}

/// Paint the exact layout used to attach the connector and size hover regions;
/// neither text shaping nor overflow decisions are repeated in this pass.
fn paint_history_ref_chips(layout: &HistoryRefsPaintLayout, window: &mut Window, cx: &mut App) {
    if layout.chips.is_empty() {
        return;
    }
    let m = &layout.metrics;
    window.with_content_mask(
        Some(ContentMask {
            bounds: layout.content_bounds,
            ..Default::default()
        }),
        |window| {
            for chip in &layout.chips {
                paint_history_chip(
                    window,
                    cx,
                    chip.bounds,
                    &chip.visual,
                    &chip.shaped,
                    m.radius,
                    m.border,
                    m.pad_x,
                    m.line_height,
                    &chip.icons,
                    &chip.counts,
                    m.icon_size,
                    m.combined_icon_size,
                    m.text_icon_gap,
                    m.icon_gap,
                    m.count_gap,
                );
            }
        },
    );
}

/// Leaders stop at the facing edge of the node in either ref layout. They are
/// decoration, not hit targets or topology: crossing a lane adds no junction.
fn history_ref_connector_bounds(
    mode: HistoryBranchNamesMode,
    refs: Bounds<Pixels>,
    node: Bounds<Pixels>,
    gap: Pixels,
    stroke: Pixels,
) -> Option<Bounds<Pixels>> {
    if refs.size.width <= px(0.0) {
        return None;
    }
    let (left, right) = match mode {
        HistoryBranchNamesMode::SeparateColumn => (refs.right() + gap, node.left()),
        HistoryBranchNamesMode::Inline => (node.right(), refs.left() - gap),
    };
    (right > left).then(|| {
        Bounds::new(
            point(left, node.center().y - stroke * 0.5),
            size(right - left, stroke),
        )
    })
}

fn history_ref_connector_dots(
    mode: HistoryBranchNamesMode,
    bounds: Bounds<Pixels>,
    leading_annotation: Bounds<Pixels>,
    pitch: Pixels,
) -> impl Iterator<Item = Bounds<Pixels>> {
    let diameter = bounds.size.height;
    let count = if diameter > px(0.0) && pitch >= diameter && bounds.size.width >= diameter {
        (f32::from(bounds.size.width - diameter) / f32::from(pitch)).floor() as usize + 1
    } else {
        0
    };
    // Inline refs may follow an extension's leading mark. Leave its reserved
    // width clear without restarting the dot pattern across the interruption.
    // Start at the node in both layouts; only full dots fit inside the leader.
    (0..count).filter_map(move |index| {
        let offset = pitch * index as f32;
        let left = match mode {
            HistoryBranchNamesMode::SeparateColumn => bounds.right() - diameter - offset,
            HistoryBranchNamesMode::Inline => bounds.left() + offset,
        };
        let dot = Bounds::new(point(left, bounds.top()), size(diameter, diameter));
        let overlaps_annotation = leading_annotation.size.width > px(0.0)
            && dot.left() < leading_annotation.right()
            && dot.right() > leading_annotation.left();
        (!overlaps_annotation).then_some(dot)
    })
}

fn paint_history_ref_connector(
    mode: HistoryBranchNamesMode,
    bounds: Bounds<Pixels>,
    leading_annotation: Bounds<Pixels>,
    color: gpui::Rgba,
    window: &mut Window,
) {
    let pitch = ui_scale::UiScale::from_window(window).px(HISTORY_REF_CONNECTOR_PITCH_PX);
    for dot in history_ref_connector_dots(mode, bounds, leading_annotation, pitch) {
        super::history_shapes::paint_disc(dot, color, window);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn history_commit_row_canvas(
    theme: AppTheme,
    view: Entity<HistoryView>,
    branch_names: HistoryBranchNamesMode,
    row_id: usize,
    repo_id: RepoId,
    commit_id: CommitId,
    col_branch: Pixels,
    col_graph: Pixels,
    col_author: Pixels,
    col_date: Pixels,
    col_sha: Pixels,
    show_graph: bool,
    show_author: bool,
    show_date: bool,
    show_sha: bool,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    is_stash_node: bool,
    selected: bool,
    connect_from_top_col: Option<usize>,
    draw_reserved: bool,
    graph_rows: Arc<[history_graph::GraphRow]>,
    graph_row_ix: usize,
    tag_names: Arc<[HistoryTextVm]>,
    branch_chips: Arc<[HistoryBranchChipVm]>,
    ref_items: Arc<[HistoryRefListItem]>,
    selected_branch: Option<SelectedHistoryBranch>,
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    lane_branch_name: Option<SharedString>,
    author: HistoryAuthorVm,
    author_run_interior: bool,
    summary: HistoryTextVm,
    when: HistoryTextVm,
    // Raw commit time, so the date cell's tooltip can be rendered in full
    // only when someone actually hovers it.
    commit_time: std::time::SystemTime,
    short_sha: HistoryTextVm,
    find_highlights: Option<crate::view::panes::history::find::HistoryFindHighlights>,
    active_context_menu_invoker: Option<SharedString>,
    // The same resolver paints the row and its graph-node cutouts.
    row_paint: InteractionPaint,
    annotation: gitcomet_extension_api::HistoryRowAnnotation,
    // The comparison mark's label, on the marked commit's row.
    comparison_mark: Option<SharedString>,
    node_worktrees: SmallVec<[HistoryNodeWorktree; 1]>,
    // Left edge of the worktree chips laid over the end of the message cell.
    worktree_chips_left: Option<std::rc::Rc<std::cell::Cell<Option<Pixels>>>>,
    // For each mark (leading, trailing), the annotator whose menu it opens.
    mark_menus: [Option<usize>; 2],
    // The commit, on a row with a mark that opens a menu.
    mark_commit: Option<gitcomet_core::domain::Commit>,
) -> AnyElement {
    let interaction = row_paint.clone();
    let prepaint_interaction = row_paint.clone();
    super::canvas::keyed_canvas_with_id(
        "history_commit_row_canvas",
        move |_, _, _| {
            prepaint_interaction
                .canvas_hitbox()
                .expect("canvas interaction prepaint")
        },
        move |bounds, hitbox, element_id, window, cx| {
            let Some(graph_row) = graph_rows.get(graph_row_ix) else {
                return;
            };
            let mut row_background = row_paint.background(theme.colors.surface.canvas, window);
            // Purple highlight on the commit being browsed historically, unless
            // it is the selected row: its selection highlight already says so.
            if view.read(cx).active_repo().is_some_and(|repo| {
                repo.browsing_commit() == Some(&commit_id)
                    && repo.history_state.selected_commit.as_ref() != Some(&commit_id)
            }) {
                let tint =
                    crate::theme::with_alpha(crate::theme::historical_outline(theme.is_dark), 0.22);
                window.paint_quad(PaintQuad::new(bounds).background(tint));
                row_background = crate::theme::composite_over(row_background, tint);
            }
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);

            let is_selected_branch_tip =
                history_row_is_selected_branch_tip(&ref_items, selected_branch.as_ref());

            let scale = ui_scale::UiScale::from_window(window).with_appearance(theme.metrics);
            let scaled_px = ui_scale::scaler(scale);
            let base_style = window.text_style();
            let sm_font = base_style.font_size.to_pixels(window.rem_size());
            let sm_line_height = base_style
                .line_height
                .to_pixels(sm_font.into(), window.rem_size());
            let xs_font = sm_font * 0.86;
            let xs_line_height = base_style
                .line_height
                .to_pixels(xs_font.into(), window.rem_size());
            let xxs_font = sm_font * 0.78;
            let xxs_line_height = base_style
                .line_height
                .to_pixels(xxs_font.into(), window.rem_size());
            let cell_pad_x = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
            // Find matches look like the sidebar's search matches.
            let find_match_style = gpui::HighlightStyle {
                color: Some(theme.colors.accent.foreground.into_color()),
                font_weight: Some(gpui::FontWeight::BOLD),
                ..gpui::HighlightStyle::default()
            };
            let find_match_runs = |ranges: &[std::ops::Range<usize>]| -> Vec<_> {
                ranges
                    .iter()
                    .map(|range| (range.clone(), find_match_style))
                    .collect()
            };
            let (summary_matches, author_matches, sha_matches) = find_highlights
                .as_ref()
                .map(|found| {
                    let sha = (found.sha > 0).then_some((0..found.sha, find_match_style));
                    (
                        find_match_runs(&found.summary),
                        find_match_runs(&found.author),
                        sha.into_iter().collect::<Vec<_>>(),
                    )
                })
                .unwrap_or_default();

            let center_y = |line_height: Pixels| {
                let extra = (bounds.size.height - line_height).max(px(0.0));
                bounds.top() + extra * 0.5
            };

            if let Some(range) = &annotation.range {
                let color: gpui::Rgba = range.color.into_color();
                let start = if range.starts {
                    bounds.size.height * 0.5
                } else {
                    px(0.0)
                };
                let end = if range.ends {
                    bounds.size.height * 0.5
                } else {
                    bounds.size.height
                };
                window.paint_quad(
                    PaintQuad::new(Bounds::new(
                        point(bounds.left(), bounds.top() + start),
                        size(px(3.0), (end - start).max(px(2.0))),
                    ))
                    .background(color),
                );
            }

            let column_layout = history_canvas_column_layout(
                bounds,
                window.rem_size() * 0.5,
                HistoryCanvasColumnWidths {
                    branch: col_branch,
                    graph: col_graph,
                    author: col_author,
                    date: col_date,
                    sha: col_sha,
                },
                HistoryCanvasColumnVisibility {
                    graph: show_graph,
                    author: show_author,
                    date: show_date,
                    sha: show_sha,
                },
                |value| window.pixel_snap(value),
            );
            let branch_bounds = column_layout.branch;
            let graph_bounds = column_layout.graph;
            let mut summary_bounds = column_layout.summary;
            let author_bounds = column_layout.author;
            let date_bounds = column_layout.date;
            let sha_bounds = column_layout.sha;
            let selection = if show_graph {
                super::history_node::selection_progress(element_id, selected, window, cx)
            } else {
                0.0
            };
            let initials_reveal = if author_run_interior
                && branch_chips.is_empty()
                && tag_names.is_empty()
                && connect_from_top_col.is_none()
            {
                selection
            } else {
                1.0
            };
            let graph_grid =
                show_graph.then(|| super::history_graph_paint::GraphGrid::new(window, scale));
            let graph_node = graph_grid.map(|grid| {
                super::history_graph_paint::graph_node_bounds(
                    graph_row,
                    is_stash_node,
                    initials_reveal,
                    graph_bounds,
                    grid,
                    scale,
                )
            });
            // Dots retain the same generous author tooltip target as discs.
            let author_hover_bounds = graph_node.map(|node| {
                let diameter = super::history_node::author_diameter(scale, 1.0);
                Bounds::new(
                    point(
                        node.center().x - diameter * 0.5,
                        node.center().y - diameter * 0.5,
                    ),
                    size(diameter, diameter),
                )
            });

            if let Some(chips_left) = worktree_chips_left.as_ref().and_then(|left| left.get()) {
                summary_bounds.size.width = (chips_left - summary_bounds.left())
                    .max(px(0.0))
                    .min(summary_bounds.size.width);
            }

            // Marks share the existing summary canvas, reserving their width so
            // neither the commit subject nor adjacent columns are obscured. A
            // text glyph shapes with the label; an icon glyph leads it. An
            // edge's marks sit side by side, and those that do not fit give
            // way to a "+2" counting them. An edge whose annotator offers a
            // menu draws its marks as chips, the one whose menu is open as
            // open, and keeps where each landed for a right-click on it.
            // Leading marks start after the message border, which stays the
            // cell's outermost edge.
            let message_left = summary_bounds.left();
            let border_lead = if show_graph_color_marker {
                scaled_px(HISTORY_MESSAGE_BORDER_W_PX)
            } else {
                px(0.0)
            };
            let mut leading_marks_right = message_left;
            let open_chip = active_context_menu_invoker
                .as_deref()
                .and_then(|invoker| history_mark_menu_chip(invoker, repo_id, commit_id.as_ref()));
            let mut mark_chips: SmallVec<[(MarkTarget, usize, Bounds<Pixels>); 4]> =
                SmallVec::new();
            // The hosted file list's glyph size, so a review's state icon
            // reads the same on History as in its changed files.
            let icon_size = scaled_px(ROW_MARK_ICON_PX).min(bounds.size.height);
            let mark_gap = scaled_px(3.0);
            let chip_height = scaled_px(theme.metrics.row_height(
                HISTORY_TAG_CHIP_HEIGHT_PX,
                HISTORY_TAG_CHIP_COMFORTABLE_HEIGHT_PX,
            ))
            .min(bounds.size.height);
            let chip_radius = px(theme.radii.pill).min(chip_height * 0.5);
            let inset = scaled_px(4.0);
            let chip_style = MarkChipStyle {
                icon_size,
                icon_gap: scaled_px(2.0),
                pad: scaled_px(4.0),
                gap: inset,
                height: chip_height,
                radius: chip_radius,
                border_width: scaled_px(1.0),
                font_size: xxs_font,
                line_height: xxs_line_height,
            };
            // The comparison mark leads the message, ahead of extension marks.
            let comparison_mark_hover = comparison_mark.as_ref().and_then(|label| {
                let lead = border_lead + inset;
                paint_comparison_mark_chip(
                    theme,
                    &chip_style,
                    &base_style,
                    message_left + lead,
                    summary_bounds.size.width,
                    bounds,
                    window,
                    cx,
                )
                .map(|chip| (chip, label.clone()))
            });
            if let Some((chip, _)) = &comparison_mark_hover {
                summary_bounds.origin.x += chip.size.width + chip_style.gap;
                summary_bounds.size.width -= chip.size.width + chip_style.gap;
                leading_marks_right = chip.right();
            }
            for (edge, marks, owner) in [
                (MarkEdge::Leading, &annotation.leading, mark_menus[0]),
                (MarkEdge::Trailing, &annotation.trailing, mark_menus[1]),
            ] {
                if marks.is_empty() {
                    continue;
                }
                let available = (summary_bounds.size.width * 0.3).min(scaled_px(96.0));
                let shape = |window: &mut Window, text: &SharedString, max: Pixels, color| {
                    let mut hasher = FxHasher::default();
                    text.hash(&mut hasher);
                    shape_truncated_line_cached(
                        window,
                        &base_style,
                        xxs_font,
                        text,
                        hasher.finish(),
                        max.max(px(0.0)),
                        color,
                        None,
                    )
                };
                // Each mark alone at most as wide as the edge allows.
                let mut laid: Vec<LaidMark> = Vec::with_capacity(marks.len());
                for mark in marks {
                    let color: gpui::Rgba = mark.color.into_color();
                    let (icon, text) = mark_content(mark);
                    let icon_width = if icon.is_some() {
                        icon_size + chip_style.icon_gap
                    } else {
                        px(0.0)
                    };
                    let text = text.map(|text| {
                        shape(
                            window,
                            &text,
                            available - icon_width - chip_style.pad * 2.0,
                            color,
                        )
                    });
                    laid.push(LaidMark {
                        icon,
                        icon_width,
                        text,
                        color,
                    });
                }
                let secondary = theme.colors.foreground.secondary;
                let marks_width = |laid: &[LaidMark], shown: usize| -> Pixels {
                    let marks: Pixels = laid[..shown]
                        .iter()
                        .map(|mark| chip_style.width(mark))
                        .sum();
                    marks + mark_gap * (shown.saturating_sub(1) as f32)
                };
                // The "+2" for each count of marks left out, the first none;
                // shaped only when some are.
                let more: Vec<Option<gpui::ShapedLine>> = if marks_width(&laid, laid.len())
                    <= available
                {
                    Vec::new()
                } else {
                    (0..laid.len())
                        .map(|hidden| {
                            (hidden > 0).then(|| {
                                shape(window, &format!("+{hidden}").into(), available, secondary)
                            })
                        })
                        .collect()
                };
                let more_width = |hidden: usize| {
                    more.get(hidden)
                        .and_then(Option::as_ref)
                        .map_or(px(0.0), |text| mark_gap + text.width + chip_style.pad * 2.0)
                };
                let group = |laid: &[LaidMark], shown: usize| {
                    marks_width(laid, shown) + more_width(laid.len() - shown)
                };
                let mut shown = laid.len();
                while shown > 1 && group(&laid, shown) > available {
                    shown -= 1;
                }
                // The first always shows: its label gives way to the "+2".
                if shown < laid.len()
                    && group(&laid, shown) > available
                    && let Some(text) = mark_content(&marks[0]).1
                {
                    let first = &laid[0];
                    let room = available
                        - more_width(laid.len() - 1)
                        - first.icon_width
                        - chip_style.pad * 2.0;
                    let color = first.color;
                    laid[0].text = Some(shape(window, &text, room, color));
                }
                let hidden = laid.len() - shown;
                let total = group(&laid, shown);
                // Marks that would not fit the message cell are not drawn
                // over its neighbours.
                let lead = match edge {
                    MarkEdge::Leading => border_lead + inset,
                    MarkEdge::Trailing => inset,
                };
                if total <= chip_style.pad * 2.0 || total + lead > summary_bounds.size.width {
                    continue;
                }
                let start = match edge {
                    MarkEdge::Leading => summary_bounds.left() + lead,
                    MarkEdge::Trailing => summary_bounds.right() - inset - total,
                };
                let mut x = start;
                // The "+2" is a text-only mark in the secondary colour.
                let more_mark = more.get(hidden).cloned().flatten().map(|text| LaidMark {
                    icon: None,
                    icon_width: px(0.0),
                    text: Some(text),
                    color: secondary,
                });
                let pieces = laid
                    .drain(..shown)
                    .enumerate()
                    .map(|(ix, mark)| (ix..ix + 1, mark))
                    .chain(more_mark.map(|mark| (shown..marks.len(), mark)));
                for (marks_here, mark) in pieces {
                    let chip_width = chip_style.width(&mark);
                    let keys = marks[marks_here.clone()]
                        .iter()
                        .filter_map(|mark| mark.key.clone());
                    let target = MarkTarget::new(edge, marks_here).with_keys(keys);
                    if let Some(owner) = owner {
                        let open = open_chip == Some(history_mark_chip(&target));
                        let chip = chip_style.bounds(&mark, x, bounds);
                        if open {
                            chip_style.paint_outline(
                                chip,
                                crate::kit::components::control_open_background(theme),
                                mark.color,
                                window,
                            );
                        } else {
                            chip_style.paint_closed_outline(chip, mark.color, window);
                        }
                        mark_chips.push((
                            target,
                            owner,
                            Bounds::new(
                                point(x, bounds.top()),
                                size(chip_width, bounds.size.height),
                            ),
                        ));
                    }
                    chip_style.paint_content(&mark, x, bounds, window, cx);
                    x += chip_width + mark_gap;
                }
                summary_bounds.size.width -= total + inset;
                if edge == MarkEdge::Leading {
                    leading_marks_right = start + total;
                    summary_bounds.origin.x += total + inset;
                }
            }

            // Everything coloured from this row's lane -- the node, the
            // message border, the fade wash and the hover badge -- washes with
            // that lane, so a row never shows two different strengths of the
            // same colour.
            let row_visual = HistoryRowVisual::new(
                theme,
                graph_row,
                graph_row_ix,
                selected_lane,
                row_background,
            );
            let related_to_selection = row_visual.related_to_selection;
            let node_color = row_visual.lane;

            // A lane-coloured wash across the right of the graph column, fading
            // into the border on the message cell so a commit's dot and its
            // message read as one unit. Painted before the lanes so the strokes
            // stay crisp on top of it, and a single gradient quad either way.
            //
            // `graph_bounds.right()` is exactly `message_left`, so the
            // gradient ends where the border begins.
            if show_graph && show_graph_color_marker {
                super::history_graph_paint::paint_graph_fade(
                    node_color,
                    graph_bounds,
                    scaled_px(HISTORY_GRAPH_FADE_WIDTH_PX),
                    graph_fade_opacity,
                    window,
                );
            }

            let mut summary_text_left =
                summary_bounds.left() + scaled_px(history_message_text_left_px(false));
            if show_graph_color_marker {
                // A lane-coloured border down the left edge of the message cell,
                // where the graph column's fade lands. Full row height, so it
                // changes colour row by row like the graph line beside it.
                let border_w = scaled_px(HISTORY_MESSAGE_BORDER_W_PX);
                window.paint_quad(
                    PaintQuad::new(Bounds::new(
                        point(message_left, bounds.top()),
                        size(border_w, bounds.size.height),
                    ))
                    .background(node_color),
                );
                summary_text_left =
                    summary_bounds.left() + scaled_px(history_message_text_left_px(true));
            }

            let summary_content_bounds = Bounds::new(
                point(summary_text_left, bounds.top()),
                size(
                    (summary_bounds.right() - cell_pad_x - summary_text_left).max(px(0.0)),
                    bounds.size.height,
                ),
            );
            let chip_gap = scaled_px(HISTORY_TAG_CHIP_GAP_PX);

            let branch_content_bounds = if branch_names == HistoryBranchNamesMode::Inline {
                Bounds::new(
                    summary_content_bounds.origin,
                    size(
                        history_inline_refs_max_width(summary_content_bounds.size.width, chip_gap),
                        summary_content_bounds.size.height,
                    ),
                )
            } else {
                Bounds::new(
                    point(branch_bounds.left() + cell_pad_x, branch_bounds.top()),
                    size(
                        (branch_bounds.size.width
                            - cell_pad_x * 2.0
                            - if show_graph && (!branch_chips.is_empty() || !tag_names.is_empty()) {
                                scaled_px(12.0)
                            } else {
                                px(0.0)
                            })
                        .max(px(0.0)),
                        branch_bounds.size.height,
                    ),
                )
            };

            let branch_ref_count = branch_chips.len();
            // While the row is hovered, name the branch it belongs to in the ref
            // column. Only for rows that carry no ref of their own: those
            // already say which branch they are, and a badge would collide with
            // their chips. This is the gap the feature fills -- the ref column
            // is empty on the great majority of rows.
            if branch_names == HistoryBranchNamesMode::SeparateColumn
                && tag_names.is_empty()
                && branch_ref_count == 0
                && hitbox.is_hovered(window)
                && let Some(name) = lane_branch_name.as_ref()
                && !name.is_empty()
                && branch_content_bounds.size.width >= scaled_px(HISTORY_BRANCH_BADGE_MIN_W_PX)
            {
                let shaped = shape_truncated_line_cached_from(
                    window,
                    &base_style,
                    xxs_font,
                    name,
                    fx_hash_str(name.as_ref()),
                    branch_content_bounds.size.width,
                    with_alpha(node_color, HISTORY_BRANCH_BADGE_ALPHA),
                    None,
                    // Keeps the leaf of `origin/feature/long-name` readable.
                    LineCut::Start,
                );
                let text_y = bounds.top() + (bounds.size.height - xxs_line_height) * 0.5;
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: branch_content_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        let _ = shaped.paint(
                            point(branch_content_bounds.left(), text_y),
                            xxs_line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    },
                );
            }

            let refs = layout_history_ref_chips(
                theme,
                row_visual,
                branch_content_bounds,
                repo_id,
                &commit_id,
                &tag_names,
                &branch_chips,
                selected_branch.as_ref(),
                active_context_menu_invoker.as_ref(),
                &base_style,
                xxs_font,
                xxs_line_height,
                window,
            );

            if let Some(node) = graph_node {
                let stroke = scaled_px(HISTORY_REF_CONNECTOR_DOT_PX);
                if let Some(connector) = history_ref_connector_bounds(
                    branch_names,
                    refs.bounds,
                    node,
                    scaled_px(4.0),
                    stroke,
                ) {
                    let annotation_bounds = Bounds::new(
                        column_layout.summary.origin,
                        size(
                            leading_marks_right - column_layout.summary.left(),
                            bounds.size.height,
                        ),
                    );
                    paint_history_ref_connector(
                        branch_names,
                        connector,
                        annotation_bounds,
                        node_color,
                        window,
                    );
                }
            }

            if let (Some(grid), Some(node_bounds)) = (graph_grid, graph_node) {
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: graph_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        window.paint_layer(graph_bounds, |window| {
                            super::history_graph_paint::paint_history_graph(
                                theme,
                                graph_row,
                                graph_row_ix,
                                connect_from_top_col,
                                draw_reserved,
                                is_stash_node,
                                selected_lane,
                                row_visual,
                                &author,
                                initials_reveal,
                                selection,
                                graph_bounds,
                                grid,
                                node_bounds,
                                window,
                                cx,
                            );
                        });
                    },
                );
            }

            paint_history_ref_chips(&refs, window, cx);

            let summary_text_bounds = if branch_names == HistoryBranchNamesMode::Inline {
                history_message_after_inline_refs(
                    summary_content_bounds,
                    refs.bounds.size.width,
                    chip_gap,
                )
            } else {
                summary_content_bounds
            };
            let refs_hover_bounds = if branch_names == HistoryBranchNamesMode::Inline {
                refs.bounds
            } else {
                branch_bounds
            };
            let message_hover_bounds = if branch_names == HistoryBranchNamesMode::Inline {
                summary_text_bounds
            } else {
                // Starts past the leading marks, so the chip's tooltip and the
                // message card never answer the same pointer.
                let left = summary_bounds.left().max(leading_marks_right);
                Bounds::new(
                    point(left, summary_bounds.top()),
                    size(
                        (summary_bounds.right() - left).max(px(0.0)),
                        summary_bounds.size.height,
                    ),
                )
            };
            if !summary.is_empty() {
                let shaped = shape_highlighted_line_cached(
                    window,
                    &base_style,
                    sm_font,
                    summary.shared(),
                    summary.text_hash(),
                    summary_text_bounds.size.width.max(px(0.0)),
                    history_summary_color(theme, is_selected_branch_tip, related_to_selection),
                    None,
                    &summary_matches,
                );
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: summary_text_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        let _ = shaped.paint(
                            point(summary_text_bounds.left(), center_y(sm_line_height)),
                            sm_line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    },
                );
            }

            // Hover regions resolved during paint and read by the shared move
            // listener below.
            let mut signature_hover: Option<(
                Bounds<Pixels>,
                gitcomet_core::domain::CommitSignature,
            )> = None;
            let mut date_hover_bounds: Option<Bounds<Pixels>> = None;

            if show_author && !author.is_empty() {
                let avatar_d = scale.ui_text(components::AVATAR_DIAMETER_PX);
                let avatar_gap = scaled_px(6.0);
                // Matches the header's extra left inset that clears the
                // column resize handle.
                let avatar_left = author_bounds.left() + cell_pad_x * 2.0;
                let identity_color = components::author_color(theme, author.as_ref());
                if !show_graph && author_bounds.size.width >= avatar_d + cell_pad_x * 2.0 {
                    let avatar_top = author_bounds.top()
                        + (author_bounds.size.height - avatar_d).max(px(0.0)) * 0.5;
                    let avatar = super::history_shapes::paint_disc(
                        Bounds::new(point(avatar_left, avatar_top), size(avatar_d, avatar_d)),
                        with_alpha(identity_color, 0.22),
                        window,
                    );

                    paint_author_initials(
                        avatar,
                        &author,
                        scale.ui_text(components::AVATAR_FONT_PX),
                        avatar_d,
                        identity_color,
                        1.0,
                        window,
                    );
                }

                // Signature badge, parked at the trailing edge of the author
                // cell. Keeping it off the avatar-to-name run leaves the names
                // flush against their avatars, and the badges line up in their
                // own column. Icon only: the details pane carries the signer,
                // key and format.
                //
                // The width is reserved for every row as soon as the repository
                // has any verdict at all, so a name truncates at the same place
                // whether or not its own commit is signed. A repository that
                // signs nothing gives up no width.
                let (signature, reserve_signature_gutter) = view
                    .read(cx)
                    .active_repo()
                    .map(|repo| {
                        let signatures = &repo.history_state.commit_signatures;
                        // Cloned, not rendered: building the badge's tooltip here
                        // would allocate a multi-line string per signed row per
                        // frame, for text only the hovered row ever reads.
                        (signatures.get(&commit_id).cloned(), !signatures.is_empty())
                    })
                    .unwrap_or((None, false));
                let signature_glyph = scaled_px(12.0);
                let text_left = if show_graph {
                    avatar_left
                } else {
                    avatar_left + avatar_d + avatar_gap
                };
                let signature_width = if reserve_signature_gutter {
                    signature_glyph + avatar_gap
                } else {
                    px(0.0)
                };
                let author_text_right =
                    (author_bounds.right() - cell_pad_x - signature_width).max(text_left);
                if let Some(signature) = &signature {
                    let badge_bounds = Bounds::new(
                        point(
                            author_bounds.right() - cell_pad_x - signature_glyph,
                            author_bounds.top(),
                        ),
                        size(signature_glyph, author_bounds.size.height),
                    );
                    let (icon, palette) =
                        crate::view::commit_signature::signature_glyph(theme, signature);
                    super::diff_canvas::paint_centered_svg_icon(
                        icon,
                        badge_bounds,
                        signature_glyph,
                        palette.foreground,
                        window,
                        cx,
                    );
                    signature_hover = Some((badge_bounds, signature.clone()));
                }

                let author_text_bounds = Bounds::new(
                    point(text_left, author_bounds.top()),
                    size(
                        (author_text_right - text_left).max(px(0.0)),
                        author_bounds.size.height,
                    ),
                );
                let shaped = shape_highlighted_line_cached(
                    window,
                    &base_style,
                    xs_font,
                    author.shared(),
                    author.text_hash(),
                    author_text_bounds.size.width.max(px(0.0)),
                    theme.colors.foreground.secondary,
                    None,
                    &author_matches,
                );
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: author_text_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        let _ = shaped.paint(
                            point(author_text_bounds.left(), center_y(xs_line_height)),
                            xs_line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    },
                );
            }

            if show_date && !when.is_empty() {
                date_hover_bounds = Some(date_bounds);
                let date_text_bounds = Bounds::new(
                    point(date_bounds.left() + cell_pad_x, date_bounds.top()),
                    size(
                        (date_bounds.size.width - cell_pad_x * 2.0).max(px(0.0)),
                        date_bounds.size.height,
                    ),
                );
                let shaped = shape_truncated_line_cached(
                    window,
                    &base_style,
                    xxs_font,
                    when.shared(),
                    when.text_hash(),
                    date_text_bounds.size.width.max(px(0.0)),
                    theme.colors.foreground.secondary,
                    Some(UI_MONOSPACE_FONT_FAMILY),
                );
                let origin_x =
                    (date_text_bounds.right() - shaped.width).max(date_text_bounds.left());
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: date_text_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        let _ = shaped.paint(
                            point(origin_x, center_y(xxs_line_height)),
                            xxs_line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    },
                );
            }

            if show_sha && !short_sha.is_empty() {
                let sha_text_bounds = Bounds::new(
                    point(sha_bounds.left() + cell_pad_x, sha_bounds.top()),
                    size(
                        (sha_bounds.size.width - cell_pad_x * 2.0).max(px(0.0)),
                        sha_bounds.size.height,
                    ),
                );
                let shaped = shape_highlighted_line_cached(
                    window,
                    &base_style,
                    xxs_font,
                    short_sha.shared(),
                    short_sha.text_hash(),
                    sha_text_bounds.size.width.max(px(0.0)),
                    theme.colors.foreground.secondary,
                    Some(UI_MONOSPACE_FONT_FAMILY),
                    &sha_matches,
                );
                let origin_x = (sha_text_bounds.right() - shaped.width).max(sha_text_bounds.left());
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: sha_text_bounds,
                        ..Default::default()
                    }),
                    |window| {
                        let _ = shaped.paint(
                            point(origin_x, center_y(xxs_line_height)),
                            xxs_line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    },
                );
            }

            // Share one move listener and row-level hit test across the canvas
            // hover areas, avoiding an extra boxed capture set per affordance
            // on every frame.
            window.on_mouse_event({
                let view = view.clone();
                let commit_id = commit_id.clone();
                let summary = summary.shared().clone();
                let hover_author = author.shared().clone();
                let node_worktrees = node_worktrees.clone();
                let hover_when = when.shared().clone();
                let ref_items = Arc::clone(&ref_items);
                let hitbox = hitbox.clone();
                let signature_hover = signature_hover.clone();
                let comparison_mark_hover = comparison_mark_hover.clone();
                move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    // The row's hitbox — not its bounds — decides whether this
                    // row owns the pointer: window-level listeners run whatever
                    // is painted on top, so anything overlaying the history (the
                    // collapsed sidebar's popover, a panel, a menu) must win.
                    let pointer_on_row = hitbox.is_hovered(window);

                    // Canvas cells cannot carry `.tooltip()`, so the signature
                    // badge, date cell and author node drive the shared host.
                    //
                    // Retracting is deliberately NOT gated on the hitbox: the row
                    // that owns the tooltip is by definition the one the pointer
                    // just left, so gating it would strand the host's text and
                    // make every later pointer event in the window respawn the
                    // host's delay timer.
                    let hovered_area = if !pointer_on_row {
                        None
                    } else if comparison_mark_hover
                        .as_ref()
                        .is_some_and(|(bounds, _)| bounds.contains(&event.position))
                    {
                        Some(HistoryRowHoverArea::ComparisonMark)
                    } else if signature_hover
                        .as_ref()
                        .is_some_and(|(bounds, _)| bounds.contains(&event.position))
                    {
                        Some(HistoryRowHoverArea::Signature)
                    } else if date_hover_bounds
                        .is_some_and(|bounds| bounds.contains(&event.position))
                    {
                        Some(HistoryRowHoverArea::Date)
                    } else if author_hover_bounds
                        .is_some_and(|bounds| bounds.contains(&event.position))
                    {
                        Some(if node_worktrees.is_empty() {
                            HistoryRowHoverArea::Author
                        } else {
                            HistoryRowHoverArea::Worktree
                        })
                    } else {
                        None
                    };
                    let next_hover = hovered_area.map(|area| (row_id, area));
                    let current_hover = view.read(cx).row_hover(cx);
                    // Gate hard: this listener runs for every visible row on
                    // every pixel of movement. Only this row's own hover is ever
                    // retracted, so rows never fight over the host.
                    if current_hover != next_hover
                        && (next_hover.is_some()
                            || matches!(current_hover, Some((ix, _)) if ix == row_id))
                    {
                        let signature = match hovered_area {
                            Some(HistoryRowHoverArea::Signature) => signature_hover
                                .as_ref()
                                .map(|(_, signature)| signature.clone()),
                            _ => None,
                        };
                        view.update(cx, |this, cx| {
                            // Built here, once per hover transition, rather than
                            // once per row per frame.
                            let tooltip = match hovered_area {
                                Some(HistoryRowHoverArea::Signature) => signature
                                    .as_ref()
                                    .map(crate::view::commit_signature::signature_tooltip),
                                Some(HistoryRowHoverArea::ComparisonMark) => comparison_mark_hover
                                    .as_ref()
                                    .map(|(_, label)| comparison_mark_tooltip(label)),
                                Some(HistoryRowHoverArea::Date) => {
                                    Some(this.full_commit_time_text(commit_time))
                                }
                                Some(HistoryRowHoverArea::Author) => {
                                    Some(if hover_author.trim().is_empty() {
                                        "Unknown author".into()
                                    } else {
                                        hover_author.clone()
                                    })
                                }
                                Some(HistoryRowHoverArea::Worktree) => {
                                    use std::fmt::Write as _;
                                    let mut tooltip = if hover_author.trim().is_empty() {
                                        "Unknown author".to_owned()
                                    } else {
                                        hover_author.to_string()
                                    };
                                    for worktree in &node_worktrees {
                                        let _ = write!(tooltip, "\n{worktree}");
                                    }
                                    Some(tooltip.into())
                                }
                                None => None,
                            };
                            this.update_history_row_hover(next_hover, tooltip, cx);
                        });
                    }

                    if !pointer_on_row {
                        return;
                    }

                    if !ref_items.is_empty() && refs_hover_bounds.contains(&event.position) {
                        view.update(cx, |this, cx| {
                            this.show_history_refs_hover(
                                repo_id,
                                commit_id.clone(),
                                refs_hover_bounds,
                                Arc::clone(&ref_items),
                                event.position,
                                cx,
                            );
                        });
                        return;
                    }

                    // The card is scoped to the message cell rather than the
                    // whole row: it is about the message, and pointing at the
                    // graph, the refs, the author or the date should not summon
                    // it. Closing is driven centrally from the window root, so
                    // rows the pointer merely passes over do no work.
                    if !message_hover_bounds.contains(&event.position) {
                        return;
                    }
                    // Deliberately no "is the card already open on this commit"
                    // shortcut here. Answering it means reading the root view
                    // and the hover host, and `Entity::read` aborts the process
                    // when its target is mid-update -- which the `cx.defer`
                    // below exists precisely because it can be. `show` is
                    // already a no-op for a card that is open on this commit.
                    let next = CommitMessageHoverState {
                        repo_id,
                        commit_id: commit_id.clone(),
                        summary: summary.clone(),
                        author: hover_author.clone(),
                        when: hover_when.clone(),
                        worktrees: node_worktrees.clone(),
                        source_bounds: message_hover_bounds,
                        source_pointer_x: event.position.x,
                    };
                    let view = view.clone();
                    let pointer = event.position;
                    // Deferred so the update does not nest inside whatever
                    // update is already in flight on the root view.
                    cx.defer(move |cx| {
                        view.update(cx, |this, cx| {
                            this.show_commit_message_hover(next, pointer, cx)
                        });
                    });
                }
            });

            window.on_mouse_event({
                let view = view.clone();
                move |_: &gpui::MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        view.update(cx, |this, _| this.reset_history_row_hover());
                    }
                }
            });
            let target = crate::kit::click::canvas_target(
                "history-menu",
                (view.entity_id(), repo_id.0, commit_id.as_ref()),
            );
            let view = view.clone();
            let commit_id = commit_id.clone();
            crate::kit::click::on_canvas_click(
                window,
                target,
                &hitbox,
                MouseButton::Right,
                true,
                move |event, window, cx| {
                    // A press on a mark with a menu opens that menu, asked of
                    // the annotator that drew the mark while History is only
                    // read, not updated.
                    let pressed = match event {
                        gpui::ClickEvent::Mouse(click) => click.down.position,
                        _ => event.position(),
                    };
                    let chip = mark_chips
                        .iter()
                        .find(|(_, _, bounds)| bounds.contains(&pressed))
                        .zip(mark_commit.as_ref());
                    let mark_menu = chip
                        .map(|((target, owner, _), commit)| {
                            let items = view
                                .read(cx)
                                .history_mark_menu(repo_id, commit, target, *owner, cx);
                            (target.clone(), items)
                        })
                        // Only a menu with something to choose replaces the
                        // commit's.
                        .filter(|(_, items)| {
                            items.iter().any(|item| {
                                matches!(
                                    item,
                                    gitcomet_extension_api::HostedMenuItem::Action { .. }
                                )
                            })
                        });
                    view.update(cx, |this, cx| {
                        // Right-clicking inside an active multi-selection must
                        // not collapse it — the menu acts on the whole set — but
                        // focus must still move to the clicked commit so the
                        // details pane matches the menu target. Outside the
                        // selection this collapses to the clicked commit.
                        this.cancel_history_find_navigation();
                        this.select_history_commit(
                            repo_id,
                            commit_id.clone(),
                            CommitSelectMode::PreserveIfSelected,
                            None,
                        );
                        let context_menu_invoker: SharedString =
                            format!("history_commit_menu_{}_{}", repo_id.0, commit_id.as_ref())
                                .into();

                        // The row shows its menu open either way, and a
                        // chip its own.
                        if let Some((target, mark_menu)) = mark_menu {
                            this.open_hosted_menu_at(
                                mark_menu,
                                history_mark_menu_invoker(repo_id, &commit_id, &target),
                                event.position(),
                                window,
                                cx,
                            );
                        } else {
                            let kind = PopoverKind::CommitMenu {
                                repo_id,
                                commit_id: commit_id.clone(),
                                refs: CommitMenuRefs::All,
                            };
                            this.open_popover_at(
                                kind.invoked_by(context_menu_invoker),
                                event.position(),
                                window,
                                cx,
                            );
                        }
                        cx.notify();
                    });
                },
            );
        },
    )
    .h_full()
    .w_full()
    .track_interaction(interaction)
    .into_any_element()
}

#[cfg(test)]
mod tests;
