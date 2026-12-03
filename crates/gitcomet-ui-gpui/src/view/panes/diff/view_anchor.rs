//! The reader's place across the Edit toggle.
//!
//! The read-only views (the file preview and the diff's text rows) and the
//! editor are separate widgets with their own scroll handles. When one
//! replaces the other for the same file, the top visible line is handed over,
//! so the text stays where it was. A line rather than a pixel offset: the
//! views wrap at different widths, and a diff has rows the file does not.

use super::file_editor::file_editor_line_for_visual_row;
use super::*;

/// The top of a file view: a source line, and how far past its top the
/// viewport starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct FileViewAnchor {
    pub(in crate::view) line: usize,
    pub(in crate::view) past: Pixels,
    /// Horizontal scroll offset, as a scroll handle holds it.
    pub(in crate::view) x: Pixels,
}

/// What was on screen before `apply_input` swapped the input.
pub(super) struct LeavingFileView {
    was_editing: bool,
    file: Option<(RepoId, std::path::PathBuf)>,
    anchor: Option<FileViewAnchor>,
}

/// A sideways offset the preview could not take yet: its rows report their
/// widths as they paint, and until then the list clamps to what it knows.
#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct PreviewPendingScrollX {
    x: Pixels,
    /// The vertical offset it belongs to; a scroll since drops it.
    y: Pixels,
    width_seen: Pixels,
}

/// How far a deleted block is searched for the next line the file still has.
const DIFF_ANCHOR_ROW_SEARCH: usize = 4096;

/// A place handed over, waiting for the view it is for to have its rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) enum PendingFileView {
    Editor(FileViewAnchor),
    Preview(FileViewAnchor),
    DiffRows(FileViewAnchor),
}

impl PendingFileView {
    fn anchor(self) -> FileViewAnchor {
        match self {
            Self::Editor(anchor) | Self::Preview(anchor) | Self::DiffRows(anchor) => anchor,
        }
    }
}

impl DiffRenderer {
    /// The repo and repo-relative path of the file the pane shows whole.
    fn file_view_identity(&self) -> Option<(RepoId, std::path::PathBuf)> {
        let repo = self.active_repo()?;
        match self.bound_diff_state(repo).diff_target.as_ref()? {
            DiffTarget::WorkingTree { path, .. } | DiffTarget::Commit { path, .. } => {
                Some((repo.id, path.clone()))
            }
            _ => None,
        }
    }

    /// Whether the preview draws the file's lines in its row list, rather
    /// than a rendered document or diagram that scrolls on its own.
    pub(super) fn preview_shows_source_text(&self) -> bool {
        let surface = self.diff_surface();
        let diagram = surface.toggle_kind == Some(RenderedPreviewKind::Diagram)
            && self
                .rendered_preview_modes
                .get(RenderedPreviewKind::Diagram)
                == RenderedPreviewMode::Rendered;
        surface.file_preview_target && !surface.markdown_preview && !diagram
    }

    /// Whether the diff body is a list of text rows.
    fn diff_body_lists_text_rows(&self) -> bool {
        let surface = self.diff_surface();
        matches!(surface.body, DiffBody::FileDiff | DiffBody::Patch) && !surface.markdown_preview
    }

    /// ...and those rows are built for the diff on screen.
    fn diff_rows_ready(&self) -> bool {
        self.diff_body_lists_text_rows()
            && self.file_diff_cache_error.is_none()
            && (self.lists_file_diff_rows()
                || (self.diff_surface().body == DiffBody::Patch
                    && self.rendered_patch_diff_cache_is_current()))
            && self.diff_visible_len() > 0
            && !(self.diff_word_wrap && !self.diff_wrap_projection_active())
    }

    /// The preview list's row pitch: gpui snaps rows to device pixels, so at
    /// a fractional zoom it is not the height asked for. Not read back from
    /// the list, whose last layout may be of another row count.
    fn preview_row_pitch(&self) -> Pixels {
        if self.worktree_preview_row_pitch > px(0.0) {
            self.worktree_preview_row_pitch
        } else {
            self.file_editor_gutter_row_height
        }
    }

    fn diff_row_pitch(&self) -> Pixels {
        let built = self.diff_list_built;
        // A patch opens with a taller file header, which sets its pitch.
        let pitch = if self.diff_surface().body == DiffBody::Patch {
            list_row_pitch(&self.diff_scroll, built.rows)
        } else {
            (built.scale_factor > 0.0).then(|| device_snapped(built.row_height, built.scale_factor))
        };
        pitch
            .filter(|pitch| *pitch > px(0.0))
            .unwrap_or(self.file_editor_gutter_row_height)
    }

    /// The list that shows the file's side of the diff.
    fn diff_new_side_scroll(&self) -> &UniformListScrollHandle {
        match self.diff_view {
            DiffViewMode::Inline => &self.diff_scroll,
            DiffViewMode::Split => &self.diff_split_right_scroll,
        }
    }

    fn preview_view_anchor(&self) -> Option<FileViewAnchor> {
        if !self.preview_shows_source_text() || !matches!(self.worktree_preview, Loadable::Ready(_))
        {
            return None;
        }
        let pitch = self.preview_row_pitch();
        if pitch <= px(0.0) {
            return None;
        }
        let offset = self.worktree_preview_scroll.0.borrow().base_handle.offset();
        let y = (-offset.y).max(px(0.0));
        let visual = (y / pitch).floor() as usize;
        let line = self.diff_source_visible_ix_for_visible_ix(visual)?;
        let first_visual = self.diff_visual_ix_for_source_visible_ix(line);
        Some(FileViewAnchor {
            line,
            past: y - pitch * first_visual as f32,
            x: offset.x,
        })
    }

    /// The first line of the file at or below the top of the diff: rows the
    /// file no longer has, and hunk headers, are stepped over.
    fn diff_rows_view_anchor(&self) -> Option<FileViewAnchor> {
        if !self.diff_rows_ready() {
            return None;
        }
        let pitch = self.diff_row_pitch();
        if pitch <= px(0.0) {
            return None;
        }
        let offset = self.diff_new_side_scroll().0.borrow().base_handle.offset();
        let y = (-offset.y).max(px(0.0));
        let list_ix = (y / pitch).floor() as usize;
        let top = self.diff_document_index_for_list_index(list_ix);
        let end = self
            .diff_visible_len()
            .min(top.saturating_add(DIFF_ANCHOR_ROW_SEARCH));
        let (row, line) = (top..end).find_map(|row| {
            let (_, new) = self.hosted_line_numbers(row);
            new.map(|line| (row, line.saturating_sub(1) as usize))
        })?;
        // Only pixels into the line's own rows count: not into a hunk header,
        // a removed row or a hosted view above it.
        let past = if row == top && self.diff_list_index(top) == list_ix {
            let source = self.diff_source_visible_ix_for_visible_ix(top)?;
            let first_visual = self.diff_visual_ix_for_source_visible_ix(source);
            y - pitch * list_ix as f32 + pitch * top.saturating_sub(first_visual) as f32
        } else {
            px(0.0)
        };
        Some(FileViewAnchor {
            line,
            past,
            // Split columns and the editor do not share a sideways range.
            x: match self.diff_view {
                DiffViewMode::Inline => offset.x,
                DiffViewMode::Split => px(0.0),
            },
        })
    }

    pub(in crate::view) fn editor_view_anchor(&self) -> Option<FileViewAnchor> {
        let row_height = self.file_editor_gutter_row_height;
        if !self.file_editor_shows_text() || row_height <= px(0.0) {
            return None;
        }
        let offset = self.file_editor_scroll.offset();
        let y = (-offset.y).max(px(0.0));
        let visual = (y / row_height).floor() as usize;
        let starts = self.file_editor_wrap_row_starts.as_slice();
        let (line, _) = file_editor_line_for_visual_row(starts, visual);
        let first_visual = starts.get(line).copied().unwrap_or(line);
        Some(FileViewAnchor {
            line,
            past: y - row_height * first_visual as f32,
            x: offset.x,
        })
    }

    /// Whether the editor has the file's text up, not a spinner or an error.
    pub(super) fn file_editor_shows_text(&self) -> bool {
        !self.file_editor_loading() && self.file_editor_error().is_none()
    }

    /// Read before `apply_input` replaces the input and resets the preview.
    pub(super) fn leaving_file_view(&self) -> LeavingFileView {
        let was_editing = self.is_file_editor_active();
        LeavingFileView {
            was_editing,
            file: self.file_view_identity(),
            // A view left before it took the place it was given hands that
            // place on.
            anchor: match self.pending_file_view {
                Some(PendingFileView::Editor(anchor)) if was_editing => {
                    self.file_editor_leaving_view_anchor.or(Some(anchor))
                }
                Some(pending) if !was_editing && self.shows_surface_of(pending) => {
                    Some(pending.anchor())
                }
                _ if was_editing => self
                    .file_editor_leaving_view_anchor
                    .or_else(|| self.editor_view_anchor()),
                _ => self
                    .preview_view_anchor()
                    .or_else(|| self.diff_rows_view_anchor()),
            },
        }
    }

    /// Hand the place to the view the new input shows, if it is the other
    /// view of the same file.
    pub(super) fn hand_over_file_view(&mut self, leaving: LeavingFileView) {
        // Read once: it must not outlive the hand-over its Cancel asked for.
        self.file_editor_leaving_view_anchor = None;
        let editing = self.is_file_editor_active();
        let same_file = leaving.file.is_some() && leaving.file == self.file_view_identity();
        if same_file && editing == leaving.was_editing {
            // The same file moved between its preview and its diff: a place
            // still waiting for the one left is not the other's.
            if self
                .pending_file_view
                .is_some_and(|pending| !self.shows_surface_of(pending))
            {
                self.pending_file_view = None;
            }
            return;
        }
        self.worktree_preview_applied_view_anchor = None;
        self.worktree_preview_pending_scroll_x = None;
        self.pending_file_view = leaving.anchor.filter(|_| same_file).and_then(|anchor| {
            if editing {
                Some(PendingFileView::Editor(anchor))
            } else if self.preview_shows_source_text() {
                Some(PendingFileView::Preview(anchor))
            } else if self.diff_body_lists_text_rows() {
                Some(PendingFileView::DiffRows(anchor))
            } else {
                None
            }
        });
    }

    /// Whether the surface `pending` waits for is the one the pane shows.
    fn shows_surface_of(&self, pending: PendingFileView) -> bool {
        match pending {
            PendingFileView::Editor(_) => self.is_file_editor_active(),
            PendingFileView::Preview(_) => {
                !self.is_file_editor_active() && self.preview_shows_source_text()
            }
            PendingFileView::DiffRows(_) => {
                !self.is_file_editor_active() && self.diff_body_lists_text_rows()
            }
        }
    }

    /// Whether a place is waiting for the editor to show its text.
    pub(super) fn editor_place_pending(&self) -> bool {
        matches!(self.pending_file_view, Some(PendingFileView::Editor(_)))
    }

    /// Whether a place is waiting for the preview's rows.
    pub(super) fn preview_place_pending(&self) -> bool {
        matches!(self.pending_file_view, Some(PendingFileView::Preview(_)))
    }

    /// How many list rows source row `source` takes, wrapped.
    fn visual_rows_of_source_row(&self, source: usize) -> usize {
        let first = self.diff_visual_ix_for_source_visible_ix(source);
        let end = if source + 1 < self.diff_source_visible_len() {
            self.diff_visual_ix_for_source_visible_ix(source + 1)
        } else {
            self.diff_visible_len()
        };
        end.saturating_sub(first).max(1)
    }

    /// Scroll the editor to the place a read-only view left, once it shows
    /// the text. Until then the place is kept, to hand back.
    pub(super) fn apply_file_editor_view_anchor(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.file_editor_shows_text() {
            return;
        }
        let Some(PendingFileView::Editor(anchor)) = self.pending_file_view else {
            return;
        };
        self.pending_file_view = None;
        // Wrapped lines end at the pane: there is no sideways scroll to keep.
        let x = if self.diff_word_wrap {
            px(0.0)
        } else {
            anchor.x
        };
        self.file_editor_input.update(cx, |input, cx| {
            // Typing right after Edit must not move the text either.
            input.scroll_line_to_top(anchor.line, anchor.past, x, cx);
        });
    }

    /// Run once a frame, after the rows of the view on screen are built.
    pub(super) fn apply_pending_view_anchors(&mut self) {
        self.apply_worktree_preview_view_anchor();
        self.settle_worktree_preview_scroll_x();
        self.apply_diff_rows_view_anchor();
    }

    /// Scroll the preview to the place the editor left, once its rows exist.
    fn apply_worktree_preview_view_anchor(&mut self) {
        let Some(PendingFileView::Preview(anchor)) = self.pending_file_view else {
            return;
        };
        if matches!(self.worktree_preview, Loadable::Error(_)) {
            self.pending_file_view = None;
            return;
        }
        if !matches!(self.worktree_preview, Loadable::Ready(_))
            || !self.preview_shows_source_text()
            || (self.diff_word_wrap && !self.diff_wrap_projection_active())
        {
            return;
        }
        self.pending_file_view = None;
        let pitch = self.preview_row_pitch();
        // The editor's unsaved text can run past the file the preview shows.
        let last_line = self.diff_source_visible_len().saturating_sub(1);
        let line = anchor.line.min(last_line);
        let first_visual = self.diff_visual_ix_for_source_visible_ix(line);
        let past = if line == anchor.line {
            let height = pitch * self.visual_rows_of_source_row(line) as f32;
            crate::kit::past_within_line(anchor.past, height, pitch)
        } else {
            px(0.0)
        };
        let x = if self.diff_word_wrap {
            px(0.0)
        } else {
            anchor.x
        };
        let offset = point(x, -(pitch * first_visual as f32 + past));
        {
            let mut scroll = self.worktree_preview_scroll.0.borrow_mut();
            // A reload behind the editor may have queued a jump to the top.
            scroll.deferred_scroll_to_item = None;
            // The list clamps it on paint if the file is shorter than the buffer was.
            scroll.base_handle.set_offset(offset);
        }
        self.worktree_preview_applied_view_anchor = Some((anchor, offset));
        self.keep_worktree_preview_scroll_x(offset);
    }

    /// Ask again for `offset.x` as the preview's rows report their widths.
    pub(super) fn keep_worktree_preview_scroll_x(&mut self, offset: Point<Pixels>) {
        self.worktree_preview_pending_scroll_x =
            (offset.x < px(0.0)).then_some(PreviewPendingScrollX {
                x: offset.x,
                y: offset.y,
                width_seen: self.diff_horizontal_content_width(),
            });
    }

    fn settle_worktree_preview_scroll_x(&mut self) {
        let Some(pending) = self.worktree_preview_pending_scroll_x else {
            return;
        };
        if !matches!(self.worktree_preview, Loadable::Ready(_)) {
            return;
        }
        let width = self.diff_horizontal_content_width();
        let scroll = self.worktree_preview_scroll.0.borrow();
        let offset = scroll.base_handle.offset();
        // Scrolled since, or a frame painted nothing wider: let it go.
        if offset.y != pending.y || width <= pending.width_seen {
            self.worktree_preview_pending_scroll_x = None;
            return;
        }
        scroll.base_handle.set_offset(point(pending.x, offset.y));
        self.worktree_preview_pending_scroll_x = Some(PreviewPendingScrollX {
            width_seen: width,
            ..pending
        });
    }

    /// The place the preview was given, when the file on disk was too short
    /// for it: the list clamped it to the end, where it still sits. A save
    /// landing now may bring the missing lines.
    pub(super) fn take_cut_short_preview_anchor(&mut self) -> Option<FileViewAnchor> {
        let (anchor, wanted) = self.worktree_preview_applied_view_anchor.take()?;
        let scroll = self.worktree_preview_scroll.0.borrow();
        let offset = scroll.base_handle.offset();
        let end = -scroll.base_handle.max_offset().y;
        (wanted.y < offset.y && (offset.y - end).abs() < px(1.0)).then_some(anchor)
    }

    /// The source row showing 0-based `line` of the file, or the next row
    /// below it when that line is folded away, and whether it is that line.
    fn diff_source_row_for_file_line(&self, line: usize) -> Option<(usize, bool)> {
        let last = self.diff_source_visible_len().checked_sub(1)?;
        if self.is_file_diff_view_active() && !self.is_collapsed_diff_projection_active() {
            let rows = match self.diff_view {
                DiffViewMode::Inline => &self.file_diff_new_line_to_inline_row,
                DiffViewMode::Split => &self.file_diff_new_line_to_row,
            };
            // In the full view a row is its own source row.
            return Some(match rows.get(line) {
                Some(row) if row <= last => (row, true),
                _ => (last, false),
            });
        }
        let wanted = u32::try_from(line).ok()?.saturating_add(1);
        let found = (0..=last).find_map(|source| {
            let (_, new) = self.hosted_source_line_numbers(source);
            new.filter(|new| *new >= wanted)
                .map(|new| (source, new == wanted))
        });
        Some(found.unwrap_or((last, false)))
    }

    /// Scroll the diff to the place the editor left, once its rows exist.
    fn apply_diff_rows_view_anchor(&mut self) {
        let Some(PendingFileView::DiffRows(anchor)) = self.pending_file_view else {
            return;
        };
        if self.is_file_editor_active() {
            return;
        }
        if !self.diff_rows_ready() {
            // A diff that came back with an error or no rows has no place to
            // take: rows that appear later are another diff's.
            if self.file_diff_cache_error.is_some()
                || (self.lists_file_diff_rows() && self.diff_visible_len() == 0)
            {
                self.pending_file_view = None;
            }
            return;
        }
        self.pending_file_view = None;
        let Some((source, exact)) = self.diff_source_row_for_file_line(anchor.line) else {
            return;
        };
        let pitch = self.diff_row_pitch();
        let first_visual = self.diff_visual_ix_for_source_visible_ix(source);
        let past = if exact {
            let height = pitch * self.visual_rows_of_source_row(source) as f32;
            crate::kit::past_within_line(anchor.past, height, pitch)
        } else {
            px(0.0)
        };
        let y = pitch * self.diff_list_index(first_visual) as f32 + past;
        let keeps_x = self.diff_view == DiffViewMode::Inline && !self.diff_word_wrap;
        for handle in [&self.diff_scroll, &self.diff_split_right_scroll] {
            let mut scroll = handle.0.borrow_mut();
            scroll.deferred_scroll_to_item = None;
            let x = if keeps_x {
                anchor.x
            } else {
                scroll.base_handle.offset().x
            };
            scroll.base_handle.set_offset(point(x, -y));
        }
        // The reader's place wins over the jump to the first change.
        self.diff_autoscroll_pending = false;
    }
}
