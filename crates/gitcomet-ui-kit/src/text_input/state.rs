use super::row_gaps::{LineGeometry, LineRuns, RowGaps};
use super::shaping::with_alpha;
use super::wrap::line_display_columns;
use super::*;
use palette::IntoColor;

/// Content changes only. Focus, caret, selection and highlight notifications
/// must not cause owners to materialize and compare the entire text again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextInputChanged {
    pub model_id: u64,
    pub revision: u64,
}

impl gpui::EventEmitter<TextInputChanged> for TextInput {}

// Text or display-mode changes always clear shaped-row caches, so cache keys
// only need the line index.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct ShapedRowCacheKey {
    pub(super) line_ix: usize,
    /// Rounded font size: zoom changes reshape instead of replaying stale
    /// lines (most visible on never-edited placeholder text).
    pub(super) font_size_key: i32,
}

#[derive(Clone, Default)]
pub struct HighlightProviderResult {
    pub highlights: Vec<(Range<usize>, gpui::HighlightStyle)>,
    pub pending: bool,
}

#[derive(Clone)]
pub struct HighlightProvider {
    pub(super) resolve: Arc<dyn Fn(Range<usize>) -> HighlightProviderResult + Send + Sync>,
    pub(super) drain_pending: Arc<dyn Fn() -> usize + Send + Sync>,
    pub(super) has_pending: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl HighlightProvider {
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_fn<F>(resolve: F) -> Self
    where
        F: Fn(Range<usize>) -> Vec<(Range<usize>, gpui::HighlightStyle)> + Send + Sync + 'static,
    {
        Self {
            resolve: Arc::new(move |range| HighlightProviderResult {
                highlights: resolve(range),
                pending: false,
            }),
            drain_pending: Arc::new(|| 0),
            has_pending: Arc::new(|| false),
        }
    }

    pub fn with_pending<R, D, H>(resolve: R, drain_pending: D, has_pending: H) -> Self
    where
        R: Fn(Range<usize>) -> HighlightProviderResult + Send + Sync + 'static,
        D: Fn() -> usize + Send + Sync + 'static,
        H: Fn() -> bool + Send + Sync + 'static,
    {
        Self {
            resolve: Arc::new(resolve),
            drain_pending: Arc::new(drain_pending),
            has_pending: Arc::new(has_pending),
        }
    }

    pub fn resolve(&self, range: Range<usize>) -> HighlightProviderResult {
        (self.resolve)(range)
    }

    pub(super) fn drain_pending(&self) -> usize {
        (self.drain_pending)()
    }

    pub(super) fn has_pending(&self) -> bool {
        (self.has_pending)()
    }
}

#[derive(Clone)]
pub(super) struct ProviderHighlightCacheEntry {
    pub(super) byte_start: usize,
    pub(super) byte_end: usize,
    pub(super) pending: bool,
    pub(super) highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
}

impl ProviderHighlightCacheEntry {
    pub(super) fn contains_range(&self, byte_range: &Range<usize>) -> bool {
        self.byte_start <= byte_range.start && self.byte_end >= byte_range.end
    }

    pub(super) fn span_len(&self) -> usize {
        self.byte_end.saturating_sub(self.byte_start)
    }
}

/// Windows already fetched from the highlight provider, keyed by byte range.
///
/// Those ranges are in the provider's own *source* coordinates, not the
/// buffer's live ones — `HighlightInterpolation` maps between the two — so this
/// cache survives edits that have not yet reached the provider.
#[derive(Clone)]
pub(super) struct ProviderHighlightCache {
    pub(super) highlight_epoch: u64,
    pub(super) entries: Vec<ProviderHighlightCacheEntry>,
}

impl ProviderHighlightCache {
    pub(super) fn new(highlight_epoch: u64) -> Self {
        Self {
            highlight_epoch,
            entries: Vec::new(),
        }
    }

    pub(super) fn resolve(
        &mut self,
        highlight_epoch: u64,
        byte_range: &Range<usize>,
    ) -> Option<ResolvedProviderHighlights> {
        if self.highlight_epoch != highlight_epoch {
            self.highlight_epoch = highlight_epoch;
            self.entries.clear();
            return None;
        }

        let best_idx = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.contains_range(byte_range))
            .min_by_key(|(_, entry)| entry.span_len())
            .map(|(idx, _)| idx)?;

        if best_idx + 1 != self.entries.len() {
            let entry = self.entries.remove(best_idx);
            self.entries.push(entry);
        }

        let entry = self
            .entries
            .last()
            .expect("provider highlight cache should contain the requested entry");
        Some(ResolvedProviderHighlights {
            pending: entry.pending,
            highlights: Arc::clone(&entry.highlights),
        })
    }

    pub(super) fn insert(
        &mut self,
        highlight_epoch: u64,
        byte_range: Range<usize>,
        pending: bool,
        highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
    ) {
        if self.highlight_epoch != highlight_epoch {
            self.highlight_epoch = highlight_epoch;
            self.entries.clear();
        }

        self.entries.retain(|entry| {
            entry.byte_start != byte_range.start || entry.byte_end != byte_range.end
        });
        self.entries.push(ProviderHighlightCacheEntry {
            byte_start: byte_range.start,
            byte_end: byte_range.end,
            pending,
            highlights,
        });
        if self.entries.len() > TEXT_INPUT_PROVIDER_HIGHLIGHT_CACHE_LIMIT {
            let overflow = self.entries.len() - TEXT_INPUT_PROVIDER_HIGHLIGHT_CACHE_LIMIT;
            self.entries.drain(0..overflow);
        }
    }
}

/// The single byte span separating "text the current highlight source still
/// describes" from "text edited since it was installed". A replace leaves the
/// prefix identical in both spaces, so one `start` suffices.
///
/// `old_len` is the span's length in source coordinates, `new_len` its length
/// in the buffer's live coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HighlightEditPatch {
    pub(super) start: usize,
    pub(super) old_len: usize,
    pub(super) new_len: usize,
}

/// Keeps stale highlights pinned to their tokens between the edit that moved
/// them and the debounced recompute that catches up.
///
/// Tracks edits cheaply and synchronously, applied on
/// every edit so rendering gets stale-but-positionally-correct highlights.
///
/// Deliberately one coalesced interval rather than a sorted disjoint list. A
/// run of single-character inserts at a fixed caret collapses into it exactly
/// (`old_len` stays 0 while `new_len` grows), which is the dominant typing
/// case. Two edits far apart widen the interval to their union, so the
/// untouched text between them renders in the base color instead of keeping
/// its highlights — still strictly better than the smear it replaces, and the
/// debounced recompute restores it. Upgrading to a disjoint list later is a
/// local change behind this same API.
#[derive(Debug, Default)]
pub(super) struct HighlightInterpolation {
    patch: Option<HighlightEditPatch>,
    generation: u64,
}

impl HighlightInterpolation {
    /// True while the highlight source still describes the buffer verbatim, so
    /// callers can hand its ranges straight through.
    pub(super) fn is_exact(&self) -> bool {
        self.patch.is_none()
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub(super) fn debug_patch(&self) -> Option<HighlightEditPatch> {
        self.patch
    }

    /// Drop the accumulated edits. Only correct where the highlight source is
    /// itself replaced by one describing the buffer's current text.
    pub(super) fn reset(&mut self) {
        if self.patch.is_none() {
            return;
        }
        self.patch = None;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Fold one edit into the patch. `replaced` is in the pre-edit buffer's
    /// coordinates and `inserted` in the post-edit buffer's; they always share
    /// a start.
    pub(super) fn record_edit(&mut self, replaced: &Range<usize>, inserted: &Range<usize>) {
        debug_assert_eq!(
            replaced.start, inserted.start,
            "an edit replaces a span with text beginning at the same offset"
        );

        self.patch = Some(match self.patch {
            None => HighlightEditPatch {
                start: replaced.start,
                old_len: replaced.end.saturating_sub(replaced.start),
                new_len: inserted.end.saturating_sub(inserted.start),
            },
            Some(patch) => {
                // Widen to the union of the two edited spans, in the pre-edit
                // coordinates both are expressed in.
                let union_start = patch.start.min(replaced.start);
                let union_right = patch.start.saturating_add(patch.new_len).max(replaced.end);

                // `union_right >= patch.start + patch.new_len >= patch.new_len`
                // and `union_right >= replaced.end >= union_start + replaced.len()`,
                // so both subtractions below stay non-negative in this order.
                let source_right = union_right - patch.new_len + patch.old_len;
                let live_right =
                    union_right - (replaced.end - replaced.start) + (inserted.end - inserted.start);
                HighlightEditPatch {
                    start: union_start,
                    old_len: source_right.saturating_sub(union_start),
                    new_len: live_right.saturating_sub(union_start),
                }
            }
        });
        // Edits that cancel out — typing then undoing it — leave the source
        // describing the buffer verbatim again, so hand the fast path back.
        if self
            .patch
            .is_some_and(|patch| patch.old_len == 0 && patch.new_len == 0)
        {
            self.patch = None;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Translate a live buffer offset into the coordinates the highlight source
    /// still speaks. Monotone, and the identity outside the patch.
    pub(super) fn to_source_offset(&self, offset: usize) -> usize {
        let Some(patch) = self.patch else {
            return offset;
        };
        if offset <= patch.start {
            offset
        } else if offset >= patch.start.saturating_add(patch.new_len) {
            offset - patch.new_len + patch.old_len
        } else {
            // Inside the edited span, which the source describes with different
            // text: clamp to the span so the map stays monotone.
            patch
                .start
                .saturating_add((offset - patch.start).min(patch.old_len))
        }
    }

    pub(super) fn to_source_range(&self, range: &Range<usize>) -> Range<usize> {
        self.to_source_offset(range.start)..self.to_source_offset(range.end)
    }

    /// How much further into the source a live window may reach, so a deletion
    /// since install does not under-fetch the bottom of the visible window.
    pub(super) fn source_lookahead(&self) -> usize {
        self.patch
            .map(|patch| patch.old_len.saturating_sub(patch.new_len))
            .unwrap_or(0)
    }

    /// Rewrite source-coordinate highlights into live coordinates, clamped to
    /// `clamp_len`.
    ///
    /// A range straddling the edit is split rather than dropped. The stale
    /// window here lasts a full recompute debounce, so collapsing the range
    /// would make a block comment or string around the caret vanish for that
    /// whole time. The edited bytes themselves are left to the base color
    /// until the recompute catches up.
    pub(super) fn map_highlights(
        &self,
        source: &[(Range<usize>, gpui::HighlightStyle)],
        clamp_len: usize,
    ) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
        let Some(patch) = self.patch else {
            let mut mapped = source.to_vec();
            mapped.retain(|(range, _)| range.start < clamp_len && !range.is_empty());
            for (range, _) in mapped.iter_mut() {
                range.end = range.end.min(clamp_len);
            }
            return mapped;
        };

        let source_end = patch.start.saturating_add(patch.old_len);
        let mut mapped = Vec::with_capacity(source.len());
        let mut push = |range: Range<usize>, style: &gpui::HighlightStyle| {
            let range = range.start.min(clamp_len)..range.end.min(clamp_len);
            if range.is_empty() {
                return;
            }
            debug_assert!(
                range.start <= range.end,
                "interpolated highlight ranges must stay ordered"
            );
            mapped.push((range, *style));
        };

        for (range, style) in source {
            // Before the edit: identical in both spaces.
            if range.start < patch.start {
                push(range.start..range.end.min(patch.start), style);
            }
            // After the edit: shifted by the length delta.
            if range.end > source_end {
                let start = range.start.max(source_end) - patch.old_len + patch.new_len;
                let end = range.end - patch.old_len + patch.new_len;
                push(start..end, style);
            }
        }

        // Splitting breaks source order — a range's right piece can land after
        // a later range's left piece — and `HighlightCursor` binary-searches.
        mapped.sort_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
        mapped
    }
}

/// The highlight source a rebind replaced, kept until its replacement can
/// actually answer.
///
/// The rule is that the live highlight source is swapped from old tokens
/// straight to new ones, never through an empty state, so a query landing
/// mid-handoff gets stale colors rather than none.
///
/// A provider over a freshly prepared document needs that cover: its
/// token chunks are built in the background, so until they land it can only
/// answer with silence — which paints the viewport in the base color for a
/// frame or two. This keeps the outgoing source available to cover that gap.
pub(super) struct SupersededHighlights {
    pub(super) provider: Option<HighlightProvider>,
    pub(super) highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
    /// Edits between the text this source describes and the buffer now. It goes
    /// on accumulating them while the source is held in reserve.
    pub(super) interpolation: HighlightInterpolation,
}

/// Highlights already mapped into live coordinates for one visible window.
///
/// Keyed in live coordinates, unlike `ProviderHighlightCache`, which is keyed
/// in the source's.
pub(super) struct InterpolatedHighlightCache {
    pub(super) highlight_epoch: u64,
    pub(super) interpolation_generation: u64,
    pub(super) byte_start: usize,
    pub(super) byte_end: usize,
    pub(super) pending: bool,
    pub(super) highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
}

#[derive(Clone)]
pub(super) struct ResolvedProviderHighlights {
    pub(super) pending: bool,
    pub(super) highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
}

pub(super) fn should_reset_highlight_provider_binding(
    has_existing_provider: bool,
    current_binding_key: Option<u64>,
    next_binding_key: Option<u64>,
) -> bool {
    match next_binding_key {
        Some(next_key) => !has_existing_provider || current_binding_key != Some(next_key),
        None => true,
    }
}

/// Text runs built for one visible window.
///
/// A text edit no longer bumps `highlight_epoch` — the highlights survive it by
/// interpolation — so the run identity has to name what actually changed:
/// which edits have been folded in, and the styling they were built with.
#[derive(Clone, Debug)]
pub(super) struct PrepaintHighlightRunsCache {
    pub(super) highlight_epoch: u64,
    pub(super) interpolation_generation: u64,
    pub(super) shape_style_epoch: u64,
    pub(super) visible_start: usize,
    pub(super) visible_end: usize,
    pub(super) line_runs: Arc<VisibleWindowTextRuns>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct VisibleWindowTextRuns {
    pub(super) line_offsets: Vec<usize>,
    pub(super) runs: Vec<TextRun>,
}

impl VisibleWindowTextRuns {
    pub(super) fn with_line_capacity(line_count: usize) -> Self {
        let mut line_offsets = Vec::with_capacity(line_count.saturating_add(1));
        line_offsets.push(0);
        Self {
            line_offsets,
            runs: Vec::with_capacity(
                line_count
                    .saturating_mul(TEXT_INPUT_STREAMED_HIGHLIGHT_ESTIMATED_RUNS_PER_VISIBLE_LINE),
            ),
        }
    }

    pub(super) fn finish_line(&mut self) {
        self.line_offsets.push(self.runs.len());
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(super) fn len(&self) -> usize {
        self.line_offsets.len().saturating_sub(1)
    }

    pub(super) fn line(&self, local_ix: usize) -> Option<&[TextRun]> {
        let start = *self.line_offsets.get(local_ix)?;
        let end = *self.line_offsets.get(local_ix.saturating_add(1))?;
        self.runs.get(start..end)
    }
}

#[derive(Clone, Copy)]
pub(super) struct TextShapeStyle<'a> {
    pub(super) base_font: &'a gpui::Font,
    pub(super) text_color: gpui::Hsla,
    pub(super) highlights: Option<&'a [(Range<usize>, gpui::HighlightStyle)]>,
    pub(super) font_size: Pixels,
    pub(super) reveal_whitespace: bool,
}

#[derive(Clone, Copy)]
pub(super) struct LineShapeInput<'a> {
    pub(super) line_ix: usize,
    pub(super) line_start: usize,
    pub(super) line_text: &'a str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UndoSnapshot {
    pub(super) content: TextModelSnapshot,
    pub(super) selected_range: Range<usize>,
    pub(super) selection_reversed: bool,
    pub(super) companion: Option<UndoCompanion>,
}

/// State a host keeps beside the text, such as which choices produced it.
/// Undo and redo bring back what was set when their text was current. Two are
/// equal when they are the same allocation.
#[derive(Clone)]
pub struct UndoCompanion(Arc<dyn std::any::Any + Send + Sync>);

impl UndoCompanion {
    pub fn new<T: std::any::Any + Send + Sync>(state: Arc<T>) -> Self {
        Self(state)
    }

    pub fn downcast<T: std::any::Any + Send + Sync>(&self) -> Option<Arc<T>> {
        Arc::clone(&self.0).downcast().ok()
    }
}

impl PartialEq for UndoCompanion {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(&self.0), Arc::as_ptr(&other.0))
    }
}

impl Eq for UndoCompanion {}

impl std::fmt::Debug for UndoCompanion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("UndoCompanion")
            .field(&Arc::as_ptr(&self.0).cast::<()>())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TextInputStyle {
    pub(super) menu_theme: AppTheme,
    pub(super) background: Rgba,
    pub(super) border: Rgba,
    pub(super) hover_border: Rgba,
    pub(super) focus_border: Rgba,
    pub(super) radius: f32,
    pub(super) text: gpui::Hsla,
    pub(super) placeholder: gpui::Hsla,
    pub(super) cursor: Rgba,
    pub(super) selection: Rgba,
    pub(super) guide: Rgba,
}

/// Two pixels show inside the border, one wider than the hover ring.
const INVALID_FOCUS_RING_PX: f32 = 3.0;
const INVALID_HOVER_RING_ALPHA: f32 = 0.45;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InvalidMarks {
    pub(super) border: Rgba,
    pub(super) hover_ring: gpui::BoxShadow,
    pub(super) focus_ring: gpui::BoxShadow,
}

/// A request to put a line at the top of the vertical scroll container.
#[derive(Clone, Copy, Debug)]
pub(super) struct TopReveal {
    pub(super) line: usize,
    /// How far past the line's top the viewport starts.
    pub(super) past: Pixels,
    /// The sideways offset to take with it, as a scroll handle holds it.
    pub(super) x: Pixels,
    /// The offset the last pass scrolled to: any other is the user's.
    pub(super) set: Option<Point<Pixels>>,
    pub(super) retries_remaining: u8,
    pub(super) layout_waits_remaining: u8,
}

/// Where the text sits in its vertical scroll container on this frame.
pub(super) struct VerticalScrollFrame {
    pub(super) handle: ScrollHandle,
    pub(super) current: Point<Pixels>,
    pub(super) viewport_height: Pixels,
    pub(super) viewport_width: Pixels,
    pub(super) text_origin_in_child: Pixels,
    pub(super) text_origin_x_in_child: Pixels,
    pub(super) max_offset: Pixels,
    pub(super) scroll_y: Pixels,
    /// The parent's scroll extent has not caught up with the wrapped rows.
    pub(super) extent_stale: bool,
}

impl VerticalScrollFrame {
    /// Where a caret reveal scrolls to from `scroll_y`, for a caret spanning
    /// `top..bottom` of the text: unchanged when the caret needs no scroll.
    pub(super) fn caret_reveal_target(
        &self,
        scroll_y: Pixels,
        (top, bottom): (Pixels, Pixels),
        line_height: Pixels,
    ) -> Pixels {
        let margin = px(10.0).min(((self.viewport_height - line_height) / 2.0).max(px(0.0)));
        let top = self.text_origin_in_child + top;
        let bottom = self.text_origin_in_child + bottom;
        if top < scroll_y + margin {
            top - margin
        } else if bottom > scroll_y + self.viewport_height - margin {
            bottom - self.viewport_height + margin
        } else {
            scroll_y
        }
        .max(px(0.0))
        .min(self.max_offset)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TextInputContextMenuState {
    pub(super) can_paste: bool,
    pub(super) anchor: Point<Pixels>,
}

impl TextInputStyle {
    pub(super) fn from_theme(theme: AppTheme) -> Self {
        let hover_border = if theme.is_dark {
            // Preserve the established dark-theme input treatment while light
            // themes use the stronger semantic control boundary.
            with_alpha(theme.colors.foreground.secondary, 0.55)
        } else {
            theme.colors.interaction.selected_indicator
        };
        let focus_border = if theme.is_dark {
            with_alpha(theme.colors.accent.foreground, 0.98)
        } else {
            theme.colors.interaction.focus_ring
        };
        Self {
            menu_theme: theme,
            background: theme.colors.surface.input,
            border: theme.colors.stroke.control,
            hover_border,
            focus_border,
            radius: theme.radii.control,
            text: theme.colors.editor.foreground.into_color(),
            placeholder: theme.colors.foreground.placeholder.into_color(),
            cursor: theme.colors.editor.cursor,
            selection: theme.colors.editor.selection_background,
            guide: theme.colors.stroke.subtle,
        }
    }

    /// An invalid field's danger border, with a faint ring inside it on
    /// hover and a solid one on focus, so both states still show.
    pub(super) fn invalid_marks(self) -> InvalidMarks {
        let danger = self.menu_theme.colors.status.danger.foreground;
        InvalidMarks {
            border: danger,
            hover_ring: crate::interaction::inset_outline(
                with_alpha(danger, INVALID_HOVER_RING_ALPHA),
                crate::interaction::FOCUS_RING_WIDTH_PX,
            ),
            focus_ring: crate::interaction::inset_outline(danger, INVALID_FOCUS_RING_PX),
        }
    }
}

/// A field's padding between its border and its text.
pub(super) const FIELD_PADDING_X_PX: f32 = 8.0;
const FIELD_BORDER_PX: f32 = 1.0;
/// From a field's edge to its text, for labels that line up with it.
pub const TEXT_INPUT_FIELD_TEXT_INSET_PX: f32 = FIELD_PADDING_X_PX + FIELD_BORDER_PX;

/// The font a [`TextInput`] draws its text in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextInputFont {
    /// The UI family at the UI text size.
    #[default]
    Ui,
    /// The editor family at the UI text size, for code-like text among UI text.
    Monospace,
    /// The editor family, size and line height.
    Editor,
}

/// What a [`TextInput`] draws around its text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum TextInputChrome {
    /// A filled, bordered field.
    #[default]
    Field,
    /// A field's geometry with no fill or border until the pointer is over
    /// it, or over the element group named here, such as its table row.
    /// Focus and an invalid value show as on a field.
    Quiet { group: Option<SharedString> },
    /// Bare text, for a surface that draws its own frame.
    None,
}

#[derive(Clone, Debug, Default)]
pub struct TextInputOptions {
    /// Text size in design pixels. `None` follows the surrounding font role.
    pub text_size: Option<f32>,
    /// Draw the text in the theme's secondary colour, as detail under a title.
    pub secondary_text: bool,
    pub placeholder: SharedString,
    /// Optional icon rendered before the editable text using the input's
    /// placeholder color.
    pub leading_icon: Option<&'static str>,
    pub multiline: bool,
    pub read_only: bool,
    pub chrome: TextInputChrome,
    pub soft_wrap: bool,
    /// Minimum number of visible text rows. Only effective when `multiline: true`.
    pub min_lines: u32,
    /// What Tab and Shift-Tab do while the input has focus.
    pub tab: TextInputTab,
    /// Position in its form's Tab order; see [`crate::focus_order`].
    pub tab_index: isize,
}

/// What Tab and Shift-Tab do in a [`TextInput`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextInputTab {
    /// Move focus to the next or previous field, as in a browser form.
    #[default]
    MoveFocus,
    /// Keep focus and report the key through `take_tab_pressed` and
    /// `take_shift_tab_pressed`, typing nothing. Pickers move their selection
    /// with it.
    Report,
    /// Type a tab character, as a code editor does. Shift-Tab moves focus to
    /// the previous field, and so does Tab while the input is read-only.
    Insert,
}

impl TextInputOptions {
    /// Read-only text the user can select and copy, drawn without input chrome.
    pub fn selectable() -> Self {
        Self {
            read_only: true,
            chrome: TextInputChrome::None,
            ..Self::default()
        }
    }

    /// [`Self::selectable`] across wrapped lines.
    pub fn selectable_multiline() -> Self {
        Self {
            multiline: true,
            soft_wrap: true,
            ..Self::selectable()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct WrapCache {
    pub(super) width: Pixels,
    pub(super) rows: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PendingWrapJob {
    pub(super) sequence: u64,
    pub(super) width_key: i32,
    pub(super) line_count: usize,
    pub(super) wrap_columns: usize,
}

/// The shaped lines a frame actually touches, addressed by absolute line index.
///
/// A plain multiline input only shapes its visible window, plus the caret's own
/// line when that has been scrolled out of view. Backend layouts and tab maps
/// are shared on cache hits; unvisited rows stay unshaped.
#[derive(Debug, Default)]
pub(super) struct PlainLineLayouts {
    line_count: usize,
    /// In line order, with a break where a fold hides lines.
    window: Vec<(usize, EditorLine)>,
    /// The caret's line when it sits outside the visible window. Boxed so one
    /// stray line does not widen every `TextInputLayout`.
    stray: Option<(usize, Box<EditorLine>)>,
}

impl PlainLineLayouts {
    pub(super) fn new(line_count: usize, window_len: usize) -> Self {
        Self {
            line_count,
            window: Vec::with_capacity(window_len),
            stray: None,
        }
    }

    /// Append the next shaped line of the visible window, in ascending order.
    pub(super) fn push(&mut self, line_ix: usize, line: EditorLine) {
        debug_assert!(self.window.last().is_none_or(|(last, _)| *last < line_ix));
        self.window.push((line_ix, line));
    }

    pub(super) fn set_stray(&mut self, line_ix: usize, line: EditorLine) {
        self.stray = Some((line_ix, Box::new(line)));
    }

    pub(super) fn get(&self, line_ix: usize) -> Option<&EditorLine> {
        if let Ok(index) = self.window.binary_search_by_key(&line_ix, |(ix, _)| *ix) {
            return Some(&self.window[index].1);
        }
        self.stray
            .as_ref()
            .filter(|(ix, _)| *ix == line_ix)
            .map(|(_, line)| line.as_ref())
    }

    /// The document's line count — not the number of shaped lines.
    pub(super) fn line_count(&self) -> usize {
        self.line_count
    }

    /// How many lines this frame actually shaped. Only the viewport (plus the
    /// caret's line) should ever be shaped, whatever the document's size.
    #[cfg(test)]
    pub(super) fn shaped_line_count(&self) -> usize {
        self.window.len() + usize::from(self.stray.is_some())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.line_count == 0
    }
}

/// Wrapped measurements can uncover new rows on each shaping pass. Keep
/// the lines each pass actually shapes, including edits and the caret outside
/// the viewport. An unmeasured row has the same empty layout as before.
#[derive(Debug)]
pub(super) struct WrappedLines {
    line_count: usize,
    shaped: FxHashMap<usize, EditorLine>,
    empty: EditorLine,
}

impl WrappedLines {
    pub(super) fn new(line_count: usize) -> Self {
        Self {
            line_count,
            shaped: FxHashMap::default(),
            empty: EditorLine::default(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.line_count
    }

    pub(super) fn get(&self, ix: usize) -> Option<&EditorLine> {
        (ix < self.line_count).then(|| self.shaped.get(&ix).unwrap_or(&self.empty))
    }

    pub(super) fn is_shaped(&self, ix: usize) -> bool {
        self.shaped.contains_key(&ix)
    }

    pub(super) fn insert(&mut self, ix: usize, layout: EditorLine) {
        debug_assert!(ix < self.line_count);
        self.shaped.insert(ix, layout);
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.shaped.capacity()
    }
}

impl std::ops::Index<usize> for WrappedLines {
    type Output = EditorLine;
    fn index(&self, ix: usize) -> &Self::Output {
        self.get(ix).expect("line within wrapped layout")
    }
}

#[derive(Debug)]
pub(super) enum TextInputLayout {
    Plain(PlainLineLayouts),
    TruncatedSingleLine(Arc<TruncatedLineLayout>),
    Wrapped {
        lines: WrappedLines,
        y_offsets: Arc<[Pixels]>,
    },
}

pub(super) struct HighlightState {
    pub(super) highlights: Arc<Vec<(Range<usize>, gpui::HighlightStyle)>>,
    pub(super) provider: Option<HighlightProvider>,
    pub(super) provider_binding_key: Option<u64>,
    pub(super) provider_cache: Option<ProviderHighlightCache>,
    pub(super) epoch: u64,
    pub(super) prepaint_runs_cache: Option<PrepaintHighlightRunsCache>,
    pub(super) provider_poll_task: Option<gpui::Task<()>>,
    /// Edits applied since `highlights`/`provider` were installed.
    pub(super) interpolation: HighlightInterpolation,
    pub(super) interpolated_cache: Option<InterpolatedHighlightCache>,
    /// Whether the current source has ever returned a settled (non-pending)
    /// answer. Until it has, it is not fit to become anyone's fallback.
    pub(super) answered: bool,
    pub(super) superseded: Option<SupersededHighlights>,
}

impl HighlightState {
    pub(super) fn new() -> Self {
        Self {
            highlights: Arc::new(Vec::new()),
            provider: None,
            provider_binding_key: None,
            provider_cache: None,
            epoch: 1,
            prepaint_runs_cache: None,
            provider_poll_task: None,
            interpolation: HighlightInterpolation::default(),
            interpolated_cache: None,
            answered: false,
            superseded: None,
        }
    }
}

pub(super) struct LayoutState {
    pub(super) scroll_x: Pixels,
    pub(super) last: Option<TextInputLayout>,
    pub(super) line_starts: Option<LineStarts>,
    pub(super) bounds: Option<Bounds<Pixels>>,
    /// The vertical scroll handle's offset `bounds` was laid out with. Read in
    /// prepaint: a mirror or a sibling's caret reveal can move a shared handle
    /// before this element paints.
    pub(super) painted_scroll_offset: Option<Point<Pixels>>,
    /// Lines the last frame shaped as its visible window. A wrapped layout
    /// keeps empty placeholders for the rest, indistinguishable from empty lines.
    pub(super) painted_lines: LineRuns,
    /// Where the last paint placed every line, painted or not.
    pub(super) geometry: Option<LineGeometry>,
    /// Bumped by every paint.
    pub(super) paint_seq: u64,
    pub(super) line_height: Pixels,
    /// The font and size the last layout shaped its rows in.
    pub(super) shape_font: Option<(gpui::Font, Pixels)>,
    pub(super) font_generation: crate::bundled_fonts::FontGeneration,
    pub(super) shape_style_epoch: u64,
    pub(super) plain_line_cache: FxHashMap<ShapedRowCacheKey, EditorLine>,
}

impl LayoutState {
    pub(super) fn new() -> Self {
        Self {
            scroll_x: px(0.0),
            last: None,
            line_starts: None,
            bounds: None,
            painted_scroll_offset: None,
            painted_lines: LineRuns::default(),
            geometry: None,
            paint_seq: 0,
            line_height: px(0.0),
            shape_font: None,
            font_generation: crate::bundled_fonts::FontGeneration::current(),
            shape_style_epoch: 1,
            plain_line_cache: FxHashMap::default(),
        }
    }
}

pub(super) struct WrapState {
    pub(super) geometry: super::wrap::WrapGeometry,
    pub(super) cache: Option<WrapCache>,
    pub(super) last_rows: Option<usize>,
    pub(super) row_counts: Vec<usize>,
    /// Rows measured by shaping or updated after an edit at the current wrap
    /// metrics. An estimate from a background snapshot must not replace them.
    pub(super) row_counts_current: Vec<bool>,
    pub(super) row_counts_width: Option<Pixels>,
    pub(super) row_counts_font: Option<(gpui::Font, Pixels)>,
    pub(super) recompute_sequence: u64,
    pub(super) recompute_requested: bool,
    pub(super) pending_job: Option<PendingWrapJob>,
    pub(super) dirty_ranges: Vec<Range<usize>>,
    /// Rows changed after ancestor views rendered from the old counts.
    pub(super) ancestor_rows_stale: bool,
    /// What every row leaves free at its end.
    pub(super) margin: Pixels,
}

impl WrapState {
    pub(super) fn new() -> Self {
        Self {
            cache: None,
            last_rows: None,
            geometry: Default::default(),
            row_counts: Vec::new(),
            row_counts_current: Vec::new(),
            row_counts_width: None,
            row_counts_font: None,
            recompute_sequence: 1,
            recompute_requested: false,
            pending_job: None,
            dirty_ranges: Vec::new(),
            ancestor_rows_stale: false,
            margin: Pixels::ZERO,
        }
    }

    /// How wide the rows of a text with these bounds are.
    pub(super) fn width_in(&self, bounds: Bounds<Pixels>) -> Pixels {
        (bounds.size.width - self.margin).max(px(0.0))
    }
}

pub(super) struct SelectionState {
    pub(super) range: Range<usize>,
    pub(super) reversed: bool,
    pub(super) marked_range: Option<Range<usize>>,
    pub(super) pending_text_edit_deltas: Vec<(Range<usize>, Range<usize>)>,
    pub(super) undo_stack: Vec<UndoSnapshot>,
    pub(super) redo_stack: Vec<UndoSnapshot>,
    /// The host's state for the current text. An edit leaves none.
    pub(super) companion: Option<UndoCompanion>,
}

impl SelectionState {
    pub(super) fn new() -> Self {
        Self {
            range: 0..0,
            reversed: false,
            marked_range: None,
            pending_text_edit_deltas: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            companion: None,
        }
    }
}

/// A press that could not be hit-tested yet, with the unit its click count
/// asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PendingMouseAnchor {
    pub(super) position: Point<Pixels>,
    pub(super) unit: crate::text_selection::SelectionUnit,
}

pub(super) struct InteractionState {
    pub(super) is_selecting: bool,
    /// Set by this input's own mouse-down handlers, cleared in the capture
    /// phase of every press. Read after the press resolves to tell "the user
    /// clicked me" from "the user clicked away", which is what decides blur.
    pub(super) took_press: bool,
    /// The unit the mouse drag in progress started on: a caret for a plain
    /// press, the word or line for a double or triple click. Keyboard
    /// selections can infer their anchor from `range` + `reversed`, but a mouse
    /// drag must not let repeated move handlers or a direction change move it.
    pub(super) mouse_selection_anchor: Option<crate::text_selection::UnitAnchor<usize>>,
    /// The initiating press while the text layout is temporarily unavailable.
    /// A text replacement invalidates layout before the next paint; resolving
    /// that press to byte 0 caused a one-frame selection from the top of the
    /// document.
    pub(super) pending_mouse_selection_anchor: Option<PendingMouseAnchor>,
    /// Where the drag's pointer is, even past the window edge. The autoscroll
    /// ticker scrolls toward it and re-resolves the head from it.
    pub(super) drag_pointer: Option<Point<Pixels>>,
    /// The head still needs resolving at `drag_pointer`. Otherwise a tick that
    /// did not scroll leaves the selection alone, so typing during a held drag
    /// is not overwritten.
    pub(super) drag_resolve_pending: bool,
    /// `layout.paint_seq` at the last autoscroll step: one step per painted
    /// frame, so a hit-test is never more than one step ahead of the layout.
    pub(super) drag_step_paint_seq: Option<u64>,
    pub(super) drag_autoscroll_task: Option<gpui::Task<()>>,
    pub(super) suppress_right_click: bool,
    pub(super) context_menu: Option<TextInputContextMenuState>,
    pub(super) vertical_motion_x: Option<Pixels>,
    pub(super) vertical_scroll_handle: Option<ScrollHandle>,
    /// When set, a multiline input lays out at its content (widest-line) width
    /// instead of filling its container, so an outer `overflow_scroll` container
    /// can scroll it horizontally and expose a real horizontal `max_offset` on
    /// the shared scroll handle (used for column↔output scroll sync).
    pub(super) content_width_layout: bool,
    pub(super) pending_cursor_autoscroll: bool,
    /// Bounds follow-up frames while the destination's wrapped rows and the
    /// parent scroll extent catch up with a caret reveal.
    pub(super) cursor_autoscroll_retries_remaining: u8,
    /// Waiting for a new parent extent must not spend destination reveals.
    pub(super) cursor_autoscroll_layout_waits_remaining: u8,
    /// A line the host asked to see at the top of the scroll container. A
    /// caret reveal, a click, a drag, new text or a scroll of the user's ends it.
    pub(super) pending_top_reveal: Option<TopReveal>,
    pub(super) has_focus: bool,
    pub(super) cursor_blink_visible: bool,
    pub(super) cursor_blink_task: Option<gpui::Task<()>>,
    /// Blinks since the caret last moved, the text changed or focus arrived.
    pub(super) cursor_idle_blinks: u32,
    pub(super) focus_subscriptions: Option<[gpui::Subscription; 2]>,
    pub(super) enter_pressed: bool,
    pub(super) escape_pressed: bool,
    pub(super) arrow_up_pressed: bool,
    /// Left/Right pressed with the caret already at that edge (no selection):
    /// the caret cannot move, so a list beside the input may take the key.
    pub(super) arrow_left_at_start_pressed: bool,
    pub(super) arrow_right_at_end_pressed: bool,
    pub(super) document_home_pressed: bool,
    pub(super) document_end_pressed: bool,
    pub(super) page_up_pressed: bool,
    pub(super) page_down_pressed: bool,

    pub(super) arrow_down_pressed: bool,
    pub(super) tab_pressed: bool,
    pub(super) shift_tab_pressed: bool,
    pub(super) submit_on_enter: bool,
    /// Backspace with the caret at the start and nothing selected.
    pub(super) backspace_at_start_pressed: bool,
    /// Up with the caret already on the first row.
    pub(super) arrow_up_at_top_pressed: bool,
    /// A single-line input keeps a paste's first line and hands the rest out.
    pub(super) reports_paste_overflow: bool,
    pub(super) paste_overflow: Option<String>,
}

impl InteractionState {
    pub(super) fn new() -> Self {
        Self {
            is_selecting: false,
            took_press: false,
            mouse_selection_anchor: None,
            pending_mouse_selection_anchor: None,
            drag_pointer: None,
            drag_resolve_pending: false,
            drag_step_paint_seq: None,
            drag_autoscroll_task: None,
            suppress_right_click: false,
            context_menu: None,
            vertical_motion_x: None,
            vertical_scroll_handle: None,
            content_width_layout: false,
            pending_cursor_autoscroll: false,
            cursor_autoscroll_retries_remaining: 0,
            cursor_autoscroll_layout_waits_remaining: 0,
            pending_top_reveal: None,
            has_focus: false,
            cursor_blink_visible: true,
            cursor_blink_task: None,
            cursor_idle_blinks: 0,
            focus_subscriptions: None,
            enter_pressed: false,
            escape_pressed: false,
            arrow_up_pressed: false,
            arrow_left_at_start_pressed: false,
            arrow_right_at_end_pressed: false,
            document_home_pressed: false,
            document_end_pressed: false,
            page_up_pressed: false,
            page_down_pressed: false,

            arrow_down_pressed: false,
            tab_pressed: false,
            shift_tab_pressed: false,
            submit_on_enter: false,
            backspace_at_start_pressed: false,
            arrow_up_at_top_pressed: false,
            reports_paste_overflow: false,
            paste_overflow: None,
        }
    }
}

#[derive(Default)]
pub(super) struct ContentWidthCache {
    /// Mirrors the text model's line index so an edit can replace just its
    /// affected line range. The multiset keeps maximum lookup logarithmic
    /// without rescanning every line during layout.
    pub(super) line_units: Vec<usize>,
    pub(super) unit_counts: BTreeMap<usize, usize>,
}

/// A text that was read for an editor already, which takes a while for a long
/// one and can happen on another thread.
pub struct PreparedText {
    pub(super) content: TextModel,
    pub(super) widths: ContentWidthCache,
    pub(super) tab_size: usize,
}

impl PreparedText {
    /// Read `text` for an editor with content-width layout, whose tabs go to
    /// the next multiple of `tab_size` columns.
    pub fn new(text: &str, tab_size: usize) -> Self {
        let tab_size = tab_size.max(1);
        let content = TextModel::from(text);
        Self {
            widths: ContentWidthCache::of(&content.snapshot(), tab_size),
            content,
            tab_size,
        }
    }

    pub fn snapshot(&self) -> TextModelSnapshot {
        self.content.snapshot()
    }
}

/// Width of one row, in the max of byte length and display columns.
pub(super) fn content_width_units(line: &str, tab_size: usize) -> usize {
    line.len().max(line_display_columns(line, tab_size))
}

impl ContentWidthCache {
    /// The widths of all rows. Reads the text from its start to its end, which
    /// takes a fraction of the time of looking for one row after the other.
    pub(super) fn of(content: &TextModelSnapshot, tab_size: usize) -> Self {
        let mut line_units = Vec::with_capacity(content.line_count());
        let mut unit_counts = BTreeMap::new();
        let mut push = |line: &str| {
            let units = content_width_units(line, tab_size);
            line_units.push(units);
            *unit_counts.entry(units).or_default() += 1;
        };
        // The start of a row that goes on in the next chunk.
        let mut open = String::new();
        let text = content.rope();
        for part in text.chunks().flat_map(|chunk| chunk.split_inclusive('\n')) {
            if open.is_empty() && part.ends_with('\n') {
                push(part);
                continue;
            }
            open.push_str(part);
            if part.ends_with('\n') {
                push(&open);
                open.clear();
            }
        }
        push(&open);
        Self {
            line_units,
            unit_counts,
        }
    }

    pub(super) fn max_units(&self) -> usize {
        self.unit_counts
            .last_key_value()
            .map(|(&units, _)| units)
            .unwrap_or_default()
    }
}

pub struct TextInput {
    pub(super) text_size: Option<f32>,
    pub(super) secondary_text: bool,
    pub(super) probe_action: u64,
    pub(super) appearance_metrics: crate::appearance::Appearance,
    pub(super) font: TextInputFont,
    pub(super) editor_line_height: Pixels,
    pub(super) focus_handle: FocusHandle,
    pub(super) content: TextModel,
    pub(super) placeholder: SharedString,
    pub(super) commit_message: bool,
    pub(super) text_colors: Option<fn(AppTheme) -> (Rgba, Rgba)>,
    pub(super) leading_icon: Option<&'static str>,
    pub(super) multiline: bool,
    pub(super) read_only: bool,
    pub(super) read_only_reason: Option<&'static str>,
    pub(super) chrome: TextInputChrome,
    /// Draws the border in the danger colour, focused or not.
    pub(super) invalid: bool,
    /// Read-only labels inherit surrounding typography and size to their text.
    pub(super) display_text: bool,
    pub(super) soft_wrap: bool,
    pub(super) min_lines: u32,
    pub(super) display_truncation: Option<TextTruncationProfile>,
    pub(super) masked: bool,
    pub(super) tab: TextInputTab,
    pub(super) line_ending: &'static str,
    /// Columns a tab advances to when shaped.
    pub(super) tab_size: usize,
    /// Typing past this column breaks the line at its last blank.
    pub(super) hard_wrap_column: Option<usize>,
    /// A vertical line drawn behind the text at this column.
    pub(super) guide_column: Option<usize>,
    pub(super) reveal_whitespace: bool,
    pub(super) style: TextInputStyle,
    pub(super) line_height_override: Option<Pixels>,
    /// Design px; scaled with the window's UI zoom at render.
    pub(super) vertical_padding_override: Option<f32>,
    /// Design px; an internal viewport keeps scrolling within the field's border.
    pub(super) scroll_max_height: Option<f32>,
    pub(super) highlight: HighlightState,
    pub(super) layout: LayoutState,
    pub(super) wrap: WrapState,
    pub(super) row_gaps: RowGaps,
    pub(super) content_width_cache: Option<ContentWidthCache>,
    pub(super) selection: SelectionState,
    pub(super) interaction: InteractionState,
    /// Byte spans the buffer refuses to edit, each covering a whole line
    /// including its terminator. Edits that would alter one are dropped; the
    /// spans ride along with edits elsewhere so they stay accurate between
    /// refreshes by the owner.
    pub(super) protected_ranges: Arc<[Range<usize>]>,
    /// Which window's selection this input currently owns, if any. Cleared
    /// remotely when any other surface takes over; see
    /// [`crate::text_selection_owner`].
    pub(super) selection_owner: crate::text_selection_owner::SelectionOwnerToken,
    pub(super) _selection_owner_observer: gpui::Subscription,
}

#[cfg(test)]
mod semantic_theme_tests {
    use super::*;

    #[test]
    fn light_input_uses_explicit_control_and_editor_roles() {
        let theme = AppTheme::gitcomet_light();
        let style = TextInputStyle::from_theme(theme);

        assert_eq!(style.background, theme.colors.surface.input);
        assert_eq!(style.border, theme.colors.stroke.control);
        assert_eq!(style.focus_border, theme.colors.interaction.focus_ring);
        assert_eq!(style.cursor, theme.colors.editor.cursor);
        assert_eq!(style.selection, theme.colors.editor.selection_background);
    }

    #[test]
    fn invalid_input_keeps_a_danger_border_and_rings_hover_and_focus_inside_it() {
        for theme in [AppTheme::gitcomet_light(), AppTheme::gitcomet_dark()] {
            let marks = TextInputStyle::from_theme(theme).invalid_marks();
            let danger = theme.colors.status.danger.foreground;
            assert_eq!(marks.border, danger);
            assert_eq!(marks.focus_ring.color, danger.into());
            assert_eq!(marks.hover_ring.color, with_alpha(danger, 0.45).into());
            assert!(marks.focus_ring.inset && marks.hover_ring.inset);
            assert!(
                marks.focus_ring.spread_radius > marks.hover_ring.spread_radius,
                "focus reads stronger than hover"
            );
            assert!(
                marks.hover_ring.spread_radius > gpui::px(1.0),
                "a pixel shows inside the border"
            );
        }
    }

    #[test]
    fn dark_input_keeps_its_resolved_background_and_selection() {
        let theme = AppTheme::gitcomet_dark();
        let style = TextInputStyle::from_theme(theme);

        assert_eq!(style.background, theme.colors.surface.input);
        assert_eq!(style.selection, theme.colors.editor.selection_background);
    }
}
