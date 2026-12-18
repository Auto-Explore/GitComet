//! Flowing renderer for the single-document markdown preview.
//!
//! The diff preview paints into a uniform (fixed row height) list, because its
//! two columns must stay row-aligned and every row carries a change bar. A
//! single document has neither requirement, so it lays out naturally instead:
//! text wraps by itself, images sit inline at the size the document asked for,
//! and the gaps around headings are compact interactive spacer elements.
//!
//! Modelled on Zed's markdown preview, which renders a whole document as one
//! element tree inside a scrolling container.
//!
//! Interaction still keys off the document's row indices. Selection, copy, hit
//! testing, and the link menu are all addressed by `(row index, region)`, so
//! handing the flowing renderer the same indices the row grid used keeps every
//! one of them working without a second code path.

mod change_offsets;
use super::history::{
    MARKDOWN_PREVIEW_BASE_FONT_PX, MARKDOWN_PREVIEW_BLOCKQUOTE_BAR_WIDTH_PX,
    MARKDOWN_PREVIEW_CONTENT_PAD_X_PX, MARKDOWN_PREVIEW_INDENT_STEP_PX,
    MARKDOWN_PREVIEW_INLINE_IMAGE_GAP_PX, MARKDOWN_PREVIEW_LIST_MARKER_GAP_PX,
    MARKDOWN_PREVIEW_LIST_MARKER_MIN_WIDTH_PX, MARKDOWN_PREVIEW_SHELL_PAD_X_PX,
};
use super::markdown_flow_text::MarkdownFlowText;
use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::ControlInteractionExt as _;
use crate::view::markdown_preview::{
    MarkdownBlock, MarkdownInlineImage, MarkdownInlineStyle, MarkdownPreviewDiff,
    MarkdownPreviewDocument, MarkdownPreviewRow, MarkdownPreviewRowKind, MarkdownTableCell,
    MarkdownTableCellPart, MarkdownTaskMarker, MarkdownTextAlign, markdown_document_blocks,
};
use crate::view::perf::{self, ViewPerfRenderLane};
use change_offsets::ChangeOffsets;
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::rc::Rc;

/// Everything the flowing renderer needs that is not in the document.
pub(in crate::view) struct MarkdownDocumentContext {
    pub(in crate::view) theme: AppTheme,
    pub(in crate::view) ui_scale_percent: u32,
    pub(in crate::view) editor_font_family: SharedString,
    /// Where relative picture sources resolve.
    pub(in crate::view) image_root: Option<crate::view::rows::MarkdownImageRoot>,
    pub(in crate::view) remote_image_access: crate::view::rows::MarkdownRemoteImageAccess,
    /// Sizes read from picture headers, so a picture that has not decoded yet
    /// still holds the box it is going to fill.
    pub(in crate::view) picture_sizes: crate::view::rows::MarkdownPreviewPictureSizes,
    /// Where the pictures a frame draws are listed, when the pane waits on
    /// their decode.
    pub(in crate::view) drawn_pictures: Option<crate::view::rows::MarkdownDrawnPictures>,
    /// Where this frame's rows and gaps are recorded for the document's
    /// pointer listeners; both sides of a split share one.
    pub(in crate::view) row_boxes: MarkdownRowBoxes,
    /// Where each sideways-scrolling block is scrolled to.
    pub(in crate::view) block_scrolls: MarkdownDocumentBlockScrolls,
    /// The block grouping of the document being rendered, kept across frames.
    pub(in crate::view) blocks: MarkdownDocumentBlockCache,
    /// How tall each top-level block (or split band) was when last drawn, so a
    /// frame builds only those near the viewport.
    pub(in crate::view) layout: MarkdownDocumentLayoutCache,
    /// Set when the preview is interactive: text selection, copy, the link
    /// menu, and the diff context menu all go through this view.
    pub(in crate::view) view: Option<crate::view::markdown_interaction::MarkdownInteraction>,
    pub(in crate::view) text_region: DiffTextRegion,
    /// Gutter colour for a wholly added or removed file, `None` otherwise.
    pub(in crate::view) change_bar_color: Option<gpui::Rgba>,
    /// Quick-search state, when the search box is open over this preview.
    pub(in crate::view) query: Option<crate::view::rows::MarkdownPreviewQuery>,
    /// A row the search cursor wants brought into view, and where to report the
    /// bounds that reveal needs. The flowing document has no fixed row height,
    /// so the offset can only be computed once the row has been laid out.
    pub(in crate::view) reveal: crate::view::rows::MarkdownPreviewRevealRequest,
    /// The container the document scrolls in, which the reveal moves.
    pub(in crate::view) scroll: Option<gpui::ScrollHandle>,
    /// Diagram heights already known, for sizing diagram blocks not yet drawn.
    pub(in crate::view) diagram_heights: crate::view::diagram_preview::block::DiagramHeights,
    /// The link under the pointer.
    pub(in crate::view) hovered_link: Option<crate::view::rows::MarkdownPreviewHoveredLink>,
    /// Whether a task checkbox click writes to the file: only a document parsed
    /// from the working-tree file itself, so its byte offsets are the disk's.
    pub(in crate::view) tasks_editable: bool,
    pub(in crate::view) disclosures: Option<crate::view::markdown_disclosures::MarkdownDisclosures>,
    /// The text starts at the container's left edge instead of the inset a
    /// document keeps: for a host that already insets what it shows.
    pub(in crate::view) flush_left: bool,
}

struct ChangeRecorder<'a> {
    offsets: &'a mut ChangeOffsets,
    record: &'a mut dyn FnMut(Pixels, Pixels, usize, u8),
}

impl ChangeRecorder<'_> {
    fn block(
        &mut self,
        item: usize,
        top: Pixels,
        bottom: Pixels,
        gap: Pixels,
        rows: Range<usize>,
        documents: &[&MarkdownPreviewDocument],
    ) {
        let mut flags = 0;
        let top = top + gap;
        let mut first = rows.start;
        for ix in rows.start..=rows.end {
            let mut change = 0;
            if ix < rows.end {
                for doc in documents {
                    if let Some(row) = doc.rows.get(ix) {
                        if row.diagram.is_some() {
                            self.offsets.record_diagram(item);
                        }
                        if !matches!(row.kind, MarkdownPreviewRowKind::Spacer) {
                            change |= crate::view::markdown_preview::scrollbar_flag_for_change_hint(
                                row.change_hint,
                            );
                        }
                    }
                }
            }
            if change != 0 {
                if flags == 0 {
                    first = ix;
                }
                flags |= change;
            } else if flags != 0 {
                let fraction = |row: usize| (row - rows.start) as f32 / rows.len() as f32;
                let start = fraction(first);
                let end = fraction(ix);
                if first != rows.start || ix != rows.end {
                    self.offsets.record_rows(first..ix, gap);
                }
                self.offsets.record(item, start..end);
                (self.record)(
                    top + (bottom - top) * start,
                    top + (bottom - top) * end,
                    first,
                    flags,
                );
                flags = 0;
            }
        }
    }
}

const BLOCK_GAP_PX: f32 = 8.0;
const HEADING_GAP_PX: f32 = 16.0;
const CODE_BLOCK_PAD_Y_PX: f32 = 6.0;
const TABLE_CELL_PAD_X_PX: f32 = 8.0;
const TABLE_CELL_PAD_Y_PX: f32 = 3.0;
const BLOCKQUOTE_CONTENT_GAP_PX: f32 = 6.0;
const DISCLOSURE_ICON_SIZE_PX: f32 = 14.0;
const DISCLOSURE_ICON_SLOT_PX: f32 = 16.0;
const DISCLOSURE_TITLE_GAP_PX: f32 = 4.0;

/// Width of the gutter marking a wholly added or removed file.
const MARKDOWN_DOCUMENT_CHANGE_BAR_WIDTH_PX: f32 = 3.0;

/// Keep flowing fenced blocks on the same neutral surface as fixed-row
/// markdown previews. Accent-backed selection colors happen to look neutral in
/// GitComet Dark, but become amber in Amber Dark and are not a code surface.
fn markdown_document_code_background(theme: AppTheme) -> gpui::Rgba {
    super::history::markdown_preview_code_background(theme)
}

/// How tall a flowing preview's top-level items — its blocks, or a split
/// diff's bands — were when last drawn.
///
/// The preview scrolls a plain container, and laying out every block of a
/// long document on every frame costs time in proportion to its length. Only
/// the items near the viewport are built; the rest stand in as two spacers of
/// their height — measured once an item has been drawn, estimated before.
#[derive(Clone, Default)]
pub(in crate::view) struct MarkdownDocumentLayoutCache(Rc<std::cell::RefCell<MarkdownItemHeights>>);

#[derive(Default)]
struct MarkdownItemHeights {
    revision: u64,
    /// The items the heights describe: the document's address and how many.
    key: (usize, usize),
    fonts: crate::bundled_fonts::FontGeneration,
    /// The width they were measured at; text re-flows at another.
    width: Option<Pixels>,
    split: Option<(Pixels, f32)>,
    items: Vec<ItemHeight>,
    change_offsets: Option<Box<ChangeOffsets>>,
    /// Where the column began in the scroll content, as last drawn.
    top: Pixels,
    /// The window's height, which sets how far past the viewport text keeps
    /// hitboxes — and so how far past it items are built.
    window_height: Pixels,
    /// The item at the top of the viewport last frame, and where it began.
    anchor: Option<(usize, Pixels)>,
}

#[derive(Clone, Copy, Default)]
struct ItemHeight {
    height: Pixels,
    measured: bool,
}

fn total_height(items: &[ItemHeight]) -> Pixels {
    items.iter().map(|item| item.height).sum()
}

impl MarkdownItemHeights {
    fn reset_measurements(&mut self, width: Option<Pixels>) {
        self.width = width;
        self.items.fill(ItemHeight::default());
        self.change_offsets = None;
    }

    fn refresh_estimates(&mut self, estimate: impl Fn(usize, Option<Pixels>) -> Pixels) {
        if let Some(offsets) = &mut self.change_offsets {
            for n in 0..offsets.diagrams.len() {
                let ix = offsets.diagrams[n];
                let item = &mut self.items[ix];
                if !item.measured {
                    let height = estimate(ix, self.width);
                    if height != item.height {
                        offsets.shift(ix, height - item.height);
                        item.height = height;
                        self.revision = self.revision.wrapping_add(1);
                    }
                }
            }
        } else {
            for (ix, item) in self.items.iter_mut().enumerate() {
                if !item.measured {
                    item.height = estimate(ix, self.width);
                }
            }
        }
    }

    fn record_height(&mut self, ix: usize, height: Pixels) -> bool {
        let Some(item) = self.items.get_mut(ix) else {
            return false;
        };
        let delta = height - item.height;
        if item.measured && delta.abs() <= px(0.5) {
            return false;
        }
        if let Some(offsets) = &mut self.change_offsets {
            offsets.shift(ix, delta);
        }
        *item = ItemHeight {
            height,
            measured: true,
        };
        true
    }
}

/// One frame's plan for a windowed column.
struct MarkdownWindow {
    key: (usize, usize),
    flow: Range<usize>,
    /// Items above the viewport that have never been drawn, laid out out of
    /// sight to learn their height without moving what is in view.
    measure: Vec<usize>,
}

impl MarkdownDocumentLayoutCache {
    fn record(
        &self,
        key: (usize, usize),
        items: impl Iterator<Item = (usize, Bounds<Pixels>)>,
        view: Option<&crate::view::markdown_interaction::MarkdownInteraction>,
        window: &mut Window,
    ) {
        let mut layout = self.0.borrow_mut();
        if layout.key != key {
            return;
        }
        let mut changed = false;
        for (ix, bounds) in items {
            if layout
                .width
                .is_none_or(|known| (known - bounds.size.width).abs() > px(0.5))
            {
                // Text re-flows at a new width, so every height taken at the
                // old one is stale.
                layout.reset_measurements(Some(bounds.size.width));
                changed = true;
            }
            changed |= layout.record_height(ix, bounds.size.height);
        }
        if changed {
            layout.revision = layout.revision.wrapping_add(1);
            drop(layout);
            // `refresh` is a no-op mid-draw; the corrected spacers show next
            // frame.
            match view.cloned() {
                Some(view) => window.on_next_frame(move |_, cx| view.notify(cx)),
                None => window.request_animation_frame(),
            }
        }
    }

    pub(in crate::view) fn forget_width(&self) {
        let mut layout = self.0.borrow_mut();
        if layout.width.is_some() {
            layout.reset_measurements(None);
            layout.revision = layout.revision.wrapping_add(1);
        }
    }

    pub(in crate::view) fn clear_change_offsets(&self) {
        self.0.borrow_mut().change_offsets = None;
    }

    pub(in crate::view) fn apply_change_offsets(
        &self,
        shift: impl FnMut(usize, Pixels, Pixels),
    ) -> bool {
        let mut layout = self.0.borrow_mut();
        let Some(offsets) = &mut layout.change_offsets else {
            return false;
        };
        offsets.apply(shift);
        true
    }

    #[cfg(test)]
    pub(in crate::view) fn record_block_height(&self, ix: usize, height: Pixels) {
        let mut layout = self.0.borrow_mut();
        if layout.record_height(ix, height) {
            layout.revision = layout.revision.wrapping_add(1);
        }
    }

    pub(in crate::view) fn revision(&self) -> u64 {
        self.0.borrow().revision
    }

    pub(in crate::view) fn clear_anchor(&self) {
        self.0.borrow_mut().anchor = None;
    }

    /// Plan a frame of `count` items identified by `key`: their heights — as
    /// last drawn, or `estimate`d — and which of them to build.
    ///
    /// Items above the viewport are never laid out in the column: the spacer
    /// above it stands for them. When that height changes because one of them
    /// was measured, the scroll offset moves by as much before this frame is
    /// laid out, so the item at the top of the viewport stays where it was —
    /// an adjustment made after layout would show, displaced, for a frame.
    fn plan(
        &self,
        key: (usize, usize),
        split: Option<(Pixels, f32)>,
        scroll: Option<&gpui::ScrollHandle>,
        target: Option<usize>,
        estimate: impl Fn(usize, Option<Pixels>) -> Pixels,
    ) -> MarkdownWindow {
        let mut inner = self.0.borrow_mut();
        let count = key.1;
        if inner.key != key {
            *inner = MarkdownItemHeights {
                revision: inner.revision.wrapping_add(1),
                key,
                items: vec![ItemHeight::default(); count],
                window_height: inner.window_height,
                ..MarkdownItemHeights::default()
            };
        }
        let fonts = crate::bundled_fonts::FontGeneration::current();
        if inner.fonts != fonts || inner.split != split {
            inner.fonts = fonts;
            inner.split = split;
            inner.revision = inner.revision.wrapping_add(1);
            let width = inner.width;
            inner.reset_measurements(width);
        }
        inner.refresh_estimates(estimate);
        let Some(scroll) = scroll else {
            return MarkdownWindow {
                key,
                flow: 0..count,
                measure: Vec::new(),
            };
        };

        // Keep last frame's top item where it was.
        if let Some((anchor, anchor_top)) = inner.anchor
            && anchor < count
        {
            let now = total_height(&inner.items[..anchor]);
            let moved = now - anchor_top;
            if moved != px(0.0) {
                let offset = scroll.offset();
                scroll.set_offset(point(offset.x, offset.y - moved));
            }
        }

        // Before its first layout the viewport has no height; a screen is a
        // fair guess, and the next frame corrects it.
        let viewport = scroll.bounds().size.height;
        let viewport = if viewport > px(0.0) {
            viewport
        } else {
            px(1200.0)
        };
        let top = -scroll.offset().y - inner.top;
        // The same reach the text keeps hitboxes for — two window heights —
        // so a drag that runs off the edge still finds the rows it heads for.
        let reach = inner.window_height.max(viewport) * 2.0;
        let (from, to) = (top - reach, top + viewport + reach);

        let mut y = px(0.0);
        let mut first = None;
        let mut anchor = None;
        let mut end = 0;
        for (ix, item) in inner.items.iter().enumerate() {
            if y >= to {
                break;
            }
            let bottom = y + item.height;
            if bottom > from && first.is_none() {
                first = Some(ix);
            }
            if bottom > top && anchor.is_none() {
                anchor = Some(ix);
            }
            end = ix + 1;
            y = bottom;
        }
        // Scrolled past the end — the content shrank under the offset — the
        // last item is still built.
        let mut anchor = anchor.unwrap_or(count.saturating_sub(1));
        let mut first = first.unwrap_or(anchor).min(anchor);
        let mut end = end.max((anchor + 1).min(count));
        // A reveal builds the item it waits on, wherever it is; its listener
        // then scrolls there.
        if let Some(target) = target.filter(|target| *target < count)
            && !(anchor..end).contains(&target)
        {
            anchor = target;
            first = target.saturating_sub(1);
            end = (target + 2).min(count);
        }
        inner.anchor = Some((anchor, total_height(&inner.items[..anchor])));
        // Items above the viewport whose height is known lay out exactly where
        // the spacer would have put them, so the run of them just above it
        // joins the column; the rest are measured out of sight.
        let mut start = anchor;
        while start > first && inner.items[start - 1].measured {
            start -= 1;
        }
        let measure = (first..start)
            .filter(|ix| !inner.items[*ix].measured)
            .collect();
        MarkdownWindow {
            key,
            flow: start..end,
            measure,
        }
    }
}

/// A windowed column: `window.flow` between spacers standing in for the other
/// items, and `window.measure` laid out invisibly beside them. Heights learnt
/// while laying them out are recorded, and drawn from the next frame.
fn windowed_column(
    context: &MarkdownDocumentContext,
    window: MarkdownWindow,
    mut render_item: impl FnMut(usize) -> AnyElement,
) -> gpui::Div {
    let key = window.key;
    let flow = window.flow;
    let (leading, trailing) = {
        let layout = context.layout.0.borrow();
        (
            total_height(&layout.items[..flow.start]),
            total_height(&layout.items[flow.end..]),
        )
    };
    let mut column = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .child(div().flex_none().w_full().h(leading));
    for ix in flow.clone() {
        column = column.child(render_item(ix));
    }
    column = column.child(div().flex_none().w_full().h(trailing));

    let cache = context.layout.clone();

    if !window.measure.is_empty() {
        let mut layer = div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .flex()
            .flex_col()
            .invisible();
        context.row_boxes.0.paused.set(true);
        for ix in &window.measure {
            layer = layer.child(render_item(*ix));
        }
        context.row_boxes.0.paused.set(false);
        let measured = window.measure;
        let cache = cache.clone();
        let view = context.view.clone();
        column = column.child(layer.on_children_prepainted(move |bounds, window, _cx| {
            cache.record(
                key,
                measured.iter().copied().zip(bounds),
                view.as_ref(),
                window,
            );
        }));
    }

    let scroll = context.scroll.clone();
    let planned_offset = scroll.as_ref().map(gpui::ScrollHandle::offset);
    let viewport_view = context.view.clone();
    let revealing = context.reveal.pending().is_some();
    let row_boxes = context.row_boxes.clone();
    column.on_children_prepainted(move |bounds, window, _cx| {
        let Some((spacer, rest)) = bounds.split_first() else {
            return;
        };
        let mut repositioned = false;
        {
            let mut layout = cache.0.borrow_mut();
            if layout.key != key {
                return;
            }
            // A reveal in this frame has already moved the offset past the
            // one this layout was placed at; the column itself has not moved.
            if let Some(scroll) = scroll.as_ref()
                && !revealing
            {
                let top = spacer.top() - scroll.bounds().top() - scroll.offset().y;
                if (layout.top - top).abs() > px(1.0) {
                    layout.anchor = None;
                    repositioned = true;
                }
                layout.top = top;
            }
            layout.window_height = window.viewport_size().height;
        }
        cache.record(
            key,
            flow.clone().zip(rest.iter().copied()),
            viewport_view.as_ref(),
            window,
        );
        {
            let mut layout = cache.0.borrow_mut();
            if let Some(offsets) = &mut layout.change_offsets
                && offsets.measure_rows(flow.clone(), rest, &row_boxes)
            {
                layout.revision = layout.revision.wrapping_add(1);
                repositioned = true;
            }
        }
        if repositioned
            || scroll
                .as_ref()
                .zip(planned_offset)
                .is_some_and(|(scroll, planned)| scroll.offset() != planned)
        {
            match viewport_view.clone() {
                Some(view) => window.on_next_frame(move |_, cx| view.notify(cx)),
                None => window.request_animation_frame(),
            }
        }
    })
}

/// A block's height before it has been drawn: its lines at the width the
/// column last had. Only the spacers and the scroll range rely on it, and
/// drawing the block replaces it.
fn estimated_block_height(
    document: &MarkdownPreviewDocument,
    block: &MarkdownBlock,
    context: &MarkdownDocumentContext,
    width: Option<Pixels>,
) -> Pixels {
    let font = f32::from(scaled(MARKDOWN_PREVIEW_BASE_FONT_PX, context));
    let line = font * 1.5;
    let width = width.map_or(900.0, f32::from).max(120.0);
    let lines = |text: &str, indent: f32| {
        let per_line = ((width - indent) / (font * 0.55)).max(20.0);
        (text.chars().count() as f32 / per_line).ceil().max(1.0)
    };
    let rows = RowRun::new(document, block.row_range());
    let listing = || {
        rows.iter().count() as f32 * line + 2.0 * f32::from(scaled(CODE_BLOCK_PAD_Y_PX, context))
    };
    let height = match block {
        MarkdownBlock::Heading { level, row_ix } => {
            let size = match level {
                1 => 22.0,
                2 => 18.0,
                3 => 16.0,
                4 => 14.5,
                _ => MARKDOWN_PREVIEW_BASE_FONT_PX,
            };
            let size = f32::from(scaled(size, context));
            let text = document
                .rows
                .get(*row_ix)
                .map_or("", |row| row.text.as_ref());
            lines(text, 0.0) * size * 1.3 + if *level <= 2 { 5.0 } else { 0.0 }
        }
        MarkdownBlock::Paragraph(row_ix) => {
            let text = document
                .rows
                .get(*row_ix)
                .map_or("", |row| row.text.as_ref());
            lines(text, 0.0) * line
        }
        MarkdownBlock::List(_) | MarkdownBlock::Blockquote(_) => rows
            .iter()
            .map(|(_, row)| {
                let list_indent = if row.indent_level > 0 {
                    list_content_indent(row.indent_level, context)
                } else {
                    px(0.0)
                };
                let quote_indent = scaled(
                    f32::from(row.blockquote_level)
                        * (MARKDOWN_PREVIEW_BLOCKQUOTE_BAR_WIDTH_PX + BLOCKQUOTE_CONTENT_GAP_PX),
                    context,
                );
                lines(&row.text, f32::from(list_indent + quote_indent)) * line
            })
            .sum(),
        MarkdownBlock::Code(_) => listing(),
        MarkdownBlock::Diagram(_) => rows
            .first()
            .and_then(|(_, row)| row.diagram.as_ref())
            .map_or(0.0, |diagram| {
                context.diagram_heights.estimate_block(
                    &diagram.key,
                    crate::ui_scale::UiScale::from_percent(context.ui_scale_percent)
                        .with_appearance(context.theme.metrics),
                    listing(),
                )
            }),
        MarkdownBlock::Table(_) => {
            rows.iter().count() as f32
                * (line + 2.0 * f32::from(scaled(TABLE_CELL_PAD_Y_PX, context)))
        }
        // The room its skeleton holds until the picture decodes.
        MarkdownBlock::Image(_) => rows
            .first()
            .and_then(|(_, row)| row.image.as_ref())
            .map_or(0.0, |image| {
                f32::from(scaled(image.reserved_height_px() as f32, context))
            }),
        MarkdownBlock::ThematicBreak(_) => 1.0,
    };
    px(height)
}

impl MarkdownDocumentContext {
    /// A context for measuring a document without drawing a view.
    pub(in crate::view) fn detached(theme: AppTheme, ui_scale_percent: u32) -> Self {
        Self {
            theme,
            ui_scale_percent,
            editor_font_family: crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY.into(),
            image_root: None,
            remote_image_access: Default::default(),
            picture_sizes: Default::default(),
            drawn_pictures: None,
            row_boxes: Default::default(),
            block_scrolls: Default::default(),
            blocks: Default::default(),
            layout: Default::default(),
            view: None,
            text_region: DiffTextRegion::Inline,
            change_bar_color: None,
            query: None,
            reveal: Default::default(),
            scroll: None,
            diagram_heights: Default::default(),
            hovered_link: None,
            tasks_editable: false,
            disclosures: None,
            flush_left: false,
        }
    }
}

impl MarkdownDocumentContext {
    pub(in crate::view) fn estimated_document_height(
        &self,
        document: &Arc<MarkdownPreviewDocument>,
        width: Pixels,
    ) -> Pixels {
        let blocks = self.blocks.blocks(document);
        self.estimated_blocks_height(document, &blocks, Some(width))
    }

    pub(in crate::view) fn measure_diff(
        &self,
        diff: &MarkdownPreviewDiff,
        width: Pixels,
        split: Option<(Pixels, f32)>,
        origin: Pixels,
        record: Option<&mut dyn FnMut(Pixels, Pixels, usize, u8)>,
    ) -> Pixels {
        self.layout.clear_change_offsets();
        if let Some(columns) = split {
            self.plan_bands(diff, columns);
        } else {
            self.plan_blocks(&diff.inline, &diff.inline_blocks, Some(width));
        }
        if let Some(record) = record {
            self.record_changes(diff, split.is_some(), origin, record);
        }
        total_height(&self.layout.0.borrow().items)
    }

    pub(in crate::view) fn record_changes(
        &self,
        diff: &MarkdownPreviewDiff,
        split: bool,
        mut top: Pixels,
        record: &mut dyn FnMut(Pixels, Pixels, usize, u8),
    ) {
        let mut layout = self.layout.0.borrow_mut();
        let mut offsets = Box::<ChangeOffsets>::default();
        let mut changes = ChangeRecorder {
            offsets: &mut offsets,
            record,
        };
        if split {
            for (ix, (band, item)) in diff.bands.iter().zip(&layout.items).enumerate() {
                changes.block(
                    ix,
                    top,
                    top + item.height,
                    self.band_gap(diff, ix),
                    band.rows.clone(),
                    &[&diff.old, &diff.new],
                );
                top += item.height;
            }
        } else {
            for (ix, (block, item)) in diff.inline_blocks.iter().zip(&layout.items).enumerate() {
                changes.block(
                    ix,
                    top,
                    top + item.height,
                    if ix == 0 {
                        px(0.)
                    } else {
                        gap_above(block, self)
                    },
                    block.row_range(),
                    &[&diff.inline],
                );
                top += item.height;
            }
        }
        layout.change_offsets = Some(offsets);
    }

    fn plan_bands(&self, diff: &MarkdownPreviewDiff, split: (Pixels, f32)) -> MarkdownWindow {
        // Bands are what a split frame builds or skips: a band never cuts a block
        // on either side, and its taller side sets its height.
        let key = (std::ptr::from_ref(diff) as usize, diff.bands.len());

        let target = self
            .reveal
            .pending()
            .and_then(|row| diff.bands.iter().position(|band| band.rows.contains(&row)));
        self.layout
            .plan(key, Some(split), self.scroll.as_ref(), target, |ix, _| {
                self.estimated_band_height(diff, ix, split)
            })
    }

    fn plan_blocks(
        &self,
        document: &MarkdownPreviewDocument,
        blocks: &[MarkdownBlock],
        estimate_width: Option<Pixels>,
    ) -> MarkdownWindow {
        let key = (std::ptr::from_ref(document) as usize, blocks.len());
        let gap = |ix: usize| {
            if ix > 0 {
                gap_above(&blocks[ix], self)
            } else {
                px(0.0)
            }
        };
        // A reveal waits on the block holding its row — or, for alignment padding,
        // the block after it.
        let target = self.reveal.pending().map(|row| {
            blocks
                .iter()
                .position(|block| row < block.row_range().end)
                .unwrap_or(blocks.len().saturating_sub(1))
        });
        self.layout
            .plan(key, None, self.scroll.as_ref(), target, |ix, width| {
                gap(ix)
                    + estimated_block_height(document, &blocks[ix], self, width.or(estimate_width))
            })
    }

    fn estimated_blocks_height(
        &self,
        document: &MarkdownPreviewDocument,
        blocks: &[MarkdownBlock],
        width: Option<Pixels>,
    ) -> Pixels {
        blocks
            .iter()
            .enumerate()
            .map(|(ix, block)| {
                let gap = if ix > 0 {
                    gap_above(block, self)
                } else {
                    px(0.0)
                };
                gap + estimated_block_height(document, block, self, width)
            })
            .sum()
    }

    fn band_gap(&self, diff: &MarkdownPreviewDiff, ix: usize) -> Pixels {
        if ix == 0 {
            return px(0.);
        }
        let band = &diff.bands[ix];
        diff.old_blocks[band.old_blocks.clone()]
            .first()
            .or_else(|| diff.new_blocks[band.new_blocks.clone()].first())
            .map_or(px(0.), |block| gap_above(block, self))
    }

    fn estimated_band_height(
        &self,
        diff: &MarkdownPreviewDiff,
        ix: usize,
        (width, ratio): (Pixels, f32),
    ) -> Pixels {
        let band = &diff.bands[ix];
        let old = &diff.old_blocks[band.old_blocks.clone()];
        let new = &diff.new_blocks[band.new_blocks.clone()];
        let gap = self.band_gap(diff, ix);
        let left = Some(width * ratio);
        let right = Some(width * (1. - ratio));
        gap + self
            .estimated_blocks_height(&diff.old, old, left)
            .max(self.estimated_blocks_height(&diff.new, new, right))
    }
}

/// The height the document reserves for its `block_ix`th block before drawing
/// it, for tests that compare it with the drawn block.
#[cfg(test)]
pub(in crate::view) fn markdown_block_estimate_for_tests(
    document: &MarkdownPreviewDocument,
    block_ix: usize,
    theme: AppTheme,
    ui_scale_percent: u32,
    cx: &mut App,
) -> f32 {
    let blocks = markdown_document_blocks(document);
    let context = MarkdownDocumentContext {
        diagram_heights: crate::view::diagram_preview::block::DiagramHeights::new(cx),
        ..MarkdownDocumentContext::detached(theme, ui_scale_percent)
    };
    f32::from(estimated_block_height(
        document,
        &blocks[block_ix],
        &context,
        None,
    ))
}

/// The gap a column opens above `block` when another block precedes it.
fn gap_above(block: &MarkdownBlock, context: &MarkdownDocumentContext) -> Pixels {
    scaled(
        if matches!(block, MarkdownBlock::Heading { .. }) {
            HEADING_GAP_PX
        } else {
            BLOCK_GAP_PX
        },
        context,
    )
}

/// Blocks the flowing renderer last grouped, and the document they describe.
///
/// Grouping depends only on the document, but this renderer runs on every
/// frame — a scroll, a hover, a cursor blink — and re-deriving it means a scan
/// of every row plus an allocation each time. Holding the document alongside
/// its blocks is what makes the identity check sound: while the cache keeps
/// that `Arc` alive, no later document can occupy the same address.
#[derive(Clone, Default)]
pub(in crate::view) struct MarkdownDocumentBlockCache(MarkdownDocumentBlockCacheSlot);

/// The cached document and its blocks, shared between the clones of a
/// [`MarkdownDocumentBlockCache`].
type MarkdownDocumentBlockCacheSlot = std::rc::Rc<
    std::cell::RefCell<
        Option<(
            Arc<MarkdownPreviewDocument>,
            std::rc::Rc<Vec<MarkdownBlock>>,
        )>,
    >,
>;

impl MarkdownDocumentBlockCache {
    fn blocks(&self, document: &Arc<MarkdownPreviewDocument>) -> std::rc::Rc<Vec<MarkdownBlock>> {
        let mut slot = self.0.borrow_mut();
        if let Some((cached, blocks)) = slot.as_ref()
            && Arc::ptr_eq(cached, document)
        {
            return std::rc::Rc::clone(blocks);
        }
        let blocks = std::rc::Rc::new(markdown_document_blocks(document));
        *slot = Some((Arc::clone(document), std::rc::Rc::clone(&blocks)));
        blocks
    }
}

/// The rows and gaps a frame laid out, recorded as they are placed: one set of
/// pointer listeners on the document finds the box under the pointer here,
/// instead of every box carrying listeners of its own.
#[derive(Clone, Default)]
pub(in crate::view) struct MarkdownRowBoxes(Rc<MarkdownRowBoxesState>);

#[derive(Default)]
struct MarkdownRowBoxesState {
    boxes: std::cell::RefCell<Vec<(Bounds<Pixels>, MarkdownBoxHit)>>,
    /// Set while the invisible measuring layer is built: its boxes lie under
    /// the visible ones and must not answer the pointer.
    paused: Cell<bool>,
}

/// What a recorded box stands for, and in which column.
#[derive(Clone, Copy)]
struct MarkdownBoxHit {
    kind: MarkdownBoxKind,
    region: DiffTextRegion,
}

#[derive(Clone, Copy)]
enum MarkdownBoxKind {
    /// A row's own box: a press selects in it, and its links follow.
    Row(usize),
    /// Room beside a row — a code block's padding — that selects as that row.
    RowPadding(usize),
    /// The gap before the block that starts at this row.
    Gap(usize),
}

impl MarkdownRowBoxes {
    fn hit_at(&self, position: Point<Pixels>) -> Option<MarkdownBoxHit> {
        self.0
            .boxes
            .borrow()
            .iter()
            .rev()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, hit)| *hit)
    }
}

/// `child`, recorded as `kind` when the document takes pointer input.
fn recorded(
    child: impl IntoElement,
    kind: MarkdownBoxKind,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    if context.view.is_none() || context.row_boxes.0.paused.get() {
        return child.into_any_element();
    }
    RecordedBox {
        hit: MarkdownBoxHit {
            kind,
            region: context.text_region,
        },
        boxes: context.row_boxes.clone(),
        child: child.into_any_element(),
    }
    .into_any_element()
}

/// A box that records where it was placed; layout and paint are its child's.
struct RecordedBox {
    hit: MarkdownBoxHit,
    boxes: MarkdownRowBoxes,
    child: AnyElement,
}

impl IntoElement for RecordedBox {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for RecordedBox {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.boxes.0.boxes.borrow_mut().push((bounds, self.hit));
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The pointer listeners of every row and gap in a document, once, on the
/// column that holds them. Each press and move finds its box among those this
/// frame recorded and does what that box's own listeners used to.
fn document_pointer_listeners(column: gpui::Div, context: &MarkdownDocumentContext) -> AnyElement {
    let Some(view) = context.view.clone() else {
        return column.into_any_element();
    };
    let boxes = context.row_boxes.clone();
    let disclosures = context.disclosures.clone();
    column
        .id("markdown_preview_document")
        .on_mouse_move({
            let (view, boxes) = (view.clone(), boxes.clone());
            let disclosures = disclosures.clone();
            move |event, _window, cx| {
                if let Some(disclosures) = &disclosures {
                    disclosures.pointer_moved(event);
                }
                let hit = boxes.hit_at(event.position);
                let row = match hit {
                    Some(MarkdownBoxHit {
                        kind: MarkdownBoxKind::Row(row),
                        region,
                    }) => Some((row, region)),
                    _ => None,
                };
                view.hover(row, event.position, event.pressed_button.is_some(), cx);
            }
        })
        .on_hover({
            let view = view.clone();
            let disclosures = disclosures.clone();
            move |hovered, _window, cx| {
                if !*hovered {
                    if let Some(disclosures) = &disclosures {
                        disclosures.cancel_click();
                    }
                    view.hover(None, point(px(0.0), px(0.0)), false, cx);
                }
            }
        })
        .on_mouse_down(gpui::MouseButton::Left, {
            let (view, boxes) = (view.clone(), boxes.clone());
            move |event, window, cx| {
                let Some(MarkdownBoxHit { kind, region }) = boxes.hit_at(event.position) else {
                    return;
                };
                // Padding and gaps own their press outright; a row's press
                // still reaches the panel.
                if !matches!(kind, MarkdownBoxKind::Row(_)) {
                    crate::press_gesture::claim_press(cx);
                    cx.stop_propagation();
                }
                let summary = matches!(kind, MarkdownBoxKind::Row(row) if disclosures.as_ref().is_some_and(|disclosures| disclosures.is_summary(row)));
                if !summary {
                    view.focus(window, cx);
                }
                match kind {
                    MarkdownBoxKind::Row(row) | MarkdownBoxKind::RowPadding(row) => {
                        view.row_mouse_down(row, region, event, window, cx)
                    }
                    MarkdownBoxKind::Gap(row) => {
                        view.gap_mouse_down(row, region, event.position, window, cx)
                    }
                }
                if summary {
                    cx.stop_propagation();
                }
            }
        })
        .on_pointer_click(gpui::MouseButton::Left, {
            let (view, boxes) = (view.clone(), boxes.clone());
            move |event, window, cx| {
                let Some(MarkdownBoxHit {
                    kind: MarkdownBoxKind::Row(row_ix),
                    region,
                }) = boxes.hit_at(event.position)
                else {
                    return;
                };
                view.link_click(
                    row_ix,
                    region,
                    event.position,
                    event.click_count,
                    event.modifiers.secondary(),
                    window,
                    cx,
                );
            }
        })
        .on_pointer_click(gpui::MouseButton::Right, move |event, window, cx| {
            let Some(MarkdownBoxHit { kind, region }) = boxes.hit_at(event.position) else {
                return;
            };
            let row_ix = match kind {
                MarkdownBoxKind::Row(row_ix) => row_ix,
                MarkdownBoxKind::RowPadding(row_ix) | MarkdownBoxKind::Gap(row_ix) => {
                    crate::press_gesture::claim_press(cx);
                    cx.stop_propagation();
                    view.focus(window, cx);
                    row_ix
                }
            };
            view.context_menu(row_ix, region, event.position, window, cx);
        })
        .into_any_element()
}

/// Render a whole document as one flowing element tree.
pub(in crate::view) fn render_markdown_document(
    tab_width: usize,
    document: &Arc<MarkdownPreviewDocument>,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let document = context
        .disclosures
        .as_ref()
        .map(|disclosures| disclosures.project(document))
        .unwrap_or_else(|| document.clone());
    let blocks = context.blocks.blocks(&document);
    render_markdown_document_with_blocks(tab_width, &document, &blocks, context)
}

/// As [`render_markdown_document`], for a document whose blocks are already
/// grouped — the inline diff keeps them with the document.
pub(in crate::view) fn render_markdown_document_with_blocks(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    blocks: &[MarkdownBlock],
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let column = document_pointer_listeners(
        render_windowed_block_column(tab_width, document, blocks, context),
        context,
    );

    // The change bar is one element spanning the whole document rather than a
    // segment per row: a flowing layout puts gaps between blocks, and a
    // per-row bar would leave a gap in every one of them.
    let body = div()
        .flex()
        .items_stretch()
        .w_full()
        .min_w(px(0.0))
        .when_some(context.change_bar_color, |row, color| {
            row.child(
                div()
                    .flex_none()
                    .w(scaled(MARKDOWN_DOCUMENT_CHANGE_BAR_WIDTH_PX, context))
                    .bg(color)
                    .debug_selector(|| "markdown_preview_change_bar".to_string()),
            )
        })
        .child(column);

    let mut surface = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w(px(0.0))
        .min_h_full()
        .child(body);
    if let Some(crate::view::markdown_interaction::MarkdownInteraction::Diff(view)) =
        context.view.clone()
    {
        surface = surface.child(flowing_diff_text_empty_space(view, context.text_region));
    }
    surface.into_any_element()
}

/// The split markdown diff: each band's old and new blocks side by side, so
/// the shorter side of a band is left blank and the two stay lined up.
pub(in crate::view) fn render_markdown_diff_split(
    tab_width: usize,
    diff: &MarkdownPreviewDiff,
    left: &MarkdownDocumentContext,
    right: &MarkdownDocumentContext,
    split: (Pixels, f32),
) -> AnyElement {
    let divider = left.theme.colors.stroke.default;
    let split_ratio = split.1;
    let window = left.plan_bands(diff, split);
    perf::record_row_batch(
        ViewPerfRenderLane::MarkdownPreview,
        diff.old.rows.len().max(diff.new.rows.len()),
        diff.bands[window.flow.clone()]
            .iter()
            .map(|band| band.rows.len())
            .sum(),
    );

    let render_band = |band_ix: usize| {
        let band = &diff.bands[band_ix];
        let old_blocks = &diff.old_blocks[band.old_blocks.clone()];
        let new_blocks = &diff.new_blocks[band.new_blocks.clone()];
        let mut item = div().w_full().min_w(px(0.0));
        if band_ix > 0 {
            let opens_heading = old_blocks
                .iter()
                .chain(new_blocks)
                .next()
                .is_some_and(|block| matches!(block, MarkdownBlock::Heading { .. }));
            let gap = if opens_heading {
                HEADING_GAP_PX
            } else {
                BLOCK_GAP_PX
            };
            let gap_side = |context: &MarkdownDocumentContext| {
                let selector_ix = band_ix * 2 + usize::from(context.text_region.order());
                split_side(context, split_ratio).child(render_block_gap(
                    move || format!("markdown_preview_block_gap_{selector_ix}"),
                    band.rows.start,
                    gap,
                    context,
                ))
            };
            item = item.child(
                div()
                    .id(("markdown_diff_band_gap", band_ix))
                    .flex()
                    .w_full()
                    .child(gap_side(left))
                    .child(div().w(px(1.0)).flex_none().bg(divider))
                    .child(gap_side(right)),
            );
        }
        let side = |document: &MarkdownPreviewDocument,
                    blocks: &[MarkdownBlock],
                    all_blocks: &[MarkdownBlock],
                    notice: &'static str,
                    context: &MarkdownDocumentContext| {
            let side = split_side(context, split_ratio);
            // A side with no block at all says why.
            if band_ix == 0 && all_blocks.is_empty() {
                return side.child(empty_split_side(notice, context));
            }
            side.child(render_block_column(
                tab_width,
                document,
                blocks,
                band.rows.start,
                context,
            ))
        };
        item.child(
            div()
                .id(("markdown_diff_band", band_ix))
                .debug_selector(move || format!("markdown_diff_band_{band_ix}"))
                .flex()
                .items_stretch()
                .w_full()
                .child(side(
                    &diff.old,
                    old_blocks,
                    &diff.old_blocks,
                    diff.old_empty_notice(),
                    left,
                ))
                .child(div().w(px(1.0)).flex_none().bg(divider))
                .child(side(
                    &diff.new,
                    new_blocks,
                    &diff.new_blocks,
                    diff.new_empty_notice(),
                    right,
                )),
        )
        .into_any_element()
    };
    let column = document_pointer_listeners(
        windowed_column(left, window, render_band)
            .text_size(scaled(MARKDOWN_PREVIEW_BASE_FONT_PX, left))
            .text_color(left.theme.colors.foreground.primary),
        left,
    );

    let mut surface = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w(px(0.0))
        .min_h_full()
        .child(column);
    if let (
        Some(crate::view::markdown_interaction::MarkdownInteraction::Diff(left_view)),
        Some(crate::view::markdown_interaction::MarkdownInteraction::Diff(right_view)),
    ) = (left.view.clone(), right.view.clone())
    {
        surface = surface.child(
            div()
                .flex()
                .flex_1()
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .flex_grow(split_ratio)
                        .flex()
                        .flex_col()
                        .child(flowing_diff_text_empty_space(left_view, left.text_region)),
                )
                .child(div().w(px(1.0)).flex_none().bg(divider))
                .child(
                    div()
                        .flex_1()
                        .flex_grow(1.0 - split_ratio)
                        .flex()
                        .flex_col()
                        .child(flowing_diff_text_empty_space(right_view, right.text_region)),
                ),
        );
    }
    surface.into_any_element()
}

/// The notice standing in for a side with no block at all.
fn empty_split_side(notice: &'static str, context: &MarkdownDocumentContext) -> gpui::Div {
    let region = context.text_region;
    div()
        .debug_selector(move || format!("markdown_diff_empty_side_{region:?}"))
        .w_full()
        .flex()
        .justify_center()
        .py(scaled(MARKDOWN_PREVIEW_CONTENT_PAD_X_PX, context))
        .text_size(context.theme.ui_text(14.0))
        .text_color(context.theme.colors.foreground.secondary)
        .child(
            div()
                .debug_selector(move || format!("markdown_diff_side_notice_{region:?}_{notice}"))
                .child(notice),
        )
}

/// One column of a split band, `split_ratio` of the width on the old side.
/// Both columns render the same row indices, so the column's id is what keeps
/// every element id beneath it distinct.
fn split_side(context: &MarkdownDocumentContext, split_ratio: f32) -> gpui::Stateful<gpui::Div> {
    let share = if context.text_region == DiffTextRegion::SplitRight {
        1.0 - split_ratio
    } else {
        split_ratio
    };
    div()
        .id((
            "markdown_diff_side",
            usize::from(context.text_region.order()),
        ))
        .flex_1()
        .flex_grow(share)
        .min_w(px(0.0))
        .when_some(context.change_bar_color, |side, color| {
            side.border_l(scaled(MARKDOWN_DOCUMENT_CHANGE_BAR_WIDTH_PX, context))
                .border_color(color)
        })
}

/// A document's top-level blocks as a windowed column: the blocks near the
/// viewport, each with the gap above it, between spacers for the rest.
fn render_windowed_block_column(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    blocks: &[MarkdownBlock],
    context: &MarkdownDocumentContext,
) -> gpui::Div {
    let window = context.plan_blocks(document, blocks, None);
    perf::record_row_batch(
        ViewPerfRenderLane::MarkdownPreview,
        document.rows.len(),
        blocks[window.flow.clone()]
            .iter()
            .map(|block| block.row_range().len())
            .sum(),
    );

    windowed_column(context, window, |ix| {
        let rows_from = ix
            .checked_sub(1)
            .map_or(0, |previous| blocks[previous].row_range().end);
        // Padded per item, not on the column: the measuring layer is
        // positioned absolutely, so it would span the column's padding too and
        // measure every block wider than the column lays it out.
        let mut item = div().w_full().min_w(px(0.0)).pl(content_inset(context));
        if ix > 0 {
            item = item.child(render_column_gap(blocks, ix, context, false));
        }
        item.child(render_column_block(
            tab_width,
            document,
            &blocks[ix],
            rows_from,
            context,
            BlockNesting::default(),
        ))
        .into_any_element()
    })
    .text_size(scaled(MARKDOWN_PREVIEW_BASE_FONT_PX, context))
    .text_color(context.theme.colors.foreground.primary)
}

/// Where a column of blocks sits in the document: inside how many quotes, and
/// at which list indent its container already drew.
#[derive(Clone, Copy, Default)]
struct BlockNesting {
    quote_depth: u8,
    indent_base: u8,
}

/// Blocks stacked with the gaps between them. `first_row` is where the rows
/// this column shows begin.
fn render_block_column(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    blocks: &[MarkdownBlock],
    first_row: usize,
    context: &MarkdownDocumentContext,
) -> gpui::Div {
    render_nested_block_column(
        tab_width,
        document,
        blocks,
        first_row,
        context,
        BlockNesting::default(),
    )
    .pl(content_inset(context))
    .text_size(scaled(MARKDOWN_PREVIEW_BASE_FONT_PX, context))
    .text_color(context.theme.colors.foreground.primary)
}

/// The blocks of a column at any depth, all of them: a split band's side, or
/// a quote's contents inside its bar. Change marks belong to the top-level
/// blocks only.
fn render_nested_block_column(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    blocks: &[MarkdownBlock],
    first_row: usize,
    context: &MarkdownDocumentContext,
    nesting: BlockNesting,
) -> gpui::Div {
    let mut column = div().flex().flex_col().flex_1().min_w(px(0.0));
    let nested = nesting.quote_depth > 0;
    for (ix, block) in blocks.iter().enumerate() {
        if ix > 0 {
            column = column.child(render_column_gap(blocks, ix, context, nested));
        }
        let rows_from = ix
            .checked_sub(1)
            .map_or(first_row, |previous| blocks[previous].row_range().end);
        column = column.child(render_column_block(
            tab_width, document, block, rows_from, context, nesting,
        ));
    }
    column
}

/// The interactive gap above block `ix` of a column.
fn render_column_gap(
    blocks: &[MarkdownBlock],
    ix: usize,
    context: &MarkdownDocumentContext,
    nested: bool,
) -> AnyElement {
    let block = &blocks[ix];
    let gap = if matches!(block, MarkdownBlock::Heading { .. }) {
        HEADING_GAP_PX
    } else {
        BLOCK_GAP_PX
    };
    let region = context.text_region;
    let next_row = block.row_range().start;
    render_block_gap(
        move || match (region, nested) {
            (_, true) => format!("markdown_preview_nested_block_gap_{region:?}_{next_row}"),
            (DiffTextRegion::Inline, false) => format!("markdown_preview_block_gap_{ix}"),
            (_, false) => format!("markdown_preview_block_gap_{region:?}_{next_row}"),
        },
        next_row,
        gap,
        context,
    )
}

/// One block of a column, answering a pending reveal when it holds the row
/// and, at the top level, marked down its side when it was wholly added or
/// removed. `rows_from` is where the rows it answers for begin: alignment
/// padding before it belongs to it.
fn render_column_block(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    block: &MarkdownBlock,
    rows_from: usize,
    context: &MarkdownDocumentContext,
    nesting: BlockNesting,
) -> AnyElement {
    let range = block.row_range();
    let mut rendered = render_block(tab_width, document, block, context, nesting);
    // A row with no text box of its own — a picture, a rule, a gap — is
    // revealed by bringing its block into view. Alignment padding is left to
    // the other column, which draws the row it stands in for.
    if let Some(row) = context.reveal.pending()
        && (rows_from..range.end).contains(&row)
        && !row_reveals_itself(document, block, row)
        && !document
            .rows
            .get(row)
            .is_some_and(MarkdownPreviewRow::is_alignment_padding)
    {
        rendered = reveal_listener(row, context)
            .w_full()
            .min_w(px(0.0))
            .child(rendered)
            .into_any_element();
    }
    if nesting.quote_depth > 0 || context.change_bar_color.is_some() {
        return rendered;
    }
    match block_change_bar(document, block, context) {
        // A wholly added or removed block is marked down its whole height,
        // gaps and padding included, so it reads as one change.
        Some(color) => div()
            .flex()
            .items_stretch()
            .w_full()
            .min_w(px(0.0))
            .child(
                div()
                    .flex_none()
                    .w(scaled(MARKDOWN_DOCUMENT_CHANGE_BAR_WIDTH_PX, context))
                    .mr(scaled(MARKDOWN_DOCUMENT_CHANGE_BAR_WIDTH_PX, context))
                    .bg(color)
                    .debug_selector(|| "markdown_preview_block_change_bar".to_string()),
            )
            .child(div().flex_1().min_w(px(0.0)).child(rendered))
            .into_any_element(),
        None => rendered,
    }
}

/// Whether `row` of `block` draws a text box that answers a reveal itself.
fn row_reveals_itself(
    document: &MarkdownPreviewDocument,
    block: &MarkdownBlock,
    row: usize,
) -> bool {
    !matches!(
        block,
        MarkdownBlock::Image(_) | MarkdownBlock::ThematicBreak(_)
    ) && block.row_range().contains(&row)
        && document
            .rows
            .get(row)
            .is_some_and(|row| !matches!(row.kind, MarkdownPreviewRowKind::Spacer))
}

/// The bar colour for a block every row of which was added, or removed.
fn block_change_bar(
    document: &MarkdownPreviewDocument,
    block: &MarkdownBlock,
    context: &MarkdownDocumentContext,
) -> Option<gpui::Rgba> {
    use crate::view::markdown_preview::MarkdownChangeHint;
    let rows = RowRun::new(document, block.row_range());
    let mut hints = rows.iter().map(|(_, row)| row.change_hint);
    let first = hints.next()?;
    if !hints.all(|hint| hint == first) {
        return None;
    }
    let colors = &context.theme.colors.status;
    match first {
        MarkdownChangeHint::Added => Some(colors.success.foreground),
        MarkdownChangeHint::Removed => Some(colors.danger.foreground),
        MarkdownChangeHint::Modified | MarkdownChangeHint::None => None,
    }
}

fn render_block_gap(
    selector: impl FnOnce() -> String,
    next_source_visible_ix: usize,
    gap: f32,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let space = div()
        .debug_selector(selector)
        .flex_none()
        .w_full()
        .h(scaled(gap, context))
        .when(context.view.is_some(), |space| {
            space.cursor(gpui::CursorStyle::IBeam)
        });
    recorded(space, MarkdownBoxKind::Gap(next_source_visible_ix), context)
}

fn render_block(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    block: &MarkdownBlock,
    context: &MarkdownDocumentContext,
    nesting: BlockNesting,
) -> AnyElement {
    let rows = RowRun::new(document, block.row_range());
    // A block inside a list item — code, a table, a quote, a later paragraph —
    // starts at its item's text, not at the document margin. List rows indent
    // themselves.
    let indent = rows
        .first()
        .map(|(_, row)| row.indent_level.saturating_sub(nesting.indent_base))
        .unwrap_or(0);
    let wrapper = div().w_full().min_w(px(0.0)).when(
        indent > 0 && !matches!(block, MarkdownBlock::List(_)),
        |wrapper| wrapper.pl(list_content_indent(indent, context)),
    );

    match block {
        MarkdownBlock::Heading { level, row_ix } => wrapper
            .child(render_heading(
                tab_width, *level, *row_ix, document, context,
            ))
            .into_any_element(),
        MarkdownBlock::Paragraph(row_ix) => match document.rows.get(*row_ix) {
            Some(row) if row.kind == MarkdownPreviewRowKind::DetailsSummary => wrapper
                .child(render_disclosure_row(tab_width, *row_ix, row, context))
                .into_any_element(),
            // A footnote definition reads as its label and then its text, like
            // a list item: the label hangs where a bullet would.
            Some(row) if row.footnote_label.is_some() => div()
                .w_full()
                .min_w(px(0.0))
                .child(render_marked_row(
                    tab_width,
                    *row_ix,
                    row,
                    indent.saturating_sub(1),
                    context,
                ))
                .into_any_element(),
            Some(row) => wrapper
                .child(recorded(
                    row_shell(*row_ix, row, context)
                        .child(render_row_line(tab_width, *row_ix, row, context)),
                    MarkdownBoxKind::Row(*row_ix),
                    context,
                ))
                .into_any_element(),
            None => wrapper.into_any_element(),
        },
        MarkdownBlock::List(_) => wrapper
            .child(render_list(tab_width, rows, context, nesting.indent_base))
            .into_any_element(),
        MarkdownBlock::Blockquote(range) => wrapper
            .child(render_blockquote(
                tab_width,
                document,
                range.clone(),
                context,
                nesting,
            ))
            .into_any_element(),
        MarkdownBlock::Code(_) => wrapper
            .child(render_code(tab_width, rows, context))
            .into_any_element(),
        MarkdownBlock::Diagram(range) => {
            let Some(diagram) = rows.first().and_then(|(_, row)| row.diagram.as_ref()) else {
                return wrapper.into_any_element();
            };
            non_text_block_shell(document, range.clone(), context)
                .child(crate::view::diagram_preview::DiagramPreview {
                    id: (
                        SharedString::from(format!("markdown_diagram_{:?}", context.text_region)),
                        range.start,
                    )
                        .into(),
                    theme: context.theme,
                    placement: crate::view::diagram_preview::DiagramPlacement::Block {
                        key: diagram.key.clone(),
                        scroll: context.scroll.clone(),
                    },
                    source_element: Some(render_code(tab_width, rows, context)),
                    force_source: context
                        .reveal
                        .pending()
                        .is_some_and(|row| range.contains(&row))
                        || context
                            .query
                            .as_ref()
                            .and_then(|query| query.current_row)
                            .is_some_and(|row| range.contains(&row)),
                })
                .into_any_element()
        }
        MarkdownBlock::Table(_) => wrapper
            .child(render_table(tab_width, rows, context))
            .into_any_element(),
        MarkdownBlock::Image(_) => non_text_block_shell(document, block.row_range(), context)
            .when_some(rows.first(), |wrapper, (row_ix, row)| {
                wrapper.child(render_image(row_ix, row, context))
            })
            .into_any_element(),
        MarkdownBlock::ThematicBreak(row_ix) => {
            let row_ix = *row_ix;
            non_text_block_shell(document, block.row_range(), context)
                .when(indent > 0, |shell| {
                    shell.pl(list_content_indent(indent, context))
                })
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .bg(with_alpha(
                            context.theme.colors.stroke.default,
                            if context.theme.is_dark { 0.92 } else { 0.88 },
                        ))
                        .debug_selector(move || {
                            format!("markdown_preview_thematic_break_{row_ix}")
                        }),
                )
                .into_any_element()
        }
    }
}

#[derive(IntoElement)]
struct DisclosureIcon {
    open: bool,
    theme: AppTheme,
    ui_scale_percent: u32,
}

impl RenderOnce for DisclosureIcon {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let scaled = |value| self.theme.markdown_px(value, self.ui_scale_percent);
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(scaled(DISCLOSURE_ICON_SLOT_PX))
            .h(window.text_style().line_height_in_pixels(window.rem_size()))
            .mr(scaled(DISCLOSURE_TITLE_GAP_PX))
            .child(svg_icon(
                if self.open {
                    "icons/chevron_down.svg"
                } else {
                    "icons/chevron_right.svg"
                },
                self.theme.colors.foreground.secondary,
                scaled(DISCLOSURE_ICON_SIZE_PX),
            ))
    }
}

fn render_disclosure_row(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let section = row.details.as_ref();
    let interactive = context.disclosures.is_some() && context.view.is_some() && section.is_some();
    let open = section.is_none_or(|section| {
        context
            .disclosures
            .as_ref()
            .is_none_or(|disclosures| disclosures.is_open(section))
    });
    let header = row_shell(row_ix, row, context)
        .id(("markdown_disclosure", row_ix))
        .debug_selector(move || {
            if interactive {
                format!("markdown_disclosure_{row_ix}")
            } else {
                format!("markdown_disclosure_expanded_{row_ix}")
            }
        })
        .child(DisclosureIcon {
            open,
            theme: context.theme,
            ui_scale_percent: context.ui_scale_percent,
        })
        .child(render_row_line(tab_width, row_ix, row, context));
    let header = match (context.disclosures.clone(), context.view.clone(), section) {
        (Some(disclosures), Some(view), Some(section)) => {
            let id = section.id;
            let region = context.text_region;
            let press_disclosures = disclosures.clone();
            header
                .control_interaction(
                    crate::kit::interaction::InteractionStyle::new(context.theme),
                    Default::default(),
                )
                .on_activate(
                    false,
                    crate::kit::interaction::ControlActivation::Action,
                    move |event, window, cx| {
                        if let gpui::ClickEvent::Mouse(mouse) = event
                            && !disclosures.complete_click(id, &mouse.up)
                        {
                            return;
                        }
                        view.activate_disclosure(id, row_ix, region, event, window, cx);
                    },
                )
                .on_mouse_down(gpui::MouseButton::Left, move |event, _, _| {
                    press_disclosures.begin_click(id, event);
                })
        }
        _ => header,
    };
    recorded(
        div()
            .w_full()
            .min_w(px(0.0))
            .debug_selector(move || format!("markdown_preview_row_box_{row_ix}"))
            .child(header),
        MarkdownBoxKind::Row(row_ix),
        context,
    )
}

/// Where the text of a list item `levels` deep starts: its indent, then the
/// marker column and the gap after it.
fn list_content_indent(levels: u8, context: &MarkdownDocumentContext) -> Pixels {
    scaled(
        f32::from(levels) * MARKDOWN_PREVIEW_INDENT_STEP_PX
            + MARKDOWN_PREVIEW_LIST_MARKER_MIN_WIDTH_PX
            + MARKDOWN_PREVIEW_LIST_MARKER_GAP_PX,
        context,
    )
}

/// Give a non-text block a logical range for selection motion without
/// pretending that its accessible copy text was painted as glyphs.
fn non_text_block_shell(
    document: &MarkdownPreviewDocument,
    range: Range<usize>,
    context: &MarkdownDocumentContext,
) -> gpui::Div {
    let shell = div().w_full().min_w(px(0.0));
    let (Some(view), Some(first_row_ix), Some(last_row_ix)) = (
        context.view.clone(),
        range.clone().next(),
        range.clone().next_back(),
    ) else {
        return shell;
    };
    let Some(last_row) = document.rows.get(last_row_ix) else {
        return shell;
    };
    let region = context.text_region;
    let start = DiffTextPos {
        source_visible_ix: first_row_ix,
        region,
        offset: 0,
    };
    let end = DiffTextPos {
        source_visible_ix: last_row_ix,
        region,
        offset: last_row.text.len(),
    };

    shell.on_children_prepainted(move |children_bounds, _window, app| {
        let Some(bounds) = children_bounds.first().copied() else {
            return;
        };
        view.set_motion_target(bounds, start, end, app);
    })
}

/// The rows of one block, paired with the document index each one paints at.
struct RowRun<'a> {
    document: &'a MarkdownPreviewDocument,
    range: Range<usize>,
}

impl<'a> RowRun<'a> {
    fn new(document: &'a MarkdownPreviewDocument, range: Range<usize>) -> Self {
        Self { document, range }
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &'a MarkdownPreviewRow)> {
        let document = self.document;
        self.range
            .clone()
            .filter_map(move |row_ix| document.rows.get(row_ix).map(|row| (row_ix, row)))
            // Alignment padding inside a diff block draws nothing.
            .filter(|(_, row)| !matches!(row.kind, MarkdownPreviewRowKind::Spacer))
    }

    fn first(&self) -> Option<(usize, &'a MarkdownPreviewRow)> {
        self.iter().next()
    }
}

/// Whether a row belongs to a block that scrolls sideways instead of wrapping.
///
/// A scroll container has something to scroll only when its content is allowed
/// to exceed it, so these rows size to their text. Every other row fills its
/// line, which is what lets its text wrap.
fn row_scrolls_sideways(kind: MarkdownPreviewRowKind) -> bool {
    matches!(kind, MarkdownPreviewRowKind::CodeLine { .. })
}

/// The row div, carrying the quick-search reveal when this is the target row.
///
/// The flowing document is not a `uniform_list`, so nothing can compute the
/// scroll offset from a row index: the row has to be laid out first. The
/// listener fires during prepaint, once, and clears the request so it does not
/// keep dragging the view back while the user scrolls away.
fn reveal_listener(row_ix: usize, context: &MarkdownDocumentContext) -> gpui::Div {
    let shell = div();
    if context.reveal.pending() != Some(row_ix) {
        return shell;
    }
    let Some(scroll) = context.scroll.clone() else {
        return shell;
    };
    let reveal = context.reveal.clone();
    let view = context.view.clone();
    shell.on_children_prepainted(move |children_bounds, window, _app| {
        let Some((revealed_ix, align)) = reveal.take() else {
            return;
        };
        if revealed_ix != row_ix {
            return;
        }
        let Some((row_top, row_height)) =
            crate::view::rows::markdown_preview_row_extent(&children_bounds)
        else {
            return;
        };
        let viewport = scroll.bounds();
        let offset = scroll.offset();
        // Prepaint bounds are in window space with the scroll already applied,
        // so undo it to get the row's place in the document.
        let row_top_in_content = row_top - viewport.origin.y - offset.y;
        let Some(target_y) = crate::view::rows::markdown_preview_reveal_offset_y(
            align,
            row_top_in_content,
            row_height,
            viewport.size.height,
            scroll.max_offset().y,
            offset.y,
        ) else {
            return;
        };
        scroll.set_offset(point(offset.x, target_y));
        // `refresh` is a no-op mid-draw, and this frame was laid out at the old
        // offset: repaint on the next one.
        match view.clone() {
            Some(view) => window.on_next_frame(move |_, cx| view.notify(cx)),
            None => window.request_animation_frame(),
        }
    })
}

/// The container a row's text lives in. Recorded with its row's index (see
/// [`recorded`]), so pointer events resolve to the same `(row, region)` pair
/// selection and copy use.
fn row_shell(
    row_ix: usize,
    row: &MarkdownPreviewRow,
    context: &MarkdownDocumentContext,
) -> gpui::Div {
    let shell = reveal_listener(row_ix, context)
        .debug_selector(move || format!("markdown_preview_row_box_{row_ix}"));
    let shell = if row_scrolls_sideways(row.kind) {
        shell.flex_none()
    } else {
        shell.w_full().min_w(px(0.0))
    };
    let shell = shell
        .flex()
        .items_start()
        .when_some(
            crate::view::rows::markdown_preview_row_background(
                context.theme,
                row,
                context.change_bar_color.is_none(),
            ),
            |shell, background| shell.bg(background),
        )
        // A line the parser could not interpret is shown verbatim on a warning
        // band, which needs room around the text.
        .when(
            matches!(row.kind, MarkdownPreviewRowKind::PlainFallback),
            |shell| shell.px(scaled(MARKDOWN_PREVIEW_SHELL_PAD_X_PX, context)),
        );

    row_cursor(shell, row_ix, context)
}

/// A text row's pointer: over a link a click follows, the hand. Its presses
/// go to the document's listeners.
fn row_cursor(shell: gpui::Div, row_ix: usize, context: &MarkdownDocumentContext) -> gpui::Div {
    if context.view.is_none() {
        return shell;
    }
    shell.cursor(crate::view::rows::MarkdownPreviewHoveredLink::cursor(
        context.hovered_link.as_ref(),
        context.text_region,
        row_ix,
    ))
}

/// One row's line: its pictures and its text, laid out in document order.
///
/// The text stays one contiguous run so selection, copy, and hit testing keep
/// working on it, which means a picture written mid-sentence is drawn after the
/// text rather than between its words. Every other arrangement — badges alone,
/// a logo before a heading, an icon after a label — comes out in order.
fn render_row_line(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    if row.inline_images.is_empty() {
        return render_row_text(tab_width, row_ix, row, context);
    }

    // A picture written at offset 0 comes before the text; everything else
    // follows it. Two passes over the same slice rather than partitioning into
    // a pair of vectors, which this would otherwise do on every frame.
    let leading = || row.inline_images.iter().filter(|i| i.byte_offset == 0);
    let trailing = || row.inline_images.iter().filter(|i| i.byte_offset != 0);

    let aligned = gpui_text_align(row.align).is_some();
    let alone = row.text.is_empty();
    // A logo of a declared size beside aligned text stays on one line with
    // it, the two moving as a group and the text wrapping beside it.
    // Anything else wraps like words, so a row of badges stays in the column.
    let beside_logo = aligned && !alone && trailing().next().is_none() && {
        let mut pictures = leading();
        matches!(
            (pictures.next(), pictures.next()),
            (Some(logo), None) if logo.image.width_px.is_some()
        )
    };
    let mut line = div()
        .flex()
        .when(!beside_logo, |line| line.flex_wrap())
        .items_center()
        .gap(scaled(MARKDOWN_PREVIEW_INLINE_IMAGE_GAP_PX, context))
        .flex_1()
        .min_w(px(0.0));
    line = markdown_preview_justify(line, row.align);
    // Only a picture inside a sentence is held to the line's height; one
    // before or after the words is drawn at its own size.
    let own_size = |inline: &MarkdownInlineImage| {
        inline.byte_offset == 0 || inline.byte_offset >= row.text.len()
    };
    for inline in leading() {
        line = line.child(render_inline_image(
            row_ix,
            inline,
            own_size(inline),
            context,
        ));
    }
    // A row of nothing but pictures still has to paint its (empty) text: that
    // element is what registers the row's hit-test box, and without one a drag
    // across the row finds no target and the selection skips over it. In an
    // aligned row it stays out of the flow, where its slot and gap would push
    // the pictures off centre.
    if !alone || context.view.is_some() {
        let text = render_row_text(tab_width, row_ix, row, context);
        line = if alone && aligned {
            line.child(div().absolute().child(text))
        } else {
            line.child(text)
        };
    }
    for inline in trailing() {
        line = line.child(render_inline_image(
            row_ix,
            inline,
            own_size(inline),
            context,
        ));
    }
    line.into_any_element()
}

fn render_inline_image(
    row_ix: usize,
    inline: &MarkdownInlineImage,
    own_size: bool,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    // The wrappers are held to the line too: the picture's own `max_w_full`
    // resolves against them, so unbounded they would let it overflow.
    let image =
        div()
            .flex_none()
            .max_w_full()
            .child(crate::view::rows::markdown_preview_inline_image(
                inline,
                own_size,
                context.theme,
                context.ui_scale_percent,
                pictures(context),
            ));

    // A picture wrapped in a link opens the same menu its text would.
    let (Some(view), Some(url)) = (context.view.clone(), inline.link_url.clone()) else {
        return image.into_any_element();
    };
    let load_remote_image_url =
        if context.remote_image_access.policy == RemoteMarkdownImagePolicy::AskBeforeLoading {
            crate::view::rows::markdown_preview_remote_image_url(inline.image.source.as_ref())
                .filter(|image_url| !context.remote_image_access.permits(image_url))
        } else {
            None
        };
    // The menu hangs off the picture's box, which only paint knows. Prepaint of
    // this frame runs before it can dispatch a click, so the handler always
    // reads a box from the frame it fired on.
    let painted_bounds = Rc::new(Cell::new(None));
    let record_bounds = Rc::clone(&painted_bounds);
    let region = context.text_region;
    div()
        // The wrapper stands where the picture stood, so it keeps the picture's
        // sizing in the line it sits on.
        .flex_none()
        .max_w_full()
        .on_children_prepainted(move |children_bounds, _window, _cx| {
            record_bounds.set(children_bounds.first().copied());
        })
        .child(
            image
                .id(("markdown_preview_inline_image_link", inline.source_byte))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .cursor(gpui::CursorStyle::PointingHand)
                .on_pointer_click(gpui::MouseButton::Left, move |event, window, cx| {
                    // The row underneath would otherwise also treat this as a
                    // click on its text and arm a drag-selection behind the menu.
                    cx.stop_propagation();
                    let url = url.clone();
                    let load_remote_image_url = load_remote_image_url.clone();
                    let bounds = painted_bounds.get();
                    let position = event.position;
                    let follow = event.modifiers.secondary();
                    view.image_link_click(
                        (row_ix, region),
                        url,
                        load_remote_image_url,
                        bounds,
                        position,
                        follow,
                        window,
                        cx,
                    );
                }),
        )
        .into_any_element()
}

/// One row's text, wrapping naturally and — when interactive — selectable.
fn render_row_text(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    // The flowing document renders one element per source row, so the row
    // index is also the index the search cursor addresses.
    let styled = crate::view::rows::markdown_preview_styled_row_with_query(
        tab_width,
        context.theme,
        row,
        row_ix,
        context.query.as_ref(),
        crate::view::rows::MarkdownPreviewHoveredLink::range_in_row(
            context.hovered_link.as_ref(),
            context.text_region,
            row_ix,
        ),
    );
    let styled = styled.as_ref();

    // Text that scrolls takes the width it needs; text that wraps takes the
    // width it is given — except aligned text beside a picture, which hugs
    // its words so the line can move them together.
    let aligned = gpui_text_align(row.align);
    let mut text = if row_scrolls_sideways(row.kind) {
        div().flex_none()
    } else if aligned.is_some() && !row.inline_images.is_empty() {
        div().min_w(px(0.0))
    } else {
        div().flex_1().min_w(px(0.0))
    };
    // The backend uses this style to align both glyphs and selection geometry.
    if let Some(align) = aligned {
        text = text.text_align(align);
    }
    let code_ranges = row
        .inline_spans
        .iter()
        .filter(|span| span.style == MarkdownInlineStyle::Code)
        .map(|span| span.byte_range.clone());

    let Some(view) = context.view.clone() else {
        // Without a view there is no flow text to set fonts per run, so the
        // whole line takes the editor font if any of it is code.
        if code_ranges.clone().next().is_some() {
            text = text.font_family(context.editor_font_family.clone());
        }
        return if styled.highlights.is_empty() {
            text.child(styled.text.clone()).into_any_element()
        } else {
            text.child(crate::view::rows::markdown_preview_highlighted_text(
                styled.text.clone(),
                Arc::clone(&styled.highlights),
            ))
            .into_any_element()
        };
    };

    // The selection highlight is painted inside this box against the layout the
    // text was painted with, so the box must be the glyph box: any padding here
    // would slide the highlight off the text it covers.
    text.cursor(crate::view::rows::MarkdownPreviewHoveredLink::cursor(
        context.hovered_link.as_ref(),
        context.text_region,
        row_ix,
    ))
    .debug_selector(move || format!("markdown_preview_text_box_{row_ix}"))
    .child(
        MarkdownFlowText::new(
            tab_width,
            view,
            row_ix,
            context.text_region,
            row.text.clone(),
            styled.text.clone(),
            Arc::clone(&styled.highlights),
        )
        // Inline code is set in the editor font; the prose around it is not.
        .font_family_ranges(code_ranges, context.editor_font_family.clone()),
    )
    .into_any_element()
}

/// The `gpui` alignment for `align`, when it moves anything.
fn gpui_text_align(align: MarkdownTextAlign) -> Option<gpui::TextAlign> {
    match align {
        MarkdownTextAlign::Center => Some(gpui::TextAlign::Center),
        MarkdownTextAlign::Right => Some(gpui::TextAlign::Right),
        MarkdownTextAlign::None | MarkdownTextAlign::Left => None,
    }
}

fn render_heading(
    tab_width: usize,
    level: u8,
    row_ix: usize,
    document: &MarkdownPreviewDocument,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let Some(row) = document.rows.get(row_ix) else {
        return div().into_any_element();
    };
    let font_size = match level {
        1 => 22.0,
        2 => 18.0,
        3 => 16.0,
        4 => 14.5,
        _ => MARKDOWN_PREVIEW_BASE_FONT_PX,
    };
    let mut heading = row_shell(row_ix, row, context)
        .text_size(scaled(font_size, context))
        .font_weight(FontWeight::BOLD)
        .child(render_row_line(tab_width, row_ix, row, context));

    // Only the top two levels get a rule under them, the way a rendered
    // README reads.
    if level <= 2 {
        heading = heading
            .pb(scaled(4.0, context))
            .border_b_1()
            .border_color(with_alpha(
                context.theme.colors.stroke.default,
                if context.theme.is_dark { 0.85 } else { 0.92 },
            ));
    }
    recorded(heading, MarkdownBoxKind::Row(row_ix), context)
}

fn render_list(
    tab_width: usize,
    rows: RowRun<'_>,
    context: &MarkdownDocumentContext,
    indent_base: u8,
) -> AnyElement {
    let mut list = div().flex().flex_col().w_full().min_w(px(0.0));
    for (row_ix, row) in rows.iter() {
        list = list.child(render_marked_row(
            tab_width,
            row_ix,
            row,
            row.indent_level.saturating_sub(indent_base),
            context,
        ));
    }
    list.into_any_element()
}

/// A row that hangs its text off a marker: a list item's bullet, number, or
/// checkbox, or a footnote's label. A later row of the same item keeps the
/// marker column empty so its text lines up.
fn render_marked_row(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    indent: u8,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let marker_slot = div()
        .debug_selector(move || format!("markdown_preview_marker_{row_ix}"))
        .flex_none()
        .min_w(scaled(MARKDOWN_PREVIEW_LIST_MARKER_MIN_WIDTH_PX, context))
        .mr(scaled(MARKDOWN_PREVIEW_LIST_MARKER_GAP_PX, context))
        .text_color(context.theme.colors.foreground.secondary);
    let marker_slot = match row.task {
        // A task item's box stands where its bullet would; a numbered one
        // keeps its number in front of the box.
        Some(task) => marker_slot
            .flex()
            .items_center()
            .gap(scaled(4.0, context))
            .when(
                matches!(
                    row.kind,
                    MarkdownPreviewRowKind::ListItem { number: Some(_) }
                ),
                |slot| slot.children(crate::view::rows::markdown_preview_marker_label(row)),
            )
            .child(render_task_checkbox(row_ix, task, context)),
        None => marker_slot.child(
            crate::view::rows::markdown_preview_marker_label(row)
                .unwrap_or_else(|| SharedString::new_static("")),
        ),
    };
    recorded(
        row_shell(row_ix, row, context)
            .pl(scaled(
                f32::from(indent) * MARKDOWN_PREVIEW_INDENT_STEP_PX,
                context,
            ))
            .child(marker_slot)
            .child(render_row_line(tab_width, row_ix, row, context)),
        MarkdownBoxKind::Row(row_ix),
        context,
    )
}

/// A task-list checkbox; clicking it toggles the item in the file when the
/// preview shows the working-tree copy.
fn render_task_checkbox(
    row_ix: usize,
    task: MarkdownTaskMarker,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let theme = context.theme;
    let checkbox = crate::view::rows::markdown_preview_task_checkbox(
        theme,
        task.checked,
        scaled(14.0, context),
    )
    .id(("markdown-task-checkbox", row_ix))
    .debug_selector(move || format!("markdown_task_checkbox_{row_ix}"));
    let (true, Some(view)) = (context.tasks_editable, context.view.clone()) else {
        return checkbox.into_any_element();
    };
    let region = context.text_region;
    // A nested control: its press is its own, so the row under it does not
    // start a selection, and it toggles on a completed click — a press dragged
    // off the box writes nothing.
    checkbox
        .control_interaction(
            crate::kit::interaction::InteractionStyle::new(theme).hover(
                gpui::StyleRefinement::default().border_color(theme.colors.accent.foreground),
            ),
            crate::kit::interaction::InteractionState::default(),
        )
        .on_activate(
            false,
            crate::kit::interaction::ControlActivation::Nested,
            move |_, _, cx| {
                view.toggle_task(region, task, cx);
            },
        )
        .into_any_element()
}

fn render_blockquote(
    tab_width: usize,
    document: &MarkdownPreviewDocument,
    range: Range<usize>,
    context: &MarkdownDocumentContext,
    nesting: BlockNesting,
) -> AnyElement {
    // The block's kind is its first row's: blocks are split wherever an alert
    // starts, so every row in this one shares it.
    let rows = RowRun::new(document, range.clone());
    let first = rows.first();
    let alert = first.and_then(|(_, row)| row.alert_kind);
    let bar_color = alert
        .map(|kind| crate::view::rows::markdown_preview_alert_bar_color(context.theme, kind))
        .unwrap_or_else(|| {
            with_alpha(
                context.theme.colors.stroke.default,
                if context.theme.is_dark { 0.96 } else { 0.86 },
            )
        });

    // What the quote holds — lines, lists, code, tables, deeper quotes — is a
    // column of blocks of its own, drawn inside the bar.
    let inner = BlockNesting {
        quote_depth: nesting.quote_depth.saturating_add(1),
        indent_base: first.map_or(nesting.indent_base, |(_, row)| row.indent_level),
    };
    let blocks = crate::view::markdown_preview::markdown_blocks_in(
        document,
        range.clone(),
        inner.quote_depth,
    );
    let mut body = div().flex().flex_col().w_full().min_w(px(0.0));
    if let Some(label) = alert
        .filter(|_| first.is_some_and(|(_, row)| row.starts_alert))
        .and_then(crate::view::rows::markdown_preview_alert_label)
    {
        body = body.child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(bar_color)
                .child(label),
        );
    }
    body = body.child(render_nested_block_column(
        tab_width,
        document,
        &blocks,
        range.start,
        context,
        inner,
    ));

    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .items_stretch()
        .child(
            div()
                .flex_none()
                .w(scaled(MARKDOWN_PREVIEW_BLOCKQUOTE_BAR_WIDTH_PX, context))
                .mr(scaled(BLOCKQUOTE_CONTENT_GAP_PX, context))
                .bg(bar_color)
                .rounded(scaled(2.0, context)),
        )
        .child(body.text_color(context.theme.colors.foreground.secondary))
        .into_any_element()
}

fn render_code(
    tab_width: usize,
    rows: RowRun<'_>,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let first_row_ix = rows.first().map(|(row_ix, _)| row_ix).unwrap_or_default();
    let last_row_ix = rows.iter().last().map(|(row_ix, _)| row_ix);
    let mut body = div()
        // The content moves under the shell as the block scrolls, which is the
        // only way to see that each block holds its own offset.
        .debug_selector(move || format!("markdown_preview_code_body_{first_row_ix}"))
        .flex()
        .flex_col()
        // Sized to its widest line rather than to the block, so a line longer
        // than the pane has somewhere to scroll to — but never narrower than the
        // block, so a short one still fills it.
        .flex_none()
        .min_w(relative(1.0))
        .font_family(context.editor_font_family.clone())
        .text_size(scaled(MARKDOWN_PREVIEW_BASE_FONT_PX, context));

    if rows.first().is_some() {
        body = body.child(render_code_padding(first_row_ix, false, context));
    }
    for (row_ix, row) in rows.iter() {
        body = body.child(recorded(
            row_shell(row_ix, row, context).child(render_row_line(tab_width, row_ix, row, context)),
            MarkdownBoxKind::Row(row_ix),
            context,
        ));
    }
    if let Some(last_row_ix) = last_row_ix {
        body = body.child(render_code_padding(last_row_ix, true, context));
    }

    scrolling_block(
        "markdown_document_code_block",
        "markdown_document_code_block_scrollbar",
        first_row_ix,
        context,
        |block| {
            block
                .debug_selector(move || format!("markdown_preview_code_shell_{first_row_ix}"))
                .px(scaled(MARKDOWN_PREVIEW_SHELL_PAD_X_PX, context))
                .bg(markdown_document_code_background(context.theme))
                .border_1()
                .border_color(with_alpha(
                    context.theme.colors.stroke.default,
                    if context.theme.is_dark { 0.90 } else { 0.80 },
                ))
                .rounded(scaled(4.0, context))
                .child(body)
        },
    )
}

/// The vertical breathing room inside a fenced-code shell is document space,
/// just like the gap between two Markdown blocks. Keeping it as explicit
/// elements preserves the code shell's geometry while allowing a selection to
/// begin immediately before its first row or after its last one.
fn render_code_padding(
    row_ix: usize,
    after_row: bool,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let edge = if after_row { "bottom" } else { "top" };
    let padding = div()
        .debug_selector(move || format!("markdown_preview_code_padding_{edge}_{row_ix}"))
        .flex_none()
        .w_full()
        .h(scaled(CODE_BLOCK_PAD_Y_PX, context))
        .when(context.view.is_some(), |padding| {
            padding.cursor(gpui::CursorStyle::IBeam)
        });
    recorded(padding, MarkdownBoxKind::RowPadding(row_ix), context)
}

/// A table as a grid: columns sized to their content that shrink and wrap
/// when the pane is narrow, dividers between cells, a header band, and
/// alternating rows.
///
/// An inline diff interleaves the old table's rows with the new one's, so a
/// block can mix tables of different widths: the widest sets the grid, and a
/// narrower row is filled out with empty cells.
fn render_table(
    tab_width: usize,
    rows: RowRun<'_>,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let first_row_ix = rows.first().map(|(row_ix, _)| row_ix).unwrap_or_default();
    let column_count = rows
        .iter()
        .filter_map(|(_, row)| row.table.as_ref())
        .map(|cells| cells.cells.len())
        .max()
        .unwrap_or(0);
    if column_count == 0 {
        return div().into_any_element();
    }
    let theme = context.theme;
    let divider = with_alpha(
        theme.colors.stroke.default,
        if theme.is_dark { 0.70 } else { 0.60 },
    );
    let header_band = with_alpha(
        theme.colors.surface.raised,
        if theme.is_dark { 0.64 } else { 0.86 },
    );
    let stripe = with_alpha(
        theme.colors.surface.raised,
        if theme.is_dark { 0.32 } else { 0.55 },
    );

    // `minmax(min-content, 1fr)` on a grid that sizes to its content: columns
    // hug their text while it fits, wrap when the pane is narrow, and stop at
    // the longest word, past which the table scrolls.
    let mut grid = div()
        .grid()
        .grid_cols_max_content(column_count as u16)
        .flex_none()
        .max_w(relative(1.0))
        .whitespace_normal()
        .border_1()
        .border_color(divider)
        .rounded(px(theme.radii.row));
    let mut body_ix = 0usize;
    for (grid_row, (row_ix, row)) in rows.iter().enumerate() {
        let Some(cells) = row.table.as_ref() else {
            continue;
        };
        let is_header = matches!(
            row.kind,
            MarkdownPreviewRowKind::TableRow { is_header: true }
        );
        // A change tint wins; otherwise the header band, then every other row.
        let background = crate::view::rows::markdown_preview_row_background(
            theme,
            row,
            context.change_bar_color.is_none(),
        )
        .or(is_header.then_some(header_band))
        .or((!is_header && body_ix % 2 == 1).then_some(stripe));
        if !is_header {
            body_ix += 1;
        }
        let cell_shell = |shell: gpui::Div, column: usize| {
            shell
                .px(scaled(TABLE_CELL_PAD_X_PX, context))
                .py(scaled(TABLE_CELL_PAD_Y_PX, context))
                .when(column > 0, |cell| cell.border_l_1())
                .when(grid_row > 0, |cell| cell.border_t_1())
                .border_color(divider)
                .when_some(background, |cell, background| cell.bg(background))
        };
        // Styled once for the row; each cell paints its slice.
        let styled = crate::view::rows::markdown_preview_styled_row_with_query(
            tab_width,
            context.theme,
            row,
            row_ix,
            context.query.as_ref(),
            crate::view::rows::MarkdownPreviewHoveredLink::range_in_row(
                context.hovered_link.as_ref(),
                context.text_region,
                row_ix,
            ),
        );
        for (column, cell_data) in cells.cells.iter().enumerate() {
            let header_cell = is_header || cell_data.is_header;
            let align = cell_data.align;
            // The search reveal needs one box per row; the first cell stands in.
            let shell = if column == 0 {
                reveal_listener(row_ix, context)
            } else {
                div()
            };
            let cell = cell_shell(shell, column)
                .debug_selector(move || format!("markdown_preview_cell_box_{row_ix}_{column}"))
                .when(header_cell, |cell| cell.font_weight(FontWeight::SEMIBOLD))
                .when(
                    cell_data.is_header
                        && !is_header
                        && (context.change_bar_color.is_some()
                            || row.change_hint
                                == crate::view::markdown_preview::MarkdownChangeHint::None),
                    |cell| cell.bg(header_band),
                )
                // The text box moves, not the glyphs inside it: `gpui` hit-tests
                // and places selections as if every line started at the left.
                .flex()
                .map(|cell| markdown_preview_justify(cell, align))
                .child(render_table_cell(
                    tab_width,
                    row_ix,
                    row,
                    column,
                    cell_data,
                    styled.as_ref(),
                    context,
                ));
            grid = grid.child(recorded(
                row_cursor(cell, row_ix, context),
                MarkdownBoxKind::Row(row_ix),
                context,
            ));
        }
        for column in cells.cells.len()..column_count {
            grid = grid.child(cell_shell(div(), column));
        }
    }

    // The table hugs its columns; a word too long to wrap still scrolls.
    scrolling_block(
        "markdown_document_table",
        "markdown_document_table_scrollbar",
        first_row_ix,
        context,
        |block| block.child(div().flex().w_full().min_w(px(0.0)).child(grid)),
    )
}

/// Images and selectable text retain their order within the cell.
fn render_table_cell(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    column: usize,
    cell: &MarkdownTableCell,
    styled: &CachedDiffStyledText,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    if cell.content.is_empty() {
        return render_cell_text(
            tab_width,
            row_ix,
            row,
            column,
            cell.range.clone(),
            styled,
            context,
        );
    }
    let mut content = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w(px(0.0))
        .max_w_full();
    for part in cell.content.iter() {
        content = content.child(match part {
            MarkdownTableCellPart::Text(range) => render_cell_text(
                tab_width,
                row_ix,
                row,
                column,
                range.clone(),
                styled,
                context,
            ),
            MarkdownTableCellPart::Image { index, range } => {
                render_table_image(row_ix, column, row, *index, range.clone(), context)
            }
        });
    }
    content.into_any_element()
}

fn table_image_matches_query(
    text: &str,
    range: std::ops::Range<usize>,
    query: &crate::view::rows::MarkdownPreviewQuery,
) -> bool {
    if range.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(found) = query.matcher.find_range_at_or_after(text, start) {
        if found.start >= range.end {
            break;
        }
        if found.end > range.start {
            return true;
        }
        start = found.end;
    }
    false
}

fn render_table_image(
    row_ix: usize,
    column: usize,
    row: &MarkdownPreviewRow,
    index: usize,
    range: std::ops::Range<usize>,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let mut shell = div()
        .debug_selector(move || format!("markdown_table_image_box_{row_ix}_{column}_{index}"))
        .id(SharedString::from(format!(
            "markdown_table_cell_image_{row_ix}_{column}_{index}"
        )))
        .relative()
        .min_w(px(0.0))
        .max_w_full()
        .child(render_inline_image(
            row_ix,
            &row.inline_images[index],
            true,
            context,
        ));
    if let Some(view) = context.view.clone() {
        let region = context.text_region;
        let row_len = row.text.len();
        let searched = context
            .query
            .as_ref()
            .is_some_and(|query| table_image_matches_query(&row.text, range.clone(), query));
        let search_color = context.theme.colors.editor.search_match_background;
        shell = shell.child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    if !super::markdown_flow_text::markdown_flow_row_is_near_viewport(
                        bounds, window,
                    ) {
                        return;
                    }
                    view.add_cell_hitbox(
                        row_ix,
                        region,
                        row_len,
                        DiffTextHitbox {
                            atomic: true,
                            bounds,
                            layout_key: 0,
                            source_visible_ix: row_ix,
                            text_start_offset: range.start,
                            text_len: range.len(),
                            offset_map: None,
                            painted_text: SharedString::default(),
                            streamed_ascii_monospace_cell_width: None,
                            wrapped: None,
                            cells: Vec::new(),
                        },
                        cx,
                    );
                    let selected = view
                        .selection_range(region, row_ix, range.clone(), cx)
                        .is_some_and(|selected| !selected.is_empty());
                    if selected {
                        #[cfg(test)]
                        super::markdown_flow_text::test_support::record_selection_paint_for_tests(
                            row_ix,
                            &[bounds],
                        );
                        window.paint_quad(
                            PaintQuad::new(bounds).background(view.selection_color(cx)),
                        );
                    } else if searched {
                        window.paint_quad(
                            PaintQuad::new(bounds).background(with_alpha(search_color, 0.35)),
                        );
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    }
    shell.into_any_element()
}

/// One table cell's text: its slice of the row's styled text, selectable in
/// row coordinates.
fn render_cell_text(
    tab_width: usize,
    row_ix: usize,
    row: &MarkdownPreviewRow,
    column: usize,
    range: std::ops::Range<usize>,
    row_styled: &CachedDiffStyledText,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    let styled = super::diff_text::slice_cached_diff_styled_text(
        row_styled,
        super::history::markdown_preview_expanded_slice_range(
            tab_width,
            row.text.as_ref(),
            row_styled.text.len(),
            &range,
        ),
    );
    // No percentage width: while the grid sizes its columns a `w_full` box
    // measures its text at width 0, and `gpui` keeps that one-glyph-per-line
    // size for every later probe. The column stretches the box anyway.
    let text = div().min_w(px(0.0));
    // The cell's inline code, in the cell's own coordinates.
    let code_ranges = row
        .inline_spans
        .iter()
        .filter(|span| span.style == MarkdownInlineStyle::Code)
        .filter_map(|span| {
            let start = span.byte_range.start.max(range.start);
            let end = span.byte_range.end.min(range.end);
            (start < end).then(|| (start - range.start)..(end - range.start))
        })
        .collect::<Vec<_>>();
    let Some(view) = context.view.clone() else {
        let text = text.when(!code_ranges.is_empty(), |text| {
            text.font_family(context.editor_font_family.clone())
        });
        return text
            .child(crate::view::rows::markdown_preview_highlighted_text(
                styled.text.clone(),
                Arc::clone(&styled.highlights),
            ))
            .into_any_element();
    };
    text.cursor(crate::view::rows::MarkdownPreviewHoveredLink::cursor(
        context.hovered_link.as_ref(),
        context.text_region,
        row_ix,
    ))
    .debug_selector(move || format!("markdown_preview_cell_text_box_{row_ix}_{column}"))
    .child(
        MarkdownFlowText::new(
            tab_width,
            view,
            row_ix,
            context.text_region,
            styled.text.clone(),
            styled.text.clone(),
            Arc::clone(&styled.highlights),
        )
        .cell(range, row.text.len())
        .font_family_ranges(code_ranges, context.editor_font_family.clone()),
    )
    .into_any_element()
}

/// Where each sideways-scrolling block is scrolled to, kept across frames.
///
/// `gpui` remembers a scroll offset against an element id by itself, which is
/// enough to scroll but not to *draw* a scrollbar: the bar has to read the
/// offset and the extent, and that needs a handle. Blocks come and go with the
/// document, so a handle is made the first time a block is drawn rather than
/// listed up front.
#[derive(Clone, Default)]
pub(in crate::view) struct MarkdownDocumentBlockScrolls(
    std::rc::Rc<std::cell::RefCell<FxHashMap<usize, gpui::ScrollHandle>>>,
);

impl MarkdownDocumentBlockScrolls {
    fn for_block(&self, first_row_ix: usize) -> gpui::ScrollHandle {
        self.0.borrow_mut().entry(first_row_ix).or_default().clone()
    }

    /// Forget every position: the document these blocks belonged to is gone.
    pub(in crate::view) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// How far a block can be scrolled sideways, which is what decides whether
    /// its scrollbar has a thumb to draw.
    #[cfg(test)]
    pub(in crate::view) fn max_scroll_for_tests(&self, first_row_ix: usize) -> Option<Pixels> {
        self.0
            .borrow()
            .get(&first_row_ix)
            .map(|handle| handle.max_offset().x)
    }
}

/// A block that scrolls sideways on its own rather than widening the document
/// or rewrapping content that was written to specific columns, with a scrollbar
/// along its bottom edge once there is somewhere to scroll to.
///
/// The id is keyed on the block's first row: `gpui` stores the scroll offset
/// against it, so blocks sharing one id would scroll as a single unit.
///
/// The scroller is a flex container so its content can be a `flex_none` item,
/// which is what lets that content exceed the block and give the scroll
/// something to do.
fn scrolling_block(
    name: &'static str,
    // Distinct from `name`: the bar is a sibling of the scroller, and two
    // siblings sharing an id share the state `gpui` keeps against it.
    scrollbar_name: &'static str,
    first_row_ix: usize,
    context: &MarkdownDocumentContext,
    build: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>,
) -> AnyElement {
    let handle = context.block_scrolls.for_block(first_row_ix);
    let mut block = div().id((name, first_row_ix));
    // Without this, `gpui` sends a plain wheel to whichever axis the element
    // scrolls — so a block that only scrolls sideways swallows the page scroll
    // the moment the pointer crosses it, and the document stops moving.
    block.style().restrict_scroll_to_axis = Some(true);
    let block = block
        .w_full()
        .min_w(px(0.0))
        .flex()
        .overflow_x_scroll()
        .whitespace_nowrap()
        .track_scroll(&handle)
        // Room for the bar, but only while there is one, so a block that fits
        // is not left with a strip of dead space under it.
        .pb(components::Scrollbar::visible_gutter(
            handle.clone(),
            components::ScrollbarAxis::Horizontal,
        ));

    let scrollbar = components::Scrollbar::horizontal((scrollbar_name, first_row_ix), handle);
    #[cfg(test)]
    let scrollbar = scrollbar.debug_selector(scrollbar_name);

    // The bar is positioned against this wrapper rather than the scroller: it
    // has to stay put while the content slides under it.
    div()
        .relative()
        .w_full()
        .min_w(px(0.0))
        .child(build(block))
        .child(scrollbar.render(context.theme))
        .into_any_element()
}

fn render_image(
    row_ix: usize,
    row: &MarkdownPreviewRow,
    context: &MarkdownDocumentContext,
) -> AnyElement {
    crate::view::rows::markdown_preview_flow_image(
        row,
        row_ix,
        context.theme,
        context.ui_scale_percent,
        pictures(context),
    )
}

fn pictures(context: &MarkdownDocumentContext) -> crate::view::rows::MarkdownPictureContext<'_> {
    crate::view::rows::MarkdownPictureContext {
        image_root: context.image_root.as_ref(),
        picture_sizes: &context.picture_sizes,
        remote_image_access: &context.remote_image_access,
        drawn: context.drawn_pictures.as_ref(),
    }
}

fn scaled(value: f32, context: &MarkdownDocumentContext) -> Pixels {
    context.theme.markdown_px(value, context.ui_scale_percent)
}

/// How far the document's text sits from its container's left edge.
fn content_inset(context: &MarkdownDocumentContext) -> Pixels {
    if context.flush_left {
        px(0.0)
    } else {
        scaled(MARKDOWN_PREVIEW_CONTENT_PAD_X_PX, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_map_keeps_change_types_and_distinct_locations() {
        for (old, new, expected) in [
            ("", "# New\n", vec![(0, 1)]),
            ("# Gone\n", "", vec![(0, 2)]),
            ("old\n", "new\n", vec![(0, 3)]),
            (
                "- old one\n- keep two\n- keep three\n- keep four\n- old five\n",
                "- new one\n- keep two\n- keep three\n- keep four\n- new five\n",
                vec![(0, 3), (4, 3)],
            ),
        ] {
            let preview =
                crate::view::markdown_preview::build_markdown_diff_preview(old, new).unwrap();
            let context = MarkdownDocumentContext::detached(AppTheme::gitcomet_dark(), 100);
            let mut markers = Vec::new();
            let height = context.measure_diff(
                &preview,
                px(800.),
                Some((px(800.), 0.5)),
                px(10.),
                Some(&mut |top, bottom, row, flags| {
                    assert!(bottom > top && top >= px(10.));
                    markers.push((row, flags));
                }),
            );
            assert!(height > px(0.));
            assert_eq!(markers, expected);
        }
    }

    #[test]
    fn markdown_map_uses_measured_heights_and_the_document_origin() {
        let preview = crate::view::markdown_preview::build_markdown_diff_preview(
            "One\n\nThree\n",
            "One\n\nModified\n\nThree\n",
        )
        .unwrap();
        let context = MarkdownDocumentContext::detached(AppTheme::gitcomet_dark(), 100);
        context.plan_bands(&preview, (px(800.), 0.5));
        let gap = context.band_gap(&preview, 1);
        assert!(gap > px(0.));
        context.layout.record_block_height(0, px(790.) - gap);
        context.layout.record_block_height(1, px(50.) + gap);
        let mut spans = Vec::new();
        context.record_changes(&preview, true, px(10.), &mut |top, bottom, _, _| {
            spans.push(top..bottom)
        });
        assert_eq!(spans, [px(800.)..px(850.)]);
    }

    #[test]
    fn a_warm_stream_reuses_unmeasured_block_estimates() {
        let layout = MarkdownDocumentLayoutCache::default();
        let count = 10_000;
        let key = (18, count);
        layout.plan(key, None, None, None, |_, _| px(41.));
        layout.0.borrow_mut().change_offsets = Some(Box::default());
        layout.record_block_height(0, px(34.));
        let window = layout.plan(key, None, None, None, |_, _| {
            panic!("the width is unchanged")
        });
        assert_eq!(window.flow, 0..count);
    }

    fn image_search_query(
        text: &str,
        options: crate::view::panes::diff::diff_search::DiffSearchOptions,
    ) -> crate::view::rows::MarkdownPreviewQuery {
        crate::view::rows::MarkdownPreviewQuery {
            matcher: Arc::new(
                crate::view::panes::diff::diff_search::DiffSearchMatcher::new(text, options),
            ),
            current_row: None,
        }
    }

    #[test]
    fn table_image_search_respects_full_row_regex_anchors() {
        let query = image_search_query(
            "^cat$",
            crate::view::panes::diff::diff_search::DiffSearchOptions {
                regex: true,
                ..Default::default()
            },
        );
        assert!(!table_image_matches_query("label\tcat", 6..9, &query));
        assert!(table_image_matches_query("cat", 0..3, &query));
    }

    #[test]
    fn table_image_search_highlights_phrases_crossing_image_boundaries() {
        for phrase in ["before cat", "cat after", "before cat after"] {
            let query = image_search_query(phrase, Default::default());
            assert!(table_image_matches_query("before cat after", 7..10, &query));
        }
        let query = image_search_query("before", Default::default());
        assert!(!table_image_matches_query(
            "before cat after",
            7..10,
            &query
        ));
        let query = image_search_query("cat", Default::default());
        assert!(table_image_matches_query("cat cat", 4..7, &query));
        assert!(!table_image_matches_query("cat", 1..1, &query));
    }

    #[test]
    fn table_image_search_respects_full_row_word_boundaries() {
        let query = image_search_query(
            "cat",
            crate::view::panes::diff::diff_search::DiffSearchOptions {
                whole_word: true,
                ..Default::default()
            },
        );
        assert!(!table_image_matches_query("scatter", 1..4, &query));
        assert!(table_image_matches_query("label\tcat", 6..9, &query));
    }

    #[test]
    fn amber_fenced_code_blocks_follow_gitcomet_darks_neutral_surface_rule() {
        let amber = AppTheme::from_key(crate::theme::AMBER_DARK_THEME_KEY)
            .expect("Amber Dark theme should load");
        let gitcomet_dark = AppTheme::gitcomet_dark();

        for theme in [amber, gitcomet_dark] {
            assert_eq!(
                markdown_document_code_background(theme),
                with_alpha(theme.colors.surface.raised, 0.88)
            );
        }
        assert_ne!(
            markdown_document_code_background(amber),
            with_alpha(amber.colors.interaction.selected_background, 0.55),
            "Amber's accent-backed selection color must not tint fenced code blocks"
        );
    }

    /// Frame-build cost of table-heavy previews. Run with
    /// `--ignored --nocapture`; compare raw output before and after a change.
    #[test]
    #[ignore]
    fn timing_table_preview_frames() {
        let tab_width = 4;

        use crate::view::markdown_preview::parse_markdown;
        use crate::view::panes::diff::diff_search::{DiffSearchMatcher, DiffSearchOptions};

        let theme = AppTheme::gitcomet_dark();
        let mut source = String::from(
            "| c0 | c1 | c2 | c3 | c4 | c5 | c6 | c7 | c8 | c9 |\n\
             |---|---|---|---|---|---|---|---|---|---|\n",
        );
        for row in 0..300 {
            source.push_str(&format!(
                "| **r{row}** | `code {row}` | [link](https://x.invalid/{row}) | a{row} | b{row} \
                 | c{row} | d{row} | e{row} | f{row} | needle {row} |\n"
            ));
        }
        let query = crate::view::rows::MarkdownPreviewQuery {
            matcher: Arc::new(DiffSearchMatcher::new(
                "needle",
                DiffSearchOptions::default(),
            )),
            current_row: Some(5),
        };
        const FRAMES: u32 = 100;

        // With no scroll handle to window against, every row is built.
        let document = Arc::new(parse_markdown(&source).expect("parses"));
        for (label, query) in [("idle", None), ("search", Some(query))] {
            let context = MarkdownDocumentContext {
                query,
                ..MarkdownDocumentContext::detached(theme, 100)
            };
            let start = std::time::Instant::now();
            for _ in 0..FRAMES {
                drop(render_markdown_document(tab_width, &document, &context));
            }
            eprintln!(
                "timing flowing_table[{label}] {:?}/frame",
                start.elapsed() / FRAMES
            );
        }
    }
}
