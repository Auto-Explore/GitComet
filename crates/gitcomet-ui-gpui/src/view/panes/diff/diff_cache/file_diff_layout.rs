//! Layout comparison of a file diff's change blocks (#883): the blocks it
//! judges take their row kinds and word marks from it, and every write that
//! touches one acts on all of it.

use std::ops::Range;
use std::sync::Arc;

use super::{
    FileDiffCacheError, IndexedFileDiffSource, InlineLine, PagedFileDiffInlineRows,
    PagedFileDiffRows, StreamedFileDiffSource, line_number,
};
use crate::view::rows;
use crate::view::{DiffCaseMode, DiffComparison, DiffWhitespaceMode};
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::file_diff::{FileDiffPlan, FileDiffPlanRun, FileDiffRowKind, LineToRowMap};
use gitcomet_core::layout_diff::{
    ComparedBlock, LayoutLexer, LayoutOptions, LayoutRules, LexState, SpanKind, WordSpan,
    compare_block,
};
use gitcomet_core::services::CancellationToken;

/// The change blocks layout comparison judged, in row order. Rows outside
/// them keep the ordinary comparison.
#[derive(Debug)]
pub(super) struct LayoutTable {
    blocks: Vec<LayoutBlock>,
}

#[derive(Debug)]
struct LayoutBlock {
    split_rows: Range<usize>,
    inline_rows: Range<usize>,
    /// Zero-based, as `old` and `new` index them.
    old_lines: Range<usize>,
    new_lines: Range<usize>,
    old: Vec<LineMarks>,
    new: Vec<LineMarks>,
}

/// One line's marks inside a judged block.
#[derive(Debug)]
struct LineMarks {
    changed: Arc<[Range<usize>]>,
    /// Text a line break moved where it may change meaning.
    moved: Arc<[Range<usize>]>,
}

impl LineMarks {
    fn new(spans: Vec<WordSpan>) -> Self {
        let kind_ranges = |kind: SpanKind| -> Arc<[Range<usize>]> {
            let ranges: Vec<_> = spans
                .iter()
                .filter(|span| span.kind == kind)
                .map(|span| span.range.clone())
                .collect();
            if ranges.is_empty() {
                rows::no_word_ranges()
            } else {
                ranges.into()
            }
        };
        Self {
            changed: kind_ranges(SpanKind::Changed),
            moved: kind_ranges(SpanKind::Moved),
        }
    }

    fn is_marked(&self) -> bool {
        !self.changed.is_empty() || !self.moved.is_empty()
    }
}

impl LayoutBlock {
    fn new(block: PlanBlock, compared: ComparedBlock) -> Self {
        let lines = |marks: Vec<Vec<WordSpan>>| marks.into_iter().map(LineMarks::new).collect();
        Self {
            split_rows: block.split_rows,
            inline_rows: block.inline_rows,
            old_lines: block.old_lines,
            new_lines: block.new_lines,
            old: lines(compared.old),
            new: lines(compared.new),
        }
    }

    /// The marks on a one-based line of either side.
    fn marks(&self, old: bool, line: u32) -> Option<&LineMarks> {
        let (lines, marks) = if old {
            (&self.old_lines, &self.old)
        } else {
            (&self.new_lines, &self.new)
        };
        let ix = usize::try_from(line).ok()?.checked_sub(1)?;
        marks.get(ix.checked_sub(lines.start)?)
    }

    fn marked(&self, old: bool, line: Option<u32>) -> bool {
        line.and_then(|line| self.marks(old, line))
            .is_some_and(LineMarks::is_marked)
    }

    /// The side and zero-based line the block's inline row `row` draws: its
    /// old lines first, then its new lines, so each side reads whole.
    fn inline_side(&self, row: usize) -> (bool, usize) {
        let offset = row - self.inline_rows.start;
        match offset.checked_sub(self.old_lines.len()) {
            None => (true, self.old_lines.start + offset),
            Some(new_offset) => (false, self.new_lines.start + new_offset),
        }
    }

    /// The block's one-based lines on each side.
    fn lines(&self) -> CompareBlockLines {
        let one_based = |lines: &Range<usize>| lines.start + 1..lines.end + 1;
        CompareBlockLines {
            old: one_based(&self.old_lines),
            new: one_based(&self.new_lines),
        }
    }
}

/// A compared block's one-based lines, which a write touching it takes whole.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct CompareBlockLines {
    pub(in crate::view) old: Range<usize>,
    pub(in crate::view) new: Range<usize>,
}

impl LayoutTable {
    fn block_for_split_row(&self, row: usize) -> Option<&LayoutBlock> {
        let ix = self
            .blocks
            .partition_point(|block| block.split_rows.end <= row);
        self.blocks
            .get(ix)
            .filter(|block| block.split_rows.contains(&row))
    }

    fn block_for_inline_row(&self, row: usize) -> Option<&LayoutBlock> {
        let ix = self
            .blocks
            .partition_point(|block| block.inline_rows.end <= row);
        self.blocks
            .get(ix)
            .filter(|block| block.inline_rows.contains(&row))
    }

    /// The line a judged block's inline row draws; `None` outside one.
    pub(super) fn inline_line(&self, row: usize) -> Option<InlineLine> {
        let (old, line_ix) = self.block_for_inline_row(row)?.inline_side(row);
        Some(if old {
            InlineLine::Old(line_ix)
        } else {
            InlineLine::New(line_ix)
        })
    }
}

/// One change block of the plan: a maximal run of runs that are not context.
struct PlanBlock {
    split_rows: Range<usize>,
    inline_rows: Range<usize>,
    old_lines: Range<usize>,
    new_lines: Range<usize>,
}

fn plan_blocks(plan: &FileDiffPlan) -> Vec<PlanBlock> {
    // A one-for-one line edit can't rewrap text. Keep the line comparison
    // there, and at EOF if changing the final newline needs to stay visible.
    let candidate = |block: &PlanBlock| {
        (block.old_lines.len() != 1 || block.new_lines.len() != 1)
            && (block.split_rows.end != plan.row_count || plan.eof_newline.is_none())
    };
    let mut blocks = Vec::new();
    let mut open: Option<PlanBlock> = None;
    let (mut split, mut inline, mut old, mut new) = (0, 0, 0, 0);
    for run in &plan.runs {
        let (old_start, old_len, new_start, new_len) = match *run {
            FileDiffPlanRun::Context {
                old_start,
                new_start,
                len,
            }
            | FileDiffPlanRun::Modify {
                old_start,
                new_start,
                len,
            } => (old_start, len, new_start, len),
            FileDiffPlanRun::Remove { old_start, len } => (old_start, len, new, 0),
            FileDiffPlanRun::Add { new_start, len } => (old, 0, new_start, len),
        };
        if matches!(run, FileDiffPlanRun::Context { .. }) {
            blocks.extend(open.take().filter(candidate));
        } else {
            let block = open.get_or_insert(PlanBlock {
                split_rows: split..split,
                inline_rows: inline..inline,
                old_lines: old_start..old_start,
                new_lines: new_start..new_start,
            });
            block.split_rows.end = split + run.row_len();
            block.inline_rows.end = inline + run.inline_row_len();
            block.old_lines.end = old_start + old_len;
            block.new_lines.end = new_start + new_len;
        }
        split += run.row_len();
        inline += run.inline_row_len();
        old = old_start + old_len;
        new = new_start + new_len;
    }
    blocks.extend(open.filter(candidate));
    blocks
}

/// A block's lines on one side, and the lexer state it starts in.
struct SideBlock<'a> {
    start: LexState,
    lines: Vec<&'a str>,
}

/// Streams one side once, keeping each block's lines and starting state.
/// `None` when the side's text no longer matches its index.
fn side_blocks<'a>(
    source: &IndexedFileDiffSource,
    text: &'a str,
    lines_of: impl Fn(&PlanBlock) -> Range<usize>,
    blocks: &[PlanBlock],
    rules: &LayoutRules,
) -> Option<Vec<SideBlock<'a>>> {
    let line = |ix: usize| text.get(source.line_byte_range(ix)?);
    let mut lexer = LayoutLexer::new(rules);
    let mut lexed = 0;
    blocks
        .iter()
        .map(|block| {
            let lines = lines_of(block);
            for ix in lexed..lines.start {
                lexer.advance_line(line(ix)?);
            }
            let start = lexer.state();
            let mut texts = Vec::with_capacity(lines.len());
            for ix in lines.clone() {
                let text = line(ix)?;
                texts.push(text);
                lexer.advance_line(text);
            }
            lexed = lexed.max(lines.end);
            Some(SideBlock {
                start,
                lines: texts,
            })
        })
        .collect()
}

/// Compares the layout of each change block. `Ok(None)` when no block could
/// be judged, or a side is too large or not text: the diff keeps the
/// ordinary comparison throughout.
pub(super) fn compare_layout(
    plan: &FileDiffPlan,
    old_source: &IndexedFileDiffSource,
    new_source: &IndexedFileDiffSource,
    rules: &LayoutRules,
    comparison: DiffComparison,
    cancel: &CancellationToken,
) -> Result<Option<LayoutTable>, FileDiffCacheError> {
    if [old_source, new_source]
        .iter()
        .any(|side| side.source_len == 0 || side.source_len > super::LAYOUT_MAX_SIDE_BYTES)
    {
        return Ok(None);
    }
    let mut blocks = plan_blocks(plan);
    if blocks.is_empty() {
        return Ok(None);
    }
    let (Some(old_text), Some(new_text)) = (old_source.layout_text(), new_source.layout_text())
    else {
        return Ok(None);
    };
    // A pure insertion or deletion can only be layout if it's blank.
    // Check this before lexing the unchanged lines leading up to it.
    let blank = |source: &IndexedFileDiffSource, text: &str, lines: &Range<usize>| {
        lines.clone().all(|ix| {
            source
                .line_byte_range(ix)
                .and_then(|range| text.get(range))
                .is_some_and(|line| line.trim().is_empty())
        })
    };
    blocks.retain(|block| {
        (!block.old_lines.is_empty() || blank(new_source, &new_text, &block.new_lines))
            && (!block.new_lines.is_empty() || blank(old_source, &old_text, &block.old_lines))
    });
    let (Some(old_sides), Some(new_sides)) = (
        side_blocks(
            old_source,
            &old_text,
            |block| block.old_lines.clone(),
            &blocks,
            rules,
        ),
        side_blocks(
            new_source,
            &new_text,
            |block| block.new_lines.clone(),
            &blocks,
            rules,
        ),
    ) else {
        return Ok(None);
    };
    let options = LayoutOptions {
        rules,
        ignore_case: comparison.case == DiffCaseMode::Ignore,
        ignore_whitespace: comparison.whitespace == DiffWhitespaceMode::Ignore,
    };
    let mut judged = Vec::new();
    for ((block, old), new) in blocks.into_iter().zip(old_sides).zip(new_sides) {
        let compared = compare_block(
            &old.lines,
            &new.lines,
            [old.start, new.start],
            options,
            cancel,
        )
        .map_err(|_| FileDiffCacheError::Cancelled)?;
        if let Some(compared) = compared
            && compared.rewrapped
        {
            judged.push(LayoutBlock::new(block, compared));
        }
    }
    Ok((!judged.is_empty()).then_some(LayoutTable { blocks: judged }))
}

impl StreamedFileDiffSource {
    /// Rows inside a judged block show as changed only where a side has
    /// marks: both sides make a modification, one an addition or removal,
    /// neither context. Inline, the block shows its old lines, then its new
    /// lines, and the line maps point there. The block's marks already fold
    /// case, so no row in it is a case-only pair to show once.
    pub(super) fn apply_layout(
        &mut self,
        table: LayoutTable,
        old_line_to_inline_row: &mut LineToRowMap,
        new_line_to_inline_row: &mut LineToRowMap,
    ) {
        for block in &table.blocks {
            for flag in self
                .case_only
                .split
                .get_mut(block.split_rows.clone())
                .into_iter()
                .flatten()
            {
                *flag = false;
            }
            for flag in self
                .case_only
                .inline_removals
                .get_mut(block.inline_rows.clone())
                .into_iter()
                .flatten()
            {
                *flag = false;
            }
            for row in block.split_rows.clone() {
                let Some(source) = self.split_row(row) else {
                    continue;
                };
                self.split_visual_kinds[row] = match (
                    block.marked(true, source.old_line),
                    block.marked(false, source.new_line),
                ) {
                    (true, true) => FileDiffRowKind::Modify,
                    (true, false) => FileDiffRowKind::Remove,
                    (false, true) => FileDiffRowKind::Add,
                    (false, false) => FileDiffRowKind::Context,
                };
            }
            for row in block.inline_rows.clone() {
                let (old, line_ix) = block.inline_side(row);
                if old {
                    old_line_to_inline_row.set(line_ix, row);
                } else {
                    new_line_to_inline_row.set(line_ix, row);
                }
                self.inline_visual_kinds[row] = match (old, block.marked(old, line_number(line_ix)))
                {
                    (true, true) => DiffLineKind::Remove,
                    (false, true) => DiffLineKind::Add,
                    (_, false) => DiffLineKind::Context,
                };
            }
        }
        self.layout = Some(table);
    }
}

impl PagedFileDiffRows {
    /// A split row side's marks: `None` outside a judged block, `Some(None)`
    /// for a side with no line in one.
    fn layout_marks(&self, row: usize, old: bool) -> Option<Option<&LineMarks>> {
        let block = self.source.layout.as_ref()?.block_for_split_row(row)?;
        let source = self.source.split_row(row)?;
        let line = if old {
            source.old_line
        } else {
            source.new_line
        };
        Some(line.and_then(|line| block.marks(old, line)))
    }

    /// A split row side's changed words inside a judged block; `None`
    /// outside one.
    pub(in crate::view) fn layout_changed_ranges(
        &self,
        row: usize,
        old: bool,
    ) -> Option<Arc<[Range<usize>]>> {
        let marks = self.layout_marks(row, old)?;
        Some(marks.map_or_else(rows::no_word_ranges, |marks| Arc::clone(&marks.changed)))
    }

    /// A split row side's moved words; empty outside a judged block.
    pub(in crate::view) fn layout_moved_ranges(
        &self,
        row: usize,
        old: bool,
    ) -> Arc<[Range<usize>]> {
        self.layout_marks(row, old)
            .flatten()
            .map_or_else(rows::no_word_ranges, |marks| Arc::clone(&marks.moved))
    }

    /// The judged block a split row is in, which a write takes whole.
    pub(in crate::view) fn compared_block_lines(&self, row: usize) -> Option<CompareBlockLines> {
        Some(
            self.source
                .layout
                .as_ref()?
                .block_for_split_row(row)?
                .lines(),
        )
    }
}

impl PagedFileDiffInlineRows {
    /// Read the marks from the same mapping as the row, without building
    /// another copy of the line and its patch prefix for each kind of mark.
    fn layout_marks(&self, row: usize) -> Option<Option<&LineMarks>> {
        let block = self.source.layout.as_ref()?.block_for_inline_row(row)?;
        let (old, line_ix) = block.inline_side(row);
        Some(line_number(line_ix).and_then(|line| block.marks(old, line)))
    }

    /// An inline row's changed words inside a judged block; `None` outside
    /// one.
    pub(in crate::view) fn layout_changed_ranges(&self, row: usize) -> Option<Arc<[Range<usize>]>> {
        let marks = self.layout_marks(row)?;
        Some(marks.map_or_else(rows::no_word_ranges, |marks| Arc::clone(&marks.changed)))
    }

    /// An inline row's moved words; empty outside a judged block.
    pub(in crate::view) fn layout_moved_ranges(&self, row: usize) -> Arc<[Range<usize>]> {
        self.layout_marks(row)
            .flatten()
            .map_or_else(rows::no_word_ranges, |marks| Arc::clone(&marks.moved))
    }

    /// The judged block an inline row is in, which a write takes whole.
    pub(in crate::view) fn compared_block_lines(&self, row: usize) -> Option<CompareBlockLines> {
        Some(
            self.source
                .layout
                .as_ref()?
                .block_for_inline_row(row)?
                .lines(),
        )
    }
}
