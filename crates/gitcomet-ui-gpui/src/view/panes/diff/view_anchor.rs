//! The reader's place across the Edit toggle.
//!
//! The read-only preview and the editor are two widgets with two scroll
//! handles. When one replaces the other for the same file, the top visible
//! line is handed over, so the text stays where it was. A line rather than a
//! pixel offset: with word wrap on the two wrap at different widths.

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

    pub(super) fn preview_shows_source_text(&self) -> bool {
        self.is_file_preview_active() && !self.is_markdown_preview_active()
    }

    fn preview_view_anchor(&self) -> Option<FileViewAnchor> {
        if !self.preview_shows_source_text() || !matches!(self.worktree_preview, Loadable::Ready(_))
        {
            return None;
        }
        let row_height = self.file_editor_gutter_row_height;
        if row_height <= px(0.0) {
            return None;
        }
        let offset = self.worktree_preview_scroll.0.borrow().base_handle.offset();
        let y = (-offset.y).max(px(0.0));
        let visual = (y / row_height).floor() as usize;
        let line = self.diff_source_visible_ix_for_visible_ix(visual)?;
        let first_visual = self.diff_visual_ix_for_source_visible_ix(line);
        Some(FileViewAnchor {
            line,
            past: y - row_height * first_visual as f32,
            x: offset.x,
        })
    }

    fn editor_view_anchor(&self) -> Option<FileViewAnchor> {
        let row_height = self.file_editor_gutter_row_height;
        if self.file_editor_loading() || row_height <= px(0.0) {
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

    /// Read before `apply_input` replaces the input and resets the preview.
    pub(super) fn leaving_file_view(&self) -> LeavingFileView {
        let was_editing = self.is_file_editor_active();
        LeavingFileView {
            was_editing,
            file: self.file_view_identity(),
            anchor: if was_editing {
                // An editor left before it showed its text hands back the
                // place it was given.
                self.file_editor_pending_view_anchor
                    .or_else(|| self.editor_view_anchor())
            } else {
                self.preview_view_anchor()
            },
        }
    }

    /// Hand the place to the view the new input shows, if it is the other
    /// view of the same file.
    pub(super) fn hand_over_file_view(&mut self, leaving: LeavingFileView) {
        let editing = self.is_file_editor_active();
        let same_file = leaving.file.is_some() && leaving.file == self.file_view_identity();
        if same_file && editing == leaving.was_editing {
            return;
        }
        self.file_editor_pending_view_anchor = None;
        self.worktree_preview_pending_view_anchor = None;
        if !same_file {
            return;
        }
        if editing {
            self.file_editor_pending_view_anchor = leaving.anchor;
        } else if self.preview_shows_source_text() {
            self.worktree_preview_pending_view_anchor = leaving.anchor;
        }
    }

    /// Scroll the editor to the place the preview left, once it has text.
    pub(super) fn apply_file_editor_view_anchor(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(anchor) = self.file_editor_pending_view_anchor.take() else {
            return;
        };
        // Wrapped lines end at the pane: there is no sideways scroll to keep.
        let x = if self.diff_word_wrap {
            px(0.0)
        } else {
            anchor.x
        };
        let y = self.file_editor_scroll.offset().y;
        self.file_editor_scroll.set_offset(point(x, y));
        self.file_editor_input.update(cx, |input, cx| {
            // Typing right after Edit must not move the text either.
            input.scroll_line_to_top_with_caret(anchor.line, anchor.past, cx);
        });
    }

    /// Scroll the preview to the place the editor left, once its rows exist.
    pub(super) fn apply_worktree_preview_view_anchor(&mut self) {
        if self.worktree_preview_pending_view_anchor.is_none()
            || !matches!(self.worktree_preview, Loadable::Ready(_))
            || !self.preview_shows_source_text()
            || (self.diff_word_wrap && !self.diff_wrap_projection_active())
        {
            return;
        }
        let Some(anchor) = self.worktree_preview_pending_view_anchor.take() else {
            return;
        };
        let first_visual = self.diff_visual_ix_for_source_visible_ix(anchor.line);
        let y = self.file_editor_gutter_row_height * first_visual as f32 + anchor.past;
        let x = if self.diff_word_wrap {
            px(0.0)
        } else {
            anchor.x
        };
        let mut scroll = self.worktree_preview_scroll.0.borrow_mut();
        // A reload behind the editor may have queued a jump to the top.
        scroll.deferred_scroll_to_item = None;
        // The list clamps it on paint if the file is shorter than the buffer was.
        scroll.base_handle.set_offset(point(x, -y));
    }
}
