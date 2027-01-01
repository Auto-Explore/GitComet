//! The reader's place across the Edit toggle.
//!
//! The read-only views (the file preview and the diff's text rows) and the
//! editor are separate widgets with their own scroll handles. When one
//! replaces the other for the same file, the top visible line is handed over,
//! so the text stays where it was. A line rather than a pixel offset: the
//! views wrap at different widths, and a diff has rows the file does not.
//!
//! The view that takes a place holds it until the reader scrolls, so rows that
//! change under it later, as a save, a rebuild or a zoom changes them, are put
//! back at the same line.

mod viewport;
pub(in crate::view) use viewport::DiffViewport;

use super::helpers::first_not_before;
use super::helpers::state::DiffListBuilt;
use super::{
    DiffBody, DiffPaneInput, DiffRenderer, DiffTarget, DiffViewMode, Loadable, Pixels, Point,
    RenderedPreviewKind, RenderedPreviewMode, RepoId, UniformListScrollHandle, point, px,
};

/// Scroll state shared across file previews, reloads and the Edit toggle.
#[derive(Default)]
pub(in crate::view) struct FileScrollState {
    /// Rendered previews restore a pixel offset. Text views hold a source line.
    pub(super) restore_preview_offset: Option<Point<Pixels>>,
    held: Option<HeldPlace>,
    history: Option<Box<viewport::HistoryScroll>>,
    pub(in crate::view) preview_list: DiffListBuilt,
    /// The editor's place, read before Cancel blanks the buffer.
    pub(in crate::view) leaving_editor: Option<FilePlace>,
}

/// The top of a file view: a source line, and how far past its top the
/// viewport starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) struct FilePlace {
    pub(in crate::view) line: usize,
    pub(in crate::view) past: Pixels,
    /// Horizontal scroll offset, as a scroll handle holds it.
    pub(in crate::view) x: Pixels,
}

/// A view that shows the file's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum FileView {
    Editor,
    List(FileList),
}

/// A read-only list of the file's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum FileList {
    Preview,
    DiffRows,
}

/// A place a view holds for the reader.
#[derive(Clone, Debug, PartialEq)]
struct HeldPlace {
    view: FileView,
    /// What it was taken for: another repository's or target's rows are
    /// another place.
    repo: RepoId,
    target: DiffTarget,
    place: FilePlace,
    /// The offset it last scrolled the list to, in the diff layout whose list
    /// that was.
    set: Option<(DiffViewMode, Point<Pixels>)>,
}

/// What was on screen before `apply_input` toggled Edit.
pub(super) struct LeavingPlace {
    file: Option<(RepoId, std::path::PathBuf)>,
    place: Option<FilePlace>,
}

/// Where a file line is among a list's source rows.
enum LineRow {
    Exact(usize),
    /// Folded away: the next row shown below it.
    Below(usize),
    /// Past the last line the list has.
    PastEnd,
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

    /// The view on screen, when it draws the file's lines rather than a
    /// rendered document, diagram or picture.
    fn file_view_on_screen(&self) -> Option<FileView> {
        let surface = self.diff_surface();
        let rendered = surface.markdown_preview
            || surface.toggle_kind.is_some_and(|kind| {
                kind != RenderedPreviewKind::Markdown
                    && self.rendered_preview_modes.get(kind) == RenderedPreviewMode::Rendered
            });
        match surface.body {
            DiffBody::FileEditor => Some(FileView::Editor),
            _ if rendered => None,
            DiffBody::FilePreview => Some(FileView::List(FileList::Preview)),
            // A patch body only shows targets that are not one file.
            DiffBody::FileDiff => Some(FileView::List(FileList::DiffRows)),
            _ => None,
        }
    }

    /// The place `view` holds, unless its file or target has changed or the
    /// reader has scrolled it since.
    fn place_held_by(&self, view: FileView) -> Option<FilePlace> {
        let held = self.file_scroll.held.as_ref()?;
        let current = held.view == view
            && Some(held.repo) == self.active_repo_id()
            && Some(&held.target) == self.rendered_diff_target();
        (current && !self.held_list_scrolled(held)).then_some(held.place)
    }

    /// Whether the reader scrolled the list holding `held` since it was set.
    fn held_list_scrolled(&self, held: &HeldPlace) -> bool {
        let (FileView::List(list), Some((layout, set))) = (held.view, held.set) else {
            return false;
        };
        // Set on the other diff layout's list, which this one is not.
        if layout != self.diff_view {
            return false;
        }
        let handle = self.list_scroll(list).0.borrow().base_handle.clone();
        crate::kit::scrolled_since(handle.offset(), set, handle.max_offset())
    }

    fn hold(&self, view: FileView, place: FilePlace) -> Option<HeldPlace> {
        Some(HeldPlace {
            view,
            repo: self.active_repo_id()?,
            target: self.rendered_diff_target()?.clone(),
            place,
            set: None,
        })
    }

    /// The list that shows `list`'s rows: the file's side, in a split diff.
    fn list_scroll(&self, list: FileList) -> &UniformListScrollHandle {
        match (list, self.diff_view) {
            (FileList::Preview, _) => &self.worktree_preview_scroll,
            (FileList::DiffRows, DiffViewMode::Inline) => &self.diff_scroll,
            (FileList::DiffRows, DiffViewMode::Split) => &self.diff_split_right_scroll,
        }
    }

    /// The pitch of the list's rows as last built.
    fn list_pitch(&self, list: FileList) -> Pixels {
        let built = match list {
            FileList::Preview => self.file_scroll.preview_list,
            FileList::DiffRows => self.diff_list_built,
        };
        built.pitch().unwrap_or(self.file_editor_gutter_row_height)
    }

    /// List row of visual row `visual`: a diff can host views between its rows.
    fn list_index(&self, list: FileList, visual: usize) -> usize {
        match list {
            FileList::Preview => visual,
            FileList::DiffRows => self.diff_list_index(visual),
        }
    }

    /// Whether the list's rows are built for what is on screen.
    fn list_rows_ready(&self, list: FileList) -> bool {
        let rows = match list {
            FileList::Preview => {
                matches!(self.worktree_preview, Loadable::Ready(lines) if lines > 0)
            }
            // While a rebuild runs the rows can be the patch's, which index no lines.
            FileList::DiffRows => {
                self.file_diff_cache_error.is_none()
                    && self.lists_file_diff_rows()
                    && self.diff_visible_len() > 0
            }
        };
        rows && !(self.diff_word_wrap && !self.diff_wrap_projection_active())
    }

    /// The first line of the file at or below the top of `list`, and how far
    /// into it the viewport starts. Rows the file no longer has, hunk headers
    /// and hosted views are stepped over.
    fn list_place(&self, list: FileList) -> Option<FilePlace> {
        if !self.list_rows_ready(list) {
            return None;
        }
        let pitch = self.list_pitch(list);
        let offset = self.list_scroll(list).0.borrow().base_handle.offset();
        let y = (-offset.y).max(px(0.0));
        let list_ix = (y / pitch).floor() as usize;
        let visual = match list {
            FileList::Preview => list_ix,
            FileList::DiffRows => self.diff_document_index_for_list_index(list_ix),
        };
        let source = self.diff_source_visible_ix_for_visible_ix(visual)?;
        let (line, on_this_row) = match list {
            FileList::Preview => (source, true),
            FileList::DiffRows => self.diff_line_at_or_below(source)?,
        };
        // Only pixels into the line's own rows count.
        let past = if on_this_row && self.list_index(list, visual) == list_ix {
            let first_visual = self.diff_visual_ix_for_source_visible_ix(source);
            y - pitch * list_ix as f32 + pitch * visual.saturating_sub(first_visual) as f32
        } else {
            px(0.0)
        };
        let x = match (list, self.diff_view) {
            // Split columns and the editor do not share a sideways range.
            (FileList::DiffRows, DiffViewMode::Split) => px(0.0),
            _ => offset.x,
        };
        Some(FilePlace { line, past, x })
    }

    /// The first line the file still has at or below source row `source`,
    /// else its last line, and whether that line is on `source` itself.
    fn diff_line_at_or_below(&self, source: usize) -> Option<(usize, bool)> {
        let (_, lines, _) = self.current_file_diff_line_to_row_maps();
        // A collapsed hunk header stands for the row below it.
        let row = (source..self.diff_source_visible_len())
            .find_map(|row| self.diff_source_mapped_ix_for_visible_ix(row))?;
        // Rows grow with lines, and no line's row is above its number.
        let line = first_not_before(row + 1, |line| lines.get(line).is_some_and(|r| r < row));
        match lines.get(line) {
            Some(line_row) => Some((
                line,
                line_row == row && self.diff_source_mapped_ix_for_visible_ix(source) == Some(row),
            )),
            // Removed through the end of the file.
            None => Some((line.checked_sub(1)?, false)),
        }
    }

    /// Where 0-based file `line` is among `list`'s source rows.
    fn list_row_for_line(&self, list: FileList, line: usize) -> LineRow {
        if list == FileList::Preview {
            return if line < self.diff_source_visible_len() {
                LineRow::Exact(line)
            } else {
                LineRow::PastEnd
            };
        }
        let (_, lines, _) = self.current_file_diff_line_to_row_maps();
        let Some(row) = lines.get(line) else {
            return LineRow::PastEnd;
        };
        match self.diff_source_visible_ix_for_mapped_ix(row) {
            Some(source) => LineRow::Exact(source),
            None => self
                .collapsed_visible_ix_at_or_below_row(row)
                .map_or(LineRow::PastEnd, LineRow::Below),
        }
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

    /// The offset that shows `place` at the top of `list`, for `rows` rows
    /// `pitch` tall.
    fn list_offset_for(
        &self,
        list: FileList,
        place: FilePlace,
        pitch: Pixels,
        rows: usize,
    ) -> Point<Pixels> {
        let top = |source| {
            pitch * self.list_index(list, self.diff_visual_ix_for_source_visible_ix(source)) as f32
        };
        let y = match self.list_row_for_line(list, place.line) {
            LineRow::Exact(source) => {
                let height = pitch * self.visual_rows_of_source_row(source) as f32;
                top(source) + crate::kit::past_within_line(place.past, height, pitch)
            }
            LineRow::Below(source) => top(source),
            // Unsaved lines the file lacks: its end, where the list clamps this.
            LineRow::PastEnd => pitch * rows as f32,
        };
        // Wrapped rows end at the pane, and split columns scroll on their own.
        let x = if self.diff_word_wrap
            || (list == FileList::DiffRows && self.diff_view == DiffViewMode::Split)
        {
            self.list_scroll(list).0.borrow().base_handle.offset().x
        } else {
            place.x
        };
        point(x, -y)
    }

    /// Puts `list` at the place it holds, as its `rows` rows are built this
    /// frame. Scrolling it lets the place go.
    pub(in crate::view) fn apply_held_list_place(&mut self, list: FileList, rows: usize) {
        self.apply_history_viewport(list, rows);
        let view = FileView::List(list);
        let Some(held) = self
            .file_scroll
            .held
            .as_ref()
            .filter(|held| held.view == view)
        else {
            return;
        };
        let first = held.set.is_none_or(|(layout, _)| layout != self.diff_view);
        let Some(place) = self.place_held_by(view) else {
            self.file_scroll.held = None;
            return;
        };
        if !self.list_rows_ready(list) {
            return;
        }
        let target = self.list_offset_for(list, place, self.list_pitch(list), rows);
        {
            let mut scroll = self.list_scroll(list).0.borrow_mut();
            if first {
                // A jump queued before the place arrived.
                scroll.deferred_scroll_to_item = None;
            }
            if scroll.base_handle.offset() != target {
                scroll.base_handle.set_offset(target);
            }
        }
        // Sides that scroll together move together: the split sync would take
        // one left behind for the side the reader moved, and copy it back.
        if list == FileList::DiffRows
            && self.diff_view == DiffViewMode::Split
            && self.diff_scroll_sync.includes_vertical()
        {
            let old_side = self.diff_scroll.0.borrow().base_handle.clone();
            old_side.set_offset(point(old_side.offset().x, target.y));
        }
        let layout = self.diff_view;
        if let Some(held) = self.file_scroll.held.as_mut() {
            held.set = Some((layout, target));
        }
    }

    pub(in crate::view) fn editor_place(&self) -> Option<FilePlace> {
        let row_height = self.file_editor_gutter_row_height;
        if !self.file_editor_shows_text() || row_height <= px(0.0) {
            return None;
        }
        let offset = self.file_editor_scroll.offset();
        let y = (-offset.y).max(px(0.0));
        let visual = (y / row_height).floor() as usize;
        let starts = self.file_editor_wrap.line_starts();
        let (line, _) = self.file_editor_wrap.line_for_visual_row(visual);
        let first_visual = starts.get(line).copied().unwrap_or(line);
        Some(FilePlace {
            line,
            past: y - row_height * first_visual as f32,
            x: offset.x,
        })
    }

    /// Whether the editor has the file's text up, not a spinner or an error.
    pub(super) fn file_editor_shows_text(&self) -> bool {
        !self.file_editor_loading() && self.file_editor_error().is_none()
    }

    /// Read before `apply_input` replaces the input with `next`: the place on
    /// screen, when `next` toggles Edit.
    pub(super) fn leaving_place(&self, next: &DiffPaneInput) -> Option<LeavingPlace> {
        let edit_mode = |input: &DiffPaneInput| input.diff().is_some_and(|diff| diff.edit_mode);
        if edit_mode(&self.input) == edit_mode(next) {
            return None;
        }
        // A view left before it took the place it was given hands that place on.
        let place = self.file_view_on_screen().and_then(|view| {
            self.place_held_by(view).or_else(|| match view {
                FileView::Editor => self
                    .file_scroll
                    .leaving_editor
                    .or_else(|| self.editor_place()),
                FileView::List(list) => self.list_place(list),
            })
        });
        Some(LeavingPlace {
            file: self.file_view_identity(),
            place,
        })
    }

    /// Hand the place to the view the new input shows, if it is the other
    /// view of the same file.
    pub(super) fn hand_over_place(&mut self, leaving: Option<LeavingPlace>) {
        let Some(leaving) = leaving else {
            return;
        };
        // Read once: it must not outlive the hand-over its Cancel asked for.
        self.file_scroll.leaving_editor = None;
        let same_file = leaving.file.is_some() && leaving.file == self.file_view_identity();
        self.file_scroll.held = leaving
            .place
            .filter(|_| same_file)
            .and_then(|place| self.hold(self.file_view_on_screen()?, place));
        if self
            .file_scroll
            .held
            .as_ref()
            .is_some_and(|held| held.view == FileView::List(FileList::DiffRows))
        {
            // The reader's place wins over the jump to the first change.
            self.diff_autoscroll_pending = false;
        }
    }

    /// Keeps the preview's place across a re-read of its file: the place it
    /// holds, else the line at its top now.
    pub(super) fn hold_preview_place_across_reread(&mut self) {
        let view = FileView::List(FileList::Preview);
        if self.file_view_on_screen() != Some(view) || self.place_held_by(view).is_some() {
            return;
        }
        self.file_scroll.held = self
            .list_place(FileList::Preview)
            .and_then(|place| self.hold(view, place));
    }

    pub(super) fn preview_holds_place(&self) -> bool {
        self.place_held_by(FileView::List(FileList::Preview))
            .is_some()
    }

    /// Starts the preview at its top, unless it holds the reader's place.
    pub(super) fn scroll_preview_to_top(&self) {
        if !self.preview_holds_place() {
            self.worktree_preview_scroll
                .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
        }
    }

    /// Whether a place waits for the editor to show its text.
    pub(super) fn editor_holds_place(&self) -> bool {
        self.place_held_by(FileView::Editor).is_some()
    }

    /// Lets go of a place whose view is gone, or has finished with nothing to
    /// put it on. Run once a frame.
    pub(in crate::view) fn settle_held_place(&mut self, cx: &mut gpui::Context<Self>) {
        self.settle_history_viewport(cx);
        let Some(held) = self.file_scroll.held.as_ref() else {
            return;
        };
        let nothing_to_show = match held.view {
            // An editor that could not read the file hands the place back.
            FileView::Editor => false,
            FileView::List(FileList::Preview) => {
                matches!(
                    self.worktree_preview,
                    Loadable::Error(_) | Loadable::Ready(0)
                )
            }
            FileView::List(FileList::DiffRows) => {
                self.file_diff_cache_error.is_some()
                    || matches!(
                        self.rendered_file_diff_loadable(),
                        Some(Loadable::Error(_) | Loadable::Ready(None))
                    )
            }
        };
        if nothing_to_show
            || self.place_held_by(held.view).is_none()
            || self.file_view_on_screen() != Some(held.view)
        {
            self.file_scroll.held = None;
        }
    }

    /// Scroll the editor to the place a read-only view left, once it shows
    /// the text. Until then the place is kept, to hand back.
    pub(super) fn apply_held_editor_place(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.file_editor_shows_text() {
            return;
        }
        let Some(place) = self.place_held_by(FileView::Editor) else {
            return;
        };
        self.file_scroll.held = None;
        // Wrapped lines end at the pane: there is no sideways scroll to keep.
        let x = if self.diff_word_wrap {
            px(0.0)
        } else {
            place.x
        };
        self.file_editor_input.update(cx, |input, cx| {
            // Typing right after Edit must not move the text either.
            input.scroll_line_to_top(place.line, place.past, x, cx);
        });
    }
}
