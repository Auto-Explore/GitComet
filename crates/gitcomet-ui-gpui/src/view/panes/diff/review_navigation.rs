use super::DiffRenderer;
use gitcomet_core::domain::DiffTarget;
use gitcomet_state::model::{Loadable, RepoId};
use gpui::{Pixels, Point, Window, point};

/// A file boundary is asynchronous. Keep its destination until the new diff
/// has been laid out, so repeated keys cannot navigate the previous file twice.
pub(in crate::view) struct ReviewFileJump {
    pub repo: RepoId,
    pub from: DiffTarget,
    pub to: DiffTarget,
    pub last: bool,
}

pub(in crate::view) struct ReviewPosition {
    repo: RepoId,
    target: DiffTarget,
    anchor: Option<usize>,
    offset: Point<Pixels>,
}

/// What a stream file offers a search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum StreamFileSearch {
    /// Its load, or its rows, are still to come.
    Loading,
    /// It settled without text rows: a failed load, or an image.
    NoText,
    /// Its rows are built from what loaded.
    Rows,
}

/// What a change step did inside one file of the stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum StreamStep {
    /// The file has not loaded; the key is spent.
    Loading,
    Stepped,
    /// No change left that way: the step belongs to the neighbouring file.
    AtEdge,
}

impl DiffRenderer {
    pub(in crate::view) fn remember_review_position(&mut self) {
        self.review_position = self
            .active_repo_id()
            .zip(self.rendered_diff_target().cloned())
            .map(|(repo, target)| ReviewPosition {
                repo,
                target,
                anchor: self.diff_selection_anchor,
                offset: self.diff_list_offset(),
            });
    }

    pub(in crate::view) fn restore_review_position(&mut self) -> bool {
        if !self.review_position.as_ref().is_some_and(|position| {
            self.active_repo_id() == Some(position.repo)
                && self.rendered_diff_target() == Some(&position.target)
        }) {
            return false;
        }
        let position = self.review_position.take().unwrap();
        if let Some(anchor) = position
            .anchor
            .filter(|&anchor| anchor < self.diff_visible_len())
        {
            self.focus_review_change(anchor);
        }
        self.restore_diff_list_offset(position.offset);
        self.diff_autoscroll_pending = false;
        true
    }
    pub(in crate::view) fn prepare_review_file_jump(
        &mut self,
        repo: RepoId,
        to: DiffTarget,
        last: bool,
    ) {
        if let Some(from) = self.rendered_diff_target().cloned() {
            self.review_file_jump = Some(ReviewFileJump {
                repo,
                from,
                to,
                last,
            });
        }
    }

    pub(in crate::view) fn review_diff_is_loading(&self) -> bool {
        matches!(self.rendered_patch_diff_loadable(), Some(Loadable::Loading))
            || matches!(self.rendered_file_diff_loadable(), Some(Loadable::Loading))
            || self.file_diff_cache_inflight.is_some()
            || self.file_diff_cache_retry.is_some()
    }

    pub(in crate::view) fn consume_pending_review_jump(&mut self) -> bool {
        let Some(jump) = &self.review_file_jump else {
            return false;
        };
        let target = self.rendered_diff_target();
        if self.active_repo_id() != Some(jump.repo)
            || (target != Some(&jump.from) && target != Some(&jump.to))
        {
            self.review_file_jump = None;
            return false;
        }
        if target != Some(&jump.to) || self.review_diff_is_loading() {
            return true;
        }
        // Text diffs land in maybe_autoscroll_diff_to_first_change. A binary,
        // image or empty diff is itself one review stop, with no block to select.
        if self.diff_nav_entries().is_empty() {
            self.review_file_jump = None;
            self.diff_autoscroll_pending = false;
            return true;
        }
        self.maybe_autoscroll_diff_to_first_change();
        true
    }

    pub(in crate::view) fn review_adjacent_file(
        &mut self,
        direction: i8,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.stream_body().is_none()
            && (self.consume_pending_review_jump() || self.review_diff_is_loading())
        {
            return true;
        }
        let Some(repo) = self.active_repo_id() else {
            return false;
        };
        self.try_select_review_file(repo, direction, window, cx)
    }

    pub(in crate::view) fn review_adjacent_change(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(stream) = self.stream_body().cloned() {
            return stream.update(cx, |stream, cx| stream.step_change(previous, cx));
        }
        if self.rendered_diff_target().is_none() {
            return false;
        }
        if self.is_conflict_resolver_active() {
            // The resolver retains its own editing and conflict workflow.
            return if previous {
                self.navigate_prev_diff_change(cx)
            } else {
                self.navigate_next_diff_change(cx)
            };
        }
        if self.consume_pending_review_jump() || self.review_diff_is_loading() {
            return true;
        }
        let entries = self.diff_nav_entries();
        let target = if self.diff_focus_visible_range().is_none() {
            if previous {
                entries.last()
            } else {
                entries.first()
            }
            .copied()
        } else if previous {
            self.diff_nav_prev_target_ix(&entries)
        } else {
            self.diff_nav_next_target_ix(&entries)
        };
        if let Some(target) = target {
            self.focus_review_change(target);
        } else {
            self.review_adjacent_file(if previous { -1 } else { 1 }, window, cx);
        }
        // Consume even at the outer edge of the list.
        true
    }

    pub(in crate::view) fn focus_review_change(&mut self, target: usize) {
        self.clear_diff_text_selection();
        self.diff_selection_range = None;
        self.diff_selection_anchor = Some(target);
        self.scroll_diff_to_item_strict(target, gpui::ScrollStrategy::Center);
        self.focus_change_block_at(target);
    }

    /// Whether this stream file's load has been answered. One that failed
    /// counts: it has no changes and no rows to wait for.
    pub(in crate::view) fn stream_file_loaded(&self) -> bool {
        let answered = matches!(
            self.rendered_patch_diff_loadable(),
            Some(Loadable::Ready(_) | Loadable::Error(_))
        ) || matches!(
            self.rendered_file_diff_loadable(),
            Some(Loadable::Ready(_) | Loadable::Error(_))
        ) || matches!(
            self.rendered_file_image_diff_loadable(),
            Some(Loadable::Ready(_) | Loadable::Error(_))
        );
        answered && !self.review_diff_is_loading()
    }

    /// What a search of this stream file has to read.
    pub(in crate::view) fn stream_file_search(&self) -> StreamFileSearch {
        // A reload keeps the content it is replacing on screen: rows that
        // are about to go are not what a search should count.
        let reloading = self
            .input
            .diff()
            .is_some_and(|diff| diff.diff_reload_in_flight);
        if reloading || !self.stream_file_loaded() {
            return StreamFileSearch::Loading;
        }
        let failed = matches!(self.rendered_file_diff_loadable(), Some(Loadable::Error(_)))
            || matches!(
                self.rendered_patch_diff_loadable(),
                Some(Loadable::Error(_))
            );
        // A file read as a picture loads its image and no text.
        let pictured = matches!(
            self.rendered_file_diff_loadable(),
            Some(Loadable::NotLoaded)
        ) && matches!(
            self.rendered_file_image_diff_loadable(),
            Some(Loadable::Ready(_) | Loadable::Error(_))
        );
        let preview_failed =
            self.is_file_preview_active() && matches!(self.worktree_preview, Loadable::Error(_));
        let cache_failed =
            self.rendered_file_diff_cache_is_current() && self.file_diff_cache_error.is_some();
        if failed || pictured || preview_failed || cache_failed {
            StreamFileSearch::NoText
        } else if self.change_stops_ready() {
            StreamFileSearch::Rows
        } else {
            StreamFileSearch::Loading
        }
    }

    /// One step for the stream, from this section's focus or, `from_edge`,
    /// from its first or last change.
    pub(in crate::view) fn step_stream_change(
        &mut self,
        previous: bool,
        from_edge: bool,
    ) -> StreamStep {
        match self.stream_file_search() {
            StreamFileSearch::Loading => return StreamStep::Loading,
            StreamFileSearch::NoText => return StreamStep::AtEdge,
            StreamFileSearch::Rows => {}
        }
        let entries = self.diff_nav_entries();
        let target = if from_edge || self.diff_focus_visible_range().is_none() {
            if previous {
                entries.last()
            } else {
                entries.first()
            }
            .copied()
        } else if previous {
            self.diff_nav_prev_target_ix(&entries)
        } else {
            self.diff_nav_next_target_ix(&entries)
        };
        match target {
            Some(target) => {
                self.focus_review_change(target);
                StreamStep::Stepped
            }
            None => StreamStep::AtEdge,
        }
    }

    pub(in crate::view) fn review_scroll_key(
        &mut self,
        key: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(stream) = self.stream_body().cloned() {
            return stream.update(cx, |stream, cx| stream.scroll_key(key, cx));
        }
        match key {
            "home" | "end" => {
                let entries = self.diff_nav_entries();
                let target = if key == "home" {
                    entries.first()
                } else {
                    entries.last()
                };
                if let Some(&target) = target {
                    self.focus_review_change(target);
                }
            }
            "pageup" | "pagedown" => {
                let up = key == "pageup";
                if self.is_file_preview_active() {
                    let scroll = self.worktree_preview_scroll.0.borrow().base_handle.clone();
                    let y = super::scroll::paged_offset_y(&scroll, up);
                    scroll.set_offset(point(scroll.offset().x, y));
                } else {
                    self.page_diff_list(up);
                }
            }
            _ => return false,
        }
        true
    }
}
