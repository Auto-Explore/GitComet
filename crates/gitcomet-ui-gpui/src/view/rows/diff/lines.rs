//! Shared line presentation for file comparisons and patch-only inputs.
use super::super::diff_text::diff_line_colors;
use super::super::{AnnotArea, DiffStageSlot, LineNumberCells, diff_canvas};
use super::blame_presentation::{BlameRenderCtx, build_row_blame_paint};
use super::headers::focused_diff_neutral_row_bg;
use super::{DiffRenderer, DiffTextRegion, SplitColumn};
use crate::theme::AppTheme;
use crate::view::CachedDiffStyledText;
use gitcomet_core::domain::{DiffArea, DiffLineKind, DiffPreviewTextSide};
use gitcomet_core::file_diff::{FileDiffRow, FileDiffRowKind};
use gpui::{AnyElement, Pixels, div, prelude::*};

/// The focused row sits inside the diff body, so it takes the diff palette's own
/// focused token rather than a tint derived from the status palette: those are
/// two different greens and reds in every theme, and deriving it here made
/// focusing a row shift its hue and left `diff.*.focused_background` with no
/// effect at all.
///
/// A context/header/hunk row belongs to no diff kind and keeps the neutral wash.
pub(super) fn focused_diff_line_bg(theme: AppTheme, kind: DiffLineKind) -> gpui::Rgba {
    let background = match kind {
        DiffLineKind::Add => theme.colors.diff.added.focused_background,
        DiffLineKind::Remove => theme.colors.diff.removed.focused_background,
        DiffLineKind::Context | DiffLineKind::Header | DiffLineKind::Hunk => {
            focused_diff_neutral_row_bg(theme)
        }
    };
    crate::theme::composite_over(theme.colors.editor.background, background)
}

#[derive(Clone, Copy)]
pub(super) enum ChangeHighlight {
    Line,
    Tokens,
    Gutter(DiffPreviewTextSide),
}

impl ChangeHighlight {
    pub(super) fn file(view: &DiffRenderer) -> Self {
        if let Some(side) = view.text_change_side() {
            Self::Gutter(side)
        } else if view.structural_diff_active() {
            Self::Tokens
        } else {
            Self::Line
        }
    }

    fn colors(
        self,
        theme: AppTheme,
        kind: DiffLineKind,
        column: Option<SplitColumn>,
        selected: bool,
        tint: Option<gpui::Rgba>,
    ) -> diff_canvas::DiffRowColors {
        let (bg, fg, gutter) = match self {
            Self::Line | Self::Tokens => diff_line_colors(theme, kind),
            Self::Gutter(_) => diff_line_colors(theme, DiffLineKind::Context),
        };
        let bg = if selected {
            let focus = match self {
                Self::Line => kind,
                Self::Tokens | Self::Gutter(_) => DiffLineKind::Context,
            };
            focused_diff_line_bg(theme, focus)
        } else {
            tint.unwrap_or(match self {
                Self::Tokens => theme.colors.editor.background,
                Self::Line | Self::Gutter(_) => bg,
            })
        };
        // A tinted row marks its change on its line numbers.
        let colors = match self {
            Self::Line => diff_line_color_set(theme, kind),
            Self::Tokens | Self::Gutter(_) => None,
        };
        // A host's tint covers its row, line-number cells included.
        let hosted = tint.is_some() && !selected;
        let bar = match (self, column) {
            (Self::Gutter(DiffPreviewTextSide::Old), Some(SplitColumn::Right))
            | (Self::Gutter(DiffPreviewTextSide::New), Some(SplitColumn::Left)) => None,
            (Self::Gutter(side), _) => Some(super::whole_file_bar_color(theme, side)),
            (Self::Line | Self::Tokens, _) => None,
        };
        diff_canvas::DiffRowColors {
            bg,
            fg,
            gutter,
            gutter_bg: colors.filter(|_| !hosted).map(|colors| {
                crate::theme::composite_over(
                    theme.colors.editor.background,
                    colors.gutter_background,
                )
            }),
            bar,
        }
    }
}

/// The colour set an added or removed line is drawn in.
fn diff_line_color_set(theme: AppTheme, kind: DiffLineKind) -> Option<crate::theme::DiffColorSet> {
    diff_line_word_kind(kind).map(|kind| theme.colors.diff.set(kind))
}

/// Which colour set a line's word fills come from.
pub(super) fn diff_line_word_kind(kind: DiffLineKind) -> Option<crate::theme::DiffColorKind> {
    match kind {
        DiffLineKind::Add => Some(crate::theme::DiffColorKind::Added),
        DiffLineKind::Remove => Some(crate::theme::DiffColorKind::Removed),
        _ => None,
    }
}

pub(super) fn diff_placeholder_row(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    ui_scale_percent: u32,
) -> AnyElement {
    div()
        .id(id)
        .h(theme.editor_row_height(ui_scale_percent))
        .px_2()
        .text_size(theme.editor_font_size(ui_scale_percent))
        .text_color(theme.colors.foreground.secondary)
        .child("")
        .into_any_element()
}

pub(super) struct DiffRowStyle {
    pub(super) tab_width: usize,
    pub(super) theme: AppTheme,
    pub(super) ui_scale_percent: u32,
    pub(super) min_width: Pixels,
    pub(super) reveal_whitespace_chars: bool,
    pub(super) numbers: LineNumberCells,
    pub(super) annotation_width: Pixels,
    pub(super) line_end_views: bool,
    pub(super) annot_hover: Option<(usize, AnnotArea)>,
    pub(super) stage_area: Option<DiffArea>,
    pub(super) stage_hover: Option<diff_canvas::DiffStageHover>,
}

/// The fills under a line's changed words, in its own colour set, and under
/// the words a line break moved, in the modified one.
pub(super) fn line_word_fills(
    theme: AppTheme,
    tab_width: usize,
    text: &gitcomet_core::file_diff::FileDiffLineText,
    changed: &[std::ops::Range<usize>],
    moved: &[std::ops::Range<usize>],
    kind: Option<crate::theme::DiffColorKind>,
) -> Vec<diff_canvas::DiffWordFill> {
    let mut fills = Vec::new();
    let washes = [
        (changed, kind),
        (moved, Some(crate::theme::DiffColorKind::Modified)),
    ];
    for (ranges, kind) in washes {
        if let Some(kind) = kind {
            let color = theme.colors.diff.set(kind).word_background;
            diff_canvas::diff_word_fills(tab_width, text, ranges, color, &mut fills);
        }
    }
    // Padding depends on the gaps between neighbouring fills of either kind.
    if !changed.is_empty() && !moved.is_empty() {
        fills.sort_unstable_by_key(|fill| fill.range.start);
    }
    fills
}

pub(super) struct DiffRowDecor<'a> {
    pub(super) tint: Option<gpui::Rgba>,
    pub(super) selected: bool,
    pub(super) highlight: ChangeHighlight,
    pub(super) word_fills: std::sync::Arc<[diff_canvas::DiffWordFill]>,
    pub(super) styled: Option<&'a CachedDiffStyledText>,
    pub(super) streamed_spec: Option<diff_canvas::StreamedDiffTextPaintSpec>,
    pub(super) wrap: Option<diff_canvas::DiffTextWrapSlice>,
}

pub(super) enum DiffRowContent<'a> {
    Line {
        column: Option<SplitColumn>,
        old: Option<u32>,
        new: Option<u32>,
        kind: DiffLineKind,
        text: &'a gitcomet_core::file_diff::FileDiffLineText,
    },
    Split {
        column: SplitColumn,
        row: &'a FileDiffRow,
        kind: FileDiffRowKind,
    },
}

impl SplitColumn {
    pub(super) fn line_kind(self, kind: FileDiffRowKind) -> DiffLineKind {
        match (self, kind) {
            (Self::Left, FileDiffRowKind::Remove | FileDiffRowKind::Modify) => DiffLineKind::Remove,
            (Self::Right, FileDiffRowKind::Add | FileDiffRowKind::Modify) => DiffLineKind::Add,
            _ => DiffLineKind::Context,
        }
    }
}

pub(super) fn line_row(
    style: &DiffRowStyle,
    visible_ix: usize,
    content: DiffRowContent<'_>,
    decor: DiffRowDecor<'_>,
    blame: Option<&mut BlameRenderCtx>,
    cx: &mut gpui::Context<DiffRenderer>,
) -> AnyElement {
    let DiffRowDecor {
        tint,
        selected,
        highlight,
        word_fills,
        styled,
        streamed_spec,
        wrap,
    } = decor;
    let (column, visual_kind, raw_text, old, new, context) = match content {
        DiffRowContent::Line {
            column,
            old,
            new,
            kind,
            text,
        } => (
            column,
            kind,
            Some(text),
            old,
            new,
            kind == DiffLineKind::Context,
        ),
        DiffRowContent::Split { column, row, kind } => (
            Some(column),
            column.line_kind(kind),
            column.text(row),
            row.old_line,
            row.new_line,
            kind == FileDiffRowKind::Context,
        ),
    };
    let row_blame =
        blame.and_then(|ctx| build_row_blame_paint(ctx, context, old, new, style.theme));
    let (region, slot) = match column {
        None => (DiffTextRegion::Inline, DiffStageSlot::Inline),
        Some(SplitColumn::Left) => (DiffTextRegion::SplitLeft, DiffStageSlot::SplitLeft),
        Some(SplitColumn::Right) => (DiffTextRegion::SplitRight, DiffStageSlot::SplitRight),
    };
    // A wrapped line carries its number and stage button only on the first row.
    let first = wrap.is_none_or(|wrap| wrap.wrap_ix == 0);
    let show = first && style.numbers != LineNumberCells::Hidden;
    let numbers = diff_canvas::DiffLineNumbers {
        cells: style.numbers,
        old: old.filter(|_| show && region != DiffTextRegion::SplitRight),
        new: new.filter(|_| show && region != DiffTextRegion::SplitLeft),
    };
    let stage = style
        .stage_area
        .filter(|_| first && matches!(visual_kind, DiffLineKind::Add | DiffLineKind::Remove))
        .map(|area| diff_canvas::StageGutterSpec {
            area,
            slot,
            kind: visual_kind,
        });
    // A split row's side with no line.
    let surface = match (column, raw_text) {
        (Some(_), None) => diff_canvas::DiffRowSurface::Filler,
        _ => diff_canvas::DiffRowSurface::Line(highlight.colors(
            style.theme,
            visual_kind,
            column,
            selected,
            tint,
        )),
    };

    diff_canvas::DiffLineCanvas {
        tab_width: style.tab_width,
        theme: style.theme,
        ui_scale_percent: style.ui_scale_percent,
        region,
        visible_ix,
        selected,
        numbers,
        surface,
        word_fills,
        streamed_spec,
        reveal_whitespace_chars: style.reveal_whitespace_chars,
        wrap,
    }
    .element(
        cx.entity(),
        style.min_width,
        styled,
        raw_text,
        style.annotation_width,
        style.line_end_views,
        row_blame,
        style.annot_hover,
        stage,
        style.stage_hover,
    )
}

#[cfg(test)]
mod tests;
