use super::diff_canvas;
use super::diff_text::*;
use super::history_canvas;
use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::interaction_paint::InteractionPaint;
use crate::view::caches::{HistoryListRow, HistoryNodeWorktree, HistoryWorktreeChip};
use palette::IntoColor;

use crate::view::markdown_preview::{
    MarkdownAlertKind, MarkdownChangeHint, MarkdownInlineImage, MarkdownInlineStyle,
    MarkdownPreviewRow, MarkdownPreviewRowKind, MarkdownTextAlign,
};
use crate::view::panes::diff::diff_search::DiffSearchMatcher;
use gitcomet_state::msg::CommitSelectMode;
use rustc_hash::FxHasher;
use smallvec::SmallVec;

impl HistoryView {
    pub(in super::super) fn render_history_table_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        Self::render_history_rows(this, range, None, cx)
    }

    /// `placement` is the indexed viewport's (row height, sub-row offset): rows
    /// then position themselves absolutely instead of each sitting in a wrapper
    /// layout node of its own.
    pub(in crate::view) fn render_history_rows(
        this: &mut Self,
        range: Range<usize>,
        placement: Option<(f64, f64)>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        this.sync_history_loading_rows(range.clone(), cx);
        let range_start = range.start;
        let row_top = move |list_ix: usize| {
            placement.map(|(height, within)| {
                px(((list_ix - range_start) as f64 * height - within) as f32)
            })
        };
        this.clear_history_row_hover_if_scrolled(cx);
        let (_, worktree_counts) = this.ensure_history_worktree_summary_cache();
        let indexed = this.indexed.presentation.is_some();
        let indexed_window = this.indexed.window.clone();
        let graph_start = indexed_window.as_ref().map_or(0, |window| window.start);
        let plan = if indexed {
            this.indexed.plan.clone()
        } else {
            this.ensure_history_list_plan()
        };
        let stash_ids = this.ensure_history_stash_ids_cache();
        let worktree_cache = this.ensure_history_worktree_chips_cache();
        // One lane keeps full colour; the rest wash out. Resolved once here rather
        // than per row -- it is a scan of the page behind a memo.
        let selected_lane = this.history_selected_lane(plan.show_working_tree_summary_row());
        let find_query = this.history_find_query().cloned();

        let Some(repo) = this.active_repo() else {
            return Vec::new();
        };
        let primary_selection =
            super::history_primary_selection(repo, plan.show_working_tree_summary_row());
        let show_graph_color_marker =
            history_scope_shows_graph_color_marker(repo.history_state.history_scope);

        let theme = AppTheme::current(cx);
        let graph_fade_opacity = if this.history_show_graph_gradient {
            theme.graph_fade_opacity
        } else {
            0.0
        };
        let col_branch = this.history_ref_column_width();
        let branch_names = this.history_branch_names;
        let col_graph = this.history_col_graph;
        let col_author = this.history_col_author;
        let col_date = this.history_col_date;
        let col_sha = this.history_col_sha;
        let ui_scale = this.ui_scale();
        let (show_graph, show_author, show_date, show_sha) = this.history_visible_columns();
        let display_key = HistoryDisplayKey::new(
            this.date_time_format,
            this.timezone,
            this.show_timezone,
            this.history_relative_dates,
        );

        let cache = if indexed {
            indexed_window.as_ref().map(|window| &window.cache)
        } else {
            this.history_cache.as_ref()
        }
        .filter(|cache| cache.base.request.repo_id == repo.id);
        let worktree_node_color_ix =
            history_worktree_node_color_ix(cache.map(|cache| cache.base.graph_rows.as_ref()));
        if let Some(cache) = cache {
            publish_history_branch_lanes(repo, &cache.base, graph_start, cx);
        }

        let worktree_dirty = if indexed {
            Some(this.indexed.worktrees.clone())
        } else {
            match &repo.worktree_dirty {
                Loadable::Ready(dirty) => Some(Arc::clone(dirty)),
                _ => None,
            }
        };
        range
            .map(|list_ix| {
                (|| {
                    let row = plan.row_at(list_ix)?;
                    if let HistoryListRow::WorktreeUncommitted {
                        visible_ix,
                        worktree_ix,
                    } = row
                    {
                        let cache = cache?;
                        let summary = worktree_dirty.as_ref()?.get(worktree_ix)?;
                        let selected = matches!(
                            &primary_selection,
                            Some(super::HistoryPrimarySelection::Worktree(path))
                                if path == &summary.path
                        );
                        // The row shows the lanes of the commit it sits on top of,
                        // so it needs that row's paint data.
                        let graph_ix = visible_ix.checked_sub(graph_start)?;
                        let graph_row = cache.base.graph_rows.get(graph_ix)?;
                        // Whatever sits directly above draws a connector down into
                        // this row; carry it through so the lane is not broken.
                        let connect_from_top_col =
                        super::history_graph_paint::worktree_band_connect_from_top_col_in_window(
                            &plan,
                            cache.base.graph_rows.as_ref(),
                            worktree_dirty
                                .as_ref()
                                .map_or(&[][..], |dirty| dirty.as_slice()),
                            list_ix,
                            graph_start,
                        );
                        return Some(worktree_uncommitted_history_row(
                            theme,
                            ui_scale,
                            row_top(list_ix),
                            col_branch,
                            col_graph,
                            col_author,
                            col_date,
                            col_sha,
                            show_graph,
                            show_author,
                            show_date,
                            show_sha,
                            graph_row,
                            graph_ix,
                            connect_from_top_col,
                            plan.show_working_tree_summary_row(),
                            selected_lane,
                            show_graph_color_marker,
                            graph_fade_opacity,
                            repo.id,
                            list_ix,
                            selected,
                            find_query.is_some() && !selected,
                            (summary.added, summary.modified, summary.deleted),
                            summary,
                            cx,
                        ));
                    }

                    if matches!(row, HistoryListRow::WorkingTreeSummary) {
                        let selected = matches!(
                            &primary_selection,
                            Some(super::HistoryPrimarySelection::WorkingTree)
                        );
                        return Some(working_tree_summary_history_row(
                            theme,
                            ui_scale,
                            row_top(list_ix),
                            col_branch,
                            col_graph,
                            col_author,
                            col_date,
                            col_sha,
                            show_graph,
                            show_author,
                            show_date,
                            show_sha,
                            worktree_node_color_ix,
                            selected_lane,
                            show_graph_color_marker,
                            graph_fade_opacity,
                            repo.id,
                            selected,
                            find_query.is_some() && !selected,
                            worktree_counts,
                            cx,
                        ));
                    }

                    let HistoryListRow::Commit { visible_ix } = row else {
                        return None;
                    };

                    let cache = cache?;
                    let page = &cache.page;

                    let graph_ix = visible_ix.checked_sub(graph_start)?;
                    let commit_ix = cache.base.visible_indices.get(graph_ix)?;
                    let commit = page.commits.get(commit_ix)?;
                    cache.base.graph_rows.get(graph_ix)?;
                    let base_row_vm = cache.base.row_vms.get(graph_ix)?;
                    let decoration_row_vm = cache.decorations.row_vms.get(graph_ix)?;
                    // A synthetic row above connects down into this commit, so this
                    // row draws the matching stub upwards even when its lane is born
                    // here. Same resolution the bands use, so the two never disagree
                    // about where the stub lands.
                    let connect_from_top_col =
                        super::history_graph_paint::worktree_band_connect_from_top_col_in_window(
                            &plan,
                            cache.base.graph_rows.as_ref(),
                            worktree_dirty
                                .as_ref()
                                .map_or(&[][..], |dirty| dirty.as_slice()),
                            list_ix,
                            graph_start,
                        );
                    let selected = matches!(
                        &primary_selection,
                        Some(super::HistoryPrimarySelection::Commit(commit_id))
                            if commit_id == &commit.id
                    ) || repo.history_state.multi_selection.is_multi()
                        && repo.history_state.selection_contains(&commit.id);
                    let selected_branch = this.selected_branch_for_history_row(repo.id, selected);
                    let is_stash_node = base_row_vm.is_stash
                        || stash_ids
                            .as_ref()
                            .is_some_and(|ids| ids.contains(&commit.id));
                    let when = base_row_vm.when.resolve(display_key);
                    let short_sha = base_row_vm.short_sha.resolve();

                    let lane_branch_name = if indexed {
                        indexed_window
                            .as_ref()?
                            .labels
                            .get(graph_ix)
                            .cloned()
                            .flatten()
                    } else {
                        decoration_row_vm
                            .lane_branch
                            .and_then(|ix| cache.decorations.branch_names.get(usize::from(ix)))
                            .cloned()
                    };

                    if indexed_window.as_ref().is_some_and(|window| {
                        !window.loaded.get(graph_ix).copied().unwrap_or(false)
                    }) {
                        return None;
                    }
                    let worktree_chips = worktree_cache
                        .as_ref()
                        .map(|worktrees| {
                            crate::view::caches::history_commit_worktree_chips(
                                &worktrees.chips,
                                &commit.id,
                                worktree_dirty
                                    .as_deref()
                                    .map_or(&[], |dirty| dirty.as_slice()),
                            )
                        })
                        .unwrap_or_default();
                    let node_worktrees = worktree_cache
                        .as_ref()
                        .and_then(|worktrees| worktrees.nodes.get(&commit.id))
                        .cloned()
                        .unwrap_or_default();
                    let (find_dimmed, find_highlights) =
                        crate::view::panes::history::find::history_find_row_marks(
                            find_query.as_ref(),
                            commit,
                            selected,
                            base_row_vm.summary.as_ref(),
                            base_row_vm.author.as_ref(),
                            short_sha.as_ref(),
                        );
                    Some(history_table_row(
                        theme,
                        ui_scale,
                        row_top(list_ix),
                        branch_names,
                        col_branch,
                        col_graph,
                        col_author,
                        col_date,
                        col_sha,
                        show_graph,
                        show_author,
                        show_date,
                        show_sha,
                        show_graph_color_marker,
                        graph_fade_opacity,
                        list_ix,
                        repo.id,
                        commit,
                        Arc::clone(&cache.base.graph_rows),
                        graph_ix,
                        connect_from_top_col,
                        plan.show_working_tree_summary_row(),
                        Arc::clone(&decoration_row_vm.tag_names),
                        Arc::clone(&decoration_row_vm.branch_chips),
                        Arc::clone(&decoration_row_vm.ref_items),
                        selected_branch,
                        selected_lane,
                        lane_branch_name,
                        base_row_vm.author.clone(),
                        base_row_vm.author_run_interior,
                        base_row_vm.summary.clone(),
                        when,
                        short_sha,
                        selected,
                        base_row_vm.is_head,
                        is_stash_node,
                        find_dimmed,
                        find_highlights,
                        this.active_context_menu_invoker.as_ref(),
                        this.history_row(repo, commit, cx),
                        worktree_chips,
                        node_worktrees,
                        comparison_mark_label(repo, &commit.id),
                        cx,
                    ))
                })()
                .unwrap_or_else(|| this.history_loading_row(list_ix, row_top(list_ix), cx))
            })
            .collect()
    }
    fn history_loading_row(
        &self,
        list_ix: usize,
        row_top: Option<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let height = history_row_height(self.ui_scale());
        let Some(shown) = self.indexed.presentation.as_ref() else {
            return place_history_row(div().h(height), row_top).into_any_element();
        };
        let raw = self.indexed.plan.row_at(list_ix).and_then(|row| match row {
            HistoryListRow::Commit { visible_ix }
            | HistoryListRow::WorktreeUncommitted { visible_ix, .. } => {
                shown.graph.projection.raw_position(visible_ix)
            }
            _ => None,
        });
        let block = raw.map(|row| {
            row / gitcomet_core::history_index::HISTORY_BLOCK_SIZE
                * gitcomet_core::history_index::HISTORY_BLOCK_SIZE
        });
        let failed = block.is_some_and(|block| {
            self.active_repo()
                .is_some_and(|repo| repo.history_state.indexed.range_errors.contains_key(&block))
        });
        let repo_id = shown.key.repo_id;
        let snapshot = shown.graph.projection.index.snapshot.clone();
        if !failed {
            return if self
                .loading
                .skeleton_visible(list_ix, cx.background_executor().now())
            {
                self.history_skeleton_row(list_ix, row_top, cx)
                    .into_any_element()
            } else {
                place_history_row(
                    div().id(("history_loading", list_ix)).h(height).w_full(),
                    row_top,
                )
                .into_any_element()
            };
        }
        let row = div()
            .id(("history_loading", list_ix))
            .debug_selector(move || format!("history_loading_error_{list_ix}"))
            .h(height)
            .w_full()
            .flex()
            .items_center()
            .px_3()
            .text_color(theme.colors.foreground.secondary)
            .child("Could not load commits. Click to retry.")
            .when(failed, |row| {
                row.control_interaction(
                    controls::InteractionStyle::new(theme),
                    controls::InteractionState::default(),
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Composite,
                    cx.listener(move |this, _, _, _| {
                        this.retry_indexed_window(repo_id, snapshot.clone(), block);
                    }),
                )
            });
        place_history_row(row, row_top).into_any_element()
    }

    pub(in crate::view) fn history_skeleton_row(
        &self,
        list_ix: usize,
        row_top: Option<Pixels>,
        cx: &App,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = self.ui_scale();
        let (graph, author, date, sha) = self.history_visible_columns();
        let pad = scale.px(HISTORY_COL_HANDLE_PX / 2.0);
        let message_pad = scale.px(history_message_text_left_px(
            self.active_repo().is_some_and(|repo| {
                history_scope_shows_graph_color_marker(repo.history_state.history_scope)
            }),
        ));
        let bar = |width: Pixels| {
            components::skeleton(theme)
                .h(scale.px(8.0))
                .w(width)
                .max_w_full()
        };
        let cell = |width: Pixels, content_width: f32| {
            div()
                .w(width)
                .flex_none()
                .px(pad)
                .overflow_hidden()
                .child(bar(scale.px(content_width)))
        };
        let row = div()
            .id(("history_skeleton", list_ix))
            .debug_selector(move || format!("history_skeleton_{list_ix}"))
            .h(history_row_height(scale))
            .w_full()
            .flex()
            .items_center()
            .px_2()
            .child(div().w(self.history_ref_column_width()).flex_none())
            .when(graph, |row| {
                row.child(div().w(self.history_col_graph).flex_none())
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pl(message_pad)
                    .pr(pad)
                    .overflow_hidden()
                    .child(bar(scale.px(220.0))),
            )
            .when(author, |row| row.child(cell(self.history_col_author, 80.0)))
            .when(date, |row| row.child(cell(self.history_col_date, 64.0)))
            .when(sha, |row| row.child(cell(self.history_col_sha, 48.0)));
        place_history_row(row, row_top).into_any_element()
    }
}

/// Rows in the indexed viewport position themselves; a wrapper node per row
/// would double the list's layout work.
fn place_history_row<E: Styled>(row: E, top: Option<Pixels>) -> E {
    match top {
        Some(top) => row.absolute().left_0().w_full().top(top),
        None => row,
    }
}

const HISTORY_ROW_HEIGHT_PX: f32 = 28.0;
/// The branch chips' icon size, which the worktree chips in the log share.
const HISTORY_WORKTREE_CHIP_ICON_PX: f32 = 11.0;
/// The branch chips' text, the log's base size scaled down.
const HISTORY_CHIP_TEXT_SCALE: f32 = 0.78;

/// A worktree chip in the log takes the branch chips' style: lane border and
/// icon, solid surface, and the label faded like the row's commit message.
fn history_lane_chip_style(
    theme: AppTheme,
    lane: gpui::Rgba,
    related_to_selection: Option<bool>,
) -> super::sidebar::LaneChipStyle {
    super::sidebar::LaneChipStyle {
        lane,
        label: history_canvas::selection_related_summary_color(theme, related_to_selection),
        text_size: theme.ui_text(14.0 * HISTORY_CHIP_TEXT_SCALE),
    }
}

/// Shares each branch tip's lane colour with the sidebar. Deferred: a global
/// set mid-render would not reach the sidebar's observer.
fn publish_history_branch_lanes(
    repo: &RepoState,
    base: &crate::view::caches::HistoryBaseCache,
    graph_start: usize,
    cx: &mut gpui::Context<HistoryView>,
) {
    let lane_of = |target: &CommitId| {
        let visible_ix = *base.visible_ix_by_commit.get(target)?;
        let row = base.graph_rows.get(visible_ix.checked_sub(graph_start)?)?;
        Some(row.node_color_ix)
    };
    let mut lanes = rustc_hash::FxHashMap::default();
    if let Loadable::Ready(branches) = &repo.branches {
        for branch in branches.iter() {
            if let Some(lane) = lane_of(&branch.target) {
                lanes.insert(branch.name.clone(), lane);
            }
        }
    }
    if let Loadable::Ready(remotes) = &repo.remote_branches {
        for remote in remotes.iter() {
            if let Some(lane) = lane_of(&remote.target) {
                lanes.insert(format!("{}/{}", remote.remote, remote.name), lane);
            }
        }
    }
    let next = crate::view::caches::HistoryBranchLanes {
        repo_id: Some(repo.id),
        lanes: Arc::new(lanes),
    };
    let unchanged = cx
        .try_global::<crate::view::caches::HistoryBranchLanes>()
        .is_some_and(|current| *current == next);
    if !unchanged {
        cx.defer(move |cx| cx.set_global(next));
    }
}
/// Widest a worktree row's badge may grow before its branch label truncates.
/// Matches the sidebar's branch-row worktree pill.
const HISTORY_WORKTREE_BADGE_MAX_W_PX: f32 = 200.0;

fn history_worktree_node_color_ix(
    graph_rows: Option<&[history_graph::GraphRow]>,
) -> history_graph::LaneColorIx {
    graph_rows
        .and_then(|rows| rows.first())
        .and_then(|row| {
            // Column 0 can be a hole, whose `color_ix` is a real palette index
            // rather than a lane's colour.
            row.lanes_now
                .first()
                .filter(|lane| lane.is_active())
                .map(|lane| lane.color_ix)
        })
        .unwrap_or(0)
}

/// The lane-coloured border down the left edge of a message cell, matching the
/// one the commit rows paint on their canvas.
///
/// Absolutely positioned so the label keeps the same left offset it has on a
/// commit row — a flow child would push the text over by the border's width.
fn history_message_border(ui_scale: ui_scale::UiScale, color: gpui::Rgba) -> impl IntoElement {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(ui_scale.px(HISTORY_MESSAGE_BORDER_W_PX))
        .bg(color)
}

/// Opacity of rows that miss the find bar's query.
const HISTORY_FIND_DIMMED_OPACITY: f32 = 0.35;

pub(in crate::view) fn history_row_height(ui_scale: ui_scale::UiScale) -> Pixels {
    ui_scale.row_height(HISTORY_ROW_HEIGHT_PX, 36.0)
}

/// The comparison mark's label when `commit_id` is the marked commit.
fn comparison_mark_label(repo: &RepoState, commit_id: &CommitId) -> Option<SharedString> {
    repo.navigation
        .comparison_mark
        .as_ref()
        .filter(|mark| &mark.commit_id == commit_id)
        .map(|mark| mark.label.clone().into())
}

fn history_scope_shows_graph_color_marker(scope: gitcomet_core::domain::LogScope) -> bool {
    !matches!(scope, gitcomet_core::domain::LogScope::FirstParent)
}

#[allow(clippy::too_many_arguments)]
fn history_table_row(
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    row_top: Option<Pixels>,
    branch_names: HistoryBranchNamesMode,
    col_branch: Pixels,
    col_graph: Pixels,
    col_author: Pixels,
    col_date: Pixels,
    col_sha: Pixels,
    show_graph: bool,
    show_author: bool,
    show_date: bool,
    show_sha: bool,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    ix: usize,
    repo_id: RepoId,
    commit: &Commit,
    graph_rows: Arc<[history_graph::GraphRow]>,
    graph_row_ix: usize,
    connect_from_top_col: Option<usize>,
    draw_reserved: bool,
    tag_names: Arc<[HistoryTextVm]>,
    branch_chips: Arc<[HistoryBranchChipVm]>,
    ref_items: Arc<[HistoryRefListItem]>,
    selected_branch: Option<SelectedHistoryBranch>,
    // Colour index of the lane the selection sits on; every other lane washes
    // out. A property of the lane, not of this row.
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    // Branch this commit belongs to, shown as a faded badge while the row is
    // hovered. Inherited down the lane, so unlabelled commits have one too.
    lane_branch_name: Option<SharedString>,
    author: HistoryAuthorVm,
    author_run_interior: bool,
    summary: HistoryTextVm,
    when: HistoryTextVm,
    short_sha: HistoryTextVm,
    selected: bool,
    is_head: bool,
    is_stash_node: bool,
    // A known miss while the find bar has a query.
    find_dimmed: bool,
    find_highlights: Option<crate::view::panes::history::find::HistoryFindHighlights>,
    active_context_menu_invoker: Option<&SharedString>,
    row: crate::view::panes::history::annotations::RowAnnotation,
    // Other worktrees that have this commit checked out and no changes.
    worktree_chips: SmallVec<[HistoryWorktreeChip; 1]>,
    node_worktrees: SmallVec<[HistoryNodeWorktree; 1]>,
    comparison_mark: Option<SharedString>,
    cx: &mut gpui::Context<HistoryView>,
) -> AnyElement {
    let crate::view::panes::history::annotations::RowAnnotation {
        annotation,
        mark_menus,
    } = row;
    let context_menu_active = active_context_menu_invoker.is_some_and(|active| {
        history_canvas::history_row_menu_is_open(active, repo_id, commit.id.as_ref())
    });
    let row_state = controls::InteractionState::default()
        .selected(selected, theme.colors.accent.subtle_background)
        .open(context_menu_active);
    let row_style = controls::InteractionStyle::new(theme).resting_background(if is_head {
        with_alpha(theme.colors.accent.foreground, 0.06)
    } else {
        gpui::rgba(0x00000000)
    });
    let row_paint = InteractionPaint::new(row_style, row_state);
    // Where the first worktree chip starts, so the canvas can end the message
    // there. The chips' layer prepaints before the canvas paints.
    let worktree_chips_left = (!worktree_chips.is_empty()).then(Default::default);
    let node_color_ix = graph_rows[graph_row_ix].node_color_ix;
    let node_color = super::history_graph_paint::lane_wash_color(
        theme,
        node_color_ix,
        graph_row_ix,
        selected_lane,
    );
    let chip_style = history_lane_chip_style(
        theme,
        node_color,
        selected_lane.map(|lane| lane.covers(theme, graph_row_ix, node_color_ix)),
    );
    let commit_row = history_canvas::history_commit_row_canvas(
        theme,
        cx.entity(),
        branch_names,
        ix,
        repo_id,
        commit.id.clone(),
        col_branch,
        col_graph,
        col_author,
        col_date,
        col_sha,
        show_graph,
        show_author,
        show_date,
        show_sha,
        show_graph_color_marker,
        graph_fade_opacity,
        is_stash_node,
        selected,
        connect_from_top_col,
        draw_reserved,
        graph_rows,
        graph_row_ix,
        tag_names,
        branch_chips,
        ref_items,
        selected_branch,
        selected_lane,
        lane_branch_name,
        author,
        author_run_interior,
        summary,
        when,
        commit.time,
        short_sha,
        find_highlights,
        active_context_menu_invoker.cloned(),
        row_paint.clone(),
        annotation.clone(),
        comparison_mark,
        node_worktrees,
        worktree_chips_left.clone(),
        mark_menus,
        mark_menus
            .iter()
            .any(Option::is_some)
            .then(|| commit.clone()),
    );

    let commit_id = commit.id.clone();
    let row_height = history_row_height(ui_scale);
    let mut row = div()
        .id((
            gpui::ElementId::from(("history_commit", repo_id.0)),
            SharedString::from(commit.id.0.clone()),
        ))
        .debug_selector(move || format!("history_row_{ix}"))
        .relative()
        .h(row_height)
        .w_full()
        .map(|row| row_paint.apply_with_canvas(row))
        // A find miss fades on top of whatever the annotations asked for.
        .opacity(if find_dimmed {
            annotation.opacity * HISTORY_FIND_DIMMED_OPACITY
        } else {
            annotation.opacity
        })
        .child(commit_row)
        // A completed click owns its press; a text-selection drag ending on
        // the row must not select the commit.
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, e: &ClickEvent, _w, cx| {
                let modifiers = e.modifiers();
                let mode = if modifiers.shift {
                    CommitSelectMode::Range
                } else if modifiers.secondary() || modifiers.control || modifiers.platform {
                    CommitSelectMode::Toggle
                } else {
                    CommitSelectMode::Single
                };
                this.cancel_history_find_navigation();
                this.select_history_commit(repo_id, commit_id.clone(), mode, Some(graph_row_ix));
                cx.notify();
            }),
        );

    if is_head {
        row = row.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(ui_scale.px(3.0))
                .bg(with_alpha(theme.colors.accent.foreground, 0.90)),
        );
    }

    if let Some(chips_left) = worktree_chips_left {
        // A layer over the canvas, with the row's columns, puts the chips at the
        // end of the message cell as the worktree rows do. One chip, and "+N" for
        // a menu of them all, in at most half the cell.
        let more = worktree_chips.len() - 1;
        let more_anchor = std::rc::Rc::new(std::cell::Cell::new(None));
        let mut chips = worktree_chips.into_iter();
        let first = chips.next().map(|chip| {
            history_worktree_chip(
                ("history_worktree_chip", ix),
                theme,
                ui_scale,
                repo_id,
                chip.label,
                chip_style,
                chip.path,
                chip.branch,
                cx,
            )
            .debug_selector(move || format!("history_worktree_chip_{ix}"))
        });
        let more_chip = (more > 0).then(|| {
            let anchor = std::rc::Rc::clone(&more_anchor);
            let commit_id = commit.id.clone();
            super::sidebar::worktree_origin_chip_with_lane(
                ("history_worktree_more", ix),
                theme,
                format!("+{more}").into(),
                ui_scale.px(HISTORY_WORKTREE_CHIP_ICON_PX),
                super::sidebar::worktree_badge_height(ui_scale),
                ui_scale.px(HISTORY_WORKTREE_BADGE_MAX_W_PX),
                ui_scale.px(6.0),
                Some(chip_style),
            )
            .debug_selector(move || format!("history_worktree_more_{ix}"))
            .gitcomet_tooltip(theme, "All worktrees on this commit".into())
            .on_activate(
                false,
                controls::ControlActivation::Nested,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let request = PopoverKind::worktree(
                        repo_id,
                        WorktreePopoverKind::CommitMenu {
                            commit_id: commit_id.clone(),
                        },
                    );
                    match anchor.get() {
                        Some(bounds) => this.open_popover_for_bounds(request, bounds, window, cx),
                        None => this.open_popover_at(request, e.position(), window, cx),
                    }
                }),
            )
        });
        row = row.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .px_2()
                .child(div().w(col_branch).flex_none())
                .when(show_graph, |layer| {
                    layer.child(div().w(col_graph).flex_none())
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .justify_end()
                        .pr(ui_scale.px(HISTORY_COL_HANDLE_PX / 2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .min_w(px(0.0))
                                .max_w(gpui::relative(0.5))
                                .on_children_prepainted(move |bounds, _, _| {
                                    chips_left.set(bounds.first().map(|chip| chip.left()));
                                    more_anchor.set(bounds.get(1).copied());
                                })
                                .children(first)
                                .children(more_chip),
                        ),
                )
                .when(show_author, |layer| {
                    layer.child(div().w(col_author).flex_none())
                })
                .when(show_date, |layer| {
                    layer.child(div().w(col_date).flex_none())
                })
                .when(show_sha, |layer| layer.child(div().w(col_sha).flex_none())),
        );
    }

    place_history_row(row, row_top).into_any_element()
}

/// A worktree's chip in the log, naming its branch and folder. Clicking it opens
/// that worktree; right-clicking opens the sidebar's menu for it.
#[allow(clippy::too_many_arguments)]
fn history_worktree_chip(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    repo_id: RepoId,
    label: SharedString,
    style: super::sidebar::LaneChipStyle,
    path: std::path::PathBuf,
    branch: Option<String>,
    cx: &mut gpui::Context<HistoryView>,
) -> gpui::Stateful<gpui::Div> {
    let menu = PopoverKind::worktree(
        repo_id,
        WorktreePopoverKind::Menu {
            path: path.clone(),
            branch,
        },
    );
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let tooltip: SharedString = format!("Open this worktree\n{}", path.display()).into();
    super::sidebar::worktree_origin_chip_with_lane(
        id,
        theme,
        label,
        scaled_px(HISTORY_WORKTREE_CHIP_ICON_PX),
        super::sidebar::worktree_badge_height(ui_scale),
        scaled_px(HISTORY_WORKTREE_BADGE_MAX_W_PX),
        scaled_px(6.0),
        Some(style),
    )
    .gitcomet_tooltip(theme, tooltip)
    // The chip is a control of its own: a right or middle click must not open
    // the repo, and a left click on it must not also select the row underneath
    // -- the row belongs to the repo we are navigating away from.
    .on_activate(
        false,
        controls::ControlActivation::Nested,
        cx.listener(move |_this, e: &ClickEvent, window, cx| {
            if !e.standard_click() {
                return;
            }
            cx.stop_propagation();
            crate::app::open_repository_from_view(
                cx,
                window.window_handle().window_id(),
                path.clone(),
            );
            cx.notify();
        }),
    )
    // Claims the press before the row's canvas, which would open the commit's menu.
    .on_pointer_click(
        MouseButton::Right,
        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
            this.open_popover_at(menu.clone(), e.position, window, cx);
        }),
    )
    // Gives way to its neighbours; the label shortens instead.
    .flex_shrink(1.0)
    .min_w(px(0.0))
}

/// One linked worktree's uncommitted changes, rendered directly above the commit
/// that worktree has checked out.
///
/// Unlike the working-tree summary row this one is not pinned to the top of the
/// list, so it paints the full lane band of the commit below it rather than a
/// single connector stub: the lanes have to run through it uninterrupted.
#[allow(clippy::too_many_arguments)]
fn worktree_uncommitted_history_row(
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    row_top: Option<Pixels>,
    col_branch: Pixels,
    col_graph: Pixels,
    col_author: Pixels,
    col_date: Pixels,
    col_sha: Pixels,
    show_graph: bool,
    show_author: bool,
    show_date: bool,
    show_sha: bool,
    graph_row: &history_graph::GraphRow,
    // Index of the commit row the band sits on top of, whose lanes it draws.
    visible_ix: usize,
    connect_from_top_col: Option<usize>,
    draw_reserved: bool,
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    repo_id: RepoId,
    list_ix: usize,
    selected: bool,
    find_dimmed: bool,
    counts: (usize, usize, usize),
    summary: &gitcomet_core::domain::WorktreeDirtySummary,
    cx: &mut gpui::Context<HistoryView>,
) -> AnyElement {
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let cell_pad_x = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
    let band_node = super::history_graph_paint::band_node_for(
        graph_row,
        summary.branch.is_some() && !summary.detached,
    );
    // The node washes with its lane, like every other node in the graph -- the
    // text beside it still follows the row's relation to the selection.
    let node_color = super::history_graph_paint::lane_wash_color(
        theme,
        band_node.color_ix,
        visible_ix,
        selected_lane,
    );
    // Everything on the row washes with the lane it sits on, text included.
    let on_selected_lane =
        selected_lane.map(|selected| selected.covers(theme, visible_ix, band_node.color_ix));
    let label_color = history_canvas::selection_related_summary_color(theme, on_selected_lane);

    // A pass-through band: whatever entered the commit below from above runs
    // straight through this row, so inserting it leaves the graph unbroken.
    // `None` when the node sits on a lane of its own already (a branch head's
    // fork), which needs only a straight connector down.
    let node_exit_col = (band_node.exit_col != band_node.col).then_some(band_node.exit_col);
    // Only the commit's lanes cross into the band; everything else about its row
    // (`lanes_next`, `joins_in`, `edges_out`) belongs to the commit and is never
    // painted here, so the band carries the lanes alone rather than a row-shaped
    // copy of them.
    let band_lanes = graph_row.lanes_now.clone();
    // The node's middle is opaque, so it has to be filled in what the row is
    // painted over rather than in the list's bare surface.
    let row_state = controls::InteractionState::default()
        .selected(selected, theme.colors.accent.subtle_background);
    let row_style = controls::InteractionStyle::new(theme);
    let row_paint = InteractionPaint::new(row_style, row_state);
    let paint = row_paint.clone();
    let row_identity = (
        gpui::ElementId::from(("history_worktree_uncommitted", repo_id.0)),
        worktree_row_key(&summary.path),
    );
    let graph = super::canvas::keyed_canvas_with_id(
        "history_worktree_node",
        |_, _, _| (),
        move |bounds, _, element_id, window, cx| {
            let row_background = paint.background(theme.colors.surface.canvas, window);
            let selection =
                super::history_node::selection_progress(element_id, selected, window, cx);
            super::history_graph_paint::paint_history_graph_band(
                theme,
                &band_lanes,
                visible_ix,
                connect_from_top_col,
                draw_reserved,
                selected_lane,
                super::history_graph_paint::BandNodePaint {
                    col: band_node.col,
                    color: node_color,
                    exit_col: node_exit_col,
                },
                show_graph_color_marker,
                graph_fade_opacity,
                row_background,
                selection,
                bounds,
                window,
            );
        },
    )
    .w_full()
    .h_full();

    let icon_count = |icon_path: &'static str, color: gpui::Rgba, count: usize| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(svg_icon(icon_path, color, scaled_px(12.0)))
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(count.to_string()),
            )
            .into_any_element()
    };
    let (added, modified, deleted) = counts;
    let mut parts: Vec<AnyElement> = Vec::with_capacity(3);
    if modified > 0 {
        parts.push(icon_count(
            "icons/pencil.svg",
            theme.colors.status.warning.foreground,
            modified,
        ));
    }
    if added > 0 {
        parts.push(icon_count(
            "icons/plus.svg",
            theme.colors.status.success.foreground,
            added,
        ));
    }
    if deleted > 0 {
        parts.push(icon_count(
            "icons/minus.svg",
            theme.colors.status.danger.foreground,
            deleted,
        ));
    }

    let badge = history_worktree_chip(
        ("history_worktree_badge", list_ix),
        theme,
        ui_scale,
        repo_id,
        super::sidebar::worktree_origin_label(
            summary.branch.as_deref(),
            summary.detached,
            &summary.path,
        ),
        history_lane_chip_style(theme, node_color, on_selected_lane),
        summary.path.clone(),
        summary.branch.clone(),
        cx,
    )
    .debug_selector(move || format!("history_worktree_badge_{list_ix}"));

    let select_path = summary.path.clone();
    // These cells share the canvas graph's column offsets. Keep every fixed
    // column non-shrinking so a long worktree label can only clip its summary,
    // never move this row's graph lane away from the commit rows below it.
    let row = div()
        .id(row_identity)
        .when(find_dimmed, |row| row.opacity(HISTORY_FIND_DIMMED_OPACITY))
        .h(history_row_height(ui_scale))
        .flex()
        .w_full()
        .items_center()
        .px_2()
        .cursor(CursorStyle::PointingHand)
        .map(|row| row_paint.apply(row))
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, e: &ClickEvent, _w, cx| {
                if !e.standard_click() {
                    return;
                }
                this.cancel_history_find_navigation();
                let request_id = Some(this.note_history_selection(
                    repo_id,
                    crate::view::panes::history::HistoryPrimarySelection::Worktree(
                        select_path.clone(),
                    ),
                ));
                this.store.dispatch(Msg::SelectWorktreeUncommitted {
                    request_id,
                    repo_id,
                    path: select_path.clone(),
                });
                cx.notify();
            }),
        )
        .child(
            div()
                .w(col_branch)
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .line_clamp(1)
                .whitespace_nowrap()
                .child(div()),
        )
        .when(show_graph, |row| {
            row.child(
                div()
                    .w(col_graph)
                    .flex_none()
                    .h_full()
                    .overflow_hidden()
                    .child(graph),
            )
        })
        .child({
            let mut summary = div()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                // Full row height, so the lane border does not stop short of the
                // commit rows' borders above and below.
                .h_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                // Same offset the commit rows put their text at, so the message
                // column reads as one column down the whole list.
                .pl(ui_scale.px(history_message_text_left_px(show_graph_color_marker)))
                .pr(cell_pad_x)
                .when(show_graph_color_marker, |cell| {
                    cell.child(history_message_border(ui_scale, node_color))
                });
            summary = summary.child(
                div()
                    .flex_shrink_0()
                    .text_size(theme.ui_text(14.0))
                    .text_color(label_color)
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child("Worktree changes"),
            );
            if !parts.is_empty() {
                summary = summary.child(div().flex().items_center().gap_2().children(parts));
            }
            summary.child(div().flex_1().min_w(px(0.0))).child(badge)
        })
        .when(show_author, |row| {
            row.child(div().w(col_author).flex_none())
        })
        .when(show_date, |row| row.child(div().w(col_date).flex_none()))
        .when(show_sha, |row| row.child(div().w(col_sha).flex_none()));

    place_history_row(row, row_top).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn working_tree_summary_history_row(
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    row_top: Option<Pixels>,
    col_branch: Pixels,
    col_graph: Pixels,
    col_author: Pixels,
    col_date: Pixels,
    col_sha: Pixels,
    show_graph: bool,
    show_author: bool,
    show_date: bool,
    show_sha: bool,
    node_color_ix: history_graph::LaneColorIx,
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    repo_id: RepoId,
    selected: bool,
    find_dimmed: bool,
    counts: (usize, usize, usize),
    cx: &mut gpui::Context<HistoryView>,
) -> AnyElement {
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let cell_pad_x = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
    // The connector washes with its lane, like every other node in the graph;
    // the label still follows the row's relation to the selection.
    // The pinned row sits above the newest commit, so it shares row 0's lanes.
    let node_color =
        super::history_graph_paint::lane_wash_color(theme, node_color_ix, 0, selected_lane);
    let on_selected_lane = selected_lane.map(|selected| selected.covers(theme, 0, node_color_ix));
    let label_color = history_canvas::selection_related_summary_color(theme, on_selected_lane);
    let icon_count = |icon_path: &'static str, color: gpui::Rgba, count: usize| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(svg_icon(icon_path, color, scaled_px(12.0)))
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(count.to_string()),
            )
            .into_any_element()
    };

    let (added, modified, deleted) = counts;
    let mut parts: Vec<AnyElement> = Vec::with_capacity(3);
    if modified > 0 {
        parts.push(icon_count(
            "icons/pencil.svg",
            theme.colors.status.warning.foreground,
            modified,
        ));
    }
    if added > 0 {
        parts.push(icon_count(
            "icons/plus.svg",
            theme.colors.status.success.foreground,
            added,
        ));
    }
    if deleted > 0 {
        parts.push(icon_count(
            "icons/minus.svg",
            theme.colors.status.danger.foreground,
            deleted,
        ));
    }

    // What the row is *actually* painted over, so the node's opaque middle hides
    // the lane running through its column without leaving an untinted disc
    // punched into a selected row. The shared tracker supplies the background
    // during hover and press, including gestures over the sibling label.
    let row_state = controls::InteractionState::default()
        .selected(selected, theme.colors.accent.subtle_background);
    let row_style = controls::InteractionStyle::new(theme);
    let row_paint = InteractionPaint::new(row_style, row_state);
    let paint = row_paint.clone();
    let circle = super::canvas::keyed_canvas_with_id(
        "history_uncommitted_node",
        |_, _, _| (),
        move |bounds, _, element_id, window, cx| {
            let node_background = paint.background(theme.colors.surface.canvas, window);
            let scaled_px = ui_scale::scaler(ui_scale::UiScale::from_window(window));
            if show_graph_color_marker {
                super::history_graph_paint::paint_graph_fade(
                    node_color,
                    bounds,
                    scaled_px(HISTORY_GRAPH_FADE_WIDTH_PX),
                    graph_fade_opacity,
                    window,
                );
            }

            // Column 0 on the same grid as the commit rows below.
            let grid = super::history_graph_paint::GraphGrid::new(
                window,
                ui_scale::UiScale::from_window(window).with_appearance(theme.metrics),
            );
            let (_, center_y, bottom) = grid.row_ys(bounds);
            let center = gpui::point(grid.snap(bounds.left()) + grid.margin_x, center_y);
            let selection =
                super::history_node::selection_progress(element_id, selected, window, cx);

            // Connect the working tree node into the history graph below.
            super::history_graph_paint::paint_lane_vertical(
                center.x,
                center.y,
                bottom,
                grid.stroke_width,
                node_color,
                true,
                window,
            );

            super::history_graph_paint::paint_uncommitted_node(
                theme,
                grid,
                center,
                node_color,
                node_background,
                bounds,
                selection,
                window,
            );
        },
    )
    .w_full()
    .h_full()
    .cursor(CursorStyle::PointingHand);

    // Match the same fixed column geometry used by commit and worktree rows;
    // the flexible summary is the only cell allowed to absorb width pressure.
    let row = div()
        .id(("history_worktree_summary", repo_id.0))
        .when(find_dimmed, |row| row.opacity(HISTORY_FIND_DIMMED_OPACITY))
        .h(history_row_height(ui_scale))
        .flex()
        .w_full()
        .items_center()
        .px_2()
        .cursor(CursorStyle::PointingHand)
        .map(|row| row_paint.apply(row))
        .child(
            div()
                .w(col_branch)
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .line_clamp(1)
                .whitespace_nowrap()
                .child(div()),
        )
        .when(show_graph, |row| {
            row.child(
                div()
                    .w(col_graph)
                    .flex_none()
                    .h_full()
                    .flex()
                    .justify_center()
                    .overflow_hidden()
                    .child(circle),
            )
        })
        .child({
            let mut summary = div()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                // Full row height, so the lane border does not stop short of the
                // commit rows' borders above and below.
                .h_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                // Same offset the commit rows put their text at, so the message
                // column reads as one column down the whole list.
                .pl(ui_scale.px(history_message_text_left_px(show_graph_color_marker)))
                .pr(cell_pad_x)
                .when(show_graph_color_marker, |cell| {
                    cell.child(history_message_border(ui_scale, node_color))
                });
            summary = summary.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(theme.ui_text(14.0))
                    .text_color(label_color)
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child("Uncommitted changes"),
            );
            if !parts.is_empty() {
                summary = summary.child(div().flex().items_center().gap_2().children(parts));
            }
            summary
        })
        .when(show_author, |row| {
            row.child(div().w(col_author).flex_none())
        })
        .when(show_date, |row| {
            row.child(
                div()
                    .w(col_date)
                    .flex_none()
                    .flex()
                    .justify_end()
                    .px(cell_pad_x)
                    .text_size(theme.ui_text(12.0))
                    .font_family(UI_MONOSPACE_FONT_FAMILY)
                    .text_color(theme.colors.foreground.secondary)
                    .whitespace_nowrap()
                    .child("Click to review"),
            )
        })
        .when(show_sha, |row| row.child(div().w(col_sha).flex_none()))
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                this.select_working_tree_summary_row(repo_id, cx);
            }),
        );

    place_history_row(row, row_top).into_any_element()
}

mod markdown_preview_rows;
mod worktree_preview;

pub(in crate::view) use markdown_preview_rows::*;
#[cfg(test)]
use worktree_preview::*;

#[cfg(test)]
mod markdown_preview_search_tests;
#[cfg(test)]
mod tests;

/// Exact path identity: lossy UTF-8 would merge distinct non-UTF-8 paths.
fn worktree_row_key(path: &std::path::Path) -> SharedString {
    match path.to_str() {
        Some(path) => SharedString::from(path.to_owned()),
        // A path never contains NUL, so these keys cannot meet a UTF-8 one.
        None => format!(
            "\0{}",
            gitcomet_core::hex::encode(path.as_os_str().as_encoded_bytes())
        )
        .into(),
    }
}
