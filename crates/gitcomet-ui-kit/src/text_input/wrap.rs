use super::row_gaps::RowGaps;
use super::shaping::*;
use super::*;

/// The visual rows of one text input at a particular measurement generation.
/// Gutters keep a cheap snapshot, including the provisional heights used
/// while off-screen lines are being measured.
#[derive(Clone, Debug, Default)]
pub struct WrapProjection {
    generation: u64,
    starts: Arc<[usize]>,
    total: usize,
}

impl WrapProjection {
    /// Before the first measurement each logical line gets a single row.
    pub fn unwrapped(lines: usize) -> Self {
        Self {
            total: lines,
            ..Self::default()
        }
    }

    fn from_counts(counts: &[usize], generation: u64) -> Self {
        let mut total = 0usize;
        let starts = counts
            .iter()
            .map(|&rows| {
                let start = total;
                total = total.saturating_add(rows.max(1));
                start
            })
            .collect();
        Self {
            generation,
            starts,
            total,
        }
    }

    /// Scoped to the owning input. Zero denotes the unwrapped fallback.
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn total_rows(&self) -> usize {
        self.total
    }

    pub(super) fn rows_of_line(&self, line: usize) -> usize {
        let Some(&start) = self.starts.get(line) else {
            return 1;
        };
        self.starts.get(line + 1).copied().unwrap_or(self.total) - start
    }

    /// First visual row of each logical line. Empty for a one-to-one fallback.
    pub fn line_starts(&self) -> &[usize] {
        &self.starts
    }

    /// Logical line and whether this row continues an earlier one.
    pub fn line_for_visual_row(&self, row: usize) -> (usize, bool) {
        if self.starts.is_empty() {
            return (row, false);
        }
        let line = self
            .starts
            .partition_point(|&start| start <= row)
            .saturating_sub(1);
        (line, self.starts[line] != row)
    }
}

/// Pixel offsets use the same accumulation order as painting, including
/// fractional line heights. A height change alone keeps the row projection.
#[derive(Default)]
pub(super) struct WrapGeometry {
    generation: u64,
    projection: std::cell::OnceCell<WrapProjection>,
    offsets: std::cell::RefCell<Option<MeasuredOffsets>>,
}

/// The offsets of one generation, with the metrics they were summed from.
struct MeasuredOffsets {
    line_height: Pixels,
    first_gap: Pixels,
    offsets: Arc<[Pixels]>,
}

impl super::state::WrapState {
    pub(super) fn invalidate_geometry(&mut self) {
        self.geometry.projection.take();
        self.geometry.offsets.take();
        self.geometry.generation = self.geometry.generation.wrapping_add(1);
    }

    pub(super) fn projection(&self) -> &WrapProjection {
        self.geometry.projection.get_or_init(|| {
            WrapProjection::from_counts(
                &self.row_counts,
                self.geometry.generation.wrapping_add(1).max(1),
            )
        })
    }

    /// The top of every line. `gaps` belong to the generation: a caller that
    /// changes them invalidates it.
    pub(super) fn offsets(
        &self,
        line_height: Pixels,
        first_gap: Pixels,
        gaps: &RowGaps,
    ) -> Arc<[Pixels]> {
        if let Some(measured) = &*self.geometry.offsets.borrow()
            && measured.line_height == line_height
            && measured.first_gap == first_gap
        {
            return measured.offsets.clone();
        }
        let mut y = Pixels::ZERO;
        let mut gaps = gaps.iter().peekable();
        // The lines a fold hides sit at its top.
        let mut fold = 0..0;
        let mut fold_top = y;
        let offsets: Arc<[Pixels]> = self
            .row_counts
            .iter()
            .enumerate()
            .map(|(index, &count)| {
                while let Some(gap) = gaps.next_if(|gap| gap.line == index) {
                    if gap.hidden > 0 {
                        fold = index..index + gap.hidden;
                        fold_top = y;
                    }
                    y += gap.height;
                }
                if fold.contains(&index) {
                    return fold_top;
                }
                let start = y;
                y += line_height * count.max(1) as f32;
                if index == 0 {
                    y += first_gap;
                }
                start
            })
            .collect();
        *self.geometry.offsets.borrow_mut() = Some(MeasuredOffsets {
            line_height,
            first_gap,
            offsets: offsets.clone(),
        });
        offsets
    }
}

#[cfg(feature = "benchmarks")]
#[inline]
pub fn benchmark_text_input_wrap_rows_for_line(text: &str, wrap_columns: usize) -> usize {
    estimate_wrap_rows_for_line(text, wrap_columns, TEXT_INPUT_WRAP_TAB_STOP_COLUMNS)
}

pub(super) fn wrap_width_cache_key(wrap_width: Pixels) -> i32 {
    let mut key = f32::from(wrap_width.round()) as i32;
    if key == i32::MIN {
        key = i32::MIN + 1;
    }
    key
}

pub(super) fn line_index_for_offset<S: LineStartLookup + ?Sized>(
    starts: &S,
    offset: usize,
    line_count: usize,
) -> usize {
    if line_count == 0 {
        return 0;
    }
    let mut ix = starts.lines_starting_through(offset);
    if ix == 0 {
        ix = 1;
    }
    (ix - 1).min(line_count.saturating_sub(1))
}

pub(super) fn visible_vertical_window(
    bounds: Bounds<Pixels>,
    scroll_handle: Option<&ScrollHandle>,
) -> (Pixels, Pixels) {
    let full_top = Pixels::ZERO;
    let full_bottom = bounds.size.height.max(px(0.0));
    let Some(scroll_handle) = scroll_handle else {
        return (full_top, full_bottom);
    };

    let viewport = scroll_handle.bounds();
    let top = (viewport.top() - bounds.top()).max(Pixels::ZERO);
    let bottom = (viewport.bottom() - bounds.top())
        .max(Pixels::ZERO)
        .min(full_bottom);
    if bottom <= top {
        (full_top, full_bottom)
    } else {
        (top, bottom)
    }
}

pub(super) fn visible_plain_line_range(
    line_count: usize,
    line_height: Pixels,
    visible_top: Pixels,
    visible_bottom: Pixels,
    guard_rows: usize,
) -> Range<usize> {
    if line_count == 0 {
        return 0..0;
    }
    let safe_line_height = if line_height <= px(0.0) {
        px(1.0)
    } else {
        line_height
    };
    let start_row = (f32::from(visible_top) / f32::from(safe_line_height))
        .floor()
        .max(0.0) as usize;
    let end_row = (f32::from(visible_bottom) / f32::from(safe_line_height))
        .ceil()
        .max(0.0) as usize;
    let start = start_row
        .saturating_sub(guard_rows)
        .min(line_count.saturating_sub(1));
    let mut end = end_row
        .saturating_add(guard_rows.saturating_add(1))
        .min(line_count);
    if end <= start {
        end = (start + 1).min(line_count);
    }
    start..end
}

pub(super) fn byte_range_for_line_range<S: LineStartLookup + ?Sized>(
    line_starts: &S,
    text_len: usize,
    line_range: Range<usize>,
) -> Range<usize> {
    if line_range.is_empty() {
        return 0..0;
    }

    let start = line_starts
        .line_start(line_range.start)
        .unwrap_or(text_len)
        .min(text_len);
    let end = line_starts
        .line_start(line_range.end)
        .unwrap_or(text_len)
        .min(text_len);
    start.min(end)..end.max(start)
}

pub(super) fn wrapped_line_index_for_y(y_offsets: &[Pixels], local_y: Pixels) -> usize {
    let line_count = y_offsets.len();
    if line_count == 0 {
        return 0;
    }
    y_offsets[..line_count]
        .partition_point(|&y| y <= local_y)
        .saturating_sub(1)
        .min(line_count.saturating_sub(1))
}

pub(super) fn visible_wrapped_line_range(
    y_offsets: &[Pixels],
    line_height: Pixels,
    visible_top: Pixels,
    visible_bottom: Pixels,
    guard_rows: usize,
) -> Range<usize> {
    let line_count = y_offsets.len();
    if line_count == 0 {
        return 0..0;
    }
    let safe_line_height = if line_height <= px(0.0) {
        px(1.0)
    } else {
        line_height
    };

    let guard = safe_line_height * guard_rows as f32;
    let top = (visible_top - guard).max(Pixels::ZERO);
    let bottom = (visible_bottom + guard).max(top);
    let start = wrapped_line_index_for_y(y_offsets, top).min(line_count.saturating_sub(1));
    let mut end = y_offsets.partition_point(|&y| y <= bottom).min(line_count);
    if end <= start {
        end = (start + 1).min(line_count);
    }
    start..end
}

#[cfg(test)]
pub(super) fn total_wrap_rows(row_counts: &[usize]) -> usize {
    row_counts
        .iter()
        .copied()
        .map(|rows| rows.max(1))
        .sum::<usize>()
        .max(1)
}

pub(super) fn wrap_columns_for_width(wrap_width: Pixels, font_size: Pixels) -> usize {
    let width_px = f32::from(wrap_width.max(px(1.0)));
    let font_px = f32::from(font_size.max(px(1.0)));
    let advance_px = (font_px * TEXT_INPUT_WRAP_CHAR_ADVANCE_FACTOR).max(1.0);
    (width_px / advance_px).floor().max(1.0) as usize
}

/// Display-column width of a single line with tabs expanded to the standard
/// tab stop, without wrapping. Used to size content-width layout so the
/// horizontal scroll bound reflects rendered tab expansion instead of raw byte
/// length (a tab is one byte but advances to the next tab stop when rendered).
#[inline]
pub(super) fn line_display_columns(line_text: &str, tab_stop: usize) -> usize {
    let bytes = line_text.as_bytes();
    let tab_stop = tab_stop.max(1);

    // ASCII fast path: jump between tabs and advance whole segments at once.
    if line_text.is_ascii() {
        let mut column = 0usize;
        let mut pos = 0usize;
        for tab_pos in memchr::memchr_iter(b'\t', bytes) {
            column += tab_pos - pos;
            column += tab_stop - (column % tab_stop);
            pos = tab_pos + 1;
        }
        return column + (bytes.len() - pos);
    }

    // Non-ASCII fallback: count each char as one column (a safe under-bound the
    // caller pairs with byte length, which over-counts multi-byte glyphs).
    let mut column = 0usize;
    for ch in line_text.chars() {
        if ch == '\t' {
            column += tab_stop - (column % tab_stop);
        } else {
            column += 1;
        }
    }
    column
}

pub(super) fn estimate_wrap_rows_for_text(
    text: &str,
    wrap_columns: usize,
    tab_stop: usize,
) -> Vec<usize> {
    let line_starts = compute_line_starts(text);
    let mut rows = Vec::with_capacity(line_starts.len().max(1));
    estimate_wrap_rows_with_line_starts(
        text,
        line_starts.as_slice(),
        wrap_columns,
        tab_stop,
        &mut rows,
    );
    rows
}

pub(super) fn estimate_wrap_rows_with_line_starts(
    text: &str,
    line_starts: &[usize],
    wrap_columns: usize,
    tab_stop: usize,
    rows: &mut Vec<usize>,
) {
    let line_count = line_starts.len().max(1);
    rows.resize(line_count, 1);
    for (line_ix, row_slot) in rows.iter_mut().take(line_count).enumerate() {
        if line_ix > 0 && line_ix % TEXT_INPUT_WRAP_BACKGROUND_YIELD_EVERY_ROWS == 0 {
            std::thread::yield_now();
        }
        let line_text = line_text_for_index(text, line_starts, line_ix);
        *row_slot = estimate_wrap_rows_for_line(line_text, wrap_columns, tab_stop);
    }
}

pub(super) fn estimate_wrap_rows_budgeted(
    text: &str,
    line_starts: &[usize],
    wrap_columns: usize,
    tab_stop: usize,
    rows: &mut [usize],
    current: &[bool],
    budget: Duration,
) -> bool {
    let line_count = line_starts.len().min(rows.len());
    let mut changed = false;

    let start = Instant::now();
    for (line_ix, row_slot) in rows.iter_mut().take(line_count).enumerate() {
        if line_ix > 0
            && line_ix % TEXT_INPUT_WRAP_BACKGROUND_YIELD_EVERY_ROWS == 0
            && start.elapsed() >= budget
        {
            break;
        }
        if !current.get(line_ix).copied().unwrap_or(false) {
            let line_text = line_text_for_index(text, line_starts, line_ix);
            let estimate = estimate_wrap_rows_for_line(line_text, wrap_columns, tab_stop);
            changed |= *row_slot != estimate;
            *row_slot = estimate;
        }
    }
    changed
}

#[inline]
pub(super) fn estimate_wrap_rows_for_line(
    line_text: &str,
    wrap_columns: usize,
    tab_stop: usize,
) -> usize {
    if line_text.is_empty() {
        return 1;
    }
    let wrap_columns = wrap_columns.max(1);
    let tab_stop = tab_stop.max(1);
    let bytes = line_text.as_bytes();

    // ASCII fast path: process segments between tabs in O(1) each
    // instead of iterating character by character.
    if line_text.is_ascii() {
        let mut rows = 1usize;
        let mut column = 0usize;
        let mut pos = 0usize;

        if wrap_columns > tab_stop {
            for tab_pos in memchr::memchr_iter(b'\t', bytes) {
                let seg = tab_pos - pos;
                if seg > 0 {
                    advance_ascii_segment(&mut rows, &mut column, seg, wrap_columns);
                }
                advance_ascii_tab_common(&mut rows, &mut column, wrap_columns, tab_stop);
                pos = tab_pos + 1;
            }
        } else {
            for tab_pos in memchr::memchr_iter(b'\t', bytes) {
                let seg = tab_pos - pos;
                if seg > 0 {
                    advance_ascii_segment(&mut rows, &mut column, seg, wrap_columns);
                }
                advance_ascii_tab_general(&mut rows, &mut column, wrap_columns, tab_stop);
                pos = tab_pos + 1;
            }
        }

        let trailing = bytes.len() - pos;
        if trailing > 0 {
            advance_ascii_segment(&mut rows, &mut column, trailing, wrap_columns);
        }
        return rows.max(1);
    }

    // Non-ASCII fallback: character-by-character scan
    let mut rows = 1usize;
    let mut column = 0usize;
    for ch in line_text.chars() {
        let width = if ch == '\t' {
            tab_stop - column % tab_stop
        } else {
            1
        };

        if width >= wrap_columns {
            if column > 0 {
                rows = rows.saturating_add(1);
            }
            rows = rows.saturating_add(width / wrap_columns);
            column = width % wrap_columns;
            if column == 0 {
                column = wrap_columns;
            }
            continue;
        }

        if column + width > wrap_columns {
            rows = rows.saturating_add(1);
            column = width;
        } else {
            column += width;
        }
    }
    rows.max(1)
}

/// Advance column by `segment_len` ASCII characters (width 1 each),
/// updating rows and column for wraps. O(1) per segment.
#[inline]
pub(super) fn advance_ascii_segment(
    rows: &mut usize,
    column: &mut usize,
    segment_len: usize,
    wrap_columns: usize,
) {
    let remaining = wrap_columns - *column;
    if segment_len <= remaining {
        *column += segment_len;
    } else {
        let after = segment_len - remaining;
        *rows += 1 + after / wrap_columns;
        *column = after % wrap_columns;
    }
}

#[inline]
pub(super) fn advance_ascii_tab_common(
    rows: &mut usize,
    column: &mut usize,
    wrap_columns: usize,
    tab_stop: usize,
) {
    let tab_width = tab_stop - *column % tab_stop;
    if *column > wrap_columns - tab_width {
        *rows += 1;
        *column = tab_width;
    } else {
        *column += tab_width;
    }
}

#[inline]
pub(super) fn advance_ascii_tab_general(
    rows: &mut usize,
    column: &mut usize,
    wrap_columns: usize,
    tab_stop: usize,
) {
    let rem = *column % tab_stop;
    let tab_width = if rem == 0 { tab_stop } else { tab_stop - rem };
    if tab_width >= wrap_columns {
        if *column > 0 {
            *rows += 1;
        }
        *rows += tab_width / wrap_columns;
        *column = tab_width % wrap_columns;
        if *column == 0 {
            *column = wrap_columns;
        }
    } else if *column + tab_width > wrap_columns {
        *rows += 1;
        *column = tab_width;
    } else {
        *column += tab_width;
    }
}
