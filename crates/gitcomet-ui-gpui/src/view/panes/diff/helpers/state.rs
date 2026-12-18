//! `DiffRenderer` and the state, cache-entry, and key types its fields hold.

use super::*;
use crate::kit::text_model::TextModelSnapshot;
use gitcomet_core::file_diff::LineToRowMap;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;

/// The viewer's own diff engine, and what ends with it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffEngineOverride {
    pub(in crate::view) engine: DiffEngine,
    /// The whitespace mode to return to: "Show line changes" shows whitespace
    /// for as long as its override lasts, unless the user picks one meanwhile.
    pub(in crate::view) restores_whitespace: Option<DiffWhitespaceMode>,
    /// Set by closing the viewer: the override ends with its target, so the
    /// closing file is not rebuilt with the default engine first.
    pub(in crate::view) ends_with_target: bool,
}

impl DiffEngineOverride {
    pub(in crate::view) fn new(engine: DiffEngine) -> Self {
        Self {
            engine,
            restores_whitespace: None,
            ends_with_target: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::view) struct VersionedCachedDiffStyledText {
    pub(in crate::view) syntax_epoch: u64,
    pub(in crate::view) query_generation: u64,
    pub(in crate::view) styled: CachedDiffStyledText,
}

#[derive(Clone, Debug)]
pub(in crate::view) struct StashedResolvedOutlineState {
    pub(in crate::view) text: TextModelSnapshot,
    pub(in crate::view) marker_segments: Vec<conflict_resolver::ConflictSegment>,
    pub(in crate::view) view_mode: ConflictResolverViewMode,
    pub(in crate::view) outline: ResolvedOutlineData,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct FileDiffStyleCacheEpochs {
    pub(in crate::view) split_left: u64,
    pub(in crate::view) split_right: u64,
}

impl FileDiffStyleCacheEpochs {
    pub(in crate::view) fn bump_left(&mut self) {
        self.split_left = self.split_left.wrapping_add(1);
    }

    pub(in crate::view) fn bump_right(&mut self) {
        self.split_right = self.split_right.wrapping_add(1);
    }

    pub(in crate::view) fn bump_both(&mut self) {
        self.bump_left();
        self.bump_right();
    }

    pub(in crate::view) fn split_epoch(self, region: crate::view::DiffTextRegion) -> u64 {
        match region {
            crate::view::DiffTextRegion::SplitLeft => self.split_left,
            crate::view::DiffTextRegion::SplitRight => self.split_right,
            crate::view::DiffTextRegion::Inline => 0,
        }
    }

    pub(in crate::view) fn inline_epoch(self, kind: gitcomet_core::domain::DiffLineKind) -> u64 {
        match kind {
            gitcomet_core::domain::DiffLineKind::Remove => self.split_left,
            gitcomet_core::domain::DiffLineKind::Add
            | gitcomet_core::domain::DiffLineKind::Context => self.split_right,
            gitcomet_core::domain::DiffLineKind::Header
            | gitcomet_core::domain::DiffLineKind::Hunk => 0,
        }
    }
}

pub(in crate::view) const FILE_DIFF_WORD_HIGHLIGHT_CACHE_MAX_ENTRIES: usize = 4_096;

#[derive(Clone, Debug, Default)]
pub(in crate::view) struct FileDiffSplitWordHighlights {
    pub(in crate::view) old: Arc<[Range<usize>]>,
    pub(in crate::view) new: Arc<[Range<usize>]>,
}

pub(in crate::view) fn versioned_cached_diff_styled_text_is_current(
    entry: Option<&VersionedCachedDiffStyledText>,
    syntax_epoch: u64,
) -> Option<&CachedDiffStyledText> {
    let entry = entry?;
    (entry.syntax_epoch == syntax_epoch).then_some(&entry.styled)
}

pub(in crate::view) fn versioned_query_cached_diff_styled_text_is_current(
    entry: Option<&VersionedCachedDiffStyledText>,
    syntax_epoch: u64,
    query_generation: u64,
) -> Option<&CachedDiffStyledText> {
    let entry = entry?;
    (entry.syntax_epoch == syntax_epoch && entry.query_generation == query_generation)
        .then_some(&entry.styled)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum PreparedSyntaxViewMode {
    FileDiffSplitLeft,
    FileDiffSplitRight,
    WorktreePreview,
}

#[derive(Default)]
pub(in crate::view) struct ViewportSyntax {
    pub(in crate::view) file: FileSyntaxViewports,
    pub(in crate::view) preview: gitcomet_syntax::PreparedSyntaxViewport,
    pub(in crate::view) conflict: ConflictSyntaxViewports,
    pub(in crate::view) poll: Option<gpui::Task<()>>,
}

#[derive(Default)]
pub(in crate::view) struct ConflictSyntaxViewports {
    pub(in crate::view) columns: ThreeWaySides<gitcomet_syntax::PreparedSyntaxViewport>,
    pub(in crate::view) compare: gitcomet_syntax::PreparedSyntaxViewport,
}

#[derive(Default)]
pub(in crate::view) struct FileSyntaxViewports {
    pub(in crate::view) inline: gitcomet_syntax::PreparedSyntaxViewport,
    pub(in crate::view) old: gitcomet_syntax::PreparedSyntaxViewport,
    pub(in crate::view) new: gitcomet_syntax::PreparedSyntaxViewport,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) struct PreparedSyntaxDocumentKey {
    pub(in crate::view) repo_id: DiffSourceId,
    pub(in crate::view) target_rev: u64,
    pub(in crate::view) file_path: std::path::PathBuf,
    pub(in crate::view) view_mode: PreparedSyntaxViewMode,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct CachedPreparedSyntaxDocument {
    pub(in crate::view) document: rows::PreparedDiffSyntaxDocument,
    pub(in crate::view) insertion_sequence: u64,
}

/// Retry budget for the current row/source generation; cleared when it advances.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct FileDiffSideSyntaxAttempt {
    pub(in crate::view) retries: usize,
    pub(in crate::view) retry_pending: bool,
    pub(in crate::view) stopped: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum CollapsedDiffExpansionKind {
    #[default]
    None,
    Up,
    Down,
    Both,
    Short,
}

#[derive(Default)]
pub(in crate::view::panes::diff) struct PatchLineKinds {
    pub(in crate::view::panes::diff) original: Vec<gitcomet_core::domain::DiffLineKind>,
    pub(in crate::view::panes::diff) visual: Vec<gitcomet_core::domain::DiffLineKind>,
    pub(in crate::view::panes::diff) case_only: Vec<bool>,
    pub(in crate::view::panes::diff) word_edit: super::super::diff_cache::PatchEdit,
    /// Change navigation in source-visible rows, shared across scroll frames.
    pub(in crate::view::panes::diff) changes: std::cell::OnceCell<Vec<Range<usize>>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct CollapsedDiffHunk {
    pub(in crate::view) src_ix: usize,
    pub(in crate::view) base_row_start: usize,
    pub(in crate::view) base_row_end_exclusive: usize,
    pub(in crate::view) case_only: bool,
    pub(in crate::view) reveal: CollapsedDiffReveal,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct CollapsedDiffReveal {
    pub(in crate::view) up_lines: usize,
    pub(in crate::view) down_lines: usize,
    pub(in crate::view) case_changes: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct CollapsedDiffProjectionIdentity {
    pub(in crate::view) repo_id: DiffSourceId,
    pub(in crate::view) diff_target: DiffTarget,
    pub(in crate::view) file_path: std::path::PathBuf,
    pub(in crate::view) comparison: DiffComparison,
    pub(in crate::view) patch_content_signature: Option<u64>,
    pub(in crate::view) file_content_signature: Option<u64>,
}

/// The `ensure_diff_visible_indices` cache key: changes whenever the visible
/// rows are laid out afresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffVisibleLayoutKey {
    pub(in crate::view) len: usize,
    pub(in crate::view) view: DiffViewMode,
    pub(in crate::view) is_file_view: bool,
    pub(in crate::view) projection_rev: u64,
}

/// Which sides of a diff a row, or a whole block, changes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) struct DiffChangeSides {
    pub(in crate::view) removed: bool,
    pub(in crate::view) added: bool,
}

impl DiffChangeSides {
    pub(in crate::view) fn union(self, other: Self) -> Self {
        Self {
            removed: self.removed || other.removed,
            added: self.added || other.added,
        }
    }
}

/// Where S leaves the outline once the diff it staged from reloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffStageAdvance {
    /// Change blocks wholly above the staged lines. Staging leaves them as
    /// they were, so after the reload the block at this position is the next.
    pub(in crate::view) blocks_above: usize,
    /// `diff_rev` and `diff_file_rev` when S was pressed: the reload moves them.
    pub(in crate::view) revs: (u64, u64),
}

/// What an armed Stage, Unstage or Discard does to the open file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum OpenFileChange {
    /// Lines or hunks: the diff stays on the file.
    Part,
    /// The whole file: the reducer closes its diff.
    WholeFile,
}

/// Armed by Stage, Unstage or Discard on the open working-tree file. Decided
/// once that action finished: if the file has left its list, the diff opens
/// `next`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct NextFileAdvance {
    pub(in crate::view) repo_id: RepoId,
    pub(in crate::view) path: std::path::PathBuf,
    pub(in crate::view) area: DiffArea,
    pub(in crate::view) change: OpenFileChange,
    /// The file's neighbour in its list when the action ran.
    pub(in crate::view) next: std::path::PathBuf,
    pub(in crate::view) section: StatusSection,
    /// `ops_rev` before the action began; its start and finish move it.
    pub(in crate::view) ops_rev: u64,
}

/// The change block F2/F3 last landed on, for the accent bar and outline
/// that mark it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffFocusedChangeBlock {
    /// Visual row navigation selected; the marks hide once the selection moves.
    pub(in crate::view) anchor: usize,
    /// Source-visible rows, so word-wrap continuations are covered too.
    pub(in crate::view) rows: std::ops::Range<usize>,
    /// Split views outline the old column only if the block removes something
    /// and the new column only if it adds something.
    pub(in crate::view) sides: DiffChangeSides,
    pub(in crate::view) layout: DiffVisibleLayoutKey,
}

/// The column the structural diff editor menu last opened in, so line keys
/// pressed after it closes act on the lines it did: that column of the
/// selected rows. Live only while everything that chose those lines is as the
/// menu saw it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffEditorMenuColumn {
    pub(in crate::view) column: DiffTextRegion,
    pub(in crate::view) seen: DiffLineSelectionState,
}

/// The selection and rows a line action is chosen from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffLineSelectionState {
    pub(in crate::view) target: Option<DiffTarget>,
    pub(in crate::view) view: DiffViewMode,
    pub(in crate::view) layout: DiffVisibleLayoutKey,
    pub(in crate::view) content: (Option<u64>, Option<u64>),
    pub(in crate::view) row_anchor: Option<usize>,
    pub(in crate::view) rows: Option<(usize, usize)>,
    pub(in crate::view) text: (Option<DiffTextPos>, Option<DiffTextPos>),
    pub(in crate::view) block: Option<DiffFocusedChangeBlock>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DiffChangeSide {
    Removed,
    Added,
}

/// How one visual row paints its part of the focused block's marks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct FocusedChangeBlockRow {
    /// First and last visual rows close the outline.
    pub(in crate::view) top: bool,
    pub(in crate::view) bottom: bool,
    /// What this row itself changes; inline rows outline in their own colour.
    pub(in crate::view) row_sides: DiffChangeSides,
    pub(in crate::view) block_sides: DiffChangeSides,
}

impl FocusedChangeBlockRow {
    /// Inline rows outline in their own colour; a `\ No newline` marker row,
    /// which changes nothing itself, borrows the block's.
    pub(in crate::view) fn inline_outline(self) -> DiffChangeSide {
        if self.row_sides.removed {
            DiffChangeSide::Removed
        } else if self.row_sides.added || !self.block_sides.removed {
            DiffChangeSide::Added
        } else {
            DiffChangeSide::Removed
        }
    }

    /// A split column is outlined only if the block changes that side.
    pub(in crate::view) fn column_outline(self, old_side: bool) -> Option<DiffChangeSide> {
        if old_side {
            self.block_sides.removed.then_some(DiffChangeSide::Removed)
        } else {
            self.block_sides.added.then_some(DiffChangeSide::Added)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum CollapsedDiffVisibleRow {
    HunkHeader {
        src_ix: usize,
        expansion_kind: CollapsedDiffExpansionKind,
        display_src_ix: Option<usize>,
        hidden_rows: usize,
    },
    FileRow {
        row_ix: usize,
    },
}

impl CollapsedDiffVisibleRow {
    pub(in crate::view) const fn row_ix(self) -> Option<usize> {
        match self {
            Self::FileRow { row_ix } => Some(row_ix),
            Self::HunkHeader { .. } => None,
        }
    }

    pub(in crate::view) const fn header_display_src_ix(self) -> Option<usize> {
        match self {
            Self::HunkHeader { display_src_ix, .. } => display_src_ix,
            Self::FileRow { .. } => None,
        }
    }

    pub(in crate::view) const fn header_action_src_ix(self) -> Option<usize> {
        match self {
            Self::HunkHeader { src_ix, .. } => Some(src_ix),
            Self::FileRow { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DiffHorizontalScrollColumn {
    Primary,
    SplitRight,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffWrapVisualRow {
    pub(in crate::view) source_visible_ix: usize,
    pub(in crate::view) wrap_ix: usize,
    pub(in crate::view) primary_range: rows::DiffWrapByteRange,
    pub(in crate::view) secondary_range: rows::DiffWrapByteRange,
}

/// How a diff's list was built: its rows, and the row height they asked
/// for at the window's scale factor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::view) struct DiffListBuilt {
    pub(in crate::view) rows: usize,
    pub(in crate::view) row_height: Pixels,
    pub(in crate::view) scale_factor: f32,
}

impl DiffListBuilt {
    /// The pitch gpui lays the rows out at: their height in whole device
    /// pixels. `None` before the list is built.
    pub(in crate::view) fn pitch(self) -> Option<Pixels> {
        (self.scale_factor > 0.0)
            .then(|| crate::view::panes::diff::device_snapped(self.row_height, self.scale_factor))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffWrapVisibleCacheKey {
    pub(in crate::view) source_len: usize,
    pub(in crate::view) diff_view: DiffViewMode,
    pub(in crate::view) is_file_view: bool,
    pub(in crate::view) collapsed_projection_active: bool,
    pub(in crate::view) projection_rev: u64,
    pub(in crate::view) diff_cache_rev: u64,
    pub(in crate::view) file_diff_cache_seq: u64,
    pub(in crate::view) inline_columns: usize,
    pub(in crate::view) split_columns: usize,
    /// Columns a file preview row wraps at. The preview is a single column
    /// with its own gutter, so neither of the diff's two widths describes it.
    pub(in crate::view) preview_columns: usize,
    /// Bumped when the previewed file's content changes, so the rows are
    /// rebuilt for the new text rather than kept from the old.
    pub(in crate::view) preview_content_rev: u64,
    pub(in crate::view) reveal_whitespace_chars: bool,
}

impl DiffHorizontalScrollColumn {
    pub(in crate::view) const fn index(self) -> usize {
        match self {
            Self::Primary => 0,
            Self::SplitRight => 1,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::view) struct DiffHorizontalScrollState {
    pub(in crate::view) content_widths: [Pixels; 2],
}

/// Memoized blame author-time range, keyed by a clone of the blame `Arc`. See
/// [`DiffRenderer::blame_time_range_cache`].
pub(in crate::view) type BlameTimeRangeCache = Option<(
    std::sync::Arc<Vec<gitcomet_core::services::BlameLine>>,
    Option<(i64, i64)>,
)>;

/// Test hook that observes the pane before a click worker completes.
#[cfg(test)]
pub(in crate::view) type ClickSyntaxCompleteHook = Arc<dyn Fn(&DiffRenderer) + Send + Sync>;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::view) struct FileImagePreviewAnimationSide {
    pub(in crate::view) image_id: Option<gpui::ImageId>,
    pub(in crate::view) frame_index: usize,
    pub(in crate::view) frame_started_at: Option<std::time::Instant>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::view) struct FileImagePreviewAnimation {
    pub(in crate::view) old: FileImagePreviewAnimationSide,
    pub(in crate::view) new: FileImagePreviewAnimationSide,
}

impl DiffHorizontalScrollState {
    pub(in crate::view) fn new() -> Self {
        Self {
            content_widths: [px(0.0); 2],
        }
    }

    pub(in crate::view) fn reset(&mut self) {
        self.content_widths = [px(0.0); 2];
    }

    pub(in crate::view) fn record_content_width(
        &mut self,
        column: DiffHorizontalScrollColumn,
        width: Pixels,
    ) -> bool {
        let ix = column.index();
        if width > self.content_widths[ix] {
            self.content_widths[ix] = width;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Default)]
pub(in crate::view::panes::diff) enum RemoteMarkdownImageDocumentSet {
    #[default]
    None,
    Worktree(Arc<crate::view::markdown_preview::MarkdownPreviewDocument>),
    Diff(Arc<crate::view::markdown_preview::MarkdownPreviewDiff>),
    Conflict([Option<Arc<crate::view::markdown_preview::MarkdownPreviewDocument>>; 3]),
}

impl RemoteMarkdownImageDocumentSet {
    pub(in crate::view::panes::diff) fn has_same_identity(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (Self::Worktree(left), Self::Worktree(right)) => Arc::ptr_eq(left, right),
            (Self::Diff(left), Self::Diff(right)) => Arc::ptr_eq(left, right),
            (Self::Conflict(left), Self::Conflict(right)) => {
                left.iter().zip(right).all(|(left, right)| {
                    matches!((left, right), (None, None))
                        || matches!((left, right), (Some(left), Some(right)) if Arc::ptr_eq(left, right))
                })
            }
            _ => false,
        }
    }
}

#[derive(Default)]
pub(in crate::view::panes::diff) struct RemoteMarkdownImageSummaryCache {
    pub(in crate::view::panes::diff) documents: RemoteMarkdownImageDocumentSet,
    pub(in crate::view::panes::diff) approval_revision: u64,
    pub(in crate::view::panes::diff) urls: Arc<FxHashSet<SharedString>>,
    pub(in crate::view::panes::diff) has_blocked: bool,
}

#[derive(Default)]
pub(in crate::view) struct DiffQueryOverlay {
    pub(in crate::view) segments: Vec<Option<VersionedCachedDiffStyledText>>,
    pub(in crate::view) query: SharedString,
    pub(in crate::view) options: super::super::diff_search::DiffSearchOptions,
    pub(in crate::view) matcher: Option<Arc<super::super::diff_search::DiffSearchMatcher>>,
    pub(in crate::view) generation: u64,
}

#[derive(Default)]
pub(in crate::view) struct RendererStream {
    pub(in crate::view) marker_scan: bool,
    pub(in crate::view::panes::diff) wrapped_markers:
        Option<Box<super::super::diff_cache::WrappedMarkerScan>>,
    /// A search step (forward?) the pane owes its stream: asked for where no
    /// context is at hand, carried out when the pane next draws.
    pub(in crate::view) search_step: Option<bool>,
    /// The main pane's stream, which stands in for this pane's body while it shows.
    pub(in crate::view) view: Option<Entity<super::super::stream::DiffStreamView>>,
    /// A stream section's vertical move, waiting for its stream to make it.
    pub(in crate::view) scroll_request: Option<super::super::scroll::StreamScrollRequest>,
}

pub(crate) struct DiffRenderer {
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) render_count: usize,
    // Store, theme, and window wiring.
    pub(in crate::view) store: crate::view::pane_store::PaneStore,
    pub(in crate::view::panes::diff) input: DiffPaneInput,
    pub(in crate::view::panes::diff) pending_target: Option<DiffTarget>,
    pub(in crate::view) view_mode: GitCometViewMode,
    pub(in crate::view) focused_mergetool_labels: Option<FocusedMergetoolLabels>,
    pub(in crate::view) focused_mergetool_exit_code: Option<Arc<AtomicI32>>,
    pub(in crate::view) theme: AppTheme,
    pub(in crate::view) date_time_format: DateTimeFormat,
    pub(in crate::view::panes::diff) _text_selection_owner_subscription: gpui::Subscription,
    pub(in crate::view) commands: DiffCommands,
    pub(in crate::view) extension_editor_available: bool,
    pub(in crate::view) tooltip_host: WeakEntity<TooltipHost>,
    pub(in crate::view::panes::diff) notify_fingerprint: u64,
    pub(in crate::view) active_context_menu_invoker: Option<SharedString>,

    pub(in crate::view) hosted_decor: Option<super::super::hosted_binding::HostedDiffDecor>,
    pub(in crate::view) measured_content_width: Option<Pixels>,
    pub(in crate::view) stream: RendererStream,

    // Surrounding pane layout, as last rendered.
    pub(in crate::view) last_window_size: Size<Pixels>,
    pub(in crate::view) layout_sidebar_render_width: Pixels,
    pub(in crate::view) layout_details_render_width: Pixels,
    pub(in crate::view) layout_sidebar_collapsed: bool,
    pub(in crate::view) layout_details_collapsed: bool,

    // Display settings: whitespace, merge tool, diff view, blame, tabs, split.
    pub(in crate::view) reveal_whitespace_chars: bool,
    /// Merge tool: auto-advance to the next unresolved conflict after a
    /// source pick. Persisted UI setting (cog menu).
    pub(in crate::view) mergetool_auto_advance: bool,
    /// Merge tool: default for the collapse-unchanged-context mode when a
    /// conflicted file opens. Persisted UI setting (cog menu).
    pub(in crate::view) mergetool_collapse_unchanged: bool,
    /// Merge tool: sync the resolved output pane's scroll with the source
    /// columns (in modes where they share a row space). Persisted UI setting
    /// (cog menu). Merge-tool-specific rather than a general diff setting
    /// because the resolver ships as a standalone tool.
    pub(in crate::view) mergetool_output_scroll_sync: bool,
    /// Merge tool: show per-column and resolved-output line number
    /// gutters. Persisted UI setting (cog menu).
    pub(in crate::view) mergetool_show_line_numbers: bool,
    /// Merge tool: last-used view mode (true = 3-way). Fresh opens of
    /// base-present conflicts default to this; toolbar toggle persists it.
    pub(in crate::view) mergetool_view_three_way: bool,
    pub(in crate::view) diff_view: DiffViewMode,
    /// The requested layout while a single file side fills the pane.
    pub(in crate::view::panes::diff) layout_before_one_sided: Option<DiffViewMode>,
    pub(in crate::view) annotate_enabled: bool,
    pub(in crate::view) placement: DiffPlacement,
    /// Width (design px) of the annotate column; user-resizable, session-local.
    pub(in crate::view) annotate_column_width: f32,
    /// Active annotate-column resize drag, if any.
    pub(in crate::view) annotate_resize: Option<AnnotateResizeState>,
    /// Blame annotation sub-area currently hovered (row index + area). Drives the
    /// accent highlight and tooltip for the annotation column on the next paint.
    pub(in crate::view) blame_annot_hover: Option<(usize, crate::view::rows::AnnotArea)>,
    /// Diff row whose stage/unstage gutter button is currently hovered, as the
    /// row index plus which column's gutter it sits in. Drives painting the
    /// button and its tooltip on the next paint; `None` means none is showing.
    pub(in crate::view) diff_stage_gutter_hover: Option<crate::view::rows::DiffStageHover>,
    /// Painted bounds of each row's stage-gutter cell, recorded during paint so
    /// tests can drive the button without duplicating its geometry.
    pub(in crate::view) diff_stage_gutter_cells:
        FxHashMap<(usize, crate::view::rows::DiffStageSlot), gpui::Bounds<Pixels>>,
    /// Memoized `(min, max)` author-time range for the currently loaded blame,
    /// keyed by a clone of the blame `Arc`. The range never changes after load,
    /// so this avoids rescanning all blame lines on every render frame. Holding
    /// the `Arc` (rather than a bare pointer) keeps the allocation alive while
    /// cached, so a reloaded blame can never alias the same address and return a
    /// stale range.
    pub(in crate::view) blame_time_range_cache: BlameTimeRangeCache,
    pub(in crate::view) rendered_preview_modes: RenderedPreviewModes,
    /// Last observed diagram target, including asynchronous kind recognition.
    pub(in crate::view) diagram_search_target:
        Option<(RepoId, DiffTarget, gitcomet_diagrams::DiagramKind)>,
    pub(in crate::view) remote_markdown_images: RemoteMarkdownImages,
    pub(in crate::view) diff_word_wrap: bool,
    /// The settings' tab size; a file's attributes or the user's choice win.
    pub(in crate::view) default_tab_size: u8,
    /// Width used by this pane's current layout and selection geometry.
    pub(in crate::view) display_tab_width: usize,
    pub(in crate::view) diff_show_line_numbers: bool,
    pub(in crate::view) diff_scroll_sync: DiffScrollSync,
    pub(in crate::view) diff_content_mode: DiffContentMode,
    pub(in crate::view) diff_whitespace_mode: DiffWhitespaceMode,
    pub(in crate::view) diff_case_mode: DiffCaseMode,
    pub(in crate::view) diff_split_ratio: f32,
    pub(in crate::view) diff_engine_default: DiffEngine,
    pub(in crate::view) diff_engine_override: Option<DiffEngineOverride>,
    pub(in crate::view) diff_engine_status: DiffEngineStatus,
    /// Cancels patches still being prepared when the renderer goes away.
    pub(in crate::view::panes::diff) patch_cancellation: gitcomet_core::services::CancellationToken,
    pub(in crate::view) diff_engine_anchor: Option<gitcomet_extension_api::DiffScrollAnchor>,
    /// A scroll to a source row, waiting for word-wrapped rows to be built.
    pub(in crate::view) diff_wrap_pending_scroll: Option<(usize, gpui::ScrollStrategy)>,
    pub(in crate::view) diff_split_resize: Option<DiffSplitResizeState>,
    pub(in crate::view) diff_split_last_synced_x: [Pixels; 2],
    pub(in crate::view) diff_split_last_synced_y: [Pixels; 2],
    pub(in crate::view) diff_horizontal_scroll: DiffHorizontalScrollState,

    // Patch diff rows and their per-row indexes.
    pub(in crate::view) diff_cache_repo_id: Option<DiffSourceId>,
    pub(in crate::view) diff_cache_rev: u64,
    pub(in crate::view) diff_cache_content_signature: Option<u64>,
    /// The last patch `patch_diff_content_signature` hashed and its result.
    /// Holding the `Arc` keeps its address from being reused by another diff.
    pub(in crate::view) patch_signature_memo: Option<(Arc<gitcomet_core::domain::Diff>, u64)>,
    pub(in crate::view) diff_cache_target: Option<DiffTarget>,
    pub(in crate::view) diff_cache: Arc<[AnnotatedDiffLine]>,
    pub(in crate::view) diff_row_provider:
        Option<Arc<super::super::diff_cache::PagedPatchDiffRows>>,
    pub(in crate::view) diff_split_row_provider:
        Option<Arc<super::super::diff_cache::PagedPatchSplitRows>>,
    pub(in crate::view) diff_file_for_src_ix: Vec<Option<Arc<str>>>,
    pub(in crate::view) diff_language_for_src_ix: Vec<Option<rows::DiffSyntaxLanguage>>,
    pub(in crate::view) diff_yaml_block_scalar_for_src_ix: Vec<bool>,
    pub(in crate::view) diff_click_kinds: Vec<DiffClickKind>,
    pub(in crate::view::panes::diff) patch_line_kinds: PatchLineKinds,
    pub(in crate::view) diff_hide_unified_header_for_src_ix: Vec<bool>,
    pub(in crate::view) diff_header_display_cache: FxHashMap<usize, SharedString>,
    pub(in crate::view) diff_split_cache: Arc<[PatchSplitRow]>,
    pub(in crate::view) diff_split_cache_len: usize,

    // Diff panel focus, raw input, and submodule summary.
    pub(in crate::view) diff_panel_focus_handle: FocusHandle,
    pub(in crate::view) diff_autoscroll_pending: bool,
    pub(in crate::view) review_file_jump: Option<super::super::review_navigation::ReviewFileJump>,
    pub(in crate::view) review_position: Option<super::super::review_navigation::ReviewPosition>,
    pub(in crate::view) diff_raw_input: Entity<components::TextInput>,
    /// The error-text containers' scroll, so a drag selection can scroll them.
    pub(in crate::view) diff_raw_scroll: ScrollHandle,
    pub(in crate::view) submodule_summary_cache:
        Option<super::super::submodule_summary::SubmoduleSummaryCache>,
    pub(in crate::view) submodule_hash_inputs: Vec<Entity<components::TextInput>>,

    // Visible-row projection: filtered rows, word wrap, collapsed hunks.
    pub(in crate::view) diff_visible_indices: Arc<[usize]>,
    pub(in crate::view) diff_visible_inline_map:
        Option<super::super::diff_cache::PatchInlineVisibleMap>,
    pub(in crate::view) diff_wrap_visible_rows: Arc<[DiffWrapVisualRow]>,
    pub(in crate::view) diff_wrap_visible_cache_key: Option<DiffWrapVisibleCacheKey>,
    pub(in crate::view) collapsed_diff_hunks: Vec<CollapsedDiffHunk>,
    pub(in crate::view) collapsed_diff_hunk_ix_by_src_ix: FxHashMap<usize, usize>,
    pub(in crate::view) collapsed_diff_reveals: FxHashMap<usize, CollapsedDiffReveal>,
    pub(in crate::view) collapsed_diff_visible_rows: Arc<[CollapsedDiffVisibleRow]>,
    pub(in crate::view) collapsed_diff_hunk_visible_indices: Vec<usize>,
    pub(in crate::view) collapsed_diff_header_display_cache: FxHashMap<usize, SharedString>,
    pub(in crate::view) collapsed_diff_projection_identity: Option<CollapsedDiffProjectionIdentity>,
    pub(in crate::view) diff_visible_cache_len: usize,
    pub(in crate::view) diff_visible_view: DiffViewMode,
    pub(in crate::view) diff_visible_is_file_view: bool,
    pub(in crate::view) diff_visible_projection_rev: u64,
    pub(in crate::view) diff_visible_cache_projection_rev: u64,

    // Per-row render caches: scrollbar markers, word highlights, styled text.
    pub(in crate::view) diff_scrollbar_markers_cache: Vec<components::ScrollbarMarker>,
    pub(in crate::view) diff_word_highlights: Vec<Option<Vec<Range<usize>>>>,
    pub(in crate::view) diff_word_highlights_inflight: Option<u64>,
    pub(in crate::view) diff_file_stats: Vec<crate::view::diff_utils::PatchFileStats>,
    pub(in crate::view) diff_text_segments_cache: Vec<Option<VersionedCachedDiffStyledText>>,
    pub(in crate::view) query_overlay: DiffQueryOverlay,

    // Row and text selection, click highlights, and per-frame hit targets.
    pub(in crate::view) diff_selection_anchor: Option<usize>,
    pub(in crate::view) diff_selection_range: Option<(usize, usize)>,
    pub(in crate::view) diff_focused_change_block: Option<DiffFocusedChangeBlock>,
    pub(in crate::view) diff_editor_menu_column: Option<DiffEditorMenuColumn>,
    /// Set by S: outline the next change block once the diff reloads.
    pub(in crate::view) diff_stage_advance: Option<DiffStageAdvance>,
    /// Set by Stage, Unstage or Discard: open the next file once this one has no changes left.
    pub(in crate::view) next_file_advance: Option<NextFileAdvance>,
    pub(in crate::view) diff_text_selecting: bool,
    pub(in crate::view) diff_text_anchor: Option<DiffTextPos>,
    pub(in crate::view) diff_text_head: Option<DiffTextPos>,
    /// Which window's text selection the diff/preview character selection owns.
    /// See [`crate::text_selection_owner`].
    pub(in crate::view) diff_text_selection_owner: crate::text_selection_owner::SelectionOwnerToken,
    pub(in crate::view::panes::diff) diff_text_drag: DiffTextDrag,
    pub(in crate::view) diff_suppress_clicks_remaining: u8,
    /// The delimiter pair the last click selected, already projected onto rows.
    ///
    /// Not folded into any cache key: unlike the file editor's highlight runs,
    /// this is painted as a quad outside every cached artifact, and `KeyedCanvas`
    /// re-runs prepaint and paint every frame regardless of its revision key.
    pub(in crate::view) diff_text_pair_match: Option<DiffTextPairMatch>,
    /// Every place the clicked name appears, already projected onto rows and
    /// bucketed by the row that paints it.
    ///
    /// Separate from `diff_text_pair_match` because a click produces both: the
    /// name's other uses, and the construct enclosing it. Bucketed because the
    /// paint path asks per row per region per frame, and scanning a flat list of
    /// up to `MAX_OCCURRENCES` for each of them is work proportional to rows
    /// times matches, repeated at frame rate for as long as the highlight is up.
    pub(in crate::view) diff_text_occurrences:
        FxHashMap<(usize, DiffTextRegion), smallvec::SmallVec<[Range<usize>; 4]>>,
    /// A click waiting for a cold full-document syntax parse. The second region
    /// is the real old/new side to prepare (inline rows still belong to one of
    /// those documents). Projection resets clear this before its worker can
    /// replay stale coordinates.
    pub(in crate::view) diff_text_pending_syntax_click: Option<(DiffTextPos, DiffTextRegion)>,
    pub(in crate::view) diff_text_hitboxes: FxHashMap<(usize, DiffTextRegion), DiffTextHitbox>,
    /// Non-text Markdown blocks that still carry logical copy text. Rebuilt
    /// every frame alongside `diff_text_hitboxes`.
    pub(in crate::view) diff_text_motion_targets: Vec<DiffTextMotionTarget>,
    /// A search match whose row still has to be brought into view sideways, and
    /// how many more frames to keep trying for.
    ///
    /// The vertical jump is deferred to the list's own prepaint and the row is
    /// only measurable once it paints at its new position, which is not always
    /// the very next frame — the frame that applies the scroll can still be
    /// painting the rows it was showing before. The budget is what stops a row
    /// that never paints from leaving the request live for good.
    pub(in crate::view) diff_search_horizontal_reveal: Option<(usize, u8)>,
    /// Where the merge tool's column rows painted their text this frame, for the
    /// sideways half of a search reveal. Rebuilt every frame like
    /// [`Self::diff_text_hitboxes`].
    pub(in crate::view) conflict_text_hitboxes:
        FxHashMap<(usize, ThreeWayColumn), crate::view::mod_helpers::ConflictTextHitbox>,

    // Shaped text layout cache.
    pub(in crate::view) diff_text_layout_cache_epoch: u64,
    pub(in crate::view) diff_text_layout_cache: FxHashMap<u64, DiffTextLayoutCacheEntry>,

    // Quick search.
    pub(in crate::view) diff_search_active: bool,
    pub(in crate::view) diff_search_query: SharedString,
    pub(in crate::view) diff_search_options: super::super::diff_search::DiffSearchOptions,
    pub(in crate::view) diff_search_regex_error: Option<SharedString>,
    pub(in crate::view) diff_search_matches: Vec<usize>,
    pub(in crate::view) diff_search_inline_patch_trigram_index:
        Option<super::super::diff_search::DiffSearchVisibleTrigramIndex>,
    pub(in crate::view) diff_search_match_ix: Option<usize>,
    pub(in crate::view) diff_search_debounce_seq: u64,
    pub(in crate::view) diff_search_pending_previous_query: Option<SharedString>,
    pub(in crate::view) diff_search_worker_running: bool,
    /// `diff_search_debounce_seq` the running worker may publish under.
    pub(in crate::view) diff_search_worker_seq: u64,
    pub(in crate::view) diff_search_pending_finalize:
        super::super::diff_search::DiffSearchFinalizeMode,
    pub(in crate::view) diff_search_cancellation:
        Option<gitcomet_core::services::CancellationToken>,
    pub(in crate::view) diff_search_document: Option<(
        super::super::diff_search::SearchDocumentKey,
        Arc<super::super::diff_search::SearchDocument>,
    )>,
    pub(in crate::view) diff_search_pending_navigation: isize,
    pub(in crate::view) diff_search_probe_action: u64,
    pub(in crate::view) diff_search_probe_render: u64,
    pub(in crate::view) diff_search_scroll: ScrollHandle,
    /// The search bar's own layout: its width tier and overflow menu.
    pub(in crate::view) diff_search_bar: std::rc::Rc<components::QuickSearchState>,
    pub(in crate::view) diff_search_input: Entity<components::TextInput>,
    pub(in crate::view::panes::diff) _diff_search_subscription: gpui::Subscription,

    // File-to-file diff rows, source-backed sides, and their syntax.
    pub(in crate::view) file_diff_cache_repo_id: Option<DiffSourceId>,
    pub(in crate::view) file_diff_cache_rev: u64,
    pub(in crate::view) file_diff_cache_content_signature: Option<u64>,
    pub(in crate::view) file_diff_cache_comparison: DiffComparison,
    pub(in crate::view) file_diff_cache_engine: DiffEngine,
    pub(in crate::view) file_diff_cancellation: gitcomet_core::services::CancellationToken,
    pub(in crate::view) file_diff_cache_target: Option<DiffTarget>,
    pub(in crate::view) file_diff_cache_error:
        Option<crate::view::panes::diff::diff_cache::FileDiffCacheError>,
    pub(in crate::view) file_diff_cache_path: Option<std::path::PathBuf>,
    pub(in crate::view) file_diff_cache_language: Option<rows::DiffSyntaxLanguage>,
    pub(in crate::view) file_diff_cache_rows: Arc<[FileDiffRow]>,
    pub(in crate::view) file_diff_row_provider:
        Option<Arc<super::super::diff_cache::PagedFileDiffRows>>,
    /// Text read back from a source-backed side for a click, kept alive.
    ///
    /// Not just a cache: the prepared-document identity is keyed partly on the
    /// text's *address*, so handing it a `SharedString` that is dropped when the
    /// call returns leaves an identity pointing at freed memory, which a later
    /// allocation of the same length can alias. Retaining it also means a second
    /// click resolves by identity instead of re-reading and re-parsing the file.
    ///
    /// The read happens inline only for small files and otherwise on the click
    /// syntax worker. Cleared whenever the cache rebuilds, so what it holds is
    /// always the body the current generation's line index was built from.
    pub(in crate::view) file_diff_pair_syntax_text: FxHashMap<DiffTextRegion, SharedString>,
    /// Source sides currently being read and parsed for an interactive click.
    /// Prevents repeated clicks from launching duplicate full-document work.
    /// The value identifies the syntax generation that owns the marker, so a
    /// superseded worker cannot remove a newer generation's marker.
    pub(in crate::view) file_diff_click_syntax_inflight: FxHashMap<DiffTextRegion, u64>,
    pub(in crate::view) file_diff_side_syntax_attempts:
        FxHashMap<DiffTextRegion, FileDiffSideSyntaxAttempt>,
    pub(in crate::view) file_diff_side_syntax_deferred: FxHashMap<DiffTextRegion, u64>,
    /// Test-only switch for the eager source-backed prepare. Off, a source-backed
    /// side gets a document only when clicked, which is what the click-path tests
    /// are there to cover and what they would otherwise stop exercising.
    #[cfg(test)]
    pub(in crate::view) eager_source_backed_syntax_prepare: bool,
    /// Test-only mutation point after a click worker has parsed but before its
    /// result is returned to the UI thread.
    #[cfg(test)]
    pub(in crate::view) file_diff_click_syntax_after_prepare_hook:
        Option<Arc<dyn Fn() + Send + Sync>>,
    /// Test-only observation point immediately before a click worker updates
    /// its in-flight marker and installs or rejects its prepared document.
    #[cfg(test)]
    pub(in crate::view) file_diff_click_syntax_before_complete_hook:
        Option<ClickSyntaxCompleteHook>,
    /// Where each side's content lives when it is a file rather than text in
    /// memory. A source-backed side keeps its text off the heap so a huge diff
    /// can render from per-line slices; the click path reads it back from here
    /// when it needs a whole-document parse.
    pub(in crate::view) file_diff_old_source_path: Option<Arc<std::path::PathBuf>>,
    pub(in crate::view) file_diff_new_source_path: Option<Arc<std::path::PathBuf>>,
    /// Filesystem identity of each source-backed side as this generation indexed
    /// it. A click re-reads the file, so it needs to know whether the file is
    /// still the one the rows are showing.
    pub(in crate::view) file_diff_old_source_identity: Option<Arc<str>>,
    pub(in crate::view) file_diff_new_source_identity: Option<Arc<str>>,
    /// Real old-side file text used for split and inline syntax projection.
    /// Empty when the side is source-backed; `file_diff_old_source_path` says so.
    pub(in crate::view) file_diff_old_text: SharedString,
    pub(in crate::view) file_diff_old_line_starts: Arc<[usize]>,
    pub(in crate::view) file_diff_old_line_to_row: Arc<LineToRowMap>,
    pub(in crate::view) file_diff_old_line_to_inline_row: Arc<LineToRowMap>,
    /// Real new-side file text used for split and inline syntax projection.
    /// Empty when the side is source-backed; `file_diff_new_source_path` says so.
    pub(in crate::view) file_diff_new_text: SharedString,
    pub(in crate::view) file_diff_new_line_starts: Arc<[usize]>,
    pub(in crate::view) file_diff_new_line_to_row: Arc<LineToRowMap>,
    pub(in crate::view) file_diff_new_line_to_inline_row: Arc<LineToRowMap>,
    pub(in crate::view) file_diff_inline_cache: Arc<[AnnotatedDiffLine]>,
    pub(in crate::view) file_diff_inline_row_provider:
        Option<Arc<super::super::diff_cache::PagedFileDiffInlineRows>>,
    pub(in crate::view) file_diff_inline_text: SharedString,
    pub(in crate::view) blame_label_cache:
        std::rc::Rc<std::cell::RefCell<crate::view::rows::BlameLabelCache>>,
    pub(in crate::view) file_diff_inline_word_highlights:
        rows::LruCache<usize, Arc<[Range<usize>]>>,
    pub(in crate::view) file_diff_split_word_highlights:
        rows::LruCache<usize, FileDiffSplitWordHighlights>,
    pub(in crate::view) file_diff_cache_seq: u64,
    /// Content signature of the build currently running.
    pub(in crate::view) file_diff_cache_inflight: Option<u64>,
    pub(in crate::view) file_diff_cache_retry: Option<usize>,
    /// Identity of the row/source generation currently visible to clicks.
    /// Kept stable while a same-target replacement builds, then advanced at the
    /// atomic row swap.
    pub(in crate::view) file_diff_syntax_generation: u64,
    pub(in crate::view) file_diff_style_cache_epochs: FileDiffStyleCacheEpochs,
    pub(in crate::view) file_diff_syntax_availability: [Option<bool>; 2],
    pub(in crate::view) file_diff_resident_syntax_inflight: bool,
    pub(in crate::view) viewport_syntax: ViewportSyntax,
    pub(in crate::view) prepared_syntax_documents:
        FxHashMap<PreparedSyntaxDocumentKey, CachedPreparedSyntaxDocument>,
    pub(in crate::view) prepared_syntax_document_insert_sequence: u64,
    #[cfg(test)]
    pub(in crate::view) diff_syntax_budget_override: Option<rows::DiffSyntaxBudget>,
    #[cfg(test)]
    pub(in crate::view) live_syntax_unbounded_for_tests: bool,
    #[cfg(test)]
    pub(in crate::view) live_syntax_background_gate_for_tests: Option<smol::channel::Receiver<()>>,
    #[cfg(test)]
    pub(in crate::view) live_syntax_background_jobs_started: usize,

    // Markdown preview and the resolved preview surface.
    pub(in crate::view) diff_markdown: DiffMarkdownPreview,
    pub(in crate::view) markdown_interaction: MarkdownPreviewInteraction,
    /// The preview surface this frame, once resolved; see
    /// [`DiffRenderer::diff_surface`].
    pub(in crate::view) diff_surface_memo: RefCell<Option<DiffSurfaceMemo>>,

    pub(in crate::view) image_preview_group: Entity<crate::view::image_preview::Group>,
    pub(in crate::view) image_preview_active: bool,
    pub(in crate::view) file_image_sources: [Option<Arc<crate::view::image_preview::Source>>; 2],

    // Image diff decoding and animation.
    pub(in crate::view) file_image_diff_cache_repo_id: Option<DiffSourceId>,
    pub(in crate::view) file_image_diff_cache_rev: u64,
    pub(in crate::view) file_image_diff_cache_content_signature: Option<u64>,
    pub(in crate::view) file_image_diff_cache_target: Option<DiffTarget>,
    pub(in crate::view) file_image_diff_cache_seq: u64,
    pub(in crate::view) file_image_diff_cache_inflight: Option<(Arc<()>, gpui::Task<()>)>,
    pub(in crate::view) file_image_diff_cache_complete: bool,
    pub(in crate::view) file_image_diff_cache_failed: bool,
    pub(in crate::view) file_image_diff_cache_path: Option<std::path::PathBuf>,
    pub(in crate::view) file_image_diff_cache_old: Option<Arc<gpui::RenderImage>>,
    pub(in crate::view) file_image_diff_cache_new: Option<Arc<gpui::RenderImage>>,
    pub(in crate::view) file_image_diff_cache_old_svg_path: Option<std::path::PathBuf>,
    pub(in crate::view) file_image_diff_cache_new_svg_path: Option<std::path::PathBuf>,
    pub(in crate::view) file_image_preview_animation: FileImagePreviewAnimation,
    pub(in crate::view) file_image_preview_timer: crate::view::image_preview::FrameTimer,

    // Conflict image preview loading.
    pub(in crate::view) conflict_image_preview_seq: u64,
    pub(in crate::view) conflict_image_preview_inflight: Option<u64>,
    pub(in crate::view) conflict_image_preview_task: Option<gpui::Task<()>>,
    pub(in crate::view) conflict_image_preview_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,

    // Read-only worktree file preview.
    pub(in crate::view) worktree_preview_path: Option<std::path::PathBuf>,
    pub(in crate::view) worktree_preview_source_path: Option<std::path::PathBuf>,
    /// What the preview was decoded with; a change re-reads it.
    pub(in crate::view) worktree_preview_decode_key: Option<super::super::preview::TextDecodeKey>,
    /// How the previewed bytes were read, for the status strip.
    pub(in crate::view) worktree_preview_text_format:
        Option<gitcomet_core::text_format::SideTextFormat>,
    pub(in crate::view) worktree_preview: Loadable<usize>,
    pub(in crate::view) worktree_preview_source_len: usize,
    pub(in crate::view) worktree_preview_text: SharedString,
    pub(in crate::view) worktree_preview_line_starts: Arc<[usize]>,
    pub(in crate::view) worktree_preview_line_flags: Arc<[u8]>,
    pub(in crate::view) worktree_preview_search_trigram_index:
        Option<super::super::diff_search::DiffSearchVisibleTrigramIndex>,
    pub(in crate::view) worktree_preview_content_rev: u64,
    pub(in crate::view) worktree_markdown: WorktreeMarkdownPreview,
    pub(in crate::view) worktree_preview_segments_cache_path: Option<std::path::PathBuf>,
    pub(in crate::view) worktree_preview_syntax_language: Option<rows::DiffSyntaxLanguage>,
    pub(in crate::view) worktree_preview_style_cache_epoch: u64,
    pub(in crate::view) worktree_preview_cache_write_blocked_until_rev: Option<u64>,
    /// The content a preview parse was last requested for. Kept while that
    /// parse runs and after it yields no document, so frames ask only once.
    pub(in crate::view) worktree_preview_syntax_requested: Option<PreparedSyntaxDocumentKey>,
    /// Rows were styled without the preview's document.
    pub(in crate::view) worktree_preview_syntax_missing: bool,
    pub(in crate::view) worktree_preview_segments_cache:
        FxHashMap<usize, VersionedCachedDiffStyledText>,
    pub(in crate::view) diff_preview_is_new_file: bool,
    /// What the read-only preview was read from. See `super::super::file_disk`.
    pub(in crate::view) worktree_preview_disk: DiskIdentity,
    pub(in crate::view) file_scroll: super::super::file_place::FileScrollState,

    // Editable working-tree buffer: disk sync, saves, syntax, search.
    /// The editable working-tree buffer. See `super::super::file_editor`.
    pub(in crate::view) file_editor_input: Entity<components::TextInput>,
    pub(in crate::view::panes::diff) _file_editor_input_subscription: gpui::Subscription,
    pub(in crate::view) editor_documents: crate::view::documents::repository::RepositoryDocuments,
    pub(in crate::view) file_editor_language: Option<rows::DiffSyntaxLanguage>,
    pub(in crate::view) file_editor_decode_key: Option<super::super::preview::TextDecodeKey>,
    pub(in crate::view) file_editor_waiting_for_attributes: bool,
    /// "File changed on disk", for the surface it names. See `super::super::file_disk`.
    pub(in crate::view) file_disk_notice: Option<FileDiskNotice>,
    /// Generation of the last disk check, so a superseded check is dropped.
    pub(in crate::view) file_disk_check_seq: u64,
    /// Why the check in flight was started, if one is.
    pub(in crate::view) file_disk_check_in_flight: Option<DiskCheckCause>,
    /// The surface on screen and the repo revisions it was last read or
    /// checked at. `None` until a read lands, so bumps that predate the read
    /// never fire a check.
    pub(in crate::view) file_disk_seen: Option<FileDiskSeen>,
    /// The pending quiet-period timer for auto-save. Dropping it cancels it, so
    /// every keystroke simply replaces it.
    pub(in crate::view) file_editor_autosave: Option<gpui::Task<()>>,
    /// The editor's tree-sitter document. Owned here for the same reason the
    /// resolved output's is: it must survive every keystroke, which is exactly
    /// what a content-hash-keyed cache cannot do.
    pub(in crate::view) file_editor_live_syntax: Option<rows::LiveSyntaxDocument>,
    /// `(model_id, revision)` the live tree was last built or synced for.
    pub(in crate::view) file_editor_live_syntax_source: Option<(u64, u64)>,
    pub(in crate::view) file_editor_live_syntax_building: Option<(u64, (u64, u64))>,
    /// In-flight *first* parse. Kept apart from the reparse slot, which is
    /// cleared whenever there is no document to reparse — the state a first
    /// parse runs in.
    pub(in crate::view) file_editor_live_syntax_build: Option<gpui::Task<()>>,
    pub(in crate::view) file_editor_live_syntax_reparse: Option<gpui::Task<()>>,
    pub(in crate::view) file_editor_live_syntax_reparsing: Option<u64>,
    /// The delimiters currently washed as the caret's bracket pair.
    pub(in crate::view) file_editor_syntax_pair: Option<rows::SyntaxPair>,
    /// Everywhere the editor's buffer names the token under the caret.
    pub(in crate::view) file_editor_occurrences: Vec<Range<usize>>,
    /// The document version `file_editor_occurrences` was computed against, so
    /// a caret moving *within* the same name does not rescan the document.
    pub(in crate::view) file_editor_occurrences_version: Option<u64>,
    /// Byte ranges of every search match in the editor buffer, one per
    /// occurrence and parallel to `diff_search_matches`, which carries the line
    /// each of them sits on. Keeping the two parallel is what lets the shared
    /// `n/N` label and match cursor work over the editor unchanged.
    pub(in crate::view) file_editor_search_matches: Vec<Range<usize>>,
    /// The buffer the scan reads. It runs without a `cx` and so cannot reach the
    /// input; a snapshot is an `Arc` bump and immutable under later edits, which
    /// makes caching one here the cheap way to hand it the live text.
    pub(in crate::view) file_editor_search_source: Option<TextModelSnapshot>,
    /// Bumped whenever the *painted* match set moves — a rescan, a cursor step,
    /// the search closing. `render_file_editor` rebinds the highlight provider
    /// when it differs from `file_editor_search_applied_rev`.
    pub(in crate::view) file_editor_search_rev: u64,
    pub(in crate::view) file_editor_search_applied_rev: u64,
    /// Bumped only when the match *cursor* moves. Separate from the rev above
    /// because it drives the selection, and a rescan alone must not re-select:
    /// the buffer is rescanned on every keystroke while the search box is open,
    /// which would drag the caret off what the user is typing.
    pub(in crate::view) file_editor_search_reveal_rev: u64,
    pub(in crate::view) file_editor_search_reveal_applied_rev: u64,
    /// Set once a search reveal has moved the caret, cleared once the editor
    /// has been scrolled sideways to it.
    ///
    /// The caret's x can only be read from the layout of a frame that already
    /// painted it, so the horizontal half of the reveal lands one frame after
    /// the selection does.
    pub(in crate::view) file_editor_search_reveal_x_pending: bool,
    /// Bumped on every theme change: the syntax palette is baked into the
    /// snapshot the provider closes over, so a new theme needs a new binding key.
    pub(in crate::view) file_editor_provider_theme_epoch: u64,
    /// Mirrors the settings window's toggle; the pane never writes it back.
    pub(in crate::view) auto_save_file_edits: bool,
    pub(in crate::view) open_next_file_after_last_change: bool,

    // Merge conflict resolver: input, layout, caches, resolved output.
    pub(in crate::view) conflict_resolver_input: Entity<components::TextInput>,
    pub(in crate::view::panes::diff) _conflict_resolver_input_subscription: gpui::Subscription,
    pub(in crate::view) conflict_resolver: ConflictResolverUiState,
    pub(in crate::view) conflict_open_summary_toasted_files:
        FxHashSet<(RepoId, std::path::PathBuf)>,
    pub(in crate::view) conflict_resolver_vsplit_ratio: f32,
    pub(in crate::view) conflict_resolver_vsplit_resize: Option<ConflictVSplitResizeState>,
    pub(in crate::view) conflict_three_way_col_ratios: [f32; 2],
    pub(in crate::view) conflict_three_way_col_widths: [Pixels; 3],
    pub(in crate::view) conflict_hsplit_resize: Option<ConflictHSplitResizeState>,
    pub(in crate::view) conflict_diff_split_ratio: f32,
    pub(in crate::view) conflict_diff_split_resize: Option<ConflictDiffSplitResizeState>,
    pub(in crate::view) conflict_diff_split_col_widths: [Pixels; 2],
    pub(in crate::view) conflict_canvas_rows_enabled: bool,
    pub(in crate::view) conflict_diff_segments_cache_split:
        crate::view::conflict_style_cache::ConflictSplitStyledTextCache,
    pub(in crate::view) conflict_diff_query_segments_cache_split:
        crate::view::conflict_style_cache::ConflictSplitStyledTextCache,
    pub(in crate::view) conflict_diff_query_cache_query: SharedString,
    pub(in crate::view) conflict_diff_query_cache_options:
        super::super::diff_search::DiffSearchOptions,
    pub(in crate::view) conflict_three_way_segments_cache:
        FxHashMap<(usize, ThreeWayColumn), CachedDiffStyledText>,
    /// Quick-search overlay layered on top of `conflict_three_way_segments_cache`.
    ///
    /// Separate so a query change throws away only the wash and leaves the
    /// syntax/word-highlight work standing, the way the two-way columns split
    /// `conflict_diff_segments_cache_split` from its query twin. Holds only
    /// non-current matches — the current one moves with the search cursor and
    /// is built per frame.
    pub(in crate::view) conflict_three_way_query_segments_cache:
        FxHashMap<(usize, ThreeWayColumn), CachedDiffStyledText>,
    /// Prepared full-document syntax trees for each merge-input side (base, ours, theirs).
    /// When present, three-way rendering uses document-based syntax instead of per-line heuristics.
    pub(in crate::view) conflict_three_way_prepared_syntax_documents:
        ThreeWaySides<Option<rows::PreparedDiffSyntaxDocument>>,
    /// Per-side flag tracking whether a background syntax parse is in-flight.
    pub(in crate::view) conflict_three_way_syntax_inflight: ThreeWaySides<bool>,
    pub(in crate::view) conflict_resolved_preview_path: Option<std::path::PathBuf>,
    /// Latest editable-output revision observed by the input subscription. This
    /// is intentionally independent of the content hash so a keypress can
    /// supersede debounce work without materializing and scanning the document.
    pub(in crate::view) conflict_resolved_preview_source_revision:
        Option<ResolvedOutputSourceRevision>,
    /// Editable-output snapshot at the last file load/save refresh. Snapshot
    /// equality is O(1), and undo restores the matching snapshot, so this can
    /// drive the user-facing Modified state without hashing the whole output.
    pub(in crate::view) conflict_resolved_output_saved_snapshot: Option<TextModelSnapshot>,
    pub(in crate::view) conflict_resolved_output_modified: bool,
    pub(in crate::view) conflict_resolved_output_projection:
        Option<conflict_resolver::ResolvedOutputProjection>,
    /// Byte ownership for displayed conflict blocks in the live output.
    pub(in crate::view) conflict_resolved_output_block_map:
        conflict_resolver::ResolvedOutputBlockMap,
    pub(in crate::view) conflict_resolved_preview_text: TextModelSnapshot,
    pub(in crate::view) conflict_resolved_preview_syntax_language: Option<rows::DiffSyntaxLanguage>,
    pub(in crate::view) conflict_resolved_preview_line_count: usize,
    /// The editable resolved output's tree-sitter document. Owned here rather
    /// than in the shared thread-local cache because there is exactly one of
    /// them at a time and it must survive every keystroke — which is precisely
    /// what a content-hash-keyed cache cannot do.
    pub(in crate::view) conflict_resolved_output_live_syntax: Option<rows::LiveSyntaxDocument>,
    /// In-flight reparse for an edit that outran the foreground budget.
    pub(in crate::view) conflict_resolved_output_live_syntax_reparse: Option<gpui::Task<()>>,
    pub(in crate::view) conflict_resolved_output_live_syntax_reparsing: Option<u64>,
    /// What the live tree was last built for: the buffer revision and the
    /// placeholder mask. Both must be unchanged for a refresh to be a no-op.
    ///
    /// Deliberately not pointer identity on the text. `SharedString` can be
    /// `Borrowed`, and `Arc<str>::from(&str)` then allocates afresh on every
    /// call, so a pointer check would never match — turning every refresh into a
    /// reparse and, because installing a provider notifies the input that
    /// triggered the refresh, into an unbreakable loop.
    pub(in crate::view) conflict_resolved_output_live_syntax_source:
        Option<(ResolvedOutputSourceRevision, Arc<[Range<usize>]>)>,
    /// Bumped on every theme change. The syntax palette is baked into
    /// `LiveSyntaxSnapshot`, so a new theme needs a new provider -- and the
    /// binding key is the only thing that makes `TextInput` adopt one.
    /// Hashing theme *colours* into the key instead is not enough: two dark
    /// themes can agree on the few colours sampled and still differ on the
    /// syntax palette, leaving stale colours installed.
    pub(in crate::view) conflict_resolved_output_provider_theme_epoch: u64,
    /// Which conflict the installed output highlights wash yellow. Conflict
    /// navigation moves no text and touches no tree, so none of the refresh
    /// paths fire on it; this is what tells the render pass the active row moved
    /// and the provider has to be rebuilt.
    pub(in crate::view) conflict_resolved_output_highlighted_conflict: Option<usize>,
    /// Unresolved output rows and their conflict, cached for the buffer
    /// revision they were computed from.
    ///
    /// Conflict navigation moves the yellow wash but changes no text, so
    /// recomputing these would rescan the whole document on every jump — which
    /// is exactly what made F3 cost tens of milliseconds on a large file.
    pub(in crate::view) conflict_resolved_output_unresolved_rows: Option<CachedUnresolvedRows>,
    /// How many times the resolved output's syntax refresh has gone past its
    /// early-out and rescanned the document. Only an edit should do that;
    /// navigation must not.
    #[cfg(test)]
    pub(in crate::view) conflict_resolved_output_full_scans: usize,
    /// Revision an off-thread first parse is currently running for, so repeated
    /// refreshes over the same text do not pile up duplicate builds.
    pub(in crate::view) conflict_resolved_output_live_syntax_building:
        Option<(u64, ResolvedOutputSourceRevision)>,
    /// In-flight *first* parse. Kept apart from the reparse slot: that one is
    /// cleared whenever there is no document to reparse, which is exactly the
    /// state a first parse runs in -- sharing the slot would cancel it.
    pub(in crate::view) conflict_resolved_output_live_syntax_build: Option<gpui::Task<()>>,
    pub(in crate::view) conflict_resolved_output_measure_row: usize,
    pub(in crate::view) conflict_resolved_outline_stash: Option<StashedResolvedOutlineState>,
    #[cfg(test)]
    pub(in crate::view) conflict_resolved_outline_background_delay_override:
        Option<std::time::Duration>,

    // History view, scroll handles, and gutter geometry.
    pub(in crate::view) diff_scroll: UniformListScrollHandle,
    pub(in crate::view) diff_split_right_scroll: UniformListScrollHandle,
    /// How the list on `diff_scroll` was last built, which its handle's
    /// measured contents are of.
    pub(in crate::view) diff_list_built: DiffListBuilt,
    pub(in crate::view) conflict_resolver_diff_scroll: UniformListScrollHandle,
    pub(in crate::view) conflict_preview_ours_scroll: UniformListScrollHandle,
    pub(in crate::view) conflict_preview_theirs_scroll: UniformListScrollHandle,
    pub(in crate::view) conflict_preview_last_synced_x: [Pixels; 4],
    pub(in crate::view) conflict_preview_last_synced_y: [Pixels; 4],
    /// Source/output handle index that received the latest vertical wheel
    /// gesture: base/left=0, ours=1, theirs/right=2, output=3.
    pub(in crate::view) conflict_preview_vertical_wheel_master: Option<usize>,
    /// The next output/gutter sync belongs to that wheel gesture, so output
    /// must drive the pair instead of a stale gutter baseline.
    pub(in crate::view) conflict_output_gutter_wheel_sync_pending: bool,
    pub(in crate::view) conflict_resolved_preview_scroll: UniformListScrollHandle,
    /// Scroll handle for the editable resolved-output `TextInput`. The input lays
    /// out at full content height inside an `overflow_y_scroll` container that
    /// tracks this handle, and the input reads the same handle to window its line
    /// shaping. It is also the output member (index 3) of the conflict-preview
    /// scroll-sync group, so it stands in for `conflict_resolved_preview_scroll`
    /// (which now only backs the read-only projection paths).
    pub(in crate::view) conflict_resolved_output_editor_scroll: ScrollHandle,
    pub(in crate::view) conflict_resolved_preview_gutter_scroll: UniformListScrollHandle,
    pub(in crate::view) conflict_resolved_preview_gutter_last_synced_y: [Pixels; 2],
    pub(in crate::view) worktree_preview_scroll: UniformListScrollHandle,
    /// Scroll handle for the editor's `TextInput`: the input lays out at full
    /// content size inside an `overflow_scroll` container tracking this handle,
    /// and reads the same handle to window its line shaping.
    pub(in crate::view) file_editor_scroll: ScrollHandle,
    /// Gutter list, mirrored to `file_editor_scroll`'s vertical offset.
    pub(in crate::view) file_editor_gutter_scroll: UniformListScrollHandle,
    /// UI-scaled row height the gutter list paints at, computed by the render
    /// pass so the virtualized row processor can read it without a scale lookup.
    pub(in crate::view) file_editor_gutter_row_height: Pixels,
    /// The same, for the merge tool's resolved-output gutter. Navigation centres
    /// the editable output on a row from `&self`, where there is no `cx` to look
    /// the scale up through, so the render pass leaves it here.
    pub(in crate::view) conflict_resolved_gutter_row_height: Pixels,
    /// Blame for the edited file, resolved by the render pass so the virtualized
    /// gutter rows can read it without rebuilding the context per row.
    pub(in crate::view) file_editor_blame: Option<rows::BlameRenderCtx>,
    pub(in crate::view) file_editor_blame_width: Pixels,
    /// First gutter row owned by each logical line, so a wrapped line's number
    /// sits on the first of the rows it spans. Empty when the buffer is not
    /// wrapping. Retained to keep its allocation across frames.
    pub(in crate::view) file_editor_wrap_row_starts: Vec<usize>,

    // Path display cache and per-repo interactive rebase state.
    pub(in crate::view::panes::diff) path_display_cache:
        std::cell::RefCell<path_display::PathDisplayCache>,
}

/// How a held text-selection press grows the selection and autoscrolls.
#[derive(Default)]
pub(in crate::view::panes::diff) struct DiffTextDrag {
    /// The word or line a double or triple click picked: the drag keeps it
    /// selected and grows by that unit. `None` for a plain drag, whose fixed
    /// end is `diff_text_anchor`.
    pub(in crate::view::panes::diff) unit: Option<crate::text_selection::UnitAnchor<DiffTextPos>>,
    pub(in crate::view::panes::diff) autoscroll_seq: u64,
    pub(in crate::view::panes::diff) autoscroll_target: Option<DiffTextAutoscrollTarget>,
    pub(in crate::view::panes::diff) last_mouse_pos: Point<Pixels>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view::panes::diff) enum DiffTextAutoscrollTarget {
    DiffLeftOrInline,
    DiffSplitRight,
    WorktreePreview,
    ConflictResolvedPreview,
}
