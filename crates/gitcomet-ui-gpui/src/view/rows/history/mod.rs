use super::diff_canvas;
use super::diff_text::*;
use super::history_canvas::{self, HistoryCanvasColumnVisibility, HistoryCanvasColumnWidths};
use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::interaction_paint::InteractionPaint;
use crate::view::caches::{HistoryListRow, HistoryNodeWorktree, HistoryWorktreeChip};
use crate::view::lane_colors::BranchLaneColors;
use palette::IntoColor;

use crate::view::markdown_preview::{
    MarkdownAlertKind, MarkdownChangeHint, MarkdownInlineImage, MarkdownInlineStyle,
    MarkdownPreviewRow, MarkdownPreviewRowKind, MarkdownTextAlign,
};
use crate::view::panes::diff::diff_search::DiffSearchMatcher;
use gitcomet_state::model::SelectedWorkingTree;
use gitcomet_state::msg::CommitSelectMode;
use gpui::{Div, Stateful};
use rustc_hash::FxHasher;
use smallvec::SmallVec;

impl HistoryView {
    pub(in super::super) fn render_history_table_rows(
        this: &mut Self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let focused = this.history_panel_focus_handle.is_focused(window);
        Self::render_history_rows(this, range, None, focused, cx)
    }

    /// `placement` is the indexed viewport's (row height, sub-row offset): rows
    /// then position themselves absolutely instead of each sitting in a wrapper
    /// layout node of its own. `focused` outlines the cursor row.
    pub(in crate::view) fn render_history_rows(
        this: &mut Self,
        range: Range<usize>,
        placement: Option<(f64, f64)>,
        focused: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        this.sync_history_loading_rows(range.clone(), cx);
        let range_start = range.start;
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
        let selected_lane = this.history_lane_highlight().lane();
        let find_query = this.history_find_query().cloned();

        let Some(repo) = this.active_repo() else {
            return Vec::new();
        };
        let primary_selection = super::history_primary_selection(repo);
        let show_graph_color_marker =
            history_scope_shows_graph_color_marker(repo.history_state.history_scope);

        let theme = AppTheme::current(cx);
        let graph_fade_opacity = if this.history_show_graph_gradient {
            theme.graph_fade_opacity
        } else {
            0.0
        };
        let widths = HistoryCanvasColumnWidths {
            branch: this.history_ref_column_width(),
            graph: this.history_graph_width(),
            author: this.history_col_author,
            date: this.history_col_date,
            sha: this.history_col_sha,
        };
        let (graph, author, date, sha) = this.history_visible_columns();
        let visible = HistoryCanvasColumnVisibility {
            graph,
            author,
            date,
            sha,
        };
        let branch_names = this.displayed_branch_names();
        let ui_scale = this.ui_scale();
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
        let colors = cache.map_or_else(
            || this.graph_refs.get(repo).colors.clone(),
            |cache| cache.decorations.request.branch_colors.clone(),
        );
        let worktree_node_color_ix = history_worktree_node_color_ix(
            cache.map(|cache| cache.base.graph_rows.as_ref()),
            cache.map_or_else(
                || colors.current_worktree(repo),
                |cache| cache.base.request.graph_style.tip_colors.worktree,
            ),
        );

        let worktree_dirty = if indexed {
            this.indexed.worktrees.as_slice()
        } else {
            repo.worktree_dirty
                .ready()
                .map_or(&[][..], |rows| rows.as_slice())
        };
        range
            .map(|list_ix| {
                let top = placement.map(|(height, within)| {
                    px(((list_ix - range_start) as f64 * height - within) as f32)
                });
                (|| {
                    let row = plan.row_at(list_ix)?;
                    if let HistoryListRow::WorktreeUncommitted {
                        visible_ix,
                        worktree_ix,
                    } = row
                    {
                        let cache = cache?;
                        let summary = worktree_dirty.get(worktree_ix)?;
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
                            worktree_dirty,
                            list_ix,
                            graph_start,
                        );
                        let row = worktree_uncommitted_history_row(
                            theme,
                            ui_scale,
                            widths,
                            visible,
                            graph_row,
                            graph_ix,
                            cache.base.graph_routes.row(visible_ix),
                            connect_from_top_col,
                            plan.show_working_tree_summary_row(),
                            selected_lane.clone(),
                            show_graph_color_marker,
                            graph_fade_opacity,
                            repo.id,
                            list_ix,
                            selected,
                            find_query.is_some() && !selected,
                            summary,
                            &colors,
                            this.active_context_menu_invoker.as_ref(),
                            cx,
                        );
                        return Some((row, selected));
                    }

                    if matches!(row, HistoryListRow::WorkingTreeSummary) {
                        let selected =
                            repo.shown_working_tree_selection() == Some(SelectedWorkingTree::Own);
                        let row = working_tree_summary_history_row(
                            theme,
                            ui_scale,
                            widths,
                            visible,
                            worktree_node_color_ix,
                            selected_lane.clone().filter(|_| !selected),
                            show_graph_color_marker,
                            graph_fade_opacity,
                            repo.id,
                            selected,
                            find_query.is_some() && !selected,
                            worktree_counts,
                            cx,
                        );
                        let primary =
                            primary_selection == Some(super::HistoryPrimarySelection::WorkingTree);
                        return Some((row, primary));
                    }

                    let HistoryListRow::Commit { visible_ix } = row else {
                        return None;
                    };

                    let cache = cache?;
                    let page = &cache.page;

                    let graph_ix = visible_ix.checked_sub(graph_start)?;
                    let commit_ix = cache.base.visible_indices.get(graph_ix)?;
                    let commit = page.commits.get(commit_ix)?;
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
                            worktree_dirty,
                            list_ix,
                            graph_start,
                        );
                    let primary = matches!(
                        &primary_selection,
                        Some(super::HistoryPrimarySelection::Commit(commit_id)) if commit_id == &commit.id
                    );
                    let selected = primary || repo.history_state.multi_selection.row_count() > 1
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
                                worktree_dirty,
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
                    let row = history_table_row(
                        theme,
                        ui_scale,
                        branch_names,
                        widths,
                        visible,
                        show_graph_color_marker,
                        graph_fade_opacity,
                        list_ix,
                        repo.id,
                        commit,
                        Arc::clone(&cache.base.graph_rows),
                        graph_ix,
                        cache.base.graph_routes.row(visible_ix),
                        connect_from_top_col,
                        plan.show_working_tree_summary_row(),
                        Arc::clone(&decoration_row_vm.tag_names),
                        Arc::clone(&decoration_row_vm.branch_chips),
                        Arc::clone(&colors),
                        Arc::clone(&decoration_row_vm.ref_items),
                        selected_branch,
                        selected_lane.clone(),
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
                    );
                    Some((row, primary))
                })()
                .map(|(row, primary)| place_loaded_history_row(row, top, focused && primary, theme))
                .unwrap_or_else(|| this.history_loading_row(list_ix, top, cx))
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
                row.child(div().w(self.history_graph_width()).flex_none())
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

/// Outlines only the focused log's primary row, including during multi-selection.
fn place_loaded_history_row(
    row: Stateful<Div>,
    top: Option<Pixels>,
    cursor: bool,
    theme: AppTheme,
) -> AnyElement {
    let row = row.when(cursor, |row| {
        row.child(crate::view::rows::row_focus_outline(
            "history_row_focus",
            theme,
        ))
    });
    place_history_row(row, top).into_any_element()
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

fn worktree_chip_style(
    theme: AppTheme,
    chips: &[HistoryWorktreeChip],
    colors: &BranchLaneColors,
    head: &CommitId,
    selected: Option<&super::history_graph_paint::SelectedLane>,
    row_ix: usize,
    col: u16,
) -> Option<super::sidebar::LaneChipStyle> {
    let color = colors.worktree(chips.first()?.branch.as_deref(), Some(head))?;
    let related = selected.map(|lane| lane.primary_at(row_ix, col) == Some(color));
    Some(history_lane_chip_style(
        theme,
        super::history_graph_paint::lane_wash_color(theme, color, related),
        related,
    ))
}

/// Widest a worktree row's badge may grow before its branch label truncates.
/// Matches the sidebar's branch-row worktree pill.
const HISTORY_WORKTREE_BADGE_MAX_W_PX: f32 = 200.0;

fn history_worktree_node_color_ix(
    graph_rows: Option<&[history_graph::GraphRow]>,
    worktree_color: Option<history_graph::LaneColorIx>,
) -> history_graph::LaneColorIx {
    if let Some(color) = worktree_color {
        return color;
    }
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
    branch_names: HistoryBranchNamesMode,
    widths: HistoryCanvasColumnWidths,
    visible: HistoryCanvasColumnVisibility,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    ix: usize,
    repo_id: RepoId,
    commit: &Commit,
    graph_rows: Arc<[history_graph::GraphRow]>,
    graph_row_ix: usize,
    graph_layout: history_graph::RowLayout,
    connect_from_top_col: Option<usize>,
    draw_reserved: bool,
    tag_names: Arc<[HistoryTextVm]>,
    branch_chips: Arc<[HistoryBranchChipVm]>,
    branch_colors: Arc<BranchLaneColors>,
    ref_items: Arc<[HistoryRefListItem]>,
    selected_branch: Option<SelectedHistoryBranch>,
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
) -> Stateful<Div> {
    let crate::view::panes::history::annotations::RowAnnotation {
        annotation,
        mark_menus,
    } = row;
    let context_menu_active = active_context_menu_invoker.is_some_and(|active| {
        history_canvas::history_row_menu_is_open(active, repo_id, commit.id.as_ref())
    });
    let row_state = controls::InteractionState::default()
        .selected(selected, selected_row_bg(theme))
        .open(context_menu_active);
    let row_style = controls::InteractionStyle::new(theme).resting_background(if is_head {
        with_alpha(theme.colors.accent.foreground, 0.06)
    } else {
        gpui::rgba(0x00000000)
    });
    let row_paint = InteractionPaint::new(row_style, row_state);
    // The chips prepaint before the canvas needs their message cutoff and menu bounds.
    let worktree_chip_bounds = (!worktree_chips.is_empty()).then(Default::default);
    let chip_style = worktree_chip_style(
        theme,
        &worktree_chips,
        &branch_colors,
        &commit.id,
        selected_lane.as_ref(),
        graph_row_ix,
        graph_rows[graph_row_ix].node_col,
    );
    let commit_row = history_canvas::history_commit_row_canvas(
        theme,
        cx.entity(),
        branch_names,
        ix,
        repo_id,
        commit.id.clone(),
        widths,
        visible,
        show_graph_color_marker,
        graph_fade_opacity,
        is_stash_node,
        selected,
        connect_from_top_col,
        draw_reserved,
        graph_rows,
        graph_row_ix,
        graph_layout,
        tag_names,
        branch_chips,
        branch_colors,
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
        worktree_chip_bounds.clone(),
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
                } else if toggles_history_selection(modifiers) {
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
        row = row.child(head_marker(theme, ui_scale));
    }

    if let (Some(chip_bounds), Some(chip_style)) = (worktree_chip_bounds, chip_style) {
        // A layer over the canvas, with the row's columns, puts the chips at the
        // end of the message cell as the worktree rows do. One chip, and "+N" for
        // a menu of them all, in at most half the cell.
        let more = worktree_chips.len() - 1;
        let mut chips = worktree_chips.into_iter();
        let first = chips.next().map(|chip| {
            history_worktree_chip(
                ("history_worktree_chip", ix),
                theme,
                ui_scale,
                repo_id,
                chip,
                chip_style,
                active_context_menu_invoker,
                cx,
            )
            .debug_selector(move || format!("history_worktree_chip_{ix}"))
        });
        let more_chip = (more > 0).then(|| {
            let anchor = std::rc::Rc::clone(&chip_bounds);
            let commit_id = commit.id.clone();
            let invoker =
                history_canvas::HistoryMenuChip::MoreWorktrees.menu_invoker(repo_id, &commit_id);
            history_worktree_badge(
                ("history_worktree_more", ix),
                theme,
                ui_scale,
                format!("+{more}").into(),
                chip_style,
                active_context_menu_invoker == Some(&invoker),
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
                    )
                    .invoked_by(invoker.clone());
                    match anchor.more.get() {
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
                .child(div().w(widths.branch).flex_none())
                .when(visible.graph, |layer| {
                    layer.child(div().w(widths.graph).flex_none())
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
                                    chip_bounds.left.set(bounds.first().map(|chip| chip.left()));
                                    chip_bounds.more.set(bounds.get(1).copied());
                                })
                                .children(first)
                                .children(more_chip),
                        ),
                )
                .when(visible.author, |layer| {
                    layer.child(div().w(widths.author).flex_none())
                })
                .when(visible.date, |layer| {
                    layer.child(div().w(widths.date).flex_none())
                })
                .when(visible.sha, |layer| {
                    layer.child(div().w(widths.sha).flex_none())
                }),
        );
    }

    row
}

fn history_worktree_badge(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    label: SharedString,
    style: super::sidebar::LaneChipStyle,
    menu_open: bool,
) -> gpui::Stateful<gpui::Div> {
    super::sidebar::worktree_origin_chip_with_lane(
        id,
        theme,
        label,
        ui_scale.px(HISTORY_WORKTREE_CHIP_ICON_PX),
        super::sidebar::worktree_badge_height(ui_scale),
        ui_scale.px(HISTORY_WORKTREE_BADGE_MAX_W_PX),
        ui_scale.px(6.0),
        Some(style),
        menu_open,
    )
}

/// A worktree's chip in the log, naming its branch and folder. Clicking it opens
/// that worktree; right-clicking opens the sidebar's menu for it.
fn history_worktree_chip(
    id: impl Into<gpui::ElementId>,
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    repo_id: RepoId,
    chip: HistoryWorktreeChip,
    style: super::sidebar::LaneChipStyle,
    active_context_menu_invoker: Option<&SharedString>,
    cx: &mut gpui::Context<HistoryView>,
) -> gpui::Stateful<gpui::Div> {
    let HistoryWorktreeChip {
        path,
        branch,
        label,
    } = chip;
    let invoker: SharedString = format!(
        "history_worktree_menu_{}_{}",
        repo_id.0,
        worktree_row_key(&path)
    )
    .into();
    let menu_open = active_context_menu_invoker == Some(&invoker);
    let menu = PopoverKind::worktree(
        repo_id,
        WorktreePopoverKind::Menu {
            path: path.clone(),
            branch,
        },
    )
    .invoked_by(invoker);
    let tooltip: SharedString = format!("Open this worktree\n{}", path.display()).into();
    history_worktree_badge(id, theme, ui_scale, label, style, menu_open)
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
    widths: HistoryCanvasColumnWidths,
    visible: HistoryCanvasColumnVisibility,
    graph_row: &history_graph::GraphRow,
    // Index of the commit row the band sits on top of, whose lanes it draws.
    visible_ix: usize,
    graph_layout: history_graph::RowLayout,
    connect_from_top_col: Option<usize>,
    draw_reserved: bool,
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    repo_id: RepoId,
    list_ix: usize,
    selected: bool,
    find_dimmed: bool,
    summary: &gitcomet_core::domain::WorktreeDirtySummary,
    colors: &BranchLaneColors,
    active_context_menu_invoker: Option<&SharedString>,
    cx: &mut gpui::Context<HistoryView>,
) -> Stateful<Div> {
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let cell_pad_x = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
    let band_node = super::history_graph_paint::worktree_band_node(graph_row, summary, colors);
    let (node_color, on_selected_lane) =
        band_node.lane_color(theme, graph_row, visible_ix, selected_lane.as_ref());
    let label_color = history_canvas::selection_related_summary_color(theme, on_selected_lane);

    // Only the commit's lanes cross into the band; everything else about its row
    // (`lanes_next`, `joins_in`, `edges_out`) belongs to the commit and is never
    // painted here, so the band carries the lanes alone rather than a row-shaped
    // copy of them.
    let band_lanes = graph_row.lanes_now.clone();
    // The node's middle is opaque, so it has to be filled in what the row is
    // painted over rather than in the list's bare surface.
    let row_state =
        controls::InteractionState::default().selected(selected, selected_row_bg(theme));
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
            let selection = super::selection_progress(element_id, selected, window, cx);
            super::history_graph_paint::paint_history_graph_band(
                theme,
                &band_lanes,
                &graph_layout,
                connect_from_top_col,
                draw_reserved,
                selected_lane.as_ref(),
                super::history_graph_paint::BandNodePaint {
                    list_ix,
                    col: band_node.col,
                    color: node_color,
                    exit_col: band_node.exit_col,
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
    let mut parts: Vec<AnyElement> = Vec::with_capacity(3);
    if summary.modified > 0 {
        parts.push(icon_count(
            "icons/pencil.svg",
            theme.colors.status.warning.foreground,
            summary.modified,
        ));
    }
    if summary.added > 0 {
        parts.push(icon_count(
            "icons/plus.svg",
            theme.colors.status.success.foreground,
            summary.added,
        ));
    }
    if summary.deleted > 0 {
        parts.push(icon_count(
            "icons/minus.svg",
            theme.colors.status.danger.foreground,
            summary.deleted,
        ));
    }

    let badge = history_worktree_chip(
        ("history_worktree_badge", list_ix),
        theme,
        ui_scale,
        repo_id,
        HistoryWorktreeChip::new(&summary.path, summary.branch.as_deref(), summary.detached),
        history_lane_chip_style(theme, node_color, on_selected_lane),
        active_context_menu_invoker,
        cx,
    )
    .debug_selector(move || format!("history_worktree_badge_{list_ix}"));

    let select_path = summary.path.clone();
    // These cells share the canvas graph's column offsets. Keep every fixed
    // column non-shrinking so a long worktree label can only clip its summary,
    // never move this row's graph lane away from the commit rows below it.
    div()
        .id(row_identity)
        .debug_selector(move || format!("history_worktree_row_{list_ix}"))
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
                .w(widths.branch)
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .line_clamp(1)
                .whitespace_nowrap()
                .child(div()),
        )
        .when(visible.graph, |row| {
            row.child(
                div()
                    .w(widths.graph)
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
        .when(visible.author, |row| {
            row.child(div().w(widths.author).flex_none())
        })
        .when(visible.date, |row| {
            row.child(div().w(widths.date).flex_none())
        })
        .when(visible.sha, |row| {
            row.child(div().w(widths.sha).flex_none())
        })
}

#[allow(clippy::too_many_arguments)]
fn working_tree_summary_history_row(
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    widths: HistoryCanvasColumnWidths,
    visible: HistoryCanvasColumnVisibility,
    node_color_ix: history_graph::LaneColorIx,
    selected_lane: Option<super::history_graph_paint::SelectedLane>,
    show_graph_color_marker: bool,
    graph_fade_opacity: f32,
    repo_id: RepoId,
    selected: bool,
    find_dimmed: bool,
    counts: (usize, usize, usize),
    cx: &mut gpui::Context<HistoryView>,
) -> Stateful<Div> {
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let cell_pad_x = scaled_px(HISTORY_COL_HANDLE_PX / 2.0);
    // The connector washes with its lane, like every other node in the graph;
    // the label still follows the row's relation to the selection.
    // The pinned row sits above the newest commit, so it shares row 0's lanes.
    let on_selected_lane = selected_lane
        .as_ref()
        .map(|lane| lane.on_summary(node_color_ix));
    let node_color =
        super::history_graph_paint::lane_wash_color(theme, node_color_ix, on_selected_lane);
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
    let row_state =
        controls::InteractionState::default().selected(selected, selected_row_bg(theme));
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
            )
            .at_row(0, bounds);
            let (_, center_y, bottom) = grid.row_ys(bounds);
            let center = gpui::point(grid.snap(bounds.left()) + grid.margin_x, center_y);
            let selection = super::selection_progress(element_id, selected, window, cx);

            // Connect the working tree node into the history graph below.
            super::history_graph_paint::paint_lane_vertical(
                center.x, center.y, bottom, grid, node_color, true, window,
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
    div()
        .id(("history_worktree_summary", repo_id.0))
        .debug_selector(|| "history_working_tree_summary_row".to_string())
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
                .w(widths.branch)
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .line_clamp(1)
                .whitespace_nowrap()
                .child(div()),
        )
        .when(visible.graph, |row| {
            row.child(
                div()
                    .w(widths.graph)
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
        .when(visible.author, |row| {
            row.child(div().w(widths.author).flex_none())
        })
        .when(visible.date, |row| {
            row.child(
                div()
                    .w(widths.date)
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
        .when(visible.sha, |row| {
            row.child(div().w(widths.sha).flex_none())
        })
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, e: &ClickEvent, _w, cx| {
                if toggles_history_selection(e.modifiers()) {
                    this.toggle_history_working_tree(repo_id, SelectedWorkingTree::Own, cx);
                } else {
                    this.select_working_tree_summary_row(repo_id, cx);
                }
            }),
        )
}

fn toggles_history_selection(modifiers: gpui::Modifiers) -> bool {
    modifiers.secondary() || modifiers.control || modifiers.platform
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
