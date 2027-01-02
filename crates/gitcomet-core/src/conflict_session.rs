use crate::domain::FileConflictKind;
use crate::merge::{
    InteractiveMergePlanBudget, MergeOptions, MergePlan,
    try_build_interactive_merge_plan_with_optional_base,
};
use std::path::PathBuf;
use std::sync::Arc;

mod autosolve;
mod marker_parse;
mod marker_size;
mod subchunk;

pub use autosolve::{is_whitespace_only_diff, safe_auto_resolve_pick, try_autosolve_merge_plan};
pub use marker_parse::{
    ConflictBlocks, ParsedConflictBlockRanges, ParsedConflictSegmentRanges,
    parse_conflict_marker_ranges, parse_conflict_marker_ranges_bytes,
    parse_conflict_marker_ranges_of_versions, reader_has_conflict_markers,
    text_has_conflict_markers, worktree_file_has_conflict_markers,
};
pub use marker_size::MarkerSize;
pub use subchunk::{Subchunk, split_conflict_into_subchunks};

/// The payload content for one side of a conflict.
///
/// Supports text, raw bytes (for non-UTF8 files), or absent content
/// (e.g. when a file was deleted on one side of a merge).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConflictPayload {
    /// Valid UTF-8 text content.
    Text(Arc<str>),
    /// Decoded text whose source bytes differ from its UTF-8 representation.
    /// Keep the originals for whole-side restore actions, including lossy text.
    EncodedText { text: Arc<str>, bytes: Arc<[u8]> },
    /// Non-UTF8 binary content.
    Binary(Arc<[u8]>),
    /// Side is absent (file deleted or not present on this branch).
    Absent,
}

/// Tuple form used by staged conflict-file loading: `(raw_bytes, utf8_text)`.
pub type ConflictStageParts = (Option<Arc<[u8]>>, Option<Arc<str>>);

/// Drop a redundant UTF-8 byte copy, retaining original bytes when text was decoded.
pub fn canonicalize_stage_parts(
    bytes: Option<Arc<[u8]>>,
    text: Option<Arc<str>>,
) -> ConflictStageParts {
    if let Some(text) = text {
        return (
            bytes.filter(|bytes| bytes.as_ref() != text.as_bytes()),
            Some(text),
        );
    }

    match bytes {
        Some(bytes) => match std::str::from_utf8(bytes.as_ref()) {
            Ok(text) => (None, Some(Arc::<str>::from(text))),
            Err(_) => (Some(bytes), None),
        },
        None => (None, None),
    }
}

impl ConflictPayload {
    /// Returns decoded text, when available.
    pub fn as_text(&self) -> Option<&str> {
        self.as_shared_text().map(AsRef::as_ref)
    }

    /// Shared decoded text for projections that need to retain its backing.
    pub fn as_shared_text(&self) -> Option<&Arc<str>> {
        match self {
            ConflictPayload::Text(text) | ConflictPayload::EncodedText { text, .. } => Some(text),
            _ => None,
        }
    }

    /// Returns the raw bytes for this payload.
    ///
    /// For UTF-8 text payloads this returns the encoded text bytes.
    /// For decoded text and binary payloads this returns the original bytes.
    /// For absent payloads this returns `None`.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            ConflictPayload::Text(s) => Some(s.as_bytes()),
            ConflictPayload::EncodedText { bytes, .. } | ConflictPayload::Binary(bytes) => {
                Some(bytes.as_ref())
            }
            ConflictPayload::Absent => None,
        }
    }

    /// Returns the payload size in bytes, or `None` when absent.
    pub fn byte_len(&self) -> Option<usize> {
        self.as_bytes().map(<[u8]>::len)
    }

    /// Returns `true` if this side has no content.
    pub fn is_absent(&self) -> bool {
        matches!(self, ConflictPayload::Absent)
    }

    /// Returns `true` if this is binary content.
    pub fn is_binary(&self) -> bool {
        matches!(self, ConflictPayload::Binary(_))
    }

    /// Decode `bytes` as the attributes, content or the user's `encoding` say;
    /// content that is text in no encoding stays `Binary`. `text` is the same
    /// bytes already known to be UTF-8, reused when they read as UTF-8.
    pub fn decode(
        bytes: Option<Arc<[u8]>>,
        text: Option<Arc<str>>,
        kind: crate::text_format::SideKind,
        attributes: &crate::text_format::TextAttributes,
        encoding: Option<crate::text_format::TextEncoding>,
    ) -> (Self, Option<crate::text_format::SideTextFormat>) {
        let raw: &[u8] = match (&bytes, &text) {
            (Some(bytes), _) => bytes,
            (None, Some(text)) => text.as_bytes(),
            (None, None) => return (ConflictPayload::Absent, None),
        };
        let decoded = crate::text_format::decode_bytes(raw, kind, attributes, encoding);
        let format = decoded.format;
        if format.binary {
            return (
                ConflictPayload::Binary(bytes.clone().unwrap_or_else(|| Arc::from(raw))),
                Some(format),
            );
        }
        let unchanged = (format.format.is_plain_utf8()
            && matches!(decoded.text, std::borrow::Cow::Borrowed(_)))
            || decoded.text.as_bytes() == raw;
        let decoded: Arc<str> = if unchanged && let Some(text) = &text {
            Arc::clone(text)
        } else {
            Arc::from(decoded.text.as_ref())
        };
        let payload = if unchanged {
            ConflictPayload::Text(decoded)
        } else {
            ConflictPayload::EncodedText {
                text: decoded,
                bytes: bytes.clone().unwrap_or_else(|| Arc::from(raw)),
            }
        };
        (payload, Some(format))
    }

    /// Try to create from raw bytes: if valid UTF-8, produce `Text`; otherwise `Binary`.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(s) => ConflictPayload::Text(s.into()),
            Err(e) => ConflictPayload::Binary(e.into_bytes().into()),
        }
    }

    /// Construct from the separate bytes/text fields used by `ConflictFileStages`.
    ///
    /// Prefers text when present; falls back to binary bytes; produces `Absent`
    /// when both are `None`.
    pub fn from_stage_parts(bytes: Option<Arc<[u8]>>, text: Option<Arc<str>>) -> Self {
        match (bytes, text) {
            (Some(bytes), Some(text)) if bytes.as_ref() != text.as_bytes() => {
                ConflictPayload::EncodedText { text, bytes }
            }
            (_, Some(text)) => ConflictPayload::Text(text),
            (Some(bytes), None) => ConflictPayload::Binary(bytes),
            (None, None) => ConflictPayload::Absent,
        }
    }

    /// Decompose into the separate bytes/text fields used by `ConflictFileStages`.
    ///
    /// Inverse of [`from_stage_parts`](Self::from_stage_parts).
    pub fn into_stage_parts(self) -> ConflictStageParts {
        match self {
            ConflictPayload::Text(text) => (None, Some(text)),
            ConflictPayload::EncodedText { text, bytes } => (Some(bytes), Some(text)),
            ConflictPayload::Binary(bytes) => (Some(bytes), None),
            ConflictPayload::Absent => (None, None),
        }
    }
}

/// Identifies which auto-resolve rule was applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutosolveRule {
    /// Both sides are identical (`ours == theirs`), so either is correct.
    IdenticalSides,
    /// Only "ours" changed from base; "theirs" equals base.
    OnlyOursChanged,
    /// Only "theirs" changed from base; "ours" equals base.
    OnlyTheirsChanged,
    /// Whitespace-only difference between sides.
    ///
    /// "Whitespace-only" here means KDiff3's whitespace-*insensitive* compare:
    /// every whitespace character is deleted before comparing, so this also
    /// covers a change in whether whitespace is present at all. In an
    /// indentation-sensitive language that includes a re-indent that moves a
    /// statement between blocks, which is a semantic change. That is why the
    /// rule only runs when somebody asks for it.
    WhitespaceOnly,
    /// The edits of both sides were combined, since they are about different
    /// words. Only runs when somebody asks for it.
    WordsMerged,
    /// Both sides added entries to a list. Only runs when somebody asks for it.
    ListsMerged,
}

impl AutosolveRule {
    pub fn description(&self) -> &'static str {
        match self {
            AutosolveRule::IdenticalSides => "both sides identical",
            AutosolveRule::OnlyOursChanged => "only ours changed from base",
            AutosolveRule::OnlyTheirsChanged => "only theirs changed from base",
            AutosolveRule::WhitespaceOnly => "whitespace-only difference (ignoring indentation)",
            AutosolveRule::WordsMerged => "both sides changed different words",
            AutosolveRule::ListsMerged => "both sides added entries to a list",
        }
    }
}

/// Side chosen by an auto-resolve decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutosolvePickSide {
    Ours,
    Theirs,
}

/// What resolver strategy to use for a given conflict kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictResolverStrategy {
    /// Merges the texts of both sides.
    /// Used for `BothModified`, `BothAdded`.
    FullTextResolver,
    /// 2-way resolver with one side being empty/absent. Shows keep/delete actions.
    /// Used for `DeletedByUs`, `DeletedByThem`, `AddedByUs`, `AddedByThem`.
    TwoWayKeepDelete,
    /// Decision-only panel — accept deletion or restore from a side.
    /// Used for `BothDeleted`.
    DecisionOnly,
    /// Binary/non-UTF8 side-pick resolver.
    BinarySidePick,
}

impl ConflictResolverStrategy {
    /// Determine the resolver strategy for a given conflict kind and payload state.
    pub fn for_conflict(kind: FileConflictKind, is_binary: bool) -> Self {
        match kind {
            // Both-deleted conflicts are decision-only regardless of payload encoding.
            // There is no side content to pick, so binary side-pick would dead-end.
            FileConflictKind::BothDeleted => ConflictResolverStrategy::DecisionOnly,
            _ if is_binary => ConflictResolverStrategy::BinarySidePick,
            FileConflictKind::BothModified | FileConflictKind::BothAdded => {
                ConflictResolverStrategy::FullTextResolver
            }
            FileConflictKind::DeletedByUs
            | FileConflictKind::DeletedByThem
            | FileConflictKind::AddedByUs
            | FileConflictKind::AddedByThem => ConflictResolverStrategy::TwoWayKeepDelete,
        }
    }

    /// Human-readable label for this strategy.
    pub fn label(&self) -> &'static str {
        match self {
            ConflictResolverStrategy::FullTextResolver => "Text Merge",
            ConflictResolverStrategy::TwoWayKeepDelete => "Keep / Delete",
            ConflictResolverStrategy::BinarySidePick => "Side Pick (Binary)",
            ConflictResolverStrategy::DecisionOnly => "Decision",
        }
    }
}

/// One conflicted file: its versions as Git and the working tree have them,
/// and the plan of their merge.
///
/// What somebody decides about the conflicts is not part of it.
#[derive(Clone, Debug)]
pub struct ConflictSession {
    /// Path of the conflicted file relative to workdir.
    pub path: PathBuf,
    /// The kind of conflict from git status.
    pub conflict_kind: FileConflictKind,
    /// Resolver strategy determined from kind + payload.
    pub strategy: ConflictResolverStrategy,
    /// Base (common ancestor) content — full file.
    pub base: ConflictPayload,
    /// "Ours" (local/HEAD) content — full file.
    pub ours: ConflictPayload,
    /// "Theirs" (remote/incoming) content — full file.
    pub theirs: ConflictPayload,
    /// Loaded current merged/worktree content, when the loader already has it.
    ///
    /// `None` means the current payload was not loaded alongside the session.
    /// `Some(ConflictPayload::Absent)` means it was loaded and is absent.
    pub current: Option<ConflictPayload>,
    /// How the working-tree file was read. `None` when it was not decoded.
    pub current_format: Option<crate::text_format::SideTextFormat>,
    /// Format for resolved output, when it needs to differ from the working
    /// tree's encoding to represent text from every stage.
    pub output_format: Option<crate::text_format::SideTextFormat>,
    /// How long the conflict markers of the file are.
    pub marker_size: MarkerSize,
    /// Whether the file on disk has nothing of the merge yet, so that what it
    /// says is nobody's decision. See [`Self::left_unmerged`].
    pub is_left_unmerged: bool,
    /// Shared KDiff3-compatible plan of a text conflict whose sides are both
    /// loaded. `None` too for more lines than
    /// [`InteractiveMergePlanBudget`] allows.
    pub merge_plan: Option<MergePlan>,
}

impl ConflictSession {
    /// Build a session from Git's stages, with the plan of their merge if they
    /// are texts in conflict.
    pub fn from_stage_inputs(
        path: PathBuf,
        conflict_kind: FileConflictKind,
        base: ConflictPayload,
        ours: ConflictPayload,
        theirs: ConflictPayload,
    ) -> Self {
        Self::from_stage_inputs_with_current(path, conflict_kind, base, ours, theirs, None)
    }

    /// Build a session from Git's stages while retaining a loaded worktree
    /// payload. Its conflict markers have no say in the plan.
    pub fn from_stage_inputs_with_current(
        path: PathBuf,
        conflict_kind: FileConflictKind,
        base: ConflictPayload,
        ours: ConflictPayload,
        theirs: ConflictPayload,
        current: Option<ConflictPayload>,
    ) -> Self {
        let is_binary = base.is_binary() || ours.is_binary() || theirs.is_binary();
        let mut session = Self {
            path,
            conflict_kind,
            strategy: ConflictResolverStrategy::for_conflict(conflict_kind, is_binary),
            base,
            ours,
            theirs,
            current,
            current_format: None,
            output_format: None,
            marker_size: MarkerSize::default(),
            is_left_unmerged: false,
            merge_plan: None,
        };
        session.merge_plan = session.plan_within(InteractiveMergePlanBudget::default());
        if matches!(session.current, Some(ConflictPayload::Absent)) {
            return session.left_unmerged();
        }
        session
    }

    /// This session of a file whose lines Git does not merge. It leaves `ours`
    /// on disk then, without markers, and only the index knows of the conflict.
    /// So that text is nobody's decision against `theirs`.
    pub fn without_line_merge(self) -> Self {
        let texts = self.current_text().zip(self.ours.as_text());
        if texts.is_some_and(|(text, ours)| text.lines().eq(ours.lines())) {
            self.left_unmerged()
        } else {
            self
        }
    }

    /// This session of a file that has nothing of the merge yet. Its texts are
    /// merged from the start, or one of them is chosen when they are too long
    /// to be compared.
    pub fn left_unmerged(mut self) -> Self {
        if self.strategy != ConflictResolverStrategy::FullTextResolver {
            return self;
        }
        self.is_left_unmerged = true;
        if self.merge_plan.is_none() {
            // Nothing in the file would show what the versions say.
            self.strategy = ConflictResolverStrategy::BinarySidePick;
        }
        self
    }

    fn plan_within(&self, budget: InteractiveMergePlanBudget) -> Option<MergePlan> {
        if self.strategy != ConflictResolverStrategy::FullTextResolver {
            return None;
        }
        try_build_interactive_merge_plan_with_optional_base(
            self.base.as_text(),
            self.ours.as_text()?,
            self.theirs.as_text()?,
            &MergeOptions::default(),
            budget,
        )
    }

    /// How long conflict markers in the file have to be, so that no line of the
    /// versions is taken for one when it is read back.
    pub fn collision_free_marker_size(&self) -> usize {
        let versions = [&self.base, &self.ours, &self.theirs];
        let texts = versions.into_iter().filter_map(ConflictPayload::as_text);
        self.marker_size.free_of(texts)
    }

    /// Returns the loaded current merged/worktree text, when available.
    pub fn current_text(&self) -> Option<&str> {
        self.current.as_ref().and_then(ConflictPayload::as_text)
    }
}

#[cfg(test)]
mod tests;
