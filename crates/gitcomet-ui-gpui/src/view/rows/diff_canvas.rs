use super::canvas::keyed_canvas;
use super::canvas_text;
use super::canvas_text::LineMetrics;
use super::canvas_text::center_text_y;
use super::canvas_text::compute_runs;
use super::canvas_text::diff_text_style;
use super::canvas_text::line_metrics;
use super::diff_text::hash_rgba_bits as hash_rgba;
use super::*;
use crate::view::panes::diff::diff_search::DiffSearchMatcher;
use crate::view::panes::diff::diff_search::DiffSearchOptions;
use crate::view::panes::diff::helpers::state::DiffChangeSide;
use crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn;
use crate::view::panes::diff::helpers::state::FocusedChangeBlockRow;
use annotation::BlameColumn;
use annotation::mix_blame_revision;
use gitcomet_core::domain::DiffArea;
use gitcomet_core::domain::DiffLineKind;
use gitcomet_ui_kit::text_layout::TextLayoutExt as _;
use gpui::App;
use gpui::Bounds;
use gpui::CursorStyle;
use gpui::DispatchPhase;
use gpui::HighlightStyle;
use gpui::Hitbox;
use gpui::HitboxBehavior;
use gpui::PaintQuad;
use gpui::Pixels;
use gpui::Styled;
use gpui::TextStyle;
use gpui::TransformationMatrix;
use gpui::Window;
use gpui::point;
use gpui::px;
use gpui::size;
use interaction::DiffRowMouseHandlers;
use interaction::DiffRowTextRegion;
use interaction::diff_canvas_click_target;
use interaction::install_diff_row_mouse_handlers;
use palette::IntoColor;
use rustc_hash::FxHashMap;
use rustc_hash::FxHasher;
use stage_gutter::DIFF_STAGE_GUTTER_STAGE_ICON;
use stage_gutter::DIFF_STAGE_GUTTER_UNSTAGE_ICON;
use stage_gutter::StageGutterPrepaint;
use stage_gutter::build_stage_gutter;
use stage_gutter::mix_stage_gutter_revision;
use stage_gutter::paint_stage_gutter;
use std::cell::RefCell;
use std::hash::Hash;
use std::hash::Hasher;
use std::ops::Range;
use std::sync::Arc;
use streamed_text::STREAMED_DIFF_TEXT_MIN_BYTES;
use streamed_text::STREAMED_DIFF_TEXT_OVERSCAN_COLUMNS;
use streamed_text::build_streamed_diff_slice_styled_text;
use streamed_text::diff_text_paint_payload;
use streamed_text::prepare_streamed_diff_slice_for_paint;
use streamed_text::should_stream_diff_text;
use streamed_text::streamed_diff_text_ascii_cell_width;
use streamed_text::streamed_diff_text_visible_slice_range;
use streamed_text::streamed_drawn_len;
use streamed_text::whitespace_marker_len;

pub(super) mod annotation;
mod interaction;
mod stage_gutter;
mod streamed_text;

const GUTTER_TEXT_LAYOUT_CACHE_MAX_ENTRIES: usize = 16_384;

const DIFF_TEXT_WRAP_WIDTH_SAMPLE: &str = "WWWWWWWWWW";

/// Width of a line-number cell (excluding the shared horizontal padding).
/// Sized to fit six digits of the diff monospace font; numbers right-align
/// toward the content so any slack sits before the digits, not between the
/// digits and the code.
const DIFF_GUTTER_BASE_WIDTH_PX: f32 = 38.0;

const DIFF_ROW_HORIZONTAL_PADDING_PX: f32 = 8.0;

const DIFF_ROW_TEXT_TRAILING_PADDING_PX: f32 = 16.0;

/// Row background between the line-number cells and the code.
const DIFF_GUTTER_TEXT_GAP_PX: f32 = 16.0;

const DIFF_CHANGE_BAR_WIDTH_PX: f32 = 3.0;

/// A changed word's fill is inset from the row's top and bottom by this
/// share of the row height, so the row tint shows above and below it.
const DIFF_WORD_FILL_INSET_RATIO: f32 = 2.0 / 24.0;

/// Space a changed word's fill leaves on each side of the word.
const DIFF_WORD_FILL_PADDING_PX: f32 = 2.0;

const DIFF_WORD_FILL_RADIUS_PX: f32 = 3.0;

/// Thickness of a filler cell's hatch lines, and the distance between
/// them, both measured across the lines.
const DIFF_FILLER_HATCH_LINE_PX: f32 = 1.0;
const DIFF_FILLER_HATCH_PERIOD_PX: f32 = 6.0;

/// Outline around the change block F2/F3 landed on.
const FOCUSED_CHANGE_BLOCK_OUTLINE_WIDTH_PX: f32 = 1.0;

const DIFF_ROW_BACKGROUND_OVERDRAW_PX: f32 = 1.0;

#[derive(Default)]
pub(super) struct BlameLabel {
    pub(super) stream_top: Option<Pixels>,
    pub(super) paint_row: std::cell::Cell<Option<Pixels>>,
    /// Relative time ("3 days ago").
    pub(in crate::view) when: SharedString,
    /// Author initials.
    pub(in crate::view) initials: SharedString,
    /// Commit summary (truncated with an ellipsis at paint time).
    pub(in crate::view) summary: SharedString,
    /// Commit message body (everything after the first line), used for tooltips.
    pub(in crate::view) body: Option<SharedString>,
}

/// Per-row blame data prepared for painting in the annotation column.
#[derive(Clone)]
pub(in crate::view) struct RowBlamePaint {
    /// Recency "heat" color for the left border bar (older → newer).
    pub(in crate::view) border: gpui::Rgba,
    pub(super) label: std::rc::Rc<BlameLabel>,
    /// Commit attributed to this line, used for click handling.
    pub(in crate::view) commit_id: gitcomet_core::domain::CommitId,
    /// File path of the annotated view, used by the "view prior change" action.
    pub(in crate::view) path: std::sync::Arc<std::path::Path>,
    /// The file's path at `commit_id` when it differs from `path` because the
    /// file was renamed at/after that commit. Navigation actions ("view file at
    /// this commit" / "prior revision") use this historical name so they don't
    /// look up the current path in an older tree where it doesn't exist.
    pub(in crate::view) source_path: Option<std::sync::Arc<std::path::Path>>,
    /// Whether the file existed in this commit's parent. When `false`, the
    /// "view file at parent commit" icon is hidden and non-interactive (the
    /// commit introduced the file, so there is no prior revision to show).
    pub(in crate::view) prior_exists: bool,
    /// For an uncommitted ("Now") line, the base revision the working-tree change
    /// was made against (git blame porcelain `previous`). When `Some`, the
    /// "view file at parent commit" icon is shown on the local-change row and
    /// navigating opens that revision directly. `None` for committed lines (which
    /// resolve their parent from `commit_id`) and for newly-added files.
    pub(in crate::view) prior_commit: Option<gitcomet_core::domain::CommitId>,
    /// Whether this line's commit is the revision currently being viewed. When
    /// `true`, the "view file at this commit" icon is hidden and non-interactive
    /// (navigating there would be a no-op).
    pub(in crate::view) is_viewed_commit: bool,
}

/// Paint `path` as a square icon of `glyph` size, centered in `cell` and clamped
/// so it never spills out of it.
pub(super) fn paint_centered_svg_icon(
    path: impl Into<SharedString>,
    cell: Bounds<Pixels>,
    glyph: Pixels,
    color: gpui::Rgba,
    window: &mut Window,
    cx: &mut App,
) {
    let glyph = glyph.min(cell.size.width).min(cell.size.height);
    let ox = cell.left() + (cell.size.width - glyph) * 0.5;
    let oy = cell.top() + (cell.size.height - glyph) * 0.5;
    let bounds = Bounds::new(point(ox, oy), size(glyph, glyph));
    let _ = window.paint_svg(
        bounds,
        path.into(),
        None,
        TransformationMatrix::unit(),
        color.into_color(),
        cx,
    );
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::view) enum AnnotArea {
    Message,
    PriorIcon,
    BrowseIcon,
}

/// Which column's left gutter a stage/unstage button belongs to. Split views
/// paint one button per column for the same row, so the row index alone cannot
/// identify a button.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(in crate::view) enum DiffStageSlot {
    Inline,
    SplitLeft,
    SplitRight,
}

/// The stage-gutter button the pointer is currently on or near. Hovering
/// anywhere in the row reveals its button; hovering the button itself is tracked
/// separately so it can render brighter and show a tooltip.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(in crate::view) struct DiffStageHover {
    pub(in crate::view) visible_ix: usize,
    pub(in crate::view) slot: DiffStageSlot,
    pub(in crate::view) on_button: bool,
}

/// What a row's stage-gutter button does. Rows that get no button (context
/// lines, headers, diffs that are not worktree diffs) pass `None` instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct StageGutterSpec {
    /// Which side of the index the shown diff is: an unstaged diff stages the
    /// line, a staged diff unstages it.
    pub(in crate::view) area: DiffArea,
    pub(in crate::view) slot: DiffStageSlot,
    /// The change this button acts on, used to resolve the row back to a single
    /// patch source line on click.
    pub(in crate::view) kind: DiffLineKind,
}

impl StageGutterSpec {
    fn icon(self) -> &'static str {
        match self.area {
            DiffArea::Unstaged => DIFF_STAGE_GUTTER_STAGE_ICON,
            DiffArea::Staged => DIFF_STAGE_GUTTER_UNSTAGE_ICON,
        }
    }

    fn color(self, theme: AppTheme) -> gpui::Rgba {
        match self.area {
            DiffArea::Unstaged => theme.colors.diff.added.foreground,
            DiffArea::Staged => theme.colors.diff.removed.foreground,
        }
    }

    pub(super) fn tooltip(self) -> SharedString {
        match self.area {
            DiffArea::Unstaged => SharedString::from("Stage line"),
            DiffArea::Staged => SharedString::from("Unstage line"),
        }
    }
}

thread_local! {
    static GUTTER_TEXT_LAYOUT_CACHE: RefCell<FxLruCache<u64, gpui::ShapedLine>> =
        crate::bundled_fonts::layout_cache(new_fx_lru_cache(GUTTER_TEXT_LAYOUT_CACHE_MAX_ENTRIES),
            || GUTTER_TEXT_LAYOUT_CACHE.with_borrow_mut(FxLruCache::clear));
    static STREAMED_DIFF_TEXT_CELL_WIDTH_CACHE: RefCell<FxHashMap<u64, Pixels>> =
        crate::bundled_fonts::layout_cache(FxHashMap::default(),
            || STREAMED_DIFF_TEXT_CELL_WIDTH_CACHE.with_borrow_mut(FxHashMap::clear));
}

#[derive(Clone)]
pub(super) enum StreamedDiffTextSyntaxSource {
    None,
    Heuristic {
        language: rows::DiffSyntaxLanguage,
        mode: rows::DiffSyntaxMode,
    },
    Prepared {
        viewport: gitcomet_syntax::PreparedSyntaxViewportRequest,
        document_text: Arc<str>,
        line_starts: Arc<[usize]>,
        document: rows::PreparedDiffSyntaxDocument,
        language: rows::DiffSyntaxLanguage,
        line_ix: usize,
    },
}

#[derive(Clone)]
pub(super) struct StreamedDiffTextPaintSpec {
    pub(super) raw_text: gitcomet_core::file_diff::FileDiffLineText,
    pub(super) query: SharedString,
    pub(super) query_options: DiffSearchOptions,
    pub(super) query_matcher: Option<Arc<DiffSearchMatcher>>,
    /// Only the read-only file view sets this; the diff and conflict views mark
    /// their current match by selecting the row instead.
    pub(super) query_emphasis: DiffSearchMatchEmphasis,
    pub(super) syntax: StreamedDiffTextSyntaxSource,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct DiffWrapByteRange {
    pub(in crate::view) start: usize,
    pub(in crate::view) end: usize,
}

impl DiffWrapByteRange {
    pub(in crate::view) fn from_range(range: Range<usize>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }

    pub(in crate::view) fn range(self) -> Range<usize> {
        self.start..self.end
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffTextWrapSlice {
    pub(in crate::view) wrap_ix: usize,
    pub(in crate::view) primary_is_last: bool,
    pub(in crate::view) secondary_is_last: bool,
    pub(in crate::view) primary_range: DiffWrapByteRange,
    pub(in crate::view) secondary_range: DiffWrapByteRange,
}

impl DiffTextWrapSlice {
    fn is_last_for_region(self, region: DiffTextRegion) -> bool {
        match region {
            DiffTextRegion::Inline | DiffTextRegion::SplitLeft => self.primary_is_last,
            DiffTextRegion::SplitRight => self.secondary_is_last,
        }
    }

    pub(in crate::view) fn range_for_region(self, region: DiffTextRegion) -> Range<usize> {
        match region {
            DiffTextRegion::Inline | DiffTextRegion::SplitLeft => self.primary_range.range(),
            DiffTextRegion::SplitRight => self.secondary_range.range(),
        }
    }
}

fn hash_shared_string(hasher: &mut FxHasher, text: &SharedString) {
    text.as_ref().hash(hasher);
}

fn row_bg_fill_bounds(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        bounds.origin,
        size(
            bounds.size.width,
            bounds.size.height + px(DIFF_ROW_BACKGROUND_OVERDRAW_PX),
        ),
    )
}

/// One integer id per (row, revision) instead of a `NamedChild` carrying a
/// freshly formatted hex `String` (an allocation plus an `Arc` per visible
/// row per frame). The identity still changes exactly when the revision does.
fn diff_row_canvas_id(name: &'static str, visible_ix: usize, revision: u64) -> gpui::ElementId {
    let mut hasher = FxHasher::default();
    visible_ix.hash(&mut hasher);
    revision.hash(&mut hasher);
    (name, hasher.finish()).into()
}

#[derive(Clone, Copy)]
pub(super) struct DiffRowColors {
    pub(super) bg: gpui::Rgba,
    pub(super) fg: gpui::Rgba,
    /// The line numbers.
    pub(super) gutter: gpui::Rgba,
    /// The line-number cells, where the row tints them.
    pub(super) gutter_bg: Option<gpui::Rgba>,
    pub(super) bar: Option<gpui::Rgba>,
}

impl DiffRowColors {
    fn hash_into(self, hasher: &mut FxHasher) {
        hash_rgba(hasher, self.bg);
        hash_rgba(hasher, self.fg);
        hash_rgba(hasher, self.gutter);
        for color in [self.gutter_bg, self.bar] {
            color.is_some().hash(hasher);
            if let Some(color) = color {
                hash_rgba(hasher, color);
            }
        }
    }
}

/// What one side of a row shows.
#[derive(Clone, Copy)]
pub(super) enum DiffRowSurface {
    Line(DiffRowColors),
    /// The side of a split row that has no line.
    Filler,
}

impl DiffRowSurface {
    fn hash_into(self, hasher: &mut FxHasher) {
        match self {
            Self::Line(colors) => colors.hash_into(hasher),
            Self::Filler => true.hash(hasher),
        }
    }

    /// The opaque fill under the row's content.
    fn background(self, theme: AppTheme) -> gpui::Rgba {
        match self {
            Self::Line(colors) => colors.bg,
            Self::Filler => diff_filler_background(theme),
        }
    }

    fn foreground(self, theme: AppTheme) -> gpui::Rgba {
        match self {
            Self::Line(colors) => colors.fg,
            Self::Filler => theme.colors.editor.foreground,
        }
    }

    /// The outline of the focused row. A tinted row's focused fill is too
    /// close to its tint to find alone, so its outline takes the colour of
    /// its line numbers; any other row keeps a quiet edge in its own fill.
    pub(super) fn focus_outline(self, theme: AppTheme) -> gpui::Rgba {
        match self {
            Self::Line(colors) if colors.gutter_bg.is_some() => colors.gutter,
            Self::Line(_) | Self::Filler => with_alpha(
                self.background(theme),
                if theme.is_dark { 0.72 } else { 0.56 },
            ),
        }
    }

    /// What the stage button is drawn on: the line-number cells wherever
    /// they are shown.
    fn stage_background(self, theme: AppTheme, cells: LineNumberCells) -> gpui::Rgba {
        match self {
            Self::Line(colors) if cells != LineNumberCells::Hidden => {
                colors.gutter_bg.unwrap_or(colors.bg)
            }
            Self::Line(_) | Self::Filler => self.background(theme),
        }
    }

    /// Paints what lies under the row's text and numbers: a line's fill, its
    /// line-number cells `cells_width` wide and its edge bar, or the filler.
    fn paint(
        self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        cells_width: Pixels,
        visible_ix: usize,
        theme: AppTheme,
        ui_scale_percent: u32,
    ) {
        let colors = match self {
            Self::Line(colors) => colors,
            Self::Filler => {
                return paint_row_filler(window, bounds, visible_ix, theme, ui_scale_percent);
            }
        };
        window.paint_quad(PaintQuad::new(row_bg_fill_bounds(bounds)).background(colors.bg));
        if let Some(color) = colors.gutter_bg {
            let cells = Bounds::new(bounds.origin, size(cells_width, bounds.size.height));
            window.paint_quad(PaintQuad::new(row_bg_fill_bounds(cells)).background(color));
        }
        if let Some(color) = colors.bar {
            paint_edge_bar(window, bounds, color, ui_scale_percent);
        }
    }
}

fn diff_filler_background(theme: AppTheme) -> gpui::Rgba {
    crate::theme::composite_over(
        theme.colors.editor.background,
        theme.colors.editor.diff_filler_background,
    )
}

fn paint_row_background(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    background: gpui::Rgba,
    bar: Option<gpui::Rgba>,
    scale: u32,
) {
    window.paint_quad(PaintQuad::new(row_bg_fill_bounds(bounds)).background(background));
    if let Some(color) = bar {
        paint_edge_bar(window, bounds, color, scale);
    }
}

/// The bar on a row's left edge.
fn paint_edge_bar(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    color: gpui::Rgba,
    ui_scale_percent: u32,
) {
    let bar = Bounds::new(
        bounds.origin,
        size(diff_change_bar_width(ui_scale_percent), bounds.size.height),
    );
    window.paint_quad(PaintQuad::new(bar).background(color));
}

/// The hatch of row `visible_ix`: its pitch in device pixels, and how far
/// above the row a stripe lattice shared by every row of the pane starts.
/// The pitch is whole device pixels, so rows snapped to the pixel grid keep
/// their lines joined.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FillerHatch {
    pitch: f32,
    line: f32,
    lead: f32,
}

impl FillerHatch {
    fn for_row(visible_ix: usize, row_height: Pixels, ui_scale_percent: u32, scale: f32) -> Self {
        // Both are measured across the stripes, which run at 45 degrees.
        let across = std::f32::consts::SQRT_2 * ui_scale_percent as f32 / 100.0 * scale;
        let pitch = (DIFF_FILLER_HATCH_PERIOD_PX * across).round().max(2.0);
        let row_top = visible_ix as f64 * f64::from(f32::from(row_height) * scale);
        Self {
            pitch,
            line: DIFF_FILLER_HATCH_LINE_PX * across,
            lead: (row_top % f64::from(pitch)) as f32,
        }
    }
}

/// A side with no line: the filler fill under diagonal hatch lines that
/// continue from one row into the next.
fn paint_row_filler(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    visible_ix: usize,
    theme: AppTheme,
    ui_scale_percent: u32,
) {
    let fill = row_bg_fill_bounds(bounds);
    window.paint_quad(PaintQuad::new(fill).background(diff_filler_background(theme)));
    let scale = window.scale_factor();
    let hatch = FillerHatch::for_row(visible_ix, bounds.size.height, ui_scale_percent, scale);
    let lead = px(hatch.lead / scale);
    let lattice = Bounds::new(
        point(bounds.left(), bounds.top() - lead),
        size(fill.size.width, fill.size.height + lead),
    );
    // The renderer measures the stripes in device pixels from the quad's origin.
    let stripes = gpui::pattern_slash(
        theme.colors.editor.diff_filler_hatch,
        hatch.line,
        hatch.pitch - hatch.line,
    );
    let mask = gpui::ContentMask {
        bounds: fill,
        ..Default::default()
    };
    window.with_content_mask(Some(mask), |window| {
        window.paint_quad(PaintQuad::new(lattice).background(stripes));
    });
}

#[derive(Clone, Copy, Debug, Hash)]
pub(super) struct DiffLineNumbers {
    pub(super) cells: LineNumberCells,
    pub(super) old: Option<u32>,
    pub(super) new: Option<u32>,
}

impl DiffLineNumbers {
    fn labels(self) -> [Option<u32>; 2] {
        match self.cells {
            LineNumberCells::Hidden => [None, None],
            LineNumberCells::One => [self.new.or(self.old), None],
            LineNumberCells::Both => [self.old, self.new],
        }
    }
}

fn diff_row_canvas_revision_key(
    numbers: DiffLineNumbers,
    surface: DiffRowSurface,
    word_fills: &[DiffWordFill],
    text_hash: u64,
    highlights_hash: u64,
) -> u64 {
    let mut hasher = FxHasher::default();
    numbers.hash(&mut hasher);
    surface.hash_into(&mut hasher);
    for fill in word_fills {
        fill.range.hash(&mut hasher);
        hash_rgba(&mut hasher, fill.color);
    }
    text_hash.hash(&mut hasher);
    highlights_hash.hash(&mut hasher);
    hasher.finish()
}

/// A changed or moved word's fill under a row's text. `range` counts the
/// line as displayed, with tabs expanded.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct DiffWordFill {
    pub(in crate::view) range: Range<usize>,
    pub(in crate::view) color: gpui::Rgba,
}

/// The least row tint left between two fills on a line, so unchanged text
/// between two changed words never reads as changed.
const DIFF_WORD_FILL_MIN_GAP_PX: f32 = 1.0;

/// Where a changed word's fill goes for a word spanning `x` of a row's
/// text: wider than the word by `pads` on its left and right, and inset so
/// the row tint shows above and below it. The text itself does not move.
fn word_fill_bounds(
    text_bounds: Bounds<Pixels>,
    x: Range<Pixels>,
    (left, right): (Pixels, Pixels),
) -> Option<Bounds<Pixels>> {
    if x.end <= x.start {
        return None;
    }
    let inset = text_bounds.size.height * DIFF_WORD_FILL_INSET_RATIO;
    Some(Bounds::from_corners(
        point(
            text_bounds.left() + x.start - left,
            text_bounds.top() + inset,
        ),
        point(
            text_bounds.left() + x.end + right,
            text_bounds.bottom() - inset,
        ),
    ))
}

/// The space each of a line's fills takes on its left and right: the full
/// padding, or less where the next fill is too close for both to have it.
fn word_fill_pads(words: &[Range<Pixels>], ui_scale_percent: u32) -> Vec<(Pixels, Pixels)> {
    let pad = diff_word_fill_padding(ui_scale_percent);
    let gap = diff_scaled_px(DIFF_WORD_FILL_MIN_GAP_PX, ui_scale_percent);
    let facing = |space: Pixels| ((space - gap) / 2.0).clamp(px(0.0), pad);
    (0..words.len())
        .map(|ix| {
            let before = ix
                .checked_sub(1)
                .map(|prev| words[ix].start - words[prev].end);
            let after = words.get(ix + 1).map(|next| next.start - words[ix].end);
            (before.map_or(pad, facing), after.map_or(pad, facing))
        })
        .collect()
}

/// Paints a visual line's fills, given in order with where each word lies.
fn paint_word_fills(
    window: &mut Window,
    text_bounds: Bounds<Pixels>,
    words: &[Range<Pixels>],
    fills: &[DiffWordFill],
    ui_scale_percent: u32,
) {
    let radius = diff_scaled_px(DIFF_WORD_FILL_RADIUS_PX, ui_scale_percent);
    let pads = word_fill_pads(words, ui_scale_percent);
    for ((word, pads), fill) in words.iter().zip(pads).zip(fills) {
        if let Some(bounds) = word_fill_bounds(text_bounds, word.clone(), pads) {
            window.paint_quad(
                PaintQuad::new(bounds)
                    .corner_radii(radius)
                    .background(fill.color),
            );
        }
    }
}

fn diff_word_fill_padding(ui_scale_percent: u32) -> Pixels {
    diff_scaled_px(DIFF_WORD_FILL_PADDING_PX, ui_scale_percent)
}

/// The layer a row's text is painted in: its text bounds, widened by the
/// space a fill takes beside a word at either end of them.
fn text_layer_bounds(text_bounds: Bounds<Pixels>, ui_scale_percent: u32) -> Bounds<Pixels> {
    let pad = diff_word_fill_padding(ui_scale_percent);
    Bounds::from_corners(
        point(text_bounds.left() - pad, text_bounds.top()),
        point(text_bounds.right() + pad, text_bounds.bottom()),
    )
}

/// The parts of a line's fills on the visual line showing `visual` of it,
/// counted from that visual line's start: a wrapped word gets one fill per
/// visual line.
fn word_fills_in_visual_line(
    fills: &[DiffWordFill],
    visual: &Range<usize>,
) -> smallvec::SmallVec<DiffWordFill, 4> {
    fills
        .iter()
        .filter_map(|fill| {
            let start = fill.range.start.max(visual.start);
            let end = fill.range.end.min(visual.end);
            (start < end).then(|| DiffWordFill {
                range: start - visual.start..end - visual.start,
                color: fill.color,
            })
        })
        .collect()
}

/// One fill per run of touching `ranges`, which are ascending raw byte
/// ranges of `text`.
pub(super) fn diff_word_fills(
    tab_width: usize,
    text: &gitcomet_core::file_diff::FileDiffLineText,
    ranges: &[Range<usize>],
    color: gpui::Rgba,
    fills: &mut Vec<DiffWordFill>,
) {
    if ranges.is_empty() {
        return;
    }
    // A streamed line has no tabs, and is not loaded to find that out.
    let tabbed = (!is_streamable_diff_text(text))
        .then(|| text.as_ref())
        .filter(|line| line.contains('\t'));
    let mut display =
        tabbed.map(|line| crate::view::tab_width::DisplayOffsets::new(tab_width, line));
    let first = fills.len();
    for range in ranges {
        let range = match &mut display {
            Some(display) => display.at(range.start)..display.at(range.end),
            None => range.clone(),
        };
        if range.is_empty() {
            continue;
        }
        match fills[first..].last_mut() {
            Some(last) if last.range.end >= range.start => {
                last.range.end = last.range.end.max(range.end);
            }
            _ => fills.push(DiffWordFill { range, color }),
        }
    }
}

fn semantic_diff_row_bg(theme: AppTheme, bg: gpui::Rgba) -> Option<gpui::Rgba> {
    (bg != theme.colors.surface.canvas).then_some(bg)
}

/// Marks a row of the change block F2/F3 landed on: the accent bar the
/// conflict resolver puts on its active conflict, plus an outline in the
/// change's colour that the block's first and last rows close. `left..right`
/// is the column; both edges are pinned to the visible area so horizontal
/// scrolling keeps the marks in view.
#[allow(clippy::too_many_arguments)]
fn paint_focused_change_block_marks(
    window: &mut Window,
    row_bounds: Bounds<Pixels>,
    left: Pixels,
    right: Pixels,
    row: FocusedChangeBlockRow,
    outline: Option<DiffChangeSide>,
    theme: AppTheme,
    ui_scale_percent: u32,
) {
    let clip = window.content_mask().bounds;
    let left = left.max(clip.left());
    let right = right.min(clip.right());
    if right <= left {
        return;
    }
    let top = row_bounds.top();
    let height = row_bounds.size.height;
    // Overdrawn like the row fill so stacked rows join, but not past the block.
    let run_height = if row.bottom {
        height
    } else {
        height + px(DIFF_ROW_BACKGROUND_OVERDRAW_PX)
    };

    if let Some(side) = outline {
        let color = match side {
            DiffChangeSide::Removed => theme.colors.diff.removed.foreground,
            DiffChangeSide::Added => theme.colors.diff.added.foreground,
        };
        let line_w = diff_scaled_px(FOCUSED_CHANGE_BLOCK_OUTLINE_WIDTH_PX, ui_scale_percent);
        let width = right - left;
        window.paint_quad(
            PaintQuad::new(Bounds::new(
                point(right - line_w, top),
                size(line_w, run_height),
            ))
            .background(color),
        );
        if row.top {
            window.paint_quad(
                PaintQuad::new(Bounds::new(point(left, top), size(width, line_w)))
                    .background(color),
            );
        }
        if row.bottom {
            window.paint_quad(
                PaintQuad::new(Bounds::new(
                    point(left, top + height - line_w),
                    size(width, line_w),
                ))
                .background(color),
            );
        }
    }

    // The bar is the outline's left edge, painted last so it caps the corners.
    window.paint_quad(
        PaintQuad::new(Bounds::new(
            point(left, top),
            size(
                diff_scaled_px(DIFF_CHANGE_BAR_WIDTH_PX, ui_scale_percent),
                run_height,
            ),
        ))
        .background(theme.colors.accent.foreground),
    );
}

/// One column of one row painting the focused change block's marks.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct FocusedChangeBlockPaint {
    pub(in crate::view) visible_ix: usize,
    pub(in crate::view) region: DiffTextRegion,
    pub(in crate::view) outline: Option<DiffChangeSide>,
    pub(in crate::view) top: bool,
    pub(in crate::view) bottom: bool,
}

#[cfg(test)]
thread_local! {
    static FOCUSED_CHANGE_BLOCK_PAINT_LOG: RefCell<Vec<FocusedChangeBlockPaint>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record_focused_change_block_for_tests(
    visible_ix: usize,
    region: DiffTextRegion,
    row: FocusedChangeBlockRow,
    outline: Option<DiffChangeSide>,
) {
    FOCUSED_CHANGE_BLOCK_PAINT_LOG.with(|log| {
        log.borrow_mut().push(FocusedChangeBlockPaint {
            visible_ix,
            region,
            outline,
            top: row.top,
            bottom: row.bottom,
        })
    });
}

#[cfg(test)]
pub(in crate::view) fn clear_focused_change_block_paint_log_for_tests() {
    FOCUSED_CHANGE_BLOCK_PAINT_LOG.with(|log| log.borrow_mut().clear());
}

/// Focused change block marks painted since the last clear.
#[cfg(test)]
pub(in crate::view) fn focused_change_block_paint_log_for_tests() -> Vec<FocusedChangeBlockPaint> {
    FOCUSED_CHANGE_BLOCK_PAINT_LOG.with(|log| log.borrow().clone())
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct DiffPaintRecord {
    pub(in crate::view) visible_ix: usize,
    pub(in crate::view) region: DiffTextRegion,
    pub(in crate::view) text: SharedString,
    pub(in crate::view) highlights: Vec<(Range<usize>, Option<gpui::Hsla>, Option<gpui::Hsla>)>,
    pub(in crate::view) row_bg: Option<gpui::Rgba>,
    /// Local offset ranges and colours of the changed-word fills.
    pub(in crate::view) word_fills: Vec<(Range<usize>, gpui::Rgba)>,
    /// Local offset ranges the matching-pair quad was painted for. Recorded as
    /// ranges rather than x coordinates: `#[gpui::test]` shapes on a
    /// `NoopTextSystem`, so a painted x proves nothing about which character
    /// it covered.
    pub(in crate::view) pair_quads: Vec<Range<usize>>,
    /// Local offset ranges the occurrence quads were painted for.
    pub(in crate::view) occurrence_quads: Vec<Range<usize>>,
}

#[cfg(test)]
thread_local! {
    static DIFF_PAINT_LOG: RefCell<Vec<DiffPaintRecord>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record_diff_paint_for_tests(
    visible_ix: usize,
    region: DiffTextRegion,
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    row_bg: Option<gpui::Rgba>,
    word_fills: &[DiffWordFill],
    pair_quads: &[Range<usize>],
    occurrence_quads: &[Range<usize>],
) {
    DIFF_PAINT_LOG.with(|log| {
        log.borrow_mut().push(DiffPaintRecord {
            visible_ix,
            region,
            text: text.clone(),
            highlights: highlights
                .iter()
                .map(|(range, style)| (range.clone(), style.color, style.background_color))
                .collect(),
            row_bg,
            word_fills: word_fills
                .iter()
                .map(|fill| (fill.range.clone(), fill.color))
                .collect(),
            pair_quads: pair_quads.to_vec(),
            occurrence_quads: occurrence_quads.to_vec(),
        });
    });
}

/// The fill, line-number cells and edge bar one side of a row painted; all
/// `None` for a filler.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct DiffRowSurfacePaint {
    pub(in crate::view) visible_ix: usize,
    pub(in crate::view) region: DiffTextRegion,
    pub(in crate::view) filler: bool,
    pub(in crate::view) bg: Option<gpui::Rgba>,
    pub(in crate::view) gutter_bg: Option<gpui::Rgba>,
    pub(in crate::view) bar: Option<gpui::Rgba>,
}

#[cfg(test)]
thread_local! {
    static DIFF_ROW_SURFACE_LOG: RefCell<Vec<DiffRowSurfacePaint>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record_diff_row_surface_for_tests(
    visible_ix: usize,
    region: DiffTextRegion,
    surface: DiffRowSurface,
) {
    let colors = match surface {
        DiffRowSurface::Line(colors) => Some(colors),
        DiffRowSurface::Filler => None,
    };
    DIFF_ROW_SURFACE_LOG.with(|log| {
        log.borrow_mut().push(DiffRowSurfacePaint {
            visible_ix,
            region,
            filler: colors.is_none(),
            bg: colors.map(|colors| colors.bg),
            gutter_bg: colors.and_then(|colors| colors.gutter_bg),
            bar: colors.and_then(|colors| colors.bar),
        })
    });
}

#[cfg(test)]
pub(in crate::view) fn clear_diff_row_surface_log_for_tests() {
    DIFF_ROW_SURFACE_LOG.with(|log| log.borrow_mut().clear());
}

#[cfg(test)]
pub(in crate::view) fn diff_row_surface_log_for_tests() -> Vec<DiffRowSurfacePaint> {
    DIFF_ROW_SURFACE_LOG.with(|log| log.borrow().clone())
}

#[cfg(test)]
pub(in crate::view) fn clear_diff_paint_log_for_tests() {
    DIFF_PAINT_LOG.with(|log| log.borrow_mut().clear());
}

#[cfg(test)]
pub(in crate::view) fn diff_paint_log_for_tests() -> Vec<DiffPaintRecord> {
    DIFF_PAINT_LOG.with(|log| log.borrow().clone())
}

pub(in crate::view) fn is_streamable_diff_text(
    text: &gitcomet_core::file_diff::FileDiffLineText,
) -> bool {
    text.len() >= STREAMED_DIFF_TEXT_MIN_BYTES && !text.has_tabs_without_loading()
}

pub(in crate::view) fn whitespace_visible_diff_offset_map(
    tab_width: usize,
    text: &str,
    append_eol_marker: bool,
) -> DiffTextOffsetMap {
    let source_len = crate::view::diff_utils::diff_text_display_len(tab_width, text);
    let mut display_len = text.chars().map(whitespace_marker_len).sum::<usize>();
    let append_synthetic_eol = append_eol_marker && !text.ends_with('\n');
    if append_synthetic_eol {
        display_len = display_len.saturating_add('\u{21B5}'.len_utf8());
    }

    let mut display_to_source = vec![0usize; display_len.saturating_add(1)];
    let mut source_to_display = vec![0usize; source_len.saturating_add(1)];
    let mut source = 0usize;
    let mut display = 0usize;
    let mut column = 0usize;

    for ch in text.chars() {
        let source_start = source;
        let display_start = display;
        source = source.saturating_add(crate::view::tab_width::char_expanded_len(
            tab_width, ch, column,
        ));
        column += crate::view::tab_width::char_columns(tab_width, ch, column);
        display = display.saturating_add(whitespace_marker_len(ch));

        if let Some(slot) = display_to_source.get_mut(display_start) {
            *slot = source_start;
        }
        for slot in display_to_source
            .iter_mut()
            .take(display.saturating_add(1))
            .skip(display_start.saturating_add(1))
        {
            *slot = source;
        }

        if let Some(slot) = source_to_display.get_mut(source_start) {
            *slot = display_start;
        }
        for slot in source_to_display
            .iter_mut()
            .take(source.saturating_add(1))
            .skip(source_start.saturating_add(1))
        {
            *slot = display;
        }
    }

    if append_synthetic_eol {
        let display_start = display;
        display = display.saturating_add('\u{21B5}'.len_utf8());
        if let Some(slot) = display_to_source.get_mut(display_start) {
            *slot = source;
        }
        for slot in display_to_source
            .iter_mut()
            .take(display.saturating_add(1))
            .skip(display_start.saturating_add(1))
        {
            *slot = source;
        }
    }

    DiffTextOffsetMap {
        display_to_source: Arc::from(display_to_source),
        source_to_display: Arc::from(source_to_display),
    }
}

/// A visible line occupies one canvas in either layout. Split passes one
/// column at a time, with its own line number, text region and scroll offset.
pub(super) struct DiffLineCanvas {
    pub(super) tab_width: usize,
    pub(super) theme: AppTheme,
    pub(super) ui_scale_percent: u32,
    pub(super) region: DiffTextRegion,
    pub(super) visible_ix: usize,
    pub(super) selected: bool,
    pub(super) numbers: DiffLineNumbers,
    pub(super) surface: DiffRowSurface,
    pub(super) word_fills: Arc<[DiffWordFill]>,
    pub(super) streamed_spec: Option<StreamedDiffTextPaintSpec>,
    pub(super) reveal_whitespace_chars: bool,
    pub(super) wrap: Option<DiffTextWrapSlice>,
}

impl DiffLineCanvas {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn element(
        self,
        view: Entity<DiffRenderer>,
        min_width: Pixels,
        styled: Option<&CachedDiffStyledText>,
        raw_text: Option<&gitcomet_core::file_diff::FileDiffLineText>,
        annotation_width: Pixels,
        line_end_views: bool,
        blame: Option<RowBlamePaint>,
        annot_hover: Option<(usize, AnnotArea)>,
        stage: Option<StageGutterSpec>,
        stage_hover: Option<DiffStageHover>,
    ) -> AnyElement {
        let Self {
            theme,
            ui_scale_percent,
            region,
            visible_ix,
            numbers,
            ..
        } = self;
        let payload = diff_text_paint_payload(
            self.tab_width,
            styled,
            self.streamed_spec.as_ref(),
            raw_text,
            self.reveal_whitespace_chars,
            region,
            self.wrap,
        );
        let revision = diff_row_canvas_revision_key(
            numbers,
            self.surface,
            &self.word_fills,
            payload.text_hash,
            payload.highlights_hash,
        );
        let row_hover = annot_hover.and_then(|(ix, area)| (ix == visible_ix).then_some(area));
        let revision = mix_blame_revision(revision, annotation_width, row_hover, blame.as_ref());
        let revision = mix_stage_gutter_revision(revision, stage, stage_hover, visible_ix);
        let id = match region {
            DiffTextRegion::Inline => "diff_row_canvas_inline",
            DiffTextRegion::SplitLeft => "diff_row_canvas_file_split_left",
            DiffTextRegion::SplitRight => "diff_row_canvas_file_split_right",
        };
        let text_end = line_end_views.then(|| {
            RowTextEnd::new(
                &view,
                region,
                &payload.text,
                &payload.highlights,
                payload.text_hash,
                payload.highlights_hash,
                self.streamed_spec.as_ref(),
                self.reveal_whitespace_chars,
                self.wrap,
                self.surface.foreground(theme),
                numbers.cells,
                ui_scale_percent,
                theme,
            )
        });

        keyed_canvas(
            diff_row_canvas_id(id, visible_ix, revision),
            move |bounds, window, cx| {
                let pad = px_2(window);
                let gutter_total = gutter_cell_total_width(
                    pad,
                    ui_scale::UiScale::from_percent(ui_scale_percent)
                        .with_appearance(theme.metrics),
                );
                let content_bounds = inset_left(bounds, annotation_width);
                let text_bounds = row_text_bounds(
                    content_bounds,
                    numbers.cells,
                    gutter_total,
                    pad,
                    ui_scale_percent,
                );
                if let Some(text_end) = &text_end {
                    text_end.place(visible_ix, text_bounds, window, cx);
                }
                // Everything but the annotation column, which owns its own clicks.
                let row_hitbox = window.insert_hitbox(content_bounds, HitboxBehavior::Normal);
                let text_hitbox = window.insert_hitbox(text_bounds, HitboxBehavior::Normal);
                let stage_gutter = build_stage_gutter(
                    window,
                    stage,
                    content_bounds.left(),
                    bounds,
                    ui_scale_percent,
                );

                DiffRowPrepaintState {
                    bounds,
                    pad,
                    gutter_total,
                    annot_w: annotation_width,
                    text_bounds,
                    row_hitbox,
                    text_hitbox,
                    blame: BlameColumn::prepaint(
                        window,
                        bounds,
                        annotation_width,
                        ui_scale_percent,
                        blame,
                    ),
                    stage_gutter,
                }
            },
            move |_, prepaint, window, cx| self.paint(view, payload, prepaint, window, cx),
        )
        .h(theme.editor_row_height(ui_scale_percent))
        .min_w(min_width)
        .w_full()
        .text_size(theme.editor_font_size(ui_scale_percent))
        .whitespace_nowrap()
        .into_any_element()
    }

    fn paint(
        self,
        view: Entity<DiffRenderer>,
        payload: streamed_text::DiffTextPaintPayload,
        prepaint: DiffRowPrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Self {
            tab_width,
            theme,
            ui_scale_percent,
            region,
            visible_ix,
            selected,
            numbers,
            surface,
            word_fills,
            streamed_spec,
            reveal_whitespace_chars,
            wrap,
        } = self;
        let bounds = prepaint.bounds;
        let line_metrics = line_metrics(window, theme);
        let y = center_text_y(bounds, line_metrics.line_height);
        let content_bounds = inset_left(bounds, prepaint.annot_w);

        surface.paint(
            window,
            content_bounds,
            numbers.cells.width(prepaint.gutter_total),
            visible_ix,
            theme,
            ui_scale_percent,
        );
        #[cfg(test)]
        record_diff_row_surface_for_tests(visible_ix, region, surface);

        if let Some(row) = view
            .read(cx)
            .diff_focused_change_block_row(visible_ix, window)
        {
            let outline = match region {
                DiffTextRegion::Inline => Some(row.inline_outline()),
                DiffTextRegion::SplitLeft => row.column_outline(true),
                DiffTextRegion::SplitRight => row.column_outline(false),
            };
            paint_focused_change_block_marks(
                window,
                prepaint.bounds,
                prepaint.bounds.left() + prepaint.annot_w,
                prepaint.bounds.right(),
                row,
                outline,
                theme,
                ui_scale_percent,
            );
            #[cfg(test)]
            record_focused_change_block_for_tests(visible_ix, region, row, outline);
        }

        let row_bg = surface.background(theme);
        // A filler has no text to point at and no numbers.
        if let DiffRowSurface::Line(colors) = surface {
            window.set_cursor_style(CursorStyle::IBeam, &prepaint.text_hitbox);
            let left = content_bounds.left();
            let color = colors.gutter;
            paint_line_numbers(numbers, left, &prepaint, y, color, line_metrics, window, cx);
        }

        let text_layer = text_layer_bounds(prepaint.text_bounds, ui_scale_percent);
        window.paint_layer(text_layer, |window| {
            paint_selectable_diff_text(
                tab_width,
                &view,
                visible_ix,
                region,
                prepaint.text_bounds,
                &payload.text,
                &payload.highlights,
                streamed_spec.as_ref(),
                semantic_diff_row_bg(theme, row_bg),
                &word_fills,
                payload.highlights_hash,
                payload.text_hash,
                payload.offset_map.as_ref(),
                reveal_whitespace_chars,
                y,
                surface.foreground(theme),
                line_metrics,
                ui_scale_percent,
                numbers.cells,
                wrap,
                theme,
                window,
                cx,
            );
        });

        let stage = paint_stage_gutter(
            prepaint.stage_gutter.as_ref(),
            visible_ix,
            theme,
            surface.stage_background(theme, numbers.cells),
            ui_scale_percent,
            &prepaint.row_hitbox,
            &view,
            window,
            cx,
        );

        let text_bounds = prepaint.text_bounds;
        let clip_bounds = window.content_mask().bounds;
        let visible_text_bounds = text_bounds.intersect(&clip_bounds);
        install_diff_row_mouse_handlers(
            window,
            &view,
            visible_ix,
            DiffRowMouseHandlers {
                row_hitbox: prepaint.row_hitbox,
                text: DiffRowTextRegion {
                    region,
                    bounds: visible_text_bounds,
                },
                stage,
            },
            cx,
        );

        if selected {
            window.paint_quad(
                gpui::PaintQuad::new(content_bounds)
                    .border_widths(1f32)
                    .border_color(surface.focus_outline(theme)),
            );
        }
        if let Some(column) = prepaint.blame {
            column.paint(theme, visible_ix, &view, window, cx);
        }
    }
}

/// The blame column for one row of the file editor's gutter.
pub(in crate::view) fn blame_gutter_row_canvas(
    theme: AppTheme,
    view: Entity<DiffRenderer>,
    ui_scale_percent: u32,
    visual_ix: usize,
    row_height: Pixels,
    annotation_width: Pixels,
    annot_hover: Option<(usize, AnnotArea)>,
    blame: Option<RowBlamePaint>,
) -> AnyElement {
    // Same revision key the diff rows build, for the same reason: GPUI keys
    // element state by id, so a canvas identified by its row index alone keeps
    // last frame's hitboxes and hover after the blame under it changes.
    let row_hover = annot_hover.and_then(|(ix, area)| (ix == visual_ix).then_some(area));
    let revision = mix_blame_revision(0, annotation_width, row_hover, blame.as_ref());
    keyed_canvas(
        diff_row_canvas_id("file_editor_blame_row_canvas", visual_ix, revision),
        move |bounds, window, _cx| {
            BlameColumn::prepaint(window, bounds, annotation_width, ui_scale_percent, blame)
        },
        move |_, column, window, cx| {
            if let Some(column) = column {
                column.paint(theme, visual_ix, &view, window, cx);
            }
        },
    )
    .w(annotation_width)
    .h(row_height)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn worktree_preview_row_canvas(
    tab_width: usize,
    theme: AppTheme,
    view: Entity<DiffRenderer>,
    ui_scale_percent: u32,
    ix: usize,
    min_width: Pixels,
    annotation_width: Pixels,
    blame: Option<RowBlamePaint>,
    bar_color: Option<gpui::Rgba>,
    line_no: SharedString,
    styled: Option<&CachedDiffStyledText>,
    streamed_spec: Option<StreamedDiffTextPaintSpec>,
    raw_text: Option<&gitcomet_core::file_diff::FileDiffLineText>,
    reveal_whitespace_chars: bool,
    wrap: Option<DiffTextWrapSlice>,
) -> AnyElement {
    let paint_payload = diff_text_paint_payload(
        tab_width,
        styled,
        streamed_spec.as_ref(),
        raw_text,
        reveal_whitespace_chars,
        DiffTextRegion::Inline,
        wrap,
    );
    let text = paint_payload.text;
    let highlights = paint_payload.highlights;
    let highlights_hash = paint_payload.highlights_hash;
    let text_hash = paint_payload.text_hash;
    let offset_map = paint_payload.offset_map;

    keyed_canvas(
        ("worktree_preview_row_canvas", ix),
        move |bounds, window, _cx| {
            let pad = px_2(window);
            let gutter_total = gutter_cell_total_width(
                pad,
                ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(theme.metrics),
            );
            let bar_w = if bar_color.is_some() {
                diff_change_bar_width(ui_scale_percent)
            } else {
                px(0.0)
            };
            // Inline annotate reserves a fixed column at the left edge of the row;
            // the content (change bar, gutter, text) is inset past it.
            let content = inset_left(bounds, annotation_width);
            let inner = Bounds::new(
                point(content.left() + bar_w, content.top()),
                size(
                    (content.size.width - bar_w).max(px(0.0)),
                    content.size.height,
                ),
            );
            let text_bounds = row_text_bounds(
                inner,
                LineNumberCells::One,
                gutter_total,
                pad,
                ui_scale_percent,
            );
            let text_hitbox = window.insert_hitbox(text_bounds, HitboxBehavior::Normal);
            WorktreePreviewRowPrepaintState {
                number_right: inner.left() + gutter_total - pad,
                text_bounds,
                text_hitbox,
                annot_w: annotation_width,
                blame: BlameColumn::prepaint(
                    window,
                    bounds,
                    annotation_width,
                    ui_scale_percent,
                    blame,
                ),
            }
        },
        move |bounds, prepaint, window, cx| {
            let gutter_style = diff_text_style(window);
            let line_metrics = line_metrics(window, theme);
            let y = center_text_y(bounds, line_metrics.line_height);

            paint_row_background(
                window,
                inset_left(bounds, prepaint.annot_w),
                theme.colors.surface.canvas,
                bar_color,
                ui_scale_percent,
            );

            window.set_cursor_style(CursorStyle::IBeam, &prepaint.text_hitbox);

            paint_gutter_text_right_aligned(
                &line_no,
                prepaint.number_right,
                y,
                theme.colors.foreground.secondary,
                line_metrics,
                &gutter_style,
                window,
                cx,
            );

            window.paint_layer(prepaint.text_bounds, |window| {
                paint_selectable_diff_text(
                    tab_width,
                    &view,
                    ix,
                    DiffTextRegion::Inline,
                    prepaint.text_bounds,
                    &text,
                    &highlights,
                    streamed_spec.as_ref(),
                    None,
                    &[],
                    highlights_hash,
                    text_hash,
                    offset_map.as_ref(),
                    reveal_whitespace_chars,
                    y,
                    theme.colors.foreground.primary,
                    line_metrics,
                    ui_scale_percent,
                    LineNumberCells::One,
                    None,
                    theme,
                    window,
                    cx,
                );
            });

            window.on_mouse_event({
                let view = view.clone();
                // The hitbox covers the same text area, but consulting it rather
                // than the bounds keeps clicks on anything painted over the
                // preview (a floating popover, a menu) from reaching this row.
                let text_hitbox = prepaint.text_hitbox.clone();
                move |event: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !text_hitbox.is_hovered(window) {
                        return;
                    }

                    if event.button == gpui::MouseButton::Left {
                        let focus = view.read(cx).diff_panel_focus_handle.clone();
                        window.focus(&focus, cx);
                        let click_count = event.click_count;
                        let position = event.position;
                        view.update(cx, |this, cx| {
                            this.handle_diff_text_mouse_down(
                                ix,
                                DiffTextRegion::Inline,
                                position,
                                click_count,
                                window,
                                cx,
                            );
                            cx.notify();
                        });
                    }
                }
            });
            if let Some(column) = prepaint.blame {
                column.paint(theme, ix, &view, window, cx);
            }
            let target = diff_canvas_click_target(&view, ix, "preview-context", cx);
            let view = view.clone();
            crate::kit::click::on_canvas_click(
                window,
                target,
                &prepaint.text_hitbox,
                gpui::MouseButton::Right,
                true,
                move |event, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_diff_editor_context_menu(
                            ix,
                            DiffTextRegion::Inline,
                            event.position(),
                            window,
                            cx,
                        );
                        cx.notify();
                    })
                },
            );
        },
    )
    .h(theme.editor_row_height(ui_scale_percent))
    .min_w(min_width + annotation_width)
    .w_full()
    .text_size(theme.editor_font_size(ui_scale_percent))
    .whitespace_nowrap()
    .into_any_element()
}

struct DiffRowPrepaintState {
    bounds: Bounds<Pixels>,
    pad: Pixels,
    gutter_total: Pixels,
    annot_w: Pixels,
    text_bounds: Bounds<Pixels>,
    row_hitbox: Hitbox,
    text_hitbox: Hitbox,
    blame: Option<BlameColumn>,
    stage_gutter: Option<StageGutterPrepaint>,
}

struct WorktreePreviewRowPrepaintState {
    /// Where the line number ends.
    number_right: Pixels,
    text_bounds: Bounds<Pixels>,
    text_hitbox: Hitbox,
    annot_w: Pixels,
    blame: Option<BlameColumn>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) struct DiffWrapMetrics {
    pub(in crate::view) tab_width: usize,
    pub(in crate::view) column: Pixels,
    pub(in crate::view) font_size: Pixels,
    font_hash: u64,
}

impl DiffWrapMetrics {
    pub(in crate::view) fn columns(self, width: Pixels) -> usize {
        ((f32::from(width) / f32::from(self.column)).floor() as usize).max(1)
    }

    #[cfg(test)]
    pub(in crate::view) fn monospace(tab_width: usize) -> Self {
        Self {
            tab_width,
            column: px(1.0),
            font_size: px(1.0),
            font_hash: 0,
        }
    }
}

pub(in crate::view) fn diff_text_wrap_metrics(
    window: &mut Window,
    editor_font_family: impl Into<gpui::SharedString>,
    editor_font_size_px: u32,
    tab_width: usize,
) -> (DiffWrapMetrics, gpui::TextRun) {
    let mut style = diff_text_style(window);
    style.font_family = editor_font_family.into();
    let font_size = crate::ui_scale::design_px_from_window(editor_font_size_px as f32, window);
    let sample = DIFF_TEXT_WRAP_WIDTH_SAMPLE;
    let run = style.to_run(sample.len());
    let width = window
        .text_system()
        .layout_line(sample, font_size, std::slice::from_ref(&run))
        .width;
    let mut hasher = FxHasher::default();
    run.font.hash(&mut hasher);
    let metrics = DiffWrapMetrics {
        tab_width,
        column: (width / sample.len() as f32).max(px(1.0)),
        font_size,
        font_hash: hasher.finish(),
    };
    (metrics, run)
}

#[cfg(test)]
pub(in crate::view) fn diff_text_wrap_char_width(
    window: &mut Window,
    editor_font_family: impl Into<gpui::SharedString>,
    editor_font_size_px: u32,
) -> Pixels {
    diff_text_wrap_metrics(window, editor_font_family, editor_font_size_px, 4)
        .0
        .column
}

fn px_2(window: &Window) -> Pixels {
    crate::ui_scale::design_px_from_window(DIFF_ROW_HORIZONTAL_PADDING_PX, window)
}

pub(in crate::view) fn diff_scaled_px(value: f32, ui_scale_percent: u32) -> Pixels {
    crate::ui_scale::design_px_from_percent(value, ui_scale_percent)
}

pub(in crate::view) fn diff_row_horizontal_padding(ui_scale_percent: u32) -> Pixels {
    diff_scaled_px(DIFF_ROW_HORIZONTAL_PADDING_PX, ui_scale_percent)
}

/// The line numbers reserved and painted before a row's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum LineNumberCells {
    Hidden,
    One,
    Both,
}

impl LineNumberCells {
    pub(in crate::view) fn single(show: bool) -> Self {
        if show { Self::One } else { Self::Hidden }
    }

    pub(in crate::view) fn width(self, cell: Pixels) -> Pixels {
        match self {
            Self::Hidden => px(0.0),
            Self::One => cell,
            Self::Both => cell * 2.0,
        }
    }

    /// The row background between the cells and the text: a wider gap
    /// after cells, which a changed row tints, than the row's own padding.
    pub(in crate::view) fn text_gap(self, ui_scale_percent: u32) -> Pixels {
        match self {
            Self::Hidden => diff_row_horizontal_padding(ui_scale_percent),
            Self::One | Self::Both => diff_scaled_px(DIFF_GUTTER_TEXT_GAP_PX, ui_scale_percent),
        }
    }

    pub(in crate::view) fn text_start(self, scale: ui_scale::UiScale) -> Pixels {
        self.width(diff_gutter_total_width(scale)) + self.text_gap(scale.percent())
    }
}

pub(super) fn diff_gutter_total_width(scale: impl Into<ui_scale::UiScale>) -> Pixels {
    let scale = scale.into();
    let ui_scale_percent = scale.percent();
    gutter_cell_total_width(diff_row_horizontal_padding(ui_scale_percent), scale)
}

/// Width of a row's edge bar. A file preview insets its content past it.
pub(in crate::view) fn diff_change_bar_width(ui_scale_percent: u32) -> Pixels {
    diff_scaled_px(DIFF_CHANGE_BAR_WIDTH_PX, ui_scale_percent)
}

fn gutter_cell_total_width(pad: Pixels, scale: impl Into<ui_scale::UiScale>) -> Pixels {
    let scale = scale.into();
    let ui_scale_percent = scale.percent();
    diff_scaled_px(
        DIFF_GUTTER_BASE_WIDTH_PX * scale.appearance.editor_font_size_px as f32 / 13.0,
        ui_scale_percent,
    ) + pad * 2.0
}

/// Shrink `bounds` from the left by `dx`, reserving that space (e.g. for the
/// annotation column). Width is clamped to zero.
fn inset_left(bounds: Bounds<Pixels>, dx: Pixels) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.left() + dx, bounds.top()),
        size((bounds.size.width - dx).max(px(0.0)), bounds.size.height),
    )
}

/// A row's text set off from its line-number `cells`, each `gutter_total`
/// wide, and from the row's right edge.
fn row_text_bounds(
    bounds: Bounds<Pixels>,
    cells: LineNumberCells,
    gutter_total: Pixels,
    pad: Pixels,
    ui_scale_percent: u32,
) -> Bounds<Pixels> {
    let inset = cells.width(gutter_total) + cells.text_gap(ui_scale_percent);
    let width = (bounds.size.width - inset - pad).max(px(0.0));
    Bounds::new(
        point(bounds.left() + inset, bounds.top()),
        size(width, bounds.size.height),
    )
}

/// A row's line numbers, each right-aligned in its cell; the cells start
/// at `left`.
#[allow(clippy::too_many_arguments)]
fn paint_line_numbers(
    numbers: DiffLineNumbers,
    left: Pixels,
    row: &DiffRowPrepaintState,
    y: Pixels,
    color: gpui::Rgba,
    metrics: LineMetrics,
    window: &mut Window,
    cx: &mut App,
) {
    let style = diff_text_style(window);
    for (ix, number) in numbers.labels().into_iter().enumerate() {
        let Some(number) = number else { continue };
        paint_gutter_text_right_aligned(
            &line_number_string(Some(number)),
            left + row.gutter_total * (ix + 1) as f32 - row.pad,
            y,
            color,
            metrics,
            &style,
            window,
            cx,
        );
    }
}

/// Paints `text` with its right edge at `right`; used for line numbers so the
/// digits hug the content edge of their gutter cell.
#[allow(clippy::too_many_arguments)]
fn paint_gutter_text_right_aligned(
    text: &SharedString,
    right: Pixels,
    y: Pixels,
    color: gpui::Rgba,
    metrics: LineMetrics,
    style: &TextStyle,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let shaped = shaped_gutter_line(text, color, metrics, style, window);
    let _ = shaped.paint(
        point(right - shaped.width, y),
        metrics.line_height,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}

fn shaped_gutter_line(
    text: &SharedString,
    color: gpui::Rgba,
    metrics: LineMetrics,
    style: &TextStyle,
    window: &mut Window,
) -> gpui::ShapedLine {
    GUTTER_TEXT_LAYOUT_CACHE
        .with(|cache| canvas_text::shaped_gutter_line(text, color, metrics, style, cache, window))
}

#[allow(clippy::too_many_arguments)]
fn paint_selectable_diff_text(
    tab_width: usize,
    view: &Entity<DiffRenderer>,
    visible_ix: usize,
    region: DiffTextRegion,
    bounds: Bounds<Pixels>,
    text: &SharedString,
    highlights: &Arc<[(Range<usize>, HighlightStyle)]>,
    streamed_spec: Option<&StreamedDiffTextPaintSpec>,
    row_bg: Option<gpui::Rgba>,
    word_fills: &[DiffWordFill],
    highlights_hash: u64,
    text_hash: u64,
    offset_map: Option<&DiffTextOffsetMap>,
    reveal_whitespace_chars: bool,
    y: Pixels,
    base_fg: gpui::Rgba,
    metrics: LineMetrics,
    ui_scale_percent: u32,
    numbers: LineNumberCells,
    wrap: Option<DiffTextWrapSlice>,
    theme: AppTheme,
    window: &mut Window,
    cx: &mut App,
) {
    let base_style = diff_text_base_style(window, base_fg);
    let row_extra = diff_row_text_extra(numbers, ui_scale_percent, theme, window);
    let streamed_spec = streamed_spec.filter(|spec| should_stream_diff_text(Some(spec)));
    let mut total_text_len = streamed_spec
        .map(|spec| streamed_drawn_len(&spec.raw_text, reveal_whitespace_chars))
        .unwrap_or_else(|| text.len());
    let source_text_len = offset_map
        .map(DiffTextOffsetMap::source_len)
        .unwrap_or(total_text_len);
    let (source_visible_ix, visual_text_range) = view
        .read(cx)
        .diff_text_visual_source_range_for_region(visible_ix, region);
    // Resolved once and shared by all three row queries below: the selection,
    // the delimiter pair and the name's other uses each need it, and its
    // non-wrapped arm re-fetches the row model to measure the row.
    let resolved_row = (source_visible_ix, visual_text_range.clone());
    let selection = view
        .read(cx)
        .diff_text_local_selection_range_in(region, resolved_row.clone());

    let mut streamed_styled = None;
    let mut streamed_slice_range = None;
    let streamed_slice_is_wrap = streamed_spec.is_some() && wrap.is_some();
    let mut streamed_visible_slice_len = 0;
    let mut paint_x = bounds.left();
    let mut hitbox_cell_width = None;
    let mut pending_prepared_syntax = false;

    let (layout_key, layout, shaped_new, required_row_w) = if let Some(spec) = streamed_spec {
        let cell_width =
            streamed_diff_text_ascii_cell_width(&base_style, metrics.font_size, window);
        let clip_bounds = window.content_mask().bounds;
        let overscan_columns = STREAMED_DIFF_TEXT_OVERSCAN_COLUMNS.max(spec.query.as_ref().len());
        let wrap_range = wrap.map(|wrap| wrap.range_for_region(region));
        let slice_range = wrap_range.unwrap_or_else(|| {
            streamed_diff_text_visible_slice_range(
                bounds,
                clip_bounds,
                // Include the indexed tail in this same read, even if metadata
                // says it is a CR. The file may have changed since indexing.
                spec.raw_text.len(),
                cell_width,
                overscan_columns,
            )
        });
        let (slice_styled, pending, resolved_slice_range) =
            build_streamed_diff_slice_styled_text(tab_width, theme, spec, &slice_range);
        let prepared = prepare_streamed_diff_slice_for_paint(
            &slice_styled,
            &resolved_slice_range,
            spec.raw_text.len(),
            total_text_len,
            reveal_whitespace_chars,
            wrap.is_none_or(|wrap| wrap.is_last_for_region(region)),
        );
        total_text_len = prepared.total_display_len;
        streamed_visible_slice_len = prepared.visible_source_len;
        let slice_styled = prepared.styled;
        let (layout_key, layout, shaped_new) = ensure_layout_cached(
            view,
            slice_styled.text_hash,
            &slice_styled.text,
            &base_style,
            base_fg,
            slice_styled.highlights.as_ref(),
            slice_styled.highlights_hash,
            metrics,
            window,
            cx,
        );
        paint_x = if streamed_slice_is_wrap {
            bounds.left()
        } else {
            bounds.left() + cell_width * resolved_slice_range.start as f32
        };
        hitbox_cell_width = Some(cell_width);
        pending_prepared_syntax = pending;
        streamed_slice_range = Some(resolved_slice_range);
        let total_text_cells =
            streamed_text_cells(total_text_len, 0..total_text_len, reveal_whitespace_chars);
        let required_row_w = (row_extra
            + cell_width * total_text_cells as f32
            + diff_scaled_px(DIFF_ROW_TEXT_TRAILING_PADDING_PX, ui_scale_percent))
        .round();
        streamed_styled = Some(slice_styled);
        (layout_key, layout, shaped_new, required_row_w)
    } else {
        let (layout_key, layout, shaped_new) = ensure_layout_cached(
            view,
            text_hash,
            text,
            &base_style,
            base_fg,
            highlights.as_ref(),
            highlights_hash,
            metrics,
            window,
            cx,
        );
        let required_row_w = (row_extra
            + layout.width
            + diff_scaled_px(DIFF_ROW_TEXT_TRAILING_PADDING_PX, ui_scale_percent))
        .round();
        (layout_key, layout, shaped_new, required_row_w)
    };

    let paint_text = streamed_styled
        .as_ref()
        .map(|styled| &styled.text)
        .unwrap_or(text);
    let paint_highlights = streamed_styled
        .as_ref()
        .map(|styled| styled.highlights.as_ref())
        .unwrap_or_else(|| highlights.as_ref());

    let pair_ranges = view
        .read(cx)
        .diff_text_local_pair_ranges_in(region, resolved_row.clone());
    let occurrence_ranges = view
        .read(cx)
        .diff_text_local_occurrence_ranges_in(region, resolved_row);
    let word_fills = word_fills_in_visual_line(word_fills, &visual_text_range);

    #[cfg(test)]
    record_diff_paint_for_tests(
        visible_ix,
        region,
        paint_text,
        paint_highlights,
        row_bg,
        &word_fills,
        &pair_ranges,
        &occurrence_ranges,
    );
    #[cfg(not(test))]
    let _ = row_bg;

    // Shared by the selection and matching-pair quads: three coordinate regimes
    // (streamed monospace, tab-expanded via the offset map, and plain shaped
    // text) that both must agree on, so neither gets its own copy.
    let x_range_for_local = |r: &Range<usize>| -> (Pixels, Pixels) {
        if let Some(cell_width) = hitbox_cell_width {
            let (start, end) = if streamed_slice_is_wrap {
                (
                    r.start.min(streamed_visible_slice_len),
                    r.end.min(streamed_visible_slice_len),
                )
            } else {
                let start = streamed_slice_range
                    .as_ref()
                    .map(|slice_range| r.start.max(slice_range.start))
                    .unwrap_or(r.start)
                    .min(total_text_len);
                let end = streamed_slice_range
                    .as_ref()
                    .map(|slice_range| r.end.min(slice_range.end))
                    .unwrap_or(r.end)
                    .min(total_text_len);
                (start, end)
            };
            (cell_width * start as f32, cell_width * end as f32)
        } else if let Some(offset_map) = offset_map {
            let start = offset_map.display_offset_for_source(r.start.min(source_text_len));
            let end = offset_map.display_offset_for_source(r.end.min(source_text_len));
            (layout.x_for_index(start), layout.x_for_index(end))
        } else {
            (
                layout.x_for_index(r.start.min(total_text_len)),
                layout.x_for_index(r.end.min(total_text_len)),
            )
        }
    };
    let paint_row_quad = |x0: Pixels, x1: Pixels, color: gpui::Rgba, window: &mut Window| {
        if x1 > x0 {
            window.paint_quad(
                PaintQuad::new(Bounds::from_corners(
                    point(bounds.left() + x0, bounds.top()),
                    point(bounds.left() + x1, bounds.bottom()),
                ))
                .background(color),
            );
        }
    };

    // Changed words lie under everything but the row tint.
    let words = word_fills.iter().map(|fill| x_range_for_local(&fill.range));
    let words: Vec<_> = words.map(|(x0, x1)| x0..x1).collect();
    paint_word_fills(window, bounds, &words, &word_fills, ui_scale_percent);

    // Styled run backgrounds (including rendered Markdown's inline-code wash)
    // go below interactive overlays. Painting them after selection would mask
    // that part of the selection completely; this order intentionally blends
    // the translucent selection with the run background instead.
    if !paint_text.is_empty() && !paint_highlights.is_empty() {
        let _ = layout.paint_background(
            point(paint_x, y),
            metrics.line_height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    // Occurrences go down first, then the pair, then the selection. One click
    // produces both a pair and a set of occurrences, and the clicked name is in
    // both: painting the pair second means the delimiters stay legible where
    // the two overlap.
    if !occurrence_ranges.is_empty() {
        let color = view.read(cx).diff_text_occurrence_color();
        for range in &occurrence_ranges {
            let (x0, x1) = x_range_for_local(range);
            paint_row_quad(x0, x1, color, window);
        }
    }

    if !pair_ranges.is_empty() {
        let color = view.read(cx).diff_text_pair_match_color();
        for range in &pair_ranges {
            let (x0, x1) = x_range_for_local(range);
            paint_row_quad(x0, x1, color, window);
        }
    }

    if let Some(r) = selection {
        let (x0, x1) = x_range_for_local(&r);
        let color = view.read(cx).diff_text_selection_color();
        paint_row_quad(x0, x1, color, window);
    }

    let hitbox = DiffTextHitbox {
        atomic: false,
        bounds,
        layout_key,
        source_visible_ix,
        text_start_offset: if streamed_slice_is_wrap {
            streamed_slice_range
                .as_ref()
                .map(|range| range.start)
                .unwrap_or(visual_text_range.start)
        } else {
            visual_text_range.start
        },
        text_len: if streamed_slice_is_wrap {
            streamed_visible_slice_len
        } else if let Some(offset_map) = offset_map {
            offset_map.display_len()
        } else {
            total_text_len
        },
        offset_map: offset_map.cloned(),
        painted_text: paint_text.clone(),
        streamed_ascii_monospace_cell_width: hitbox_cell_width,
        wrapped: None,
        cells: Vec::new(),
    };

    view.update(cx, |this, cx| {
        this.set_diff_text_hitbox(visible_ix, region, hitbox);
        this.touch_diff_text_layout_cache(layout_key, shaped_new);
        if pending_prepared_syntax {
            this.ensure_prepared_syntax_chunk_poll(cx);
        }
        this.record_diff_horizontal_content_width_for_column(
            horizontal_column(region),
            required_row_w,
            cx,
        );
    });

    if paint_text.is_empty() {
        return;
    }

    let _ = layout.paint(
        point(paint_x, y),
        metrics.line_height,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}

fn diff_layout_base_key(
    text_hash: u64,
    base_style: &TextStyle,
    base_fg: gpui::Rgba,
    metrics: LineMetrics,
) -> u64 {
    let mut hasher = FxHasher::default();
    text_hash.hash(&mut hasher);
    metrics.font_size.hash(&mut hasher);
    base_style.font_family.hash(&mut hasher);
    base_style.font_weight.hash(&mut hasher);
    base_fg.red.to_bits().hash(&mut hasher);
    base_fg.green.to_bits().hash(&mut hasher);
    base_fg.blue.to_bits().hash(&mut hasher);
    base_fg.alpha.to_bits().hash(&mut hasher);
    hasher.finish()
}

/// The style a row's text is shaped and painted in.
fn diff_text_base_style(window: &Window, fg: gpui::Rgba) -> TextStyle {
    let mut style = diff_text_style(window);
    style.color = fg.into_color();
    style.white_space = gpui::WhiteSpace::Nowrap;
    style.text_overflow = None;
    style
}

/// A row's width beside its text: its gutters and padding.
fn diff_row_text_extra(
    numbers: LineNumberCells,
    ui_scale_percent: u32,
    theme: AppTheme,
    window: &Window,
) -> Pixels {
    let pad = px_2(window);
    let gutter_total = gutter_cell_total_width(
        pad,
        ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(theme.metrics),
    );
    numbers.width(gutter_total) + numbers.text_gap(ui_scale_percent) + pad
}

/// The monospace cells a streamed slice of a line `len` long takes, with the
/// end-of-line mark revealed whitespace adds once the slice reaches the
/// line's end.
fn streamed_text_cells(len: usize, range: Range<usize>, reveal_whitespace: bool) -> usize {
    let ends_line = range.end >= len;
    range.len() + usize::from(reveal_whitespace && ends_line)
}

pub(in crate::view) fn horizontal_column(region: DiffTextRegion) -> DiffHorizontalScrollColumn {
    match region {
        DiffTextRegion::Inline | DiffTextRegion::SplitLeft => DiffHorizontalScrollColumn::Primary,
        DiffTextRegion::SplitRight => DiffHorizontalScrollColumn::SplitRight,
    }
}

/// What a row's canvas needs to find where its text ends, as
/// `paint_selectable_diff_text` lays it out, for hosted views after it.
struct RowTextEnd {
    view: Entity<DiffRenderer>,
    region: DiffTextRegion,
    text: SharedString,
    highlights: Arc<[(Range<usize>, HighlightStyle)]>,
    text_hash: u64,
    highlights_hash: u64,
    /// The whole line's length as drawn, when it is streamed in monospace
    /// cells: a trailing CR is drawn only while whitespace is revealed.
    streamed_len: Option<usize>,
    reveal_whitespace_chars: bool,
    wrap: Option<DiffTextWrapSlice>,
    fg: gpui::Rgba,
    numbers: LineNumberCells,
    ui_scale_percent: u32,
    theme: AppTheme,
}

impl RowTextEnd {
    #[allow(clippy::too_many_arguments)]
    fn new(
        view: &Entity<DiffRenderer>,
        region: DiffTextRegion,
        text: &SharedString,
        highlights: &Arc<[(Range<usize>, HighlightStyle)]>,
        text_hash: u64,
        highlights_hash: u64,
        streamed_spec: Option<&StreamedDiffTextPaintSpec>,
        reveal_whitespace_chars: bool,
        wrap: Option<DiffTextWrapSlice>,
        fg: gpui::Rgba,
        numbers: LineNumberCells,
        ui_scale_percent: u32,
        theme: AppTheme,
    ) -> Self {
        Self {
            view: view.clone(),
            region,
            text: text.clone(),
            highlights: highlights.clone(),
            text_hash,
            highlights_hash,
            streamed_len: streamed_spec
                .filter(|spec| should_stream_diff_text(Some(spec)))
                .map(|spec| streamed_drawn_len(&spec.raw_text, reveal_whitespace_chars)),
            reveal_whitespace_chars,
            wrap,
            fg,
            numbers,
            ui_scale_percent,
            theme,
        }
    }

    /// Finds where row `visible_ix`'s text ends if hosted views go after it,
    /// and notes how wide the row's text is, which its column's scroll range
    /// holds with them. The text is shaped as it is painted, into the same
    /// cache.
    fn place(
        &self,
        visible_ix: usize,
        text_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = &self.view;
        let Some(line_end) = view.read(cx).hosted_line_end(visible_ix, self.region) else {
            return;
        };
        let metrics = line_metrics(window, self.theme);
        let base_style = diff_text_base_style(window, self.fg);
        let (width, layout) = match self.streamed_len {
            Some(len) => {
                let cell_width =
                    streamed_diff_text_ascii_cell_width(&base_style, metrics.font_size, window);
                let range = self.wrap.map_or(0..len, |wrap| {
                    let range = wrap.range_for_region(self.region);
                    range.start.min(len)..range.end.min(len)
                });
                let include_eol = self.reveal_whitespace_chars
                    && self
                        .wrap
                        .is_none_or(|wrap| wrap.is_last_for_region(self.region));
                let cells = streamed_text_cells(len, range, include_eol);
                (cell_width * cells as f32, None)
            }
            None => {
                let (key, layout, shaped) = ensure_layout_cached(
                    view,
                    self.text_hash,
                    &self.text,
                    &base_style,
                    self.fg,
                    &self.highlights,
                    self.highlights_hash,
                    metrics,
                    window,
                    cx,
                );
                (layout.width, Some((key, shaped)))
            }
        };
        line_end.x.set(Some(text_bounds.left() + width));
        let text_width =
            diff_row_text_extra(self.numbers, self.ui_scale_percent, self.theme, window)
                + width
                + diff_scaled_px(DIFF_ROW_TEXT_TRAILING_PADDING_PX, self.ui_scale_percent);
        view.update(cx, |this, cx| {
            if let Some((key, shaped)) = layout {
                this.touch_diff_text_layout_cache(key, shaped);
            }
            this.record_hosted_line_end_text(line_end.lines, text_width, window, cx);
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn ensure_layout_cached(
    view: &Entity<DiffRenderer>,
    text_hash: u64,
    text: &SharedString,
    base_style: &TextStyle,
    base_fg: gpui::Rgba,
    highlights: &[(Range<usize>, HighlightStyle)],
    highlights_hash: u64,
    metrics: LineMetrics,
    window: &mut Window,
    cx: &mut App,
) -> (u64, gpui::ShapedLine, Option<gpui::ShapedLine>) {
    let base_key = diff_layout_base_key(text_hash, base_style, base_fg, metrics);

    let layout_key = if highlights.is_empty() {
        base_key
    } else {
        let mut hasher = FxHasher::default();
        base_key.hash(&mut hasher);
        highlights_hash.hash(&mut hasher);
        highlights.len().hash(&mut hasher);
        hasher.finish()
    };

    if let Some(entry) = view.read(cx).diff_text_layout_cache.get(&layout_key) {
        return (layout_key, entry.layout.clone(), None);
    }

    let shaped = if highlights.is_empty() {
        let run = base_style.to_run(text.len());
        window
            .text_system()
            .shape_line(text.clone(), metrics.font_size, &[run])
    } else {
        let runs = compute_runs(text.as_ref(), base_style, highlights);
        window
            .text_system()
            .shape_line(text.clone(), metrics.font_size, &runs)
    };
    (layout_key, shaped.clone(), Some(shaped))
}

#[cfg(test)]
mod tests;
