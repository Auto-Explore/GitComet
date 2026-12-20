//! A window history visit records a file and a source line, independent of the
//! current display preferences. Both the single view and the stream resolve it
//! against the rows they actually draw.

use super::{DiffRenderer, DiffTarget, DiffViewMode, FileList, FilePlace, FileView, RepoId};
use gitcomet_core::domain::DiffPreviewTextSide;
use gitcomet_extension_api::{DiffLineSide, DiffScrollAnchor};
use gpui::{App, Context, Pixels, Point, UniformListScrollHandle, point, px};

#[derive(Clone, Debug)]
pub(in crate::view) struct DiffViewport {
    pub(in crate::view) target: DiffTarget,
    streamed: bool,
    pub(in crate::view::panes::diff) expanded: bool,
    pub(in crate::view::panes::diff) blame_files: Vec<DiffTarget>,
    primary: Column,
    left: Option<Column>,
    editor: Option<FilePlace>,
}

#[derive(Clone, Copy, Debug)]
struct Column {
    offset: Point<Pixels>,
    line: Option<Line>,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    at: DiffScrollAnchor,
    segment: usize,
    leading: usize,
    within: Pixels,
}

pub(super) struct HistoryScroll {
    repo: (RepoId, u64),
    request: u64,
    waiting_for: Option<DiffTarget>,
    viewport: DiffViewport,
    placed: Option<Placement>,
}

struct Placement {
    layout: DiffViewMode,
    list: FileList,
    primary: Point<Pixels>,
    left: Option<Point<Pixels>>,
}

impl DiffViewport {
    pub(in crate::view) fn stream_file(&self) -> Option<&DiffTarget> {
        self.streamed.then_some(&self.target)
    }

    pub(in crate::view) fn stream_offset(target: DiffTarget, into: Pixels) -> Self {
        Self {
            target,
            streamed: true,
            expanded: false,
            blame_files: Vec::new(),
            primary: Column {
                offset: point(px(0.), -into),
                line: None,
            },
            left: None,
            editor: None,
        }
    }

    pub(in crate::view) fn restore_section_offset(
        &self,
        pitch: Pixels,
        pane: Option<&DiffRenderer>,
    ) -> Pixels {
        let Some(pane) = pane else {
            return -self.primary.offset.y;
        };
        let list = pane.viewport_list();
        let placement = pane.resolve_viewport(self, list, pitch);
        placement.apply(pane, true);
        -placement.primary.y
    }
}

impl DiffRenderer {
    pub(in crate::view) fn capture_diff_viewport(&self, cx: &App) -> Option<DiffViewport> {
        if let Some(stream) = self.stream_body() {
            return stream.read(cx).capture_viewport(cx);
        }
        if let Some(pending) = &self.file_scroll.history
            && pending.placed.is_none()
            && self.history_request_matches(pending)
        {
            return Some(pending.viewport.clone());
        }
        let target = self.rendered_diff_target()?.clone();
        if self.file_view_on_screen() == Some(FileView::Editor) {
            let editor = self
                .place_held_by(FileView::Editor)
                .or(self.file_scroll.leaving_editor)
                .or_else(|| self.editor_place())?;
            return Some(DiffViewport {
                target,
                streamed: false,
                expanded: false,
                blame_files: Vec::new(),
                primary: Column {
                    offset: self.file_editor_scroll.offset(),
                    line: None,
                },
                left: None,
                editor: Some(editor),
            });
        }
        if self.review_diff_is_loading() && !self.has_visible_diff_rows() {
            return None;
        }
        Some(self.capture_columns(target, None))
    }

    fn viewport_list(&self) -> FileList {
        if self.is_file_preview_active() {
            FileList::Preview
        } else {
            FileList::DiffRows
        }
    }

    pub(in crate::view) fn capture_columns(
        &self,
        target: DiffTarget,
        section: Option<(Pixels, Pixels)>,
    ) -> DiffViewport {
        let list = self.viewport_list();
        let pitch = section.map_or_else(|| self.list_pitch(list), |(_, pitch)| pitch);
        let column = |handle: &UniformListScrollHandle, old: bool| {
            let mut offset = handle.0.borrow().base_handle.offset();
            if let Some((into, _)) = section {
                offset.y = -into;
            }
            Column {
                offset,
                line: self.viewport_line(list, pitch, -offset.y, old),
            }
        };
        // Rendered Markdown has one flowing document even in a split.
        let document = self.is_rendered_markdown_diff_active();
        let split =
            !document && list == FileList::DiffRows && self.diff_view == DiffViewMode::Split;
        let primary = if document {
            self.diff_list_handles()[0]
        } else {
            self.list_scroll(list)
        };
        DiffViewport {
            target,
            streamed: section.is_some(),
            expanded: false,
            blame_files: Vec::new(),
            primary: column(primary, false),
            left: split.then(|| column(self.diff_list_handles()[0], true)),
            editor: None,
        }
    }

    fn viewport_line(&self, list: FileList, pitch: Pixels, y: Pixels, old: bool) -> Option<Line> {
        if pitch <= px(0.) || self.is_markdown_preview_active() {
            return None;
        }
        let y = y.max(px(0.));
        let top = (y / pitch).floor() as usize;
        // A hunk heading or an inserted view may precede the first source row.
        (top..top.saturating_add(8)).find_map(|index| {
            let visual = match list {
                FileList::Preview => index,
                FileList::DiffRows => self.diff_document_index_for_list_index(index),
            };
            let source = self.diff_source_visible_ix_for_visible_ix(visual)?;
            let at = match list {
                FileList::Preview => DiffScrollAnchor {
                    side: if self.one_sided_change_side() == Some(DiffPreviewTextSide::Old) {
                        DiffLineSide::Old
                    } else {
                        DiffLineSide::New
                    },
                    line: u32::try_from(source + 1).ok()?,
                },
                FileList::DiffRows
                    if old && let Some(line) = self.hosted_line_numbers(visual).0 =>
                {
                    DiffScrollAnchor {
                        side: DiffLineSide::Old,
                        line,
                    }
                }
                FileList::DiffRows => self.diff_line_anchor(visual)?,
            };
            let first = self.diff_visual_ix_for_source_visible_ix(source);
            Some(Line {
                at,
                segment: visual.saturating_sub(first),
                leading: self.list_index(list, visual).saturating_sub(top),
                within: y - pitch * top as f32,
            })
        })
    }

    fn nearest_visible_row(&self, mapped: usize) -> Option<usize> {
        if let Some(exact) = self.diff_source_visible_ix_for_mapped_ix(mapped) {
            return Some(exact);
        }
        if !self.is_collapsed_diff_projection_active() {
            return None;
        }
        let rows = &self.collapsed_diff_visible_rows;
        let next = self.collapsed_visible_ix_at_or_below_row(mapped);
        let prev = rows[..next.unwrap_or(rows.len())]
            .iter()
            .rposition(|r| r.row_ix().is_some());
        [next, prev]
            .into_iter()
            .flatten()
            .min_by_key(|&ix| rows[ix].row_ix().map_or(usize::MAX, |r| r.abs_diff(mapped)))
    }

    fn top_for_line(&self, list: FileList, pitch: Pixels, line: Line) -> Option<Pixels> {
        let index = line.at.line.checked_sub(1)? as usize;
        let source = match list {
            FileList::Preview => index.min(self.diff_source_visible_len().checked_sub(1)?),
            FileList::DiffRows => {
                let (old, new, _) = self.current_file_diff_line_to_row_maps();
                let lines = match line.at.side {
                    DiffLineSide::Old => old,
                    DiffLineSide::New => new,
                };
                self.nearest_visible_row(lines.get(index)?)?
            }
        };
        let segment = line.segment.min(self.visual_rows_of_source_row(source) - 1);
        let visual = self.diff_visual_ix_for_source_visible_ix(source) + segment;
        let mut row = self.list_index(list, visual);
        // Keep a heading at the top only if it is still there after changing modes.
        if list == FileList::DiffRows {
            for _ in 0..line.leading.min(row) {
                let prev = self.diff_document_index_for_list_index(row - 1);
                if self.list_index(list, prev) == row - 1 && self.diff_line_anchor(prev).is_some() {
                    break;
                }
                row -= 1;
            }
        }
        Some(pitch * row as f32 + line.within.min(pitch))
    }

    fn resolve_viewport(&self, saved: &DiffViewport, list: FileList, pitch: Pixels) -> Placement {
        let position = |column: Column| {
            let mut offset = column.offset;
            if !self.is_stream_section() {
                offset.y = offset.y.min(px(0.));
            }
            if self.diff_word_wrap {
                offset.x = px(0.);
            }
            if let Some(line) = column.line
                && let Some(top) = self.top_for_line(list, pitch, line)
            {
                offset.y = -top;
            }
            offset
        };
        let primary = position(saved.primary);
        let left =
            (list == FileList::DiffRows && self.diff_view == DiffViewMode::Split).then(|| {
                let mut left = saved.left.map_or(primary, position);
                if self.diff_scroll_sync.includes_vertical() {
                    left.y = primary.y;
                }
                if self.diff_scroll_sync.includes_horizontal() {
                    left.x = primary.x;
                }
                left
            });
        Placement {
            layout: self.diff_view,
            list,
            primary,
            left,
        }
    }
}

impl Placement {
    fn columns<'a>(
        &self,
        pane: &'a DiffRenderer,
    ) -> impl Iterator<Item = (&'a UniformListScrollHandle, Point<Pixels>)> {
        // A rendered document shares one scroll handle across both sides.
        let primary = if self.list == FileList::DiffRows && self.left.is_none() {
            pane.diff_list_handles()[0]
        } else {
            pane.list_scroll(self.list)
        };
        let primary = (primary, self.primary);
        let left = self
            .left
            .map(|offset| (pane.diff_list_handles()[0], offset));
        std::iter::once(primary).chain(left)
    }

    fn scrolled(&self, pane: &DiffRenderer) -> bool {
        self.layout == pane.diff_view
            && self.columns(pane).any(|(handle, set)| {
                let scroll = handle.0.borrow().base_handle.clone();
                crate::kit::scrolled_since(scroll.offset(), set, scroll.max_offset())
            })
    }

    fn apply(&self, pane: &DiffRenderer, section: bool) {
        for (handle, mut offset) in self.columns(pane) {
            let mut scroll = handle.0.borrow_mut();
            scroll.deferred_scroll_to_item = None;
            let current = scroll.base_handle.offset();
            if section {
                offset.y = current.y;
            }
            if offset != current {
                scroll.base_handle.set_offset(offset);
            }
        }
    }
}

impl DiffRenderer {
    pub(in crate::view) fn restore_diff_viewport(
        &mut self,
        saved: DiffViewport,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.active_repo() else {
            return;
        };
        let request = repo.diff_state.selection_request_rev;
        let waiting_for = repo
            .diff_state
            .diff_target
            .as_ref()
            .filter(|_| repo.navigation.awaiting_diff_stream())
            .cloned();
        let same_target = self.rendered_diff_target() == Some(&saved.target);
        if !same_target && waiting_for.is_none() && self.stream_body().is_none() {
            return;
        }
        let repo = (repo.id, repo.lifetime());
        self.file_scroll.history = None;
        if let Some(editor) = saved.editor {
            if same_target && self.file_view_on_screen() == Some(FileView::Editor) {
                self.file_scroll.held = self.hold(FileView::Editor, editor);
                // The next render seats the destination buffer before applying the hold.
                cx.notify();
            }
            return;
        }
        self.file_scroll.held = None;
        self.file_scroll.restore_preview_offset = None;
        self.diff_autoscroll_pending = false;
        self.review_file_jump = None;
        self.review_position = None;
        self.markdown_interaction.reveal.clear();
        self.diff_wrap_pending_scroll = None;
        self.diff_stage_advance = None;
        self.file_scroll.history = Some(Box::new(HistoryScroll {
            repo,
            request,
            waiting_for,
            viewport: saved,
            placed: None,
        }));
        self.settle_history_viewport(cx);
        cx.notify();
    }

    fn history_request_matches(&self, pending: &HistoryScroll) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        if pending.repo != (repo.id, repo.lifetime()) {
            return false;
        }
        let current = repo.diff_state.selection_request_rev;
        current == pending.request
            || (pending.waiting_for.is_some()
                && pending.waiting_for == repo.diff_state.diff_target
                && self.stream_body().is_some()
                && current == pending.request.wrapping_add(1))
    }

    pub(in crate::view::panes::diff) fn holds_history_viewport(&self) -> bool {
        self.file_scroll
            .history
            .as_ref()
            .is_some_and(|p| self.history_request_matches(p))
    }

    pub(in crate::view::panes::diff) fn cancel_history_viewport(&mut self) {
        self.file_scroll.history = None;
    }

    fn take_history_scroll(&mut self) -> Option<Box<HistoryScroll>> {
        self.file_scroll.history.take().filter(|pending| {
            self.history_request_matches(pending)
                && pending
                    .placed
                    .as_ref()
                    .is_none_or(|placed| !placed.scrolled(self))
        })
    }

    pub(in crate::view) fn restore_document_viewport(&mut self, scroll: &gpui::ScrollHandle) {
        let Some(mut pending) = self.take_history_scroll() else {
            return;
        };
        if self.rendered_diff_target() == Some(&pending.viewport.target) {
            let mut primary = pending.viewport.primary.offset;
            primary.y = primary.y.min(px(0.));
            if scroll.offset() != primary {
                scroll.set_offset(primary);
            }
            pending.placed = Some(Placement {
                layout: self.diff_view,
                list: self.viewport_list(),
                primary,
                left: None,
            });
        }
        // A temporary document can precede the commit's changed-file list.
        if self
            .active_repo()
            .is_some_and(|repo| repo.navigation.awaiting_diff_stream())
        {
            self.file_scroll.history = Some(pending);
        }
    }

    pub(super) fn settle_history_viewport(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.take_history_scroll() else {
            return;
        };
        if let Some(stream) = self.stream_body() {
            stream.update(cx, |stream, cx| {
                stream.restore_viewport(pending.viewport, cx)
            });
        } else if self.rendered_diff_target() == Some(&pending.viewport.target)
            || self
                .active_repo()
                .is_some_and(|repo| repo.navigation.awaiting_diff_stream())
        {
            self.file_scroll.history = Some(pending);
        }
    }

    pub(super) fn apply_history_viewport(&mut self, list: FileList, rows: usize) {
        let Some(mut pending) = self.take_history_scroll() else {
            return;
        };
        if rows > 0
            && !self.review_diff_is_loading()
            && self.rendered_diff_target() == Some(&pending.viewport.target)
            && (self.list_rows_ready(list) || !self.is_file_diff_view_active())
        {
            let placement = self.resolve_viewport(&pending.viewport, list, self.list_pitch(list));
            placement.apply(self, false);
            pending.placed = Some(placement);
        }
        self.file_scroll.history = Some(pending);
    }
}
