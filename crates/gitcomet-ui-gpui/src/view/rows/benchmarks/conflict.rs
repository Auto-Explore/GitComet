use super::*;
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::merge::MergePlan;

pub struct ConflictLoadDuplicationFixture {
    path: RepoPath,
    session: ConflictSession,
    base_stage: (Option<Arc<[u8]>>, Option<Arc<str>>),
    ours_stage: (Option<Arc<[u8]>>, Option<Arc<str>>),
    theirs_stage: (Option<Arc<[u8]>>, Option<Arc<str>>),
    current_stage: (Option<Arc<[u8]>>, Option<Arc<str>>),
    current_text: Arc<str>,
    current_bytes: Arc<[u8]>,
    line_count: usize,
    conflict_count: usize,
}

impl ConflictLoadDuplicationFixture {
    pub fn new(lines: usize, conflict_blocks: usize) -> Self {
        let path = RepoPath::from(std::path::PathBuf::from("fixtures/large_conflict.html"));
        let (base_text, ours_text, theirs_text, current_text) =
            build_synthetic_html_conflict_texts(lines, conflict_blocks);
        let current_text: Arc<str> = current_text.into();
        let current_bytes = Arc::<[u8]>::from(current_text.as_bytes());
        let session = ConflictSession::from_stage_inputs_with_current(
            path.to_path_buf(),
            gitcomet_core::domain::FileConflictKind::BothModified,
            ConflictPayload::Text(base_text.into()),
            ConflictPayload::Text(ours_text.into()),
            ConflictPayload::Text(theirs_text.into()),
            Some(ConflictPayload::Text(Arc::clone(&current_text))),
        );
        let base_stage = stage_loaded_stage_parts_from_payload(&session.base);
        let ours_stage = stage_loaded_stage_parts_from_payload(&session.ours);
        let theirs_stage = stage_loaded_stage_parts_from_payload(&session.theirs);
        let current_stage = (Some(Arc::clone(&current_bytes)), None);
        let conflict_count = open_conflicts(&session);
        let line_count = session
            .ours
            .as_text()
            .map(|text: &str| text.lines().count())
            .unwrap_or_default();

        Self {
            path,
            session,
            base_stage,
            ours_stage,
            theirs_stage,
            current_stage,
            current_text,
            current_bytes,
            line_count,
            conflict_count,
        }
    }

    pub fn run_shared_payload_forwarding_step(&self) -> u64 {
        let file = self.build_shared_conflict_file();
        let mut h = FxHasher::default();
        hash_conflict_file_load(
            &self.session,
            &self.current_text,
            &self.current_bytes,
            &file,
        )
        .hash(&mut h);
        self.line_count.hash(&mut h);
        h.finish()
    }

    pub fn run_duplicated_payload_forwarding_step(&self) -> u64 {
        let file = self.build_duplicated_conflict_file();
        let mut h = FxHasher::default();
        hash_conflict_file_load(
            &self.session,
            &self.current_text,
            &self.current_bytes,
            &file,
        )
        .hash(&mut h);
        self.line_count.hash(&mut h);
        h.finish()
    }

    pub fn conflict_count(&self) -> usize {
        self.conflict_count
    }

    #[cfg(test)]
    pub(super) fn line_count(&self) -> usize {
        self.line_count
    }

    #[cfg(test)]
    pub(super) fn session(&self) -> &ConflictSession {
        &self.session
    }

    #[cfg(test)]
    pub(super) fn current_text(&self) -> &Arc<str> {
        &self.current_text
    }

    pub(super) fn build_shared_conflict_file(&self) -> ConflictFile {
        ConflictFile::from_shared_conflict_session(self.path.clone(), &self.session)
    }

    pub(super) fn build_duplicated_conflict_file(&self) -> ConflictFile {
        ConflictFile::from_loaded_stage_parts(
            self.path.clone(),
            clone_stage_parts(&self.base_stage),
            clone_stage_parts(&self.ours_stage),
            clone_stage_parts(&self.theirs_stage),
            clone_stage_parts(&self.current_stage),
        )
    }
}

/// How many conflicts the merge of a session leaves.
pub(super) fn open_conflicts(session: &ConflictSession) -> usize {
    let plan = session.merge_plan.as_ref();
    plan.map_or(0, MergePlan::unresolved_count)
}

fn stage_loaded_stage_parts_from_payload(
    payload: &ConflictPayload,
) -> (Option<Arc<[u8]>>, Option<Arc<str>>) {
    match payload {
        ConflictPayload::Text(text) => (None, Some(Arc::<str>::from(text.as_ref()))),
        ConflictPayload::EncodedText { text, bytes } => {
            (Some(bytes.clone()), Some(Arc::<str>::from(text.as_ref())))
        }
        ConflictPayload::Binary(bytes) => (Some(bytes.clone()), None),
        ConflictPayload::Absent => (None, None),
    }
}

fn clone_stage_parts(
    parts: &(Option<Arc<[u8]>>, Option<Arc<str>>),
) -> (Option<Arc<[u8]>>, Option<Arc<str>>) {
    (parts.0.clone(), parts.1.clone())
}

fn hash_conflict_file_load(
    session: &ConflictSession,
    current_text: &Arc<str>,
    current_bytes: &Arc<[u8]>,
    file: &ConflictFile,
) -> u64 {
    let mut h = FxHasher::default();
    file.path.hash(&mut h);
    open_conflicts(session).hash(&mut h);
    hash_conflict_file_payload(
        &mut h,
        &session.base,
        file.base_bytes.as_ref(),
        file.base.as_ref(),
    );
    hash_conflict_file_payload(
        &mut h,
        &session.ours,
        file.ours_bytes.as_ref(),
        file.ours.as_ref(),
    );
    hash_conflict_file_payload(
        &mut h,
        &session.theirs,
        file.theirs_bytes.as_ref(),
        file.theirs.as_ref(),
    );

    file.current_bytes
        .as_ref()
        .map(|bytes| bytes.len())
        .hash(&mut h);
    file.current.as_ref().map(|text| text.len()).hash(&mut h);
    file.current
        .as_ref()
        .map(|text| Arc::ptr_eq(text, current_text))
        .hash(&mut h);
    file.current_bytes
        .as_ref()
        .map(|bytes| Arc::ptr_eq(bytes, current_bytes))
        .hash(&mut h);
    h.finish()
}

fn hash_conflict_file_payload(
    h: &mut FxHasher,
    payload: &ConflictPayload,
    file_bytes: Option<&Arc<[u8]>>,
    file_text: Option<&Arc<str>>,
) {
    payload.is_binary().hash(h);
    payload.byte_len().hash(h);
    file_bytes.map(|bytes| bytes.len()).hash(h);
    file_text.map(|text| text.len()).hash(h);

    match (payload, file_text) {
        (ConflictPayload::Text(payload_text), Some(file_text)) => {
            Arc::ptr_eq(payload_text, file_text).hash(h);
        }
        _ => false.hash(h),
    }
}

fn build_synthetic_html_conflict_texts(
    total_lines: usize,
    requested_conflict_blocks: usize,
) -> (String, String, String, String) {
    let header_lines = [
        "<!doctype html>",
        "<html lang=\"en\">",
        "<body class=\"fixture-root\">",
    ];
    let total_lines = total_lines.max(header_lines.len().saturating_add(1));
    let mut base_lines = header_lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let mut ours_lines = base_lines.clone();
    let mut theirs_lines = base_lines.clone();
    let mut current_lines = base_lines.clone();
    let mut next_context_row = 0usize;

    if requested_conflict_blocks == 0 {
        append_synthetic_html_conflict_context(
            &mut base_lines,
            &mut ours_lines,
            &mut theirs_lines,
            &mut current_lines,
            &mut next_context_row,
            total_lines.saturating_sub(header_lines.len()),
        );
        return (
            base_lines.join("\n"),
            ours_lines.join("\n"),
            theirs_lines.join("\n"),
            current_lines.join("\n"),
        );
    }

    let max_conflicts = total_lines.saturating_sub(header_lines.len()).max(1);
    let conflict_blocks = requested_conflict_blocks.max(1).min(max_conflicts);
    let context_lines = total_lines
        .saturating_sub(header_lines.len())
        .saturating_sub(conflict_blocks);
    let context_slots = conflict_blocks;
    let context_per_slot = context_lines / context_slots;
    let context_remainder = context_lines % context_slots;

    for conflict_ix in 0..conflict_blocks {
        let base_line = format!(
            r#"<main id="choice-{conflict_ix}" data-side="base"><section class="panel panel-base">base {conflict_ix}</section></main>"#
        );
        let ours_line = format!(
            r#"<main id="choice-{conflict_ix}" data-side="ours"><section class="panel panel-ours">ours {conflict_ix}</section></main>"#
        );
        let theirs_line = format!(
            r#"<main id="choice-{conflict_ix}" data-side="theirs"><section class="panel panel-theirs">theirs {conflict_ix}</section></main>"#
        );

        base_lines.push(base_line);
        ours_lines.push(ours_line.clone());
        theirs_lines.push(theirs_line.clone());
        current_lines.push("<<<<<<< ours".to_string());
        current_lines.push(ours_line);
        current_lines.push("=======".to_string());
        current_lines.push(theirs_line);
        current_lines.push(">>>>>>> theirs".to_string());

        let slot_lines = context_per_slot + usize::from(conflict_ix < context_remainder);
        append_synthetic_html_conflict_context(
            &mut base_lines,
            &mut ours_lines,
            &mut theirs_lines,
            &mut current_lines,
            &mut next_context_row,
            slot_lines,
        );
    }

    assert_eq!(base_lines.len(), total_lines);
    assert_eq!(ours_lines.len(), total_lines);
    assert_eq!(theirs_lines.len(), total_lines);

    (
        base_lines.join("\n"),
        ours_lines.join("\n"),
        theirs_lines.join("\n"),
        current_lines.join("\n"),
    )
}

fn append_synthetic_html_conflict_context(
    base_lines: &mut Vec<String>,
    ours_lines: &mut Vec<String>,
    theirs_lines: &mut Vec<String>,
    current_lines: &mut Vec<String>,
    next_context_row: &mut usize,
    count: usize,
) {
    for _ in 0..count {
        let row = *next_context_row;
        let line = format!(
            r#"<section id="panel-{row}" data-row="{row}"><div class="copy">row {row}</div><span class="hint">shared html benchmark content</span></section>"#
        );
        base_lines.push(line.clone());
        ours_lines.push(line.clone());
        theirs_lines.push(line.clone());
        current_lines.push(line);
        *next_context_row = next_context_row.saturating_add(1);
    }
}

/// Measures the live syntax engine on the editable result of a merge.
///
/// The number that matters is `run_keystroke_step`: a letter costs `tree.edit`
/// and an incremental reparse, not a new document.
pub struct MergeResultLiveSyntaxFixture {
    // The rope *is* the document, as in production: the benchmark edits it in
    // place so a keystroke costs what a keystroke costs, rather than rebuilding
    // a fresh buffer and line index each step and measuring that instead.
    rope: crate::kit::rope::Rope,
    document: super::diff_text::LiveSyntaxDocument,
    theme: AppTheme,
    caret: usize,
}

impl MergeResultLiveSyntaxFixture {
    pub fn new(lines: usize) -> Self {
        let text: String = (0..lines)
            .map(|ix| format!("    let resolved_{ix}: usize = compute_{ix}(shared_{ix}());\n"))
            .collect();
        let rope = crate::kit::rope::Rope::from_text(&text);
        let caret = rope.len() / 2;
        Self {
            document: Self::parse(&rope),
            rope,
            theme: AppTheme::gitcomet_dark(),
            caret,
        }
    }

    fn parse(rope: &crate::kit::rope::Rope) -> super::diff_text::LiveSyntaxDocument {
        super::diff_text::LiveSyntaxDocument::new(
            DiffSyntaxLanguage::Rust,
            rope.clone(),
            Arc::default(),
            None,
        )
        .expect("a Rust document")
    }

    /// One keystroke: insert a character, edit the tree, reparse incrementally.
    pub fn run_keystroke_step(&mut self) -> u64 {
        // Land the insert on a character boundary near the middle of the
        // document, which is where an incremental reparse has the most tree to
        // preserve on either side.
        let at = self
            .rope
            .clip_offset(self.caret.min(self.rope.len()), gpui::sum_tree::Bias::Right);
        self.rope.replace(at..at, "x");
        self.document.sync(
            self.rope.clone(),
            Arc::default(),
            Some((at..at, at..at + 1)),
            Some(Duration::from_millis(1)),
        );
        self.document.version()
    }

    /// One frame: highlight the bytes covering a visible window of rows.
    pub fn run_visible_window_resolve(&self, start_line: usize, rows: usize) -> u64 {
        let start_of = |line: usize| self.rope.line_range(line as u32).start;
        let bytes = start_of(start_line)..start_of(start_line + rows);
        let palette = crate::kit::syntax_style::SyntaxHighlightPalette::new(self.theme);
        let highlights = self
            .document
            .snapshot(palette)
            .highlights_for_byte_range(bytes);
        highlights.len() as u64
    }

    /// A parse with no tree to reuse, for comparison against the keystroke path.
    pub fn run_cold_parse(&self) -> u64 {
        Self::parse(&self.rope).version()
    }
}

/// A bounded edit trace for root and injected grammars. Insert/delete pairs
/// restore the same document size, and recovery is measured separately.
pub struct LiveSyntaxEditTraceFixture {
    rope: crate::kit::rope::Rope,
    document: super::diff_text::LiveSyntaxDocument,
    language: super::diff_text::DiffSyntaxLanguage,
    at: usize,
    inserted: bool,
}

impl LiveSyntaxEditTraceFixture {
    pub fn new(language: &str, lines: usize) -> Self {
        let blocks = if lines < 1000 { 4 } else { 16 };
        let body_lines = lines.div_ceil(blocks).saturating_sub(2);
        let (language, text) = match language {
            "rust" => (
                DiffSyntaxLanguage::Rust,
                "let value: usize = compute(shared());\n".repeat(lines),
            ),
            "markdown" => (
                DiffSyntaxLanguage::Markdown,
                format!(
                    "```rust\n{}```\n",
                    "let value: usize = compute(shared());\n".repeat(body_lines)
                )
                .repeat(blocks),
            ),
            "html" => (
                DiffSyntaxLanguage::Html,
                format!(
                    "<script>\n{}</script>\n",
                    "const value = compute(shared());\n".repeat(body_lines)
                )
                .repeat(blocks),
            ),
            _ => panic!("unsupported edit trace language"),
        };
        let rope = crate::kit::rope::Rope::from_text(&text);
        let document =
            super::diff_text::LiveSyntaxDocument::new(language, rope.clone(), Arc::default(), None)
                .unwrap();
        let at = text.find("value").unwrap() + 2;
        Self {
            rope,
            document,
            language,
            at,
            inserted: false,
        }
    }
    /// Outcome: 0 reparsed, 1 deferred, 2 abandoned. Pending injected layers
    /// can require recovery even when the root reparsed successfully.
    pub fn edit(&mut self) -> u8 {
        self.edit_with_budget(Duration::from_millis(1))
    }
    pub fn defer_edit(&mut self) {
        self.edit_with_budget(Duration::ZERO);
    }
    fn edit_with_budget(&mut self, budget: Duration) -> u8 {
        let (old, new) = if self.inserted {
            self.rope.replace(self.at..self.at + 1, "");
            (self.at..self.at + 1, self.at..self.at)
        } else {
            self.rope.replace(self.at..self.at, "x");
            (self.at..self.at, self.at..self.at + 1)
        };
        self.inserted = !self.inserted;
        match self.document.sync(
            self.rope.clone(),
            Arc::default(),
            Some((old, new)),
            Some(budget),
        ) {
            super::diff_text::LiveSyntaxSyncOutcome::Reparsed => 0,
            super::diff_text::LiveSyntaxSyncOutcome::Deferred => 1,
            super::diff_text::LiveSyntaxSyncOutcome::Abandoned => 2,
        }
    }
    pub fn recover(&mut self) -> bool {
        let Some(request) = self.document.background_reparse_request() else {
            return false;
        };
        let (version, tree, injections) = super::diff_text::live_syntax_reparse(request).unwrap();
        assert!(
            self.document
                .adopt_background_tree(version, tree, injections)
        );
        true
    }
    pub fn text_bytes(&self) -> usize {
        self.rope.len()
    }
    /// Call outside all timing and allocation measurements.
    pub fn verify(&self) {
        assert!(self.document.background_reparse_request().is_none());
        let cold = super::diff_text::LiveSyntaxDocument::new(
            self.language,
            self.rope.clone(),
            Arc::default(),
            None,
        )
        .unwrap();
        let theme = AppTheme::gitcomet_dark();
        assert_eq!(
            self.document
                .snapshot(crate::kit::syntax_style::SyntaxHighlightPalette::new(theme))
                .highlights_for_byte_range(0..self.rope.len()),
            cold.snapshot(crate::kit::syntax_style::SyntaxHighlightPalette::new(theme))
                .highlights_for_byte_range(0..self.rope.len())
        );
    }
}
