use super::super::super::*;
use crate::kit::interaction as controls;
use gitcomet_core::domain::HistoryAuthorFilter;
use gitcomet_state::model::{DefaultRowState, SelectedWorkingTree};
use std::cell::RefCell;
use std::rc::Rc;

use super::{HistoryStep, HistoryView, RowScroll};
use crate::view::caches::{HistoryListPlan, HistoryListRow};
use crate::view::components::{ControlInteractionExt, InteractionState, InteractionStyle};

struct PagedPosition {
    repo_id: RepoId,
    plan: HistoryListPlan,
    current: Option<usize>,
    /// The selection is a commit with no row: filtered out, or not loaded.
    unlisted_commit: bool,
    list_len: usize,
    log_rev: u64,
    stashes_rev: u64,
    history_scope: gitcomet_core::domain::LogScope,
}

impl PagedPosition {
    fn destination(
        &self,
        direction: i8,
        rows: usize,
        paging: bool,
        step: HistoryStep,
    ) -> Option<usize> {
        // A commit with no row has no neighbour. The `None` arms below would
        // read it as no selection and enter at an edge.
        if step == HistoryStep::CommitRow && self.unlisted_commit {
            return None;
        }
        let list_len = self.list_len;
        let next = match (self.current, direction.is_negative()) {
            (Some(current), true) => current.saturating_sub(rows),
            (Some(current), false) => current.saturating_add(rows).min(list_len - 1),
            // Home/End (`rows == usize::MAX`) go to the list edge, even with no selection.
            (None, true) if rows == usize::MAX => 0,
            (None, false) if rows == usize::MAX => list_len - 1,
            (None, _) if paging => self.plan.entry_row(),
            (None, true) => list_len.saturating_sub(1),
            (None, false) => self.plan.entry_row(),
        };
        match step {
            HistoryStep::AnyRow => Some(next),
            HistoryStep::CommitRow => self.plan.commit_row_from(next, direction, list_len),
        }
    }
}

fn moves(current: Option<usize>, destination: Option<usize>) -> bool {
    destination.is_some_and(|next| current != Some(next))
}

fn same_arc<T>(before: &Option<Arc<T>>, after: Option<&Arc<T>>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => Arc::ptr_eq(before, after),
        (None, None) => true,
        _ => false,
    }
}

/// The log's column-header bar and the chips inside it ("All branches", the
/// author filter). Bar and chips lift together, so the targets track the row.
const HISTORY_HEADER_HEIGHT_PX: f32 = 24.0;
const HISTORY_HEADER_COMFORTABLE_HEIGHT_PX: f32 = 32.0;
const HISTORY_HEADER_CHIP_HEIGHT_PX: f32 = 18.0;
const HISTORY_HEADER_CHIP_COMFORTABLE_HEIGHT_PX: f32 = 26.0;

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "benchmarks"))]
        {
            self.render_count += 1;
        }
        self.last_window_size = window.viewport_size();
        let headers = self.sync_history_annotations(window, cx);
        let content = self.history_view_inner(window, cx);
        self.publish_lane_focus(cx);
        if headers.is_empty() {
            return content.into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(headers)
            .child(content)
            .into_any_element()
    }
}

impl HistoryView {
    pub(super) fn dismiss_history_refs_hover(&self, cx: &mut gpui::Context<Self>) {
        let root_view = self.root_view.clone();
        // History reveal completion can run while GitCometView is already inside a root update.
        // Defer hover dismissal so GPUI does not attempt to lease the root view twice.
        cx.defer(move |cx| {
            let _ = root_view.update(cx, |root, cx| {
                root.dismiss_history_refs_menus(cx);
            });
        });
    }

    fn history_view_inner(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let scrollbar_gutter = super::history_scrollbar_gutter();
        let manual = std::mem::take(&mut self.scroll_interaction.borrow_mut().manual_pending);
        if manual {
            self.cancel_history_scroll_reveal();
        }
        // Lets a new indexed viewport start from the pitch its rows will get.
        let row_height = crate::view::rows::history_row_height(self.ui_scale());
        self.scroll_interaction.borrow_mut().snapped_row_height = Some((
            row_height,
            f64::from(f32::from(window.pixel_snap(row_height))),
        ));
        self.prepare_history_rows_for_draw(cx);
        self.reveal_opening_worktree(window, cx);
        self.drive_pending_history_reveal(cx);
        self.prepare_indexed_window(cx);
        self.sync_history_loading(cx);
        self.ensure_relative_time_tick(cx);
        if self.sync_history_find(cx) {
            // The jump happens after preparing this frame's text window.
            // Notify during drawing cannot invalidate the next frame.
            window.request_animation_frame();
        }
        let plan = self.ensure_history_list_plan();
        if self.indexed.presentation.is_none() {
            self.sync_history_viewport(&plan, cx);
        }
        self.sync_signature_viewport(&plan, cx);
        let repo = self.active_repo();
        let commits_count = self
            .history_cache
            .as_ref()
            .map(|cache| cache.base.visible_indices.len())
            .unwrap_or(0);
        let count = self.indexed.presentation.as_ref().map_or_else(
            || plan.list_len(commits_count),
            |shown| self.indexed.plan.list_len(shown.graph.projection.len()),
        );

        let bg = theme.colors.surface.canvas;

        let body: AnyElement = if count == 0 && self.history_initial_loading() {
            // Decorative only: these boxes never contribute a fabricated scroll range.
            let height = crate::view::rows::history_row_height(self.ui_scale());
            let rows =
                (f32::from(self.last_window_size.height) / f32::from(height)).ceil() as usize;
            div()
                .h_full()
                .min_h(px(0.0))
                .overflow_hidden()
                .pr(scrollbar_gutter)
                .when(
                    self.loading
                        .initial_skeleton_visible(cx.background_executor().now()),
                    |el| el.children((0..rows).map(|ix| self.history_skeleton_row(ix, None, cx))),
                )
                .into_any_element()
        } else if count == 0 {
            match repo.map(|r| &r.history_state.log) {
                None => {
                    components::empty_state(theme, "History", "No repository.").into_any_element()
                }
                Some(Loadable::Loading) => div().into_any_element(),
                Some(Loadable::Error(e)) => {
                    components::empty_state(theme, "History", e.clone()).into_any_element()
                }
                Some(Loadable::NotLoaded) | Some(Loadable::Ready(_)) => {
                    components::empty_state(theme, "History", "No commits.").into_any_element()
                }
            }
        } else if self.indexed.presentation.is_some() {
            self.indexed_history_body(self.history_panel_focus_handle.is_focused(window), cx)
                .into_any_element()
        } else {
            let list = uniform_list(
                "history_main",
                count,
                cx.processor(Self::render_history_table_rows),
            )
            .h_full()
            .track_scroll(&self.history_scroll)
            .on_scroll_wheel(cx.listener(Self::history_wheel));
            let list = restrict_scroll_to_vertical_axis(list);
            div()
                .id("history_main_scroll_container")
                .relative()
                .h_full()
                .child(
                    div()
                        .h_full()
                        .min_h(px(0.0))
                        .pr(scrollbar_gutter)
                        .child(list)
                        .when_some(self.next_history_page(), |wrapper, (repo_id, page)| {
                            let page = Arc::clone(page);
                            let view = cx.weak_entity();
                            let scroll = self.history_scroll.clone();
                            wrapper.on_children_prepainted(move |_, _, cx| {
                                let state = scroll.0.borrow();
                                let Some(size) = state.last_item_size else {
                                    return;
                                };
                                let remaining = size.contents.height - size.item.height
                                    + state.base_handle.offset().y;
                                if remaining <= px(240.0) {
                                    let weak = view.clone();
                                    let page = Arc::clone(&page);
                                    cx.defer(move |cx| {
                                        let _ = weak.update(cx, |view, _| {
                                            view.load_next_history_page(repo_id, &page)
                                        });
                                    });
                                }
                            })
                        }),
                )
                .child({
                    let mut scrollbar = components::Scrollbar::new(
                        "history_main_scrollbar",
                        super::scroll::HistoryScrollDriver {
                            view: cx.entity().downgrade(),
                            handle: self.history_scroll.clone(),
                            interaction: self.scroll_interaction.clone(),
                        },
                    )
                    .focus_on_press(self.history_panel_focus_handle.clone());
                    if self
                        .history_cache
                        .as_ref()
                        .is_some_and(|cache| cache.page.next_cursor.is_some())
                    {
                        scrollbar = scrollbar.max_thumb_length(px(48.0));
                    }
                    scrollbar.render(theme)
                })
                .into_any_element()
        };

        let find_bar = {
            let ui_scale = ui_scale::UiScale::from_percent(self.ui_scale_percent)
                .with_appearance(theme.metrics);
            let header_height = ui_scale.row_height(
                HISTORY_HEADER_HEIGHT_PX,
                HISTORY_HEADER_COMFORTABLE_HEIGHT_PX,
            );
            self.render_history_find(header_height, scrollbar_gutter, cx)
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .bg(bg)
            .key_context("HistoryList")
            .track_focus(&self.history_panel_focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseDownEvent, window, cx| {
                    window.focus(&this.history_panel_focus_handle, cx);
                }),
            )
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if !this.history_panel_focus_handle.is_focused(window) {
                    return;
                }
                let key = e.keystroke.key.as_str();
                let mods = e.keystroke.modifiers;

                if key == "f10" && mods.shift && mods.number_of_modifiers() == 1 {
                    if this.open_review_commit_menu(window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }

                let handled = !mods.control
                    && !mods.alt
                    && !mods.platform
                    && !mods.function
                    && !mods.shift
                    && match key {
                        "up" => this.history_select_adjacent_commit(-1, cx),
                        "down" => this.history_select_adjacent_commit(1, cx),
                        "pageup" if this.history_panel_focus_handle.is_focused(window) => {
                            this.history_select_page(-1, cx)
                        }
                        "pagedown" if this.history_panel_focus_handle.is_focused(window) => {
                            this.history_select_page(1, cx)
                        }
                        "home" if this.history_panel_focus_handle.is_focused(window) => {
                            this.history_select_edge(-1, cx)
                        }
                        "end" if this.history_panel_focus_handle.is_focused(window) => {
                            this.history_select_edge(1, cx)
                        }
                        "enter" => {
                            if !this.history_open_selected_worktree(window, cx) {
                                crate::view::review_navigation::defer(
                                    this.root_view.clone(),
                                    crate::view::review_navigation::ReviewNavigation::Files {
                                        from_graph: true,
                                    },
                                    window,
                                    cx,
                                );
                            }
                            true
                        }
                        "escape" if this.history_find_is_open() => {
                            this.close_history_find(window, cx);
                            true
                        }
                        "escape" => {
                            crate::view::review_navigation::defer(
                                this.root_view.clone(),
                                crate::view::review_navigation::ReviewNavigation::WorkingCopy,
                                window,
                                cx,
                            );
                            true
                        }
                        _ => false,
                    };

                if handled {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w_full()
                    .bg(bg)
                    .border_b_1()
                    .border_color(theme.colors.stroke.subtle)
                    .child(
                        div()
                            .pr(scrollbar_gutter)
                            .child(self.history_column_headers(cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(div().flex_1().min_h(px(0.0)).child(body)),
            )
            .children(find_bar)
    }

    /// Enter on a worktree row opens that worktree, matching what clicking its
    /// badge does. Returns `false` for every other selection so the key keeps
    /// falling through to whatever else handles it.
    pub(in crate::view) fn history_open_selected_worktree(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(path) = self
            .active_repo()
            .and_then(|repo| repo.history_state.worktree_selection.clone())
        else {
            return false;
        };
        crate::app::open_repository_from_view(cx, window.window_handle().window_id(), path);
        true
    }

    fn open_review_commit_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let Some(commit_id) = repo.history_state.selected_commit.clone() else {
            return false;
        };
        let Some(bounds) = self.history_viewport_bounds() else {
            return false;
        };
        let repo_id = repo.id;
        let y = self
            .history_selected_list_index_cache
            .as_ref()
            .filter(|cache| {
                cache.repo_id == repo_id && cache.selected_commit.as_ref() == Some(&commit_id)
            })
            .map(|cache| {
                bounds.top()
                    + crate::view::rows::history_row_height(self.ui_scale())
                        * (cache.list_ix + 1) as f32
                    - px(self.history_scroll_position() as f32)
            })
            .unwrap_or(bounds.center().y)
            .max(bounds.top())
            .min(bounds.bottom());
        let invoker: SharedString =
            format!("history_commit_menu_{}_{}", repo_id.0, commit_id.as_ref()).into();
        self.open_popover_at(
            PopoverKind::CommitMenu {
                repo_id,
                commit_id,
                refs: CommitMenuRefs::All,
            }
            .invoked_by(invoker),
            point(bounds.left() + self.ui_scale().px(24.0), y),
            window,
            cx,
        );
        true
    }

    pub(in crate::view) fn history_select_adjacent_commit(
        &mut self,
        direction: i8,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.history_select_by_rows(direction, 1, false, HistoryStep::AnyRow, cx)
    }

    pub(in crate::view) fn history_select_neighbor_commit(
        &mut self,
        direction: i8,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.pending_commit_step = None;
        if !self.prepare_hidden_history_rows(cx) {
            return false;
        }
        self.history_select_by_rows(direction, 1, false, HistoryStep::CommitRow, cx)
    }

    fn prepare_history_rows_for_draw(&mut self, cx: &mut gpui::Context<Self>) {
        let presentation_before = self.indexed.presentation.clone();
        let page_before = self
            .history_cache
            .as_ref()
            .map(|cache| Arc::clone(&cache.page));
        let plan_before = self.indexed.plan.fingerprint();
        self.prepare_history_rows(cx);
        if !same_arc(&presentation_before, self.indexed.presentation.as_ref())
            || !same_arc(
                &page_before,
                self.history_cache.as_ref().map(|cache| &cache.page),
            )
            || plan_before != self.indexed.plan.fingerprint()
        {
            notify_observers_after_the_draw(cx);
        }
    }

    fn prepare_history_rows(&mut self, cx: &mut gpui::Context<Self>) {
        self.ensure_indexed_history(cx);
        self.apply_indexed_history(cx);
        if self.indexed.presentation.is_none() && !self.indexed_is_building() {
            self.apply_pending_history_cache();
            self.ensure_history_cache(cx);
        }
        self.sync_indexed_plan(cx);
        self.finish_pending_commit_step(cx);
    }

    fn prepare_hidden_history_rows(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let hidden = self.diff_renderer.upgrade().is_some_and(|diff| {
            let diff = diff.read(cx);
            diff.rendered_diff_target().is_some()
                && diff.effective_placement() == DiffPlacement::FullScreen
        });
        if !hidden {
            return true;
        }
        self.prepare_history_rows(cx);
        self.indexed.presentation.is_some() || self.paged_log_for_commit_steps().is_some()
    }

    pub(in crate::view) fn history_select_page(
        &mut self,
        direction: i8,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let rows = self.history_page_rows();
        self.history_select_by_rows(direction, rows, true, HistoryStep::AnyRow, cx)
    }

    pub(in crate::view) fn history_select_edge(
        &mut self,
        direction: i8,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.history_select_by_rows(direction, usize::MAX, true, HistoryStep::AnyRow, cx)
    }

    pub(super) fn history_page_rows(&self) -> usize {
        let interaction = self.scroll_interaction.borrow();
        let metrics = if self.indexed.presentation.is_some() {
            interaction
                .logical
                .as_ref()
                .map(|logical| (logical.viewport, logical.height))
        } else {
            self.history_scroll.0.borrow().last_item_size.map(|size| {
                (
                    f64::from(f32::from(size.item.height)),
                    interaction.row_height(crate::view::rows::history_row_height(self.ui_scale())),
                )
            })
        };
        metrics
            .filter(|(viewport, height)| {
                viewport.is_finite() && height.is_finite() && *height > 0.0
            })
            .map_or(1, |(viewport, height)| {
                (viewport / height).floor().max(1.0) as usize
            })
    }

    pub(in crate::view) fn commit_step_availability(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> (bool, bool) {
        if !self.prepare_hidden_history_rows(cx) {
            return (false, false);
        }
        let step = HistoryStep::CommitRow;
        if self.indexed.presentation.is_some() {
            let Some(position) = self.indexed_position() else {
                return (false, false);
            };
            let plan = &self.indexed.plan;
            let available = |direction| {
                moves(
                    position.current,
                    position.destination(plan, direction, 1, step),
                )
            };
            return (available(-1), available(1));
        }
        let Some(position) = self.paged_position() else {
            return (false, false);
        };
        let available = |direction| {
            moves(
                position.current,
                position.destination(direction, 1, false, step),
            )
        };
        (
            available(-1),
            available(1)
                || (!position.unlisted_commit
                    && self
                        .paged_log_for_commit_steps()
                        .is_some_and(|(_, page)| page.next_cursor.is_some())),
        )
    }

    fn step_onto_next_page(&mut self) -> bool {
        let Some((repo, page)) = self
            .paged_log_for_commit_steps()
            .filter(|(_, page)| page.next_cursor.is_some())
        else {
            return false;
        };
        let Some(from) = self.history_navigation_selection(repo) else {
            return false;
        };
        let repo_id = repo.id;
        let page = Arc::clone(page);
        self.pending_commit_step = Some(super::PendingCommitStep {
            repo_id,
            epoch: repo.load_epoch,
            walk: repo.history_walk(),
            author: repo.history_state.history_author_filter.clone(),
            focus: repo.history_state.history_focus.clone(),
            from,
            page: Arc::clone(&page),
            snapshot: repo.history_state.log_snapshot.clone(),
            log_rev: repo.history_state.log_rev,
        });
        self.load_next_history_page(repo_id, &page);
        true
    }

    pub(super) fn finish_pending_commit_step(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(pending) = self.pending_commit_step.take() else {
            return;
        };
        let Some(repo) = self.active_repo() else {
            return;
        };
        if repo.id != pending.repo_id
            || repo.load_epoch != pending.epoch
            || repo.history_walk() != pending.walk
            || repo.history_state.history_author_filter != pending.author
            || repo.history_state.history_focus != pending.focus
            || repo.history_state.log_snapshot != pending.snapshot
            || self.history_navigation_selection(repo).as_ref() != Some(&pending.from)
        {
            return;
        }
        let Loadable::Ready(page) = &repo.history_state.log else {
            return;
        };
        if self.indexed.presentation.is_none() {
            if Arc::ptr_eq(page, &pending.page) {
                if repo.history_state.log_loading_more
                    || repo.history_state.log_rev == pending.log_rev
                {
                    // The index builder or a first-page refresh may have held
                    // the reader when the step was requested.
                    self.load_next_history_page(pending.repo_id, &pending.page);
                    self.pending_commit_step = Some(pending);
                }
                return;
            }
            if !super::viewport::extends_history_page(&pending.page, page) {
                return;
            }
            if self.current_paged_log().is_none() {
                self.pending_commit_step = Some(pending);
                return;
            }
        }
        let origin = if self.indexed.presentation.is_some() {
            self.indexed_position()
                .and_then(|position| position.current)
        } else {
            self.paged_position().and_then(|position| position.current)
        };
        if origin.is_some() {
            self.history_select_by_rows(1, 1, false, HistoryStep::CommitRow, cx);
        }
    }

    fn history_select_by_rows(
        &mut self,
        direction: i8,
        rows: usize,
        paging: bool,
        step: HistoryStep,
        _cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.pending_commit_step = None;
        self.cancel_history_find_navigation();
        if self.indexed.presentation.is_some() {
            return self.select_indexed_by_rows(direction, rows, paging, step, _cx);
        }
        let Some(position) = self.paged_position() else {
            return false;
        };
        let next_list_ix = match position.destination(direction, rows, paging, step) {
            Some(row) if Some(row) != position.current => row,
            edge => {
                return (direction > 0
                    && step == HistoryStep::CommitRow
                    && !position.unlisted_commit
                    && self.step_onto_next_page())
                    || edge.is_some();
            }
        };
        let PagedPosition {
            repo_id,
            plan,
            log_rev,
            stashes_rev,
            history_scope,
            ..
        } = position;

        let placement = if paging {
            RowScroll::Center
        } else {
            RowScroll::CenterIfHidden
        };
        if let Some(HistoryListRow::WorktreeUncommitted { worktree_ix, .. }) =
            plan.row_at(next_list_ix)
        {
            let path = self
                .active_repo()
                .and_then(|repo| match &repo.worktree_dirty {
                    Loadable::Ready(dirty) => dirty.get(worktree_ix).map(|s| s.path.clone()),
                    _ => None,
                });
            let Some(path) = path else {
                return false;
            };
            let request_id = Some(self.note_history_selection(
                repo_id,
                super::HistoryPrimarySelection::Worktree(path.clone()),
            ));
            self.store.dispatch(Msg::SelectWorktreeUncommitted {
                request_id,
                repo_id,
                path,
            });
            self.dismiss_history_refs_hover(_cx);
            self.scroll_to_history_row(next_list_ix, placement);
            return true;
        }
        if plan.show_working_tree_summary_row() && next_list_ix == 0 {
            self.select_working_tree_summary_row(repo_id, _cx);
            super::set_history_selected_list_index_cache(
                &mut self.history_selected_list_index_cache,
                repo_id,
                log_rev,
                stashes_rev,
                history_scope,
                &plan,
                None,
                0,
            );
            return true;
        }

        let Some(HistoryListRow::Commit { visible_ix }) = plan.row_at(next_list_ix) else {
            return false;
        };
        self.select_paged_commit_row(repo_id, &plan, visible_ix, placement, _cx)
    }

    fn paged_position(&mut self) -> Option<PagedPosition> {
        let repo_id = self.active_repo_id()?;

        let plan = self.ensure_history_list_plan();

        let repo = self.active_repo()?;
        let cache = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo_id)?;
        let primary_selection = self.history_navigation_selection(repo);
        let page = Arc::clone(&cache.page);
        let log_rev = cache.base.request.log_source as u64;
        let stashes_rev = cache.base.request.stashes_rev;
        let history_scope = cache.base.request.history_scope;

        let total_commits = cache.base.visible_indices.len();
        if total_commits == 0 {
            return None;
        }

        let list_len = plan.list_len(total_commits);

        let selected_worktree = match &primary_selection {
            Some(super::HistoryPrimarySelection::Worktree(path)) => Some(path.clone()),
            Some(
                super::HistoryPrimarySelection::WorkingTree
                | super::HistoryPrimarySelection::Commit(_),
            )
            | None => None,
        };

        let current_list_ix = super::resolve_history_selected_list_index(
            &mut self.history_selected_list_index_cache,
            repo_id,
            log_rev,
            stashes_rev,
            history_scope,
            &plan,
            primary_selection.as_ref(),
            &cache.base.visible_indices,
            &page.commits,
        );

        let current_list_ix = selected_worktree
            .as_deref()
            .and_then(|path| super::worktree_row_list_ix(&plan, self.active_repo(), path))
            .or(current_list_ix);

        // A selected worktree with nothing to anchor to -- it went clean, its
        // HEAD left the loaded page, or the scan has not answered yet -- leaves
        // no row to step from. The `None` arms below mean "nothing is selected"
        // and wrap to the far end of the list, which from a live selection reads
        // as the log teleporting rather than moving by one.
        if current_list_ix.is_none() && selected_worktree.is_some() {
            return None;
        }
        let unlisted_commit = current_list_ix.is_none()
            && matches!(
                primary_selection,
                Some(super::HistoryPrimarySelection::Commit(_))
            );

        Some(PagedPosition {
            repo_id,
            plan,
            current: current_list_ix,
            unlisted_commit,
            list_len,
            log_rev,
            stashes_rev,
            history_scope,
        })
    }

    /// Select a commit in the paged list as a click would.
    pub(super) fn select_paged_commit_row(
        &mut self,
        repo_id: RepoId,
        plan: &HistoryListPlan,
        visible_ix: usize,
        placement: RowScroll,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(cache) = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo_id)
        else {
            return false;
        };
        let Some(commit) = cache
            .base
            .visible_indices
            .get(visible_ix)
            .and_then(|commit_ix| cache.page.commits.get(commit_ix))
        else {
            return false;
        };
        let commit_id = commit.id.clone();
        let request = &cache.base.request;
        let (log_rev, stashes_rev, history_scope) = (
            request.log_source as u64,
            request.stashes_rev,
            request.history_scope,
        );
        let list_ix = plan.list_ix_for_visible(visible_ix);
        self.select_history_commit(
            repo_id,
            commit_id.clone(),
            gitcomet_state::msg::CommitSelectMode::Single,
            None,
        );
        super::set_history_selected_list_index_cache(
            &mut self.history_selected_list_index_cache,
            repo_id,
            log_rev,
            stashes_rev,
            history_scope,
            plan,
            Some(commit_id),
            list_ix,
        );
        self.dismiss_history_refs_hover(cx);
        self.scroll_to_history_row(list_ix, placement);
        true
    }

    pub(in crate::view) fn note_history_selection(
        &mut self,
        repo_id: RepoId,
        selection: super::HistoryPrimarySelection,
    ) -> u64 {
        let multi_selection = match &selection {
            super::HistoryPrimarySelection::Commit(id) => {
                gitcomet_state::model::CommitMultiSelection::default()
                    .select(
                        id.clone(),
                        gitcomet_state::msg::CommitSelectMode::Single,
                        None,
                        None,
                        0,
                    )
                    .0
            }
            _ => Default::default(),
        };
        self.note_history_selection_with_members(
            repo_id,
            selection,
            super::PendingHistoryMembers::Commits(multi_selection),
        )
    }

    fn note_history_selection_with_members(
        &mut self,
        repo_id: RepoId,
        selection: super::HistoryPrimarySelection,
        multi_selection: super::PendingHistoryMembers,
    ) -> u64 {
        self.pending_commit_step = None;
        static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let request_id = NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.active_repo_id() == Some(repo_id) {
            self.cancel_history_scroll_reveal();
            self.pending_history_selections
                .push_back(super::PendingHistorySelection {
                    request_id,
                    selection,
                    multi_selection,
                });
        }
        request_id
    }

    /// Dispatches the same modifier-aware selection for both row renderers.
    /// Prediction uses the reducer's rules, including the focus after a toggle.
    pub(in crate::view) fn select_history_commit(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        mode: gitcomet_state::msg::CommitSelectMode,
        clicked_index: Option<usize>,
    ) {
        use gitcomet_state::msg::CommitSelectMode;
        let projection = self
            .indexed
            .presentation
            .as_ref()
            .filter(|shown| shown.key.repo_id == repo_id)
            .map(|shown| shown.graph.projection.clone());
        let Some(repo) = self.active_repo().filter(|repo| repo.id == repo_id) else {
            return;
        };
        let pending = self.pending_history_selections.back();
        let previous_anchor = pending.map_or(
            repo.history_state.multi_selection.anchor.as_ref(),
            |pending| pending.multi_selection.anchor(),
        );
        let clicked_index = if projection.is_some() {
            None
        } else {
            clicked_index
        };
        let visible_order = (mode == CommitSelectMode::Range && projection.is_none())
            .then(|| self.visible_commit_ids_for_repo(repo_id))
            .flatten();
        let (multi, focus) = if mode == CommitSelectMode::Range
            && let Some(projection) = projection.as_ref()
            && let Some(clicked) = projection.position(commit_id.as_ref())
        {
            let anchor = previous_anchor
                .and_then(|id| projection.position(id.as_ref()))
                .unwrap_or(clicked);
            let first = anchor.min(clicked);
            (
                super::PendingHistoryMembers::IndexedRange {
                    projection: projection.clone(),
                    rows: first..=anchor.max(clicked),
                    anchor: previous_anchor.cloned().or_else(|| Some(commit_id.clone())),
                    anchor_index: anchor - first,
                    log_rev: repo.history_state.log_rev,
                },
                Some(commit_id.clone()),
            )
        } else {
            let previous = match mode {
                CommitSelectMode::Single => Default::default(),
                CommitSelectMode::Toggle => self.seeded_history_members(repo),
                CommitSelectMode::Range | CommitSelectMode::PreserveIfSelected => pending
                    .map_or_else(
                        || repo.history_state.multi_selection.clone(),
                        |pending| pending.multi_selection.materialize(),
                    ),
            };
            let (multi, focus) = previous.select(
                commit_id.clone(),
                mode,
                clicked_index,
                visible_order.clone(),
                repo.history_state.log_rev,
            );
            (super::PendingHistoryMembers::Commits(multi), focus)
        };
        let selection = focus
            .map(super::HistoryPrimarySelection::Commit)
            .unwrap_or(super::HistoryPrimarySelection::WorkingTree);
        let request_id = Some(self.note_history_selection_with_members(repo_id, selection, multi));
        if let Some(projection) = projection {
            self.store.dispatch(Msg::IndexedHistory(
                gitcomet_state::indexed_history::IndexedHistoryMsg::Select {
                    request_id,
                    repo_id,
                    commit_id,
                    mode,
                    projection,
                },
            ));
        } else if mode == CommitSelectMode::Single {
            self.store.dispatch(Msg::SelectCommit {
                request_id,
                repo_id,
                commit_id,
            });
        } else {
            self.store.dispatch(Msg::SelectCommitMulti {
                request_id,
                repo_id,
                commit_id,
                mode,
                clicked_index,
                visible_order,
            });
        }
    }

    pub(in crate::view) fn toggle_history_working_tree(
        &mut self,
        repo_id: RepoId,
        tree: SelectedWorkingTree,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo().filter(|repo| repo.id == repo_id) else {
            return;
        };
        let members = self
            .seeded_history_members(repo)
            .toggle_working_tree(tree.clone());
        let focus = match self.pending_history_selections.back() {
            Some(pending) => match &pending.selection {
                super::HistoryPrimarySelection::Commit(commit_id) => Some(commit_id.clone()),
                super::HistoryPrimarySelection::WorkingTree
                | super::HistoryPrimarySelection::Worktree(_) => None,
            },
            None => repo.history_state.selected_commit.clone(),
        }
        .filter(|commit_id| members.contains(commit_id))
        .or_else(|| members.commits.last().cloned());
        let selection = focus
            .map(super::HistoryPrimarySelection::Commit)
            .unwrap_or(super::HistoryPrimarySelection::WorkingTree);
        self.cancel_history_find_navigation();
        let request_id = self.note_history_selection_with_members(
            repo_id,
            selection,
            super::PendingHistoryMembers::Commits(members),
        );
        self.store.dispatch(Msg::ToggleHistoryWorkingTree {
            request_id: Some(request_id),
            repo_id,
            tree,
        });
        cx.notify();
    }

    fn seeded_history_members(
        &self,
        repo: &RepoState,
    ) -> gitcomet_state::model::CommitMultiSelection {
        match self.pending_history_selections.back() {
            Some(pending) => {
                let members = pending.multi_selection.materialize();
                let shown = members.shown_working_tree(DefaultRowState {
                    other_row_selected: !matches!(
                        pending.selection,
                        super::HistoryPrimarySelection::WorkingTree
                    ),
                    uncommitted_row_listed: repo.shows_uncommitted_changes_row(),
                });
                members.seeded(shown)
            }
            None => repo
                .history_state
                .multi_selection
                .clone()
                .seeded(repo.shown_working_tree_selection()),
        }
    }

    pub(super) fn history_navigation_selection(
        &self,
        repo: &RepoState,
    ) -> Option<super::HistoryPrimarySelection> {
        match self.pending_history_selections.back() {
            Some(pending) => match &pending.selection {
                super::HistoryPrimarySelection::WorkingTree
                    if !repo.shows_uncommitted_changes_row() =>
                {
                    repo.head_commit_id()
                        .map(super::HistoryPrimarySelection::Commit)
                }
                selection => Some(selection.clone()),
            },
            None => super::history_primary_selection(repo),
        }
    }

    fn history_column_headers(&mut self, cx: &mut gpui::Context<Self>) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let scaled_px = ui_scale::scaler(self.ui_scale_percent);
        let ui_scale =
            ui_scale::UiScale::from_percent(self.ui_scale_percent).with_appearance(theme.metrics);
        let icon_muted = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.72 } else { 0.82 },
        );
        let (show_graph, show_author, show_date, show_sha) = self.history_visible_columns();
        let inline_refs = self.displayed_branch_names() == HistoryBranchNamesMode::Inline;
        let col_branch = self.history_ref_column_width();
        let compact_scope = inline_refs && show_graph;
        let scope_label_visible = !compact_scope || self.history_graph_width() >= scaled_px(60.0);
        let col_author = self.history_col_author;
        let col_date = self.history_col_date;
        let col_sha = self.history_col_sha;
        let handle_w = scaled_px(HISTORY_COL_HANDLE_PX);
        let handle_half = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
        let cell_pad = handle_half;
        let scope = self
            .active_repo()
            .map(|repo| repo.history_state.history_scope)
            .unwrap_or_default();
        let history_mode_label = crate::view::history_mode::history_mode_label(scope);
        let history_focus_label: Option<String> = self
            .active_repo()
            .and_then(crate::view::history_focus::history_focus_label);
        let (scope_label, scope_tooltip): (SharedString, SharedString) = match &history_focus_label
        {
            Some(focused_on) => (
                format!("Focus: {focused_on}").into(),
                format!("Focused on {focused_on} · History mode: {history_mode_label}").into(),
            ),
            None => (
                history_mode_label.into(),
                format!("History mode: {history_mode_label}").into(),
            ),
        };
        let scope_repo_id = self.active_repo_id();
        let index_error = self
            .active_repo()
            .is_some_and(|repo| repo.history_state.indexed.error.is_some());
        let message_label: Option<SharedString> = if index_error {
            Some("Full history unavailable · retry".into())
        } else if self.loading.status_visible(cx.background_executor().now()) {
            Some(
                self.active_repo()
                    .filter(|repo| repo.history_state.indexed.loading)
                    .and_then(|repo| repo.history_state.indexed.progress.as_ref())
                    .map(|progress| format!("Loading history · {} commits found", progress.matched))
                    .unwrap_or_else(|| "Loading history…".to_owned())
                    .into(),
            )
        } else {
            self.indexed
                .presentation
                .as_ref()
                .map(|shown| format!("{} commits", shown.graph.projection.len()).into())
        };

        let scope_invoker: SharedString = "history_mode_header".into();
        let scope_anchor_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let scope_anchor_bounds_for_prepaint = Rc::clone(&scope_anchor_bounds);
        let scope_anchor_bounds_for_click = Rc::clone(&scope_anchor_bounds);
        let scope_active =
            self.active_context_menu_invoker.as_deref() == Some(scope_invoker.as_ref());
        let (author_label, author_tooltip) = author_filter_header(self.active_repo());
        let author_invoker: SharedString = "history_author_filter_header".into();
        let author_anchor_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let author_anchor_bounds_for_prepaint = Rc::clone(&author_anchor_bounds);
        let author_anchor_bounds_for_click = Rc::clone(&author_anchor_bounds);
        let author_filter_active = self
            .active_repo()
            .is_some_and(|r| r.history_state.history_author_filter.is_some());
        let author_active =
            self.active_context_menu_invoker.as_deref() == Some(author_invoker.as_ref());
        let header_chip = InteractionStyle::header(theme).dim_when_disabled(true);
        let chip_state = InteractionState::default().disabled(scope_repo_id.is_none());
        let scope_chip_state = chip_state.open(scope_active);
        let author_chip_state = chip_state.open(author_active);
        let chip_reason = scope_repo_id
            .is_none()
            .then_some(SharedString::from(OPEN_REPO_REASON));

        let ui_scale_percent = self.ui_scale_percent;
        let active_col_resize = self.history_col_resize;
        let resize_handle = |id: &'static str, handle: HistoryColResizeHandle| {
            let dragging = active_col_resize.is_some_and(|state| state.handle == handle);
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .group(id)
                .absolute()
                .w(handle_w)
                .top_0()
                .bottom_0()
                .cursor(CursorStyle::ResizeLeftRight)
                .child(components::resize_grip(
                    theme,
                    ui_scale_percent,
                    id,
                    components::ResizeGripAxis::Vertical,
                    dragging,
                    Some(theme.colors.stroke.subtle),
                ))
                .on_resize_drag(handle)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        crate::press_gesture::claim_press(cx);
                        crate::text_selection_owner::preserve(cx);
                        let available_width = this.history_content_width;
                        let drag_layout = super::HistoryColumnDragLayout {
                            show_graph: this.history_show_graph,
                            show_author: this.history_show_author,
                            show_date: this.history_show_date,
                            show_sha: this.history_show_sha,
                            branch_w: this.history_ref_column_width(),
                            graph_w: this.history_graph_width(),
                            author_w: this.history_col_author,
                            date_w: this.history_col_date,
                            sha_w: this.history_col_sha,
                        };
                        this.history_col_resize = Some(super::history_column_resize_state(
                            handle,
                            e.position.x,
                            available_width,
                            drag_layout,
                            this.ui_scale(),
                        ));
                        cx.notify();
                    }),
                )
                .on_drag_move(cx.listener(
                    move |this, e: &gpui::DragMoveEvent<HistoryColResizeHandle>, _w, cx| {
                        let Some(mut state) = this.history_col_resize else {
                            return;
                        };
                        if state.handle != *e.drag(cx) {
                            return;
                        }

                        let available_width = this.history_content_width;
                        let next = super::history_column_drag_clamped_width_for_state(
                            &mut state,
                            e.event.position.x,
                            available_width,
                            this.ui_scale_percent,
                        );
                        let width = this.history_column_width_mut(state.handle);
                        let changed = *width != next;
                        if changed {
                            *width = next;
                            this.sync_history_column_design_widths_from_pixels();
                        }
                        this.history_col_resize = Some(state);
                        if changed {
                            cx.notify();
                        }
                    },
                ))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.history_col_resize = None;
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.history_col_resize = None;
                        cx.notify();
                    }),
                )
        };

        let scope_control = div()
            .min_w(px(0.0))
            .max_w_full()
            .when(compact_scope, |d| d.w_full())
            .on_children_prepainted(move |children_bounds, _w, _cx| {
                if let Some(bounds) = children_bounds.first() {
                    *scope_anchor_bounds_for_prepaint.borrow_mut() = Some(*bounds);
                }
            })
            .child(
                div()
                    .id("history_mode_header")
                    .debug_selector(|| "history_mode_header".to_string())
                    .flex()
                    .min_w(px(0.0))
                    .max_w_full()
                    .when(compact_scope, |d| d.w_full())
                    .items_center()
                    .when(scope_label_visible, |d| d.gap_1())
                    .px_1()
                    .h(ui_scale.row_height(
                        HISTORY_HEADER_CHIP_HEIGHT_PX,
                        HISTORY_HEADER_CHIP_COMFORTABLE_HEIGHT_PX,
                    ))
                    .line_height(scaled_px(HISTORY_HEADER_CHIP_HEIGHT_PX))
                    .rounded(px(theme.radii.row))
                    .text_color(
                        header_chip.color(theme.colors.foreground.secondary, scope_chip_state),
                    )
                    .tab_index(0)
                    .control_interaction_with_help(
                        theme,
                        header_chip.clone(),
                        scope_chip_state,
                        chip_reason.clone(),
                        Some((scope_tooltip, Vec::new())),
                    )
                    .when(scope_label_visible, |d| {
                        d.child(
                            div()
                                .min_w(px(0.0))
                                .line_clamp(1)
                                .whitespace_nowrap()
                                .child(scope_label.clone()),
                        )
                    })
                    .child(svg_icon(
                        "icons/chevron_down.svg",
                        header_chip.color(icon_muted, scope_chip_state),
                        scaled_px(12.0),
                    ))
                    .when_some(scope_repo_id, |this, repo_id| {
                        let scope_invoker = scope_invoker.clone();
                        let scope_anchor_bounds_for_click =
                            Rc::clone(&scope_anchor_bounds_for_click);
                        this.on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(move |this, e: &ClickEvent, window, cx| {
                                let request = (PopoverKind::HistoryBranchFilter { repo_id })
                                    .invoked_by(scope_invoker.clone());
                                if let Some(bounds) = *scope_anchor_bounds_for_click.borrow() {
                                    this.open_popover_for_bounds(request, bounds, window, cx);
                                } else {
                                    this.open_popover_at(request, e.position(), window, cx);
                                }
                            }),
                        )
                    }),
            );
        let (ref_control, graph_control, message_control) = if !inline_refs {
            (Some(scope_control), None, None)
        } else if show_graph {
            (None, Some(scope_control), None)
        } else {
            (None, None, Some(scope_control))
        };
        let find_open = self.history_find_is_open();
        let (find_tooltip, find_keys) =
            components::quick_search_toggle_tooltip("Find commits", find_open);
        let chip_height = ui_scale.row_height(
            HISTORY_HEADER_CHIP_HEIGHT_PX,
            HISTORY_HEADER_CHIP_COMFORTABLE_HEIGHT_PX,
        );
        let find_toggle = components::quick_search_toggle(
            "history_find_toggle",
            find_open,
            scaled_px(13.0),
            theme,
        )
        .borderless()
        .disabled_when(scope_repo_id.is_none(), OPEN_REPO_REASON)
        .tooltip_keyed(find_tooltip, find_keys)
        .on_click_handler(
            theme,
            ui_scale,
            cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_history_find(window, cx)),
        )
        .w(chip_height)
        .h(chip_height);

        let mut header = div()
            .relative()
            .flex()
            .h(ui_scale.row_height(
                HISTORY_HEADER_HEIGHT_PX,
                HISTORY_HEADER_COMFORTABLE_HEIGHT_PX,
            ))
            .w_full()
            .items_center()
            .px_2()
            .text_size(theme.ui_text(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.colors.foreground.secondary)
            .when_some(ref_control, |header, control| header.child(
                div()
                    .debug_selector(|| "history_ref_header_cell".to_string())
                    .w(col_branch)
                    .flex_none()
                    .flex()
                    .items_center()
                    .min_w(px(0.0))
                    .px(cell_pad)
                    .overflow_hidden()
                    .child(control),
            ))
            .when(show_graph, |header| {
                // The graph column explains itself; a header label only adds noise.
                header.child(
                    div()
                        .debug_selector(|| "history_graph_header_cell".to_string())
                        .w(self.history_graph_width())
                        .flex_none()
                        .px(cell_pad)
                        .overflow_hidden()
                        .children(graph_control),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .px(cell_pad)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .debug_selector(|| "history_message_header_cell".to_string())
                    .items_center()
                    .when_some(message_control, |cell, control| cell.gap_2().child(control))
                    .child(div().flex_none().child("MESSAGE"))
                    .when_some(message_label, |cell, label| cell.child(
                        div()
                            .flex_1().min_w(px(0.0)).line_clamp(1).whitespace_nowrap()
                            .font_weight(FontWeight::NORMAL)
                            .id("history_index_status")
                            .child(format!(" · {label}"))
                            .when(index_error, |label| label.control_interaction(components::InteractionStyle::link(theme), components::InteractionState::default()).on_activate(false, components::ControlActivation::Action, cx.listener(move |this, _, _, _| {
                                if let Some(repo_id) = scope_repo_id { this.store.dispatch(Msg::IndexedHistory(gitcomet_state::indexed_history::IndexedHistoryMsg::Retry { repo_id })); }
                            }))),
                    ))
                    .child(div().flex_none().ml_auto().pl_1().child(find_toggle)),
            )
            .when(show_author, |header| {
                header.child(
                    div()
                        .debug_selector(|| "history_author_header_cell".to_string())
                        .w(col_author)
                        .flex_none()
                        .flex()
                        .items_center()
                        // Clear the column resize handle straddling the left
                        // boundary so the label never sits under it.
                        .pl(handle_half + cell_pad)
                        .pr(cell_pad)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(
                            // Shrinks, so a long author keeps the chevron.
                            div()
                                .min_w(px(0.0))
                                .on_children_prepainted(move |children_bounds, _w, _cx| {
                                    if let Some(bounds) = children_bounds.first() {
                                        *author_anchor_bounds_for_prepaint.borrow_mut() =
                                            Some(*bounds);
                                    }
                                })
                                .child(
                                    div()
                                        .id("history_author_filter_header")
                                        .debug_selector(|| {
                                            "history_author_filter_header".to_string()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_1()
                                        .h(ui_scale.row_height(
                                            HISTORY_HEADER_CHIP_HEIGHT_PX,
                                            HISTORY_HEADER_CHIP_COMFORTABLE_HEIGHT_PX,
                                        ))
                                        .line_height(scaled_px(HISTORY_HEADER_CHIP_HEIGHT_PX))
                                        .rounded(px(theme.radii.row))
                                        .tab_index(0)
                                        .control_interaction_with_help(
                                            theme,
                                            header_chip.clone(),
                                            author_chip_state,
                                            chip_reason,
                                            Some((author_tooltip, Vec::new())),
                                        )
                                        .child(
                                            div()
                                                .debug_selector({
                                                    let label = author_label.clone();
                                                    move || format!("history_author_filter_label:{label}")
                                                })
                                                .min_w(px(0.0))
                                                .truncate()
                                                .when(author_filter_active, |d| {
                                                    d.text_color(header_chip.color(theme.colors.accent.foreground, author_chip_state))
                                                })
                                                .when(!author_filter_active, |d| {
                                                    d.text_color(header_chip.color(
                                                        theme.colors.foreground.secondary,
                                                        author_chip_state,
                                                    ))
                                                })
                                                .child(author_label.clone()),
                                        )
                                        .child(svg_icon(
                                            "icons/chevron_down.svg",
                                            header_chip.color(icon_muted, author_chip_state),
                                            scaled_px(12.0),
                                        ))
                                        .when_some(scope_repo_id, |this, repo_id| {
                                            let author_invoker = author_invoker.clone();
                                            let author_anchor_bounds_for_click =
                                                Rc::clone(&author_anchor_bounds_for_click);
                                            this.on_activate(false, controls::ControlActivation::Action, cx.listener(
                                                move |this, e: &ClickEvent, window, cx| {
                                                    let request = (PopoverKind::HistoryAuthorFilter { repo_id })
                                                        .invoked_by(author_invoker.clone());
                                                    if let Some(bounds) =
                                                        *author_anchor_bounds_for_click.borrow()
                                                    {
                                                        this.open_popover_for_bounds(
                                                            request,
                                                            bounds,
                                                            window,
                                                            cx,
                                                        );
                                                    } else {
                                                        this.open_popover_at(
                                                            request,
                                                            e.position(),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ))
                                        })

                                ),
                        ),
                )
            });

        if show_date {
            header = header.child(
                div()
                    .w(col_date)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(cell_pad)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child("DATE"),
            );
        }

        if show_sha {
            header = header.child(
                div()
                    .w(col_sha)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(cell_pad)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child("SHA"),
            );
        }

        // Absolute insets resolve against the header's padding box, while the
        // cells start one `.px_2()` (0.5 rem = 8 design px) further in — the
        // same inset the row canvas applies. Without this correction every
        // handle renders 8px off its column boundary (the author handle's
        // hairline used to touch the AUTHOR label).
        let cell_edge_pad = scaled_px(8.0);

        let mut header_with_handles = header.when(!inline_refs, |header| {
            header.child(
                resize_handle("history_col_resize_branch", HistoryColResizeHandle::Branch)
                    .left((cell_edge_pad + col_branch - handle_half).max(px(0.0))),
            )
        });

        if show_graph {
            header_with_handles = header_with_handles.child(
                resize_handle("history_col_resize_graph", HistoryColResizeHandle::Graph).left(
                    (cell_edge_pad + col_branch + self.history_graph_width() - handle_half)
                        .max(px(0.0)),
                ),
            );
        }

        if show_author {
            let right_fixed = col_author
                + if show_date { col_date } else { px(0.0) }
                + if show_sha { col_sha } else { px(0.0) };
            header_with_handles = header_with_handles.child(
                resize_handle("history_col_resize_author", HistoryColResizeHandle::Author)
                    .right((cell_edge_pad + right_fixed - handle_half).max(px(0.0))),
            );
        }

        if show_date {
            let right_fixed = col_date + if show_sha { col_sha } else { px(0.0) };
            header_with_handles = header_with_handles.child(
                resize_handle("history_col_resize_date", HistoryColResizeHandle::Date)
                    .right((cell_edge_pad + right_fixed - handle_half).max(px(0.0))),
            );
        }

        if show_sha {
            header_with_handles = header_with_handles.child(
                resize_handle("history_col_resize_sha", HistoryColResizeHandle::Sha)
                    .right((cell_edge_pad + col_sha - handle_half).max(px(0.0))),
            );
        }

        header_with_handles
    }
}

/// The author header's label and tooltip. An email says so in words only while
/// it is still the user's own, which a remembered one need not be.
fn author_filter_header(repo: Option<&RepoState>) -> (SharedString, SharedString) {
    let filter = repo.and_then(|repo| repo.history_state.history_author_filter.as_ref());
    match filter {
        None => ("Author".into(), "Filter history by author".into()),
        Some(HistoryAuthorFilter::Name(name)) => {
            (name.clone().into(), format!("Author filter: {name}").into())
        }
        Some(HistoryAuthorFilter::Email(email)) => {
            let mine = repo
                .and_then(RepoState::user_email)
                .is_some_and(|user| user.eq_ignore_ascii_case(email));
            let label = if mine { "My commits" } else { email };
            (
                label.to_owned().into(),
                format!("Author filter: {email}").into(),
            )
        }
    }
}

fn notify_observers_after_the_draw(cx: &mut gpui::Context<HistoryView>) {
    let history = cx.weak_entity();
    cx.defer(move |cx| {
        let _ = history.update(cx, |_, cx| cx.notify());
    });
}
