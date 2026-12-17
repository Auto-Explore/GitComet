use super::super::*;
use crate::view::diff_utils::diff_content_line_text;
use gitcomet_core::domain::DiffRowProvider;
use smallvec::SmallVec;

pub(in crate::view) const PATCH_DIFF_PAGE_SIZE: usize = 256;

#[derive(Clone, Copy, Debug, Default)]
struct DiffLineNumberState {
    old_line: Option<u32>,
    new_line: Option<u32>,
}

pub(crate) struct PagedPatchDiffRowsSliceIter<'a> {
    provider: &'a PagedPatchDiffRows,
    next_ix: usize,
    end_ix: usize,
    current_page_ix: Option<usize>,
    current_page: Option<Arc<[AnnotatedDiffLine]>>,
}

impl<'a> PagedPatchDiffRowsSliceIter<'a> {
    fn empty(provider: &'a PagedPatchDiffRows) -> Self {
        Self {
            provider,
            next_ix: 0,
            end_ix: 0,
            current_page_ix: None,
            current_page: None,
        }
    }

    fn new(provider: &'a PagedPatchDiffRows, start: usize, end: usize) -> Self {
        Self {
            provider,
            next_ix: start,
            end_ix: end,
            current_page_ix: None,
            current_page: None,
        }
    }
}

impl Iterator for PagedPatchDiffRowsSliceIter<'_> {
    type Item = AnnotatedDiffLine;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next_ix >= self.end_ix {
            return None;
        }

        let page_ix = self.next_ix / self.provider.page_size;
        if self.current_page_ix != Some(page_ix) {
            self.current_page = self.provider.load_page(page_ix);
            self.current_page_ix = Some(page_ix);
        }

        let page_row_ix = self.next_ix % self.provider.page_size;
        let row = self.current_page.as_ref()?.get(page_row_ix)?.clone();
        self.next_ix += 1;
        Some(row)
    }
}

#[derive(Debug)]
pub(in crate::view) struct PagedPatchDiffRows {
    pub(super) diff: Arc<gitcomet_core::domain::Diff>,
    page_size: usize,
    page_start_states: std::sync::Mutex<Vec<DiffLineNumberState>>,
    pages: std::sync::Mutex<FxHashMap<usize, Arc<[AnnotatedDiffLine]>>>,
}

impl PagedPatchDiffRows {
    pub(in crate::view) fn new(diff: Arc<gitcomet_core::domain::Diff>, page_size: usize) -> Self {
        let page_size = page_size.max(1);
        Self {
            diff,
            page_size,
            page_start_states: std::sync::Mutex::new(vec![DiffLineNumberState::default()]),
            pages: std::sync::Mutex::new(FxHashMap::default()),
        }
    }

    fn ensure_page_start_state(&self, page_ix: usize) -> Option<DiffLineNumberState> {
        let page_count = self.diff.lines.len().div_ceil(self.page_size);
        if page_ix >= page_count {
            return None;
        }
        {
            let states = self.page_start_states.lock().ok()?;
            if let Some(&state) = states.get(page_ix) {
                return Some(state);
            }
        }
        let mut states = self.page_start_states.lock().ok()?;
        while states.len() <= page_ix {
            let prev_ix = states.len() - 1;
            let mut state = states[prev_ix];
            let start = prev_ix * self.page_size;
            let end = (start + self.page_size).min(self.diff.lines.len());
            for line in &self.diff.lines[start..end] {
                state = Self::advance_state(state, line);
            }
            states.push(state);
        }
        Some(states[page_ix])
    }

    fn page_bounds(&self, page_ix: usize) -> Option<(usize, usize)> {
        let start = page_ix.saturating_mul(self.page_size);
        (start < self.diff.lines.len()).then(|| {
            let end = start
                .saturating_add(self.page_size)
                .min(self.diff.lines.len());
            (start, end)
        })
    }

    fn parse_hunk_start(text: &str) -> Option<(u32, u32)> {
        let text = text.strip_prefix("@@")?.trim_start();
        let text = text.split("@@").next()?.trim();
        let mut it = text.split_whitespace();
        let old = it.next()?.strip_prefix('-')?;
        let new = it.next()?.strip_prefix('+')?;
        let old_start = old.split(',').next()?.parse::<u32>().ok()?;
        let new_start = new.split(',').next()?.parse::<u32>().ok()?;
        Some((old_start, new_start))
    }

    fn advance_state(
        mut state: DiffLineNumberState,
        line: &gitcomet_core::domain::DiffLine,
    ) -> DiffLineNumberState {
        if line.text.raw_bytes().starts_with(b"\\") {
            return state;
        }
        match line.kind {
            gitcomet_core::domain::DiffLineKind::Hunk => {
                if let Some((old_start, new_start)) = Self::parse_hunk_start(line.text.as_ref()) {
                    state.old_line = Some(old_start);
                    state.new_line = Some(new_start);
                } else {
                    state.old_line = None;
                    state.new_line = None;
                }
            }
            gitcomet_core::domain::DiffLineKind::Context => {
                if let Some(v) = state.old_line.as_mut() {
                    *v += 1;
                }
                if let Some(v) = state.new_line.as_mut() {
                    *v += 1;
                }
            }
            gitcomet_core::domain::DiffLineKind::Remove => {
                if let Some(v) = state.old_line.as_mut() {
                    *v += 1;
                }
            }
            gitcomet_core::domain::DiffLineKind::Add => {
                if let Some(v) = state.new_line.as_mut() {
                    *v += 1;
                }
            }
            gitcomet_core::domain::DiffLineKind::Header => {}
        }
        state
    }

    fn build_page(&self, page_ix: usize) -> Option<Arc<[AnnotatedDiffLine]>> {
        let (start, end) = self.page_bounds(page_ix)?;
        let mut state = self.ensure_page_start_state(page_ix)?;
        let mut rows = Vec::with_capacity(end - start);

        for line in &self.diff.lines[start..end] {
            let (old_line, new_line) = match line.kind {
                _ if line.text.raw_bytes().starts_with(b"\\") => (None, None),
                gitcomet_core::domain::DiffLineKind::Context => (state.old_line, state.new_line),
                gitcomet_core::domain::DiffLineKind::Remove => (state.old_line, None),
                gitcomet_core::domain::DiffLineKind::Add => (None, state.new_line),
                gitcomet_core::domain::DiffLineKind::Header
                | gitcomet_core::domain::DiffLineKind::Hunk => (None, None),
            };
            rows.push(AnnotatedDiffLine {
                kind: line.kind,
                text: line.text.clone(),
                old_line,
                new_line,
            });
            state = Self::advance_state(state, line);
        }

        Some(Arc::from(rows))
    }

    fn load_page(&self, page_ix: usize) -> Option<Arc<[AnnotatedDiffLine]>> {
        if let Ok(pages) = self.pages.lock()
            && let Some(page) = pages.get(&page_ix)
        {
            return Some(Arc::clone(page));
        }

        let page = self.build_page(page_ix)?;
        if let Ok(mut pages) = self.pages.lock() {
            return Some(Arc::clone(
                pages.entry(page_ix).or_insert_with(|| Arc::clone(&page)),
            ));
        }
        Some(page)
    }

    /// A line's text without building (and caching) its page.
    pub(in crate::view) fn line_text(
        &self,
        ix: usize,
    ) -> Option<gitcomet_core::domain::SharedLineText> {
        self.diff.lines.get(ix).map(|line| line.text.clone())
    }

    pub(in crate::view) fn content_line_text(
        &self,
        ix: usize,
    ) -> Option<gitcomet_core::file_diff::FileDiffLineText> {
        let line = self.diff.lines.get(ix)?;
        Some(crate::view::diff_utils::diff_content_line_slice(
            line.kind, &line.text,
        ))
    }

    fn row_at(&self, ix: usize) -> Option<AnnotatedDiffLine> {
        if ix >= self.diff.lines.len() {
            return None;
        }
        let page_ix = ix / self.page_size;
        let row_ix = ix % self.page_size;
        let page = self.load_page(page_ix)?;
        page.get(row_ix).cloned()
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn cached_page_count(&self) -> usize {
        self.pages.lock().map(|pages| pages.len()).unwrap_or(0)
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn materialized_row_count(&self) -> usize {
        self.pages
            .lock()
            .map(|pages| pages.values().map(|page| page.len()).sum())
            .unwrap_or(0)
    }
}

impl gitcomet_core::domain::DiffRowProvider for PagedPatchDiffRows {
    type RowRef = AnnotatedDiffLine;
    type SliceIter<'a>
        = PagedPatchDiffRowsSliceIter<'a>
    where
        Self: 'a;

    fn len_hint(&self) -> usize {
        self.diff.lines.len()
    }

    fn row(&self, ix: usize) -> Option<Self::RowRef> {
        self.row_at(ix)
    }

    fn slice(&self, start: usize, end: usize) -> Self::SliceIter<'_> {
        if start >= end || start >= self.diff.lines.len() {
            return PagedPatchDiffRowsSliceIter::empty(self);
        }
        let end = end.min(self.diff.lines.len());
        PagedPatchDiffRowsSliceIter::new(self, start, end)
    }
}

/// Source indices for a contiguous edit. Pair by position just as the split
/// view does, without loading annotated rows or computing any word diffs.
#[derive(Debug, Default)]
pub(in crate::view::panes::diff) struct PatchEdit {
    sources: Range<usize>,
    removed: Vec<usize>,
    added: Vec<usize>,
}

impl PatchEdit {
    fn read_from(
        &mut self,
        start: usize,
        kind: impl Fn(usize) -> Option<gitcomet_core::domain::DiffLineKind>,
    ) {
        use gitcomet_core::domain::DiffLineKind as DK;

        self.removed.clear();
        self.added.clear();
        let mut ix = start;
        loop {
            match kind(ix) {
                Some(DK::Remove) => self.removed.push(ix),
                Some(DK::Add) => self.added.push(ix),
                _ => break,
            }
            ix += 1;
        }
        self.sources = start..ix;
    }

    fn len(&self) -> usize {
        self.removed.len().max(self.added.len())
    }

    /// The first line visited can be on either side or midway through an edit.
    /// Keep its indices while scrolling within that edit.
    pub(super) fn pair_for(
        &mut self,
        src_ix: usize,
        kind: impl Fn(usize) -> Option<gitcomet_core::domain::DiffLineKind>,
    ) -> Option<(usize, usize)> {
        use gitcomet_core::domain::DiffLineKind as DK;

        if !self.sources.contains(&src_ix) {
            let mut first = src_ix;
            while first > 0 && matches!(kind(first - 1), Some(DK::Remove | DK::Add)) {
                first -= 1;
            }
            self.read_from(first, &kind);
        }
        let side = match kind(src_ix)? {
            DK::Remove => &self.removed,
            DK::Add => &self.added,
            _ => return None,
        };
        let row = side.binary_search(&src_ix).ok()?;
        Some((*self.removed.get(row)?, *self.added.get(row)?))
    }
}

#[derive(Debug, Default)]
struct PatchSplitMaterializationState {
    /// Each visited page contains a prefix through its last requested row.
    pages: Vec<Vec<PatchSplitRow>>,
    next_row: usize,
    next_src_ix: usize,
    edit: PatchEdit,
    next_pair: usize,
}

#[derive(Debug)]
pub(in crate::view) struct PagedPatchSplitRows {
    source: Arc<PagedPatchDiffRows>,
    len_hint: usize,
    state: std::sync::Mutex<PatchSplitMaterializationState>,
}

impl PagedPatchSplitRows {
    #[cfg(test)]
    pub(in crate::view) fn new(source: Arc<PagedPatchDiffRows>) -> Self {
        let len_hint = Self::count_rows(source.diff.lines.as_slice());
        Self::new_with_len_hint(source, len_hint)
    }

    pub(in crate::view) fn new_with_len_hint(
        source: Arc<PagedPatchDiffRows>,
        len_hint: usize,
    ) -> Self {
        Self {
            source,
            len_hint,
            state: std::sync::Mutex::new(PatchSplitMaterializationState::default()),
        }
    }

    #[cfg(test)]
    fn count_rows(lines: &[gitcomet_core::domain::DiffLine]) -> usize {
        use gitcomet_core::domain::DiffLineKind as DK;

        let mut out = 0usize;
        let mut pending_removes = 0usize;
        let mut pending_adds = 0usize;

        for line in lines {
            match line.kind {
                DK::Remove => {
                    pending_removes += 1;
                }
                DK::Add => {
                    pending_adds += 1;
                }
                DK::Context | DK::Header | DK::Hunk => {
                    out += pending_removes.max(pending_adds);
                    pending_removes = 0;
                    pending_adds = 0;
                    out += 1;
                }
            }
        }
        out += pending_removes.max(pending_adds);
        out
    }

    /// Keep a partially visited edit as indices so the alignment of a large
    /// replacement does not require building both sides of every row.
    fn in_edit(&self, state: &mut PatchSplitMaterializationState) -> bool {
        use gitcomet_core::domain::DiffLineKind as DK;

        if state.next_pair < state.edit.len() {
            return true;
        }
        let source = &self.source.diff.lines;
        let kind = |ix: usize| source.get(ix).map(|line| line.kind);
        if !matches!(kind(state.next_src_ix), Some(DK::Remove | DK::Add)) {
            return false;
        }
        state.edit.read_from(state.next_src_ix, kind);
        state.next_src_ix = state.edit.sources.end;
        state.next_pair = 0;
        true
    }

    /// Resume at a split page boundary. Between distant viewports we only
    /// inspect source line kinds, never the text or the annotated row pages.
    fn seek_to(&self, state: &mut PatchSplitMaterializationState, target: usize) {
        if target < state.next_row {
            state.next_row = 0;
            state.next_src_ix = 0;
            state.next_pair = state.edit.len();
        }
        while state.next_row < target {
            if self.in_edit(state) {
                let skip = (target - state.next_row).min(state.edit.len() - state.next_pair);
                state.next_pair += skip;
                state.next_row += skip;
            } else {
                state.next_src_ix += 1;
                state.next_row += 1;
            }
        }
    }

    fn change_row(&self, edit: &PatchEdit, offset: usize) -> PatchSplitRow {
        use gitcomet_core::file_diff::FileDiffRowKind as K;

        let old_src_ix = edit.removed.get(offset).copied();
        let new_src_ix = edit.added.get(offset).copied();
        let left = old_src_ix.and_then(|ix| self.source.row(ix));
        let right = new_src_ix.and_then(|ix| self.source.row(ix));
        let kind = match (old_src_ix, new_src_ix) {
            (Some(_), Some(_)) => K::Modify,
            (Some(_), None) => K::Remove,
            (None, Some(_)) => K::Add,
            (None, None) => unreachable!("a split edit row has at least one side"),
        };
        PatchSplitRow::Aligned {
            row: FileDiffRow {
                kind,
                old_line: left.as_ref().and_then(|line| line.old_line),
                new_line: right.as_ref().and_then(|line| line.new_line),
                old: left.as_ref().map(diff_content_line_text),
                new: right.as_ref().map(diff_content_line_text),
                eof_newline: None,
            },
            old_src_ix,
            new_src_ix,
        }
    }

    fn next_row(&self, state: &mut PatchSplitMaterializationState) -> Option<PatchSplitRow> {
        use gitcomet_core::domain::DiffLineKind as DK;

        if self.in_edit(state) {
            let row = self.change_row(&state.edit, state.next_pair);
            state.next_pair += 1;
            return Some(row);
        }
        let src_ix = state.next_src_ix;
        let line = self.source.diff.lines.get(src_ix)?;
        state.next_src_ix += 1;
        if line.kind == DK::Context {
            let line = self.source.row(src_ix)?;
            let text = diff_content_line_text(&line);
            return Some(PatchSplitRow::Aligned {
                row: FileDiffRow {
                    kind: gitcomet_core::file_diff::FileDiffRowKind::Context,
                    old_line: line.old_line,
                    new_line: line.new_line,
                    old: Some(text.clone()),
                    new: Some(text),
                    eof_newline: None,
                },
                old_src_ix: Some(src_ix),
                new_src_ix: Some(src_ix),
            });
        }
        let click_kind = match line.kind {
            DK::Header if line.text.starts_with("diff --git ") => DiffClickKind::FileHeader,
            DK::Hunk => DiffClickKind::HunkHeader,
            _ => DiffClickKind::Line,
        };
        Some(PatchSplitRow::Raw { src_ix, click_kind })
    }

    /// Populate a page only up to the requested row. A scrollbar jump must
    /// not materialize all the pages between the old and new viewports.
    fn cached_row(
        &self,
        state: &mut PatchSplitMaterializationState,
        ix: usize,
    ) -> Option<PatchSplitRow> {
        let page = ix / PATCH_DIFF_PAGE_SIZE;
        let offset = ix % PATCH_DIFF_PAGE_SIZE;
        if let Some(row) = state.pages.get(page).and_then(|rows| rows.get(offset)) {
            return Some(row.clone());
        }

        if page >= state.pages.len() {
            state.pages.resize_with(page + 1, Vec::new);
        }
        let start = page * PATCH_DIFF_PAGE_SIZE + state.pages[page].len();
        if start != state.next_row {
            self.seek_to(state, start);
        }
        while state.next_row <= ix {
            let row = self.next_row(state)?;
            state.pages[page].push(row);
            state.next_row += 1;
        }
        state.pages[page].get(offset).cloned()
    }

    fn row_at(&self, ix: usize) -> Option<PatchSplitRow> {
        if ix >= self.len_hint {
            return None;
        }
        let mut state = self.state.lock().ok()?;
        self.cached_row(&mut state, ix)
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn materialized_row_count(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.pages.iter().map(Vec::len).sum())
            .unwrap_or(0)
    }
}

impl gitcomet_core::domain::DiffRowProvider for PagedPatchSplitRows {
    type RowRef = PatchSplitRow;
    type SliceIter<'a>
        = smallvec::IntoIter<[PatchSplitRow; PATCH_DIFF_PAGE_SIZE]>
    where
        Self: 'a;

    fn len_hint(&self) -> usize {
        self.len_hint
    }

    fn row(&self, ix: usize) -> Option<Self::RowRef> {
        self.row_at(ix)
    }

    fn slice(&self, start: usize, end: usize) -> Self::SliceIter<'_> {
        let mut rows = SmallVec::<[PatchSplitRow; PATCH_DIFF_PAGE_SIZE]>::new();
        let end = end.min(self.len_hint);
        if start < end
            && let Ok(mut state) = self.state.lock()
        {
            rows.extend((start..end).map_while(|ix| self.cached_row(&mut state, ix)));
        }
        rows.into_iter()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PatchInlineVisibleRun {
    start_visible_ix: usize,
    start_src_ix: usize,
    len: usize,
}

#[derive(Clone, Debug, Default)]
pub(in crate::view) struct PatchInlineVisibleMap {
    visible_len: usize,
    visible_runs: Arc<[PatchInlineVisibleRun]>,
}

impl PatchInlineVisibleMap {
    /// Unfiltered file rows map directly to themselves. Keep their length,
    /// rather than materializing one index (or one run) per source row.
    pub(in crate::view) fn identity(visible_len: usize) -> Self {
        Self {
            visible_len,
            visible_runs: Arc::from([]),
        }
    }

    pub(in crate::view) fn from_hidden_flags(hidden_flags: &[bool]) -> Self {
        let mut visible_runs = Vec::new();
        let mut visible_len = 0usize;
        let mut run_start_src_ix = None;

        for (src_ix, hide) in hidden_flags.iter().copied().enumerate() {
            if hide {
                if let Some(start_src_ix) = run_start_src_ix.take() {
                    let len = src_ix.saturating_sub(start_src_ix);
                    if len > 0 {
                        visible_runs.push(PatchInlineVisibleRun {
                            start_visible_ix: visible_len,
                            start_src_ix,
                            len,
                        });
                        visible_len += len;
                    }
                }
            } else if run_start_src_ix.is_none() {
                run_start_src_ix = Some(src_ix);
            }
        }

        if let Some(start_src_ix) = run_start_src_ix {
            let len = hidden_flags.len().saturating_sub(start_src_ix);
            if len > 0 {
                visible_runs.push(PatchInlineVisibleRun {
                    start_visible_ix: visible_len,
                    start_src_ix,
                    len,
                });
                visible_len += len;
            }
        }

        Self {
            visible_len,
            visible_runs: visible_runs.into(),
        }
    }

    pub(in crate::view) fn visible_len(&self) -> usize {
        self.visible_len
    }

    pub(super) fn visible_source_indices(&self) -> impl Iterator<Item = usize> + '_ {
        let identity_len = if self.visible_runs.is_empty() {
            self.visible_len
        } else {
            0
        };
        (0..identity_len).chain(
            self.visible_runs
                .iter()
                .flat_map(|run| run.start_src_ix..run.start_src_ix + run.len),
        )
    }

    pub(in crate::view) fn for_each_visible_src_ix(&self, mut visit: impl FnMut(usize, usize)) {
        for (visible_ix, src_ix) in self.visible_source_indices().enumerate() {
            visit(visible_ix, src_ix);
        }
    }

    pub(in crate::view) fn src_ix_for_visible_ix(&self, visible_ix: usize) -> Option<usize> {
        if visible_ix >= self.visible_len {
            return None;
        }
        if self.visible_runs.is_empty() {
            return Some(visible_ix);
        }

        let run_ix = self
            .visible_runs
            .partition_point(|run| run.start_visible_ix <= visible_ix)
            .checked_sub(1)?;
        let run = self.visible_runs.get(run_ix)?;
        let offset = visible_ix.saturating_sub(run.start_visible_ix);
        (offset < run.len).then_some(run.start_src_ix + offset)
    }

    pub(in crate::view) fn visible_ix_for_src_ix(&self, src_ix: usize) -> Option<usize> {
        if self.visible_runs.is_empty() {
            return (src_ix < self.visible_len).then_some(src_ix);
        }
        let run_ix = self
            .visible_runs
            .partition_point(|run| run.start_src_ix <= src_ix)
            .checked_sub(1)?;
        let run = self.visible_runs.get(run_ix)?;
        let offset = src_ix.saturating_sub(run.start_src_ix);
        (offset < run.len).then_some(run.start_visible_ix + offset)
    }
}

// Whole-file edits still count for change navigation, but have no scrollbar marker.
const WHOLE_FILE_CHANGE: u8 = 4;

#[derive(Debug, Default)]
pub(super) struct PatchSplitVisibleMeta {
    pub(super) visible_indices: Vec<usize>,
    pub(super) visible_flags: Vec<u8>,
    pub(super) total_rows: usize,
    no_newline: Vec<usize>,
}

impl PatchSplitVisibleMeta {
    fn push(&mut self, flag: u8) {
        self.visible_indices.push(self.total_rows);
        self.visible_flags.push(flag);
        self.total_rows += 1;
    }

    /// Use the same alignment as the scrollbar without materializing split rows.
    pub(super) fn change_blocks(&self) -> Vec<Range<usize>> {
        crate::view::diff_navigation::change_block_ranges_with_transparent_rows(
            self.visible_flags.len(),
            |ix| self.visible_flags[ix] != 0,
            |ix| self.no_newline.binary_search(&ix).is_ok(),
        )
    }
}

pub(super) fn should_hide_unified_diff_header_raw(
    kind: gitcomet_core::domain::DiffLineKind,
    text: &str,
) -> bool {
    matches!(kind, gitcomet_core::domain::DiffLineKind::Header)
        && (text.starts_with("index ") || text.starts_with("--- ") || text.starts_with("+++ "))
}

pub(super) fn build_patch_split_visible_meta_from_src(
    line_kinds: &[gitcomet_core::domain::DiffLineKind],
    visual_line_kinds: &[gitcomet_core::domain::DiffLineKind],
    hide_unified_header_for_src_ix: &[bool],
    is_no_newline: impl Fn(usize) -> bool,
    one_sided_file: impl Fn(usize) -> bool,
) -> PatchSplitVisibleMeta {
    use gitcomet_core::domain::DiffLineKind as DK;

    let src_len = line_kinds.len().min(hide_unified_header_for_src_ix.len());

    let mut meta = PatchSplitVisibleMeta {
        visible_indices: Vec::with_capacity(src_len),
        visible_flags: Vec::with_capacity(src_len),
        ..Default::default()
    };
    let mut edit = PatchEdit::default();
    let mut ix = 0;
    while ix < src_len {
        let kind = line_kinds[ix];
        if matches!(kind, DK::Remove | DK::Add) {
            edit.read_from(ix, |ix| line_kinds[..src_len].get(ix).copied());
            let whole_file = one_sided_file(ix);
            // A suppressed change still takes its slot in the original pair.
            for row in 0..edit.len() {
                let changed = |src: &usize| {
                    visual_line_kinds
                        .get(*src)
                        .is_none_or(|v| *v == line_kinds[*src])
                };
                let removed = edit.removed.get(row).is_some_and(changed);
                let added = edit.added.get(row).is_some_and(changed);
                let flag = u8::from(removed) * 2 + u8::from(added);
                meta.push(if whole_file && flag != 0 {
                    WHOLE_FILE_CHANGE
                } else {
                    flag
                });
            }
            ix = edit.sources.end;
            continue;
        }
        if hide_unified_header_for_src_ix[ix] {
            meta.total_rows += 1;
        } else {
            if kind == DK::Context && is_no_newline(ix) {
                meta.no_newline.push(meta.visible_flags.len());
            }
            meta.push(0);
        }
        ix += 1;
    }
    meta
}

pub(super) fn scrollbar_markers_from_visible_flags(
    visible_flags: &[u8],
) -> Vec<components::ScrollbarMarker> {
    scrollbar_markers_from_flags(visible_flags.len(), |visible_ix| {
        match visible_flags[visible_ix] {
            WHOLE_FILE_CHANGE => 0,
            flag => flag,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{Diff, DiffArea, DiffTarget};
    use std::path::PathBuf;

    fn split_visible_meta_for_diff(diff: &Diff) -> PatchSplitVisibleMeta {
        let line_kinds = diff.lines.iter().map(|line| line.kind).collect::<Vec<_>>();
        let visual_line_kinds = line_kinds.clone();
        let hidden = diff
            .lines
            .iter()
            .map(|line| should_hide_unified_diff_header_raw(line.kind, line.text.as_ref()))
            .collect::<Vec<_>>();
        build_patch_split_visible_meta_from_src(
            line_kinds.as_slice(),
            visual_line_kinds.as_slice(),
            hidden.as_slice(),
            |ix| super::super::is_unified_no_newline_marker(&diff.lines[ix].text),
            |_| false,
        )
    }

    #[test]
    fn case_only_patch_with_no_newline_keeps_line_numbers_across_pages() {
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree("query.sql".into(), DiffArea::Unstaged),
            "@@ -7 +8 @@\n-SELECT name\n\\ No newline at end of file\n+select name\n\\ No newline at end of file\n",
        ));
        let meta = split_visible_meta_for_diff(&diff);
        assert_eq!(meta.change_blocks(), vec![1..5]);
        let rows = PagedPatchDiffRows::new(diff.clone(), 3);
        let added = rows.row_at(3).unwrap();
        assert_eq!((added.old_line, added.new_line), (None, Some(8)));
        for (ix, expected) in gitcomet_core::diff::annotate_unified(&diff)
            .iter()
            .enumerate()
        {
            let actual = rows.row_at(ix).unwrap();
            assert_eq!(
                (actual.old_line, actual.new_line),
                (expected.old_line, expected.new_line)
            );
        }
    }

    #[test]
    fn paged_patch_rows_load_pages_on_demand() {
        let diff = Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
@@ -1,4 +1,4 @@\n\
 old1\n\
-old2\n\
+new2\n\
 old3\n",
        );
        let provider = PagedPatchDiffRows::new(Arc::new(diff), 2);

        assert_eq!(provider.cached_page_count(), 0);
        assert!(provider.row_at(3).is_some());
        assert_eq!(provider.cached_page_count(), 1);
        assert!(provider.row_at(0).is_some());
        assert_eq!(provider.cached_page_count(), 2);

        let slice = provider
            .slice(2, 5)
            .map(|line| line.text.to_string())
            .collect::<Vec<_>>();
        assert_eq!(slice, vec!["@@ -1,4 +1,4 @@", "old1", "-old2"]);
        assert_eq!(provider.cached_page_count(), 3);
    }

    #[test]
    fn paged_patch_split_rows_materialize_prefix_before_full_scan() {
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
@@ -1,5 +1,6 @@\n\
 old1\n\
-old2\n\
-old3\n\
+new2\n\
+new3\n\
 old4\n",
        ));
        let rows_provider = Arc::new(PagedPatchDiffRows::new(Arc::clone(&diff), 2));
        let split_provider = PagedPatchSplitRows::new(Arc::clone(&rows_provider));

        let eager = build_patch_split_rows(&annotate_unified(&diff));
        assert_eq!(split_provider.len_hint(), eager.len());
        assert_eq!(split_provider.materialized_row_count(), 0);

        let first = split_provider.row_at(0).expect("first split row");
        assert!(matches!(
            first,
            PatchSplitRow::Raw {
                click_kind: DiffClickKind::FileHeader,
                ..
            }
        ));
        assert!(split_provider.materialized_row_count() < split_provider.len_hint());

        let _ = split_provider
            .row_at(split_provider.len_hint().saturating_sub(1))
            .expect("last split row");
        assert_eq!(
            split_provider.materialized_row_count(),
            split_provider.len_hint()
        );
    }

    #[test]
    fn paged_patch_split_rows_first_window_stops_inside_large_hunk() {
        let line_count = 20_000usize;
        let mut text = String::new();
        text.push_str("diff --git a/src/lib.rs b/src/lib.rs\n");
        text.push_str("index 1111111..2222222 100644\n");
        text.push_str("--- a/src/lib.rs\n");
        text.push_str("+++ b/src/lib.rs\n");
        text.push_str(&format!(
            "@@ -1,{} +1,{} @@ fn synthetic() {{\n",
            line_count.saturating_mul(2),
            line_count.saturating_mul(2)
        ));
        for ix in 0..line_count {
            if ix % 7 == 0 {
                text.push_str(&format!("-let old_{ix} = old_call({ix});\n"));
                text.push_str(&format!("+let new_{ix} = new_call({ix});\n"));
            } else {
                text.push_str(&format!(" let shared_{ix} = keep({ix});\n"));
            }
        }

        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            text.as_str(),
        ));
        let rows_provider = Arc::new(PagedPatchDiffRows::new(Arc::clone(&diff), 256));
        let split_provider = PagedPatchSplitRows::new(Arc::clone(&rows_provider));

        let first_window = split_provider.slice(0, 200).collect::<Vec<_>>();

        assert_eq!(first_window.len(), 200);
        assert_eq!(rows_provider.cached_page_count(), 1);
        assert_eq!(rows_provider.materialized_row_count(), 256);
        assert!(split_provider.materialized_row_count() < 256);
        assert!(split_provider.materialized_row_count() < split_provider.len_hint());
    }

    #[test]
    fn paged_patch_split_rows_deep_window_returns_full_requested_slice() {
        let line_count = 20_000usize;
        let mut text = String::new();
        text.push_str("diff --git a/src/lib.rs b/src/lib.rs\n");
        text.push_str("index 1111111..2222222 100644\n");
        text.push_str("--- a/src/lib.rs\n");
        text.push_str("+++ b/src/lib.rs\n");
        text.push_str(&format!(
            "@@ -1,{} +1,{} @@ fn synthetic() {{\n",
            line_count.saturating_mul(2),
            line_count.saturating_mul(2)
        ));
        for ix in 0..line_count {
            if ix % 7 == 0 {
                text.push_str(&format!("-let old_{ix} = old_call({ix});\n"));
                text.push_str(&format!("+let new_{ix} = new_call({ix});\n"));
            } else {
                text.push_str(&format!(" let shared_{ix} = keep({ix});\n"));
            }
        }

        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            text.as_str(),
        ));
        let rows_provider = Arc::new(PagedPatchDiffRows::new(Arc::clone(&diff), 256));
        let split_provider = PagedPatchSplitRows::new(Arc::clone(&rows_provider));
        let window = 200usize;
        let start = split_provider
            .len_hint()
            .saturating_mul(9)
            .checked_div(10)
            .unwrap_or(0)
            .min(split_provider.len_hint().saturating_sub(window));

        let deep_window = split_provider
            .slice(start, start + window)
            .collect::<Vec<_>>();

        assert_eq!(deep_window.len(), window);
        assert!(split_provider.materialized_row_count() >= window);
        assert!(split_provider.materialized_row_count() < split_provider.len_hint());
        assert!(rows_provider.cached_page_count() > 0);
    }

    #[test]
    fn split_jump_into_an_unbalanced_replacement_reads_only_its_window() {
        let mut text = String::from("@@ -1,771 +1,801 @@\n");
        for ix in 0..770 {
            text.push_str(&format!("-old {ix}\n"));
        }
        for ix in 0..800 {
            text.push_str(&format!("+new {ix}\n"));
        }
        text.push_str(" end\n");
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree("file.txt".into(), DiffArea::Unstaged),
            &text,
        ));
        let source = Arc::new(PagedPatchDiffRows::new(diff, 32));
        let split = PagedPatchSplitRows::new(source.clone());

        let rows: Vec<_> = split.slice(768, 778).collect();
        assert_eq!(rows.len(), 10);
        assert_eq!(split.materialized_row_count(), 10);
        assert!(source.cached_page_count() <= 4);
        for (ix, row) in (768..778).zip(rows) {
            let PatchSplitRow::Aligned {
                row,
                old_src_ix,
                new_src_ix,
            } = row
            else {
                panic!("expected an aligned row");
            };
            assert_eq!(old_src_ix, (ix <= 770).then_some(ix));
            assert_eq!(new_src_ix, Some(770 + ix));
            assert_eq!(row.old_line, (ix <= 770).then_some(ix as u32));
            assert_eq!(row.new_line, Some(ix as u32));
        }
        // Returning above the first range must not skip the start of a slice.
        assert_eq!(split.slice(0, split.len_hint()).count(), 802);
        let PatchSplitRow::Aligned { row, .. } = split.row_at(801).unwrap() else {
            panic!("expected the trailing context");
        };
        assert_eq!((row.old_line, row.new_line), (Some(771), Some(801)));
    }

    #[test]
    fn split_pages_match_eager_rows_after_scrolling_both_ways() {
        let mut text = String::from("diff --git a/file b/file\n@@ -1,2000 +1,2000 @@\n");
        for group in 0..400 {
            text.push_str(&format!(" context {group}\n-old {group}\n+new {group}\n"));
            if group % 2 == 0 {
                text.push_str("-extra removal\n");
            } else {
                text.push_str("+extra addition\n");
            }
        }
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree("file".into(), DiffArea::Unstaged),
            &text,
        ));
        let expected = build_patch_split_rows(&annotate_unified(&diff));
        let source = Arc::new(PagedPatchDiffRows::new(diff, 32));
        let split = PagedPatchSplitRows::new(source);
        assert_eq!(split.len_hint(), expected.len());

        for start in [0, 980, 498, 765, 210, 838, 471, 1130, 0] {
            let end = (start + 90).min(expected.len());
            let actual: Vec<_> = split.slice(start, end).collect();
            assert_eq!(actual.len(), end - start);
            for (ix, row) in (start..end).zip(actual) {
                match (row, &expected[ix]) {
                    (
                        PatchSplitRow::Aligned {
                            row,
                            old_src_ix,
                            new_src_ix,
                        },
                        PatchSplitRow::Aligned {
                            row: want,
                            old_src_ix: old,
                            new_src_ix: new,
                        },
                    ) => assert_eq!(
                        (&row, old_src_ix, new_src_ix),
                        (want, *old, *new),
                        "row {ix}"
                    ),
                    (
                        PatchSplitRow::Raw { src_ix, click_kind },
                        PatchSplitRow::Raw {
                            src_ix: src,
                            click_kind: click,
                        },
                    ) => assert_eq!((src_ix, click_kind), (*src, *click)),
                    _ => panic!("wrong split row type at {ix}"),
                }
            }
        }
    }

    #[test]
    fn patch_inline_visible_map_matches_eager_visible_indices() {
        let diff = Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,3 +1,3 @@\n\
 old1\n\
-old2\n\
+new2\n",
        );
        let hidden = diff
            .lines
            .iter()
            .map(|line| should_hide_unified_diff_header_raw(line.kind, line.text.as_ref()))
            .collect::<Vec<_>>();
        let map = PatchInlineVisibleMap::from_hidden_flags(hidden.as_slice());

        let eager_visible = hidden
            .iter()
            .enumerate()
            .filter_map(|(src_ix, hide)| (!hide).then_some(src_ix))
            .collect::<Vec<_>>();
        let mapped_visible = (0..map.visible_len())
            .filter_map(|visible_ix| map.src_ix_for_visible_ix(visible_ix))
            .collect::<Vec<_>>();

        assert_eq!(mapped_visible, eager_visible);
        assert!(
            map.visible_source_indices()
                .eq(eager_visible.iter().copied())
        );
        assert!(
            PatchInlineVisibleMap::identity(3)
                .visible_source_indices()
                .eq(0..3)
        );
        for (visible_ix, src_ix) in eager_visible.iter().copied().enumerate() {
            assert_eq!(map.visible_ix_for_src_ix(src_ix), Some(visible_ix));
        }
        for hidden_src_ix in hidden
            .iter()
            .enumerate()
            .filter_map(|(src_ix, hide)| hide.then_some(src_ix))
        {
            assert_eq!(map.visible_ix_for_src_ix(hidden_src_ix), None);
        }
        assert!(map.visible_len() < diff.lines.len());
    }

    #[test]
    fn patch_inline_visible_map_build_does_not_load_paged_rows() {
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,4 +1,4 @@\n\
 old1\n\
-old2\n\
+new2\n\
 old3\n",
        ));
        let provider = PagedPatchDiffRows::new(Arc::clone(&diff), 2);
        assert_eq!(provider.cached_page_count(), 0);

        let hidden = diff
            .lines
            .iter()
            .map(|line| should_hide_unified_diff_header_raw(line.kind, line.text.as_ref()))
            .collect::<Vec<_>>();
        let map = PatchInlineVisibleMap::from_hidden_flags(hidden.as_slice());

        assert_eq!(provider.cached_page_count(), 0);
        assert_eq!(map.visible_len(), diff.lines.len().saturating_sub(3));
        assert_eq!(map.src_ix_for_visible_ix(0), Some(0));
    }

    #[test]
    fn split_visible_meta_filters_hidden_unified_headers() {
        let diff = Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,3 +1,3 @@\n\
 old1\n\
-old2\n\
+new2\n",
        );
        let annotated = annotate_unified(&diff);
        let eager_split = build_patch_split_rows(&annotated);
        let expected_visible = eager_split
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| match row {
                PatchSplitRow::Raw { src_ix, .. } => {
                    (!should_hide_unified_diff_header_line(&annotated[*src_ix])).then_some(ix)
                }
                PatchSplitRow::Aligned { .. } => Some(ix),
            })
            .collect::<Vec<_>>();

        let meta = split_visible_meta_for_diff(&diff);
        assert_eq!(meta.total_rows, eager_split.len());
        assert_eq!(meta.visible_indices, expected_visible);
        assert!(meta.visible_indices.len() < meta.total_rows);
    }

    #[test]
    fn split_visible_meta_builds_non_empty_scrollbar_markers() {
        let diff = Diff::from_unified(
            DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged),
            "\
diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,6 +1,7 @@\n\
 old0\n\
-old1\n\
+new1\n\
-old2\n\
+new2\n\
+new3\n\
 old4\n",
        );
        let annotated = annotate_unified(&diff);
        let eager_split = build_patch_split_rows(&annotated);
        let expected_visible_flags = eager_split
            .iter()
            .filter_map(|row| match row {
                PatchSplitRow::Raw { src_ix, .. } => {
                    (!should_hide_unified_diff_header_line(&annotated[*src_ix])).then_some(0)
                }
                PatchSplitRow::Aligned { row, .. } => Some(match row.kind {
                    gitcomet_core::file_diff::FileDiffRowKind::Add => 1,
                    gitcomet_core::file_diff::FileDiffRowKind::Remove => 2,
                    gitcomet_core::file_diff::FileDiffRowKind::Modify => 3,
                    gitcomet_core::file_diff::FileDiffRowKind::Context => 0,
                }),
            })
            .collect::<Vec<_>>();

        let meta = split_visible_meta_for_diff(&diff);
        assert_eq!(meta.visible_flags, expected_visible_flags);

        let markers = scrollbar_markers_from_visible_flags(meta.visible_flags.as_slice());
        assert!(!markers.is_empty());
        assert_eq!(
            markers,
            scrollbar_markers_from_visible_flags(expected_visible_flags.as_slice())
        );
    }
}
