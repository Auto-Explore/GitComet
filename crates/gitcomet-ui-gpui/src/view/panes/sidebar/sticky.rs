use super::*;
use crate::view::rows::sidebar::branch_commit_id;
use crate::view::sidebar_sticky::{self, RowMetrics, RowTops, SidebarRowSurface};

type StickyLayoutCache =
    std::cell::RefCell<Option<((f32, f32, f32, f32), sidebar_sticky::StickyLayout)>>;

pub(super) struct SelectionCache {
    repo_id: RepoId,
    fingerprint: BranchSidebarFingerprint,
    selected: Option<SelectedBranch>,
    tip: Option<CommitId>,
}

pub(super) struct StickyContext {
    rows: Rc<[BranchSidebarRow]>,
    heights: Rc<[branch_sidebar::RowHeight]>,
    head: Option<String>,
    selected: Option<BranchMenuTarget>,
    selected_pin_key: Option<SharedString>,
    pin_roots: Rc<[usize]>,
    row_keys: Rc<[SharedString]>,
    layout_cache: StickyLayoutCache,
    pub(super) eligible_rows: Rc<[usize]>,
    priority_rows: Rc<[usize]>,
    sections: Rc<[usize]>,
    selected_row: Option<(usize, SharedString)>,
    /// A row key and how far its top sat below the viewport's, in lines.
    anchor: Option<(SharedString, f32)>,
    metrics: Option<RowMetrics>,
    tops: std::cell::RefCell<Option<(RowMetrics, RowTops)>>,
    click_guard: Option<StickyClickGuard>,
}

#[derive(Clone, Copy)]
struct StickyClickGuard {
    row: usize,
    bounds: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    scroll_offset: Point<Pixels>,
    metrics: RowMetrics,
    held: bool,
}

impl StickyContext {
    /// The tops of this context's rows at its current metrics.
    pub(super) fn tops(&self) -> Option<RowTops> {
        let metrics = self.metrics?;
        let mut cache = self.tops.borrow_mut();
        if let Some((cached, tops)) = cache.as_ref()
            && *cached == metrics
        {
            return Some(tops.clone());
        }
        let tops = RowTops::new(&self.heights, metrics);
        *cache = Some((metrics, tops.clone()));
        Some(tops)
    }

    /// Takes the frame's metrics; a change keeps the first visible row in place.
    fn set_metrics(&mut self, metrics: RowMetrics, scroll_handle: &UniformListScrollHandle) {
        if self.metrics == Some(metrics) {
            return;
        }
        if self.anchor.is_none() && self.metrics.is_some() {
            self.anchor = self.capture_anchor(scroll_handle);
        }
        self.metrics = Some(metrics);
    }

    fn fitted_rows(&self, height: f32, row_height: f32) -> Option<&Rc<[usize]>> {
        let fitted = sidebar_sticky::fitted_rows(
            &self.eligible_rows,
            &self.priority_rows,
            &self.sections,
            height,
            row_height,
        );
        if fitted.is_empty() {
            None
        } else if fitted.len() == self.eligible_rows.len() {
            Some(&self.eligible_rows)
        } else if fitted.len() == self.priority_rows.len() {
            Some(&self.priority_rows)
        } else {
            Some(&self.sections)
        }
    }

    fn layout(&self, height: f32, scroll: f32) -> sidebar_sticky::StickyLayout {
        let Some(tops) = self.tops() else {
            return sidebar_sticky::StickyLayout::default();
        };
        let key = (height, tops.line(), tops.total(), scroll);
        if let Some((cached, layout)) = self.layout_cache.borrow().as_ref()
            && *cached == key
        {
            return layout.clone();
        }
        let base = self
            .fitted_rows(height, tops.line())
            .map_or(&[][..], |rows| rows.as_ref());
        let layout = sidebar_sticky::fit_pins(
            base,
            &self.pin_roots,
            self.selected_row
                .as_ref()
                .filter(|_| self.selected_pin_key.is_some())
                .map(|(ix, _)| *ix),
            scroll,
            height,
            &tops,
        );
        *self.layout_cache.borrow_mut() = Some((key, layout.clone()));
        layout
    }

    /// Save the first uncovered stable row and its position in line units so
    /// asynchronous data updates and density/scale changes retain the context.
    fn capture_anchor(
        &self,
        scroll_handle: &UniformListScrollHandle,
    ) -> Option<(SharedString, f32)> {
        let handle = scroll_handle.0.borrow();
        let size = handle.last_item_size?;
        let tops = self.tops()?;
        let row_height = tops.line();
        if row_height <= 0.0 {
            return None;
        }
        let scroll = -f32::from(handle.base_handle.offset().y);
        // At the start, reveal newly loaded/inserted rows instead of anchoring
        // a later section and scrolling past the new content.
        if scroll <= 0.0 {
            return None;
        }
        let layout = self.layout(f32::from(size.item.height), scroll);
        let stacked = layout
            .slots
            .iter()
            .enumerate()
            .take_while(|(rank, slot)| tops.top(slot.row()) - scroll <= *rank as f32 * row_height)
            .count();
        let start = tops.first_at(scroll) + stacked;
        self.rows
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, row)| sidebar_sticky::same_row(row, row))
            .map(|(ix, _)| {
                (
                    self.row_keys[ix].clone(),
                    (tops.top(ix) - scroll) / row_height,
                )
            })
    }
}

/// Whether `presentation` keeps `context`'s rows up to and including `row`,
/// so `row` and every row above it are where they were.
fn only_rows_below_changed(
    context: &StickyContext,
    presentation: &SidebarPresentation,
    row: usize,
) -> bool {
    context.row_keys.get(..=row) == presentation.row_keys.get(..=row)
        && context.heights.get(..=row) == presentation.heights.get(..=row)
}

/// What a sticky context is built from besides the list's rows.
struct StickyInputs {
    head: Option<String>,
    current: Option<BranchMenuTarget>,
    selected: Option<BranchMenuTarget>,
    selected_pin_key: Option<SharedString>,
    anchor: Option<(SharedString, f32)>,
    metrics: Option<RowMetrics>,
    click_guard: Option<StickyClickGuard>,
}

/// The rows that may stick in `presentation` with these inputs. Resolved once
/// per model or selection change, never while scrolling.
fn sticky_context_for(presentation: &SidebarPresentation, inputs: StickyInputs) -> StickyContext {
    let StickyInputs {
        head,
        current,
        selected,
        selected_pin_key,
        anchor,
        metrics,
        click_guard,
    } = inputs;
    // Only visible branch rows qualify: filtering or a closed ancestor
    // removes the leaf as well as its sticky path. Pinned copies of the
    // same branch are distinguished by their root-specific row keys.
    let selected_row = selected.as_ref().and_then(|selected| {
        presentation
            .rows
            .iter()
            .enumerate()
            .position(|(ix, row)| {
                let pin_key = (ix < presentation.pins.len()).then(|| &presentation.row_keys[ix]);
                pin_key == selected_pin_key.as_ref()
                    && matches!(row, BranchSidebarRow::Branch { target, .. } if target == selected)
            })
            .map(|ix| (ix, presentation.row_keys[ix].clone()))
    });
    let mut priority_rows = presentation.structure.sections.clone();
    if let Some((ix, _)) = &selected_row
        && presentation.structure.pin_roots.binary_search(ix).is_err()
    {
        priority_rows.push(*ix);
        priority_rows.sort_unstable();
    }
    let mut eligible_rows = priority_rows.clone();
    for target in current
        .iter()
        .chain(selected.iter().filter(|_| selected_pin_key.is_none()))
    {
        eligible_rows.extend(presentation.structure.active_path(
            &presentation.rows,
            target,
            &presentation.search,
        ));
    }
    eligible_rows.sort_unstable();
    eligible_rows.dedup();
    // Stuck rows are drawn one line tall and stack line by line.
    eligible_rows.retain(|ix| presentation.heights[*ix] == branch_sidebar::RowHeight::Line);
    StickyContext {
        rows: Rc::clone(&presentation.rows),
        heights: Rc::clone(&presentation.heights),
        head,
        selected,
        selected_pin_key,
        pin_roots: presentation.structure.pin_roots.clone().into(),
        row_keys: Rc::clone(&presentation.row_keys),
        layout_cache: Default::default(),
        eligible_rows: eligible_rows.into(),
        priority_rows: priority_rows.into(),
        sections: presentation.structure.sections.clone().into(),
        selected_row,
        anchor,
        metrics,
        tops: Default::default(),
        click_guard,
    }
}

/// Whether `next` would draw the clicked row away from where it was clicked.
fn guard_row_moves(next: &StickyContext, guard: StickyClickGuard) -> bool {
    if next
        .selected_row
        .as_ref()
        .is_none_or(|(ix, _)| *ix != guard.row)
        || next.metrics != Some(guard.metrics)
    {
        return false;
    }
    let Some(tops) = next.tops() else {
        return false;
    };
    let layout = next.layout(
        f32::from(guard.viewport.size.height),
        -f32::from(guard.scroll_offset.y),
    );
    let Some(rank) = layout
        .slots
        .iter()
        .position(|slot| matches!(slot, sidebar_sticky::StickySlot::Row(ix) if *ix == guard.row))
    else {
        return false;
    };
    let y = sidebar_sticky::row_y(
        &tops,
        guard.row,
        rank,
        layout.slots.len(),
        -f32::from(guard.scroll_offset.y),
        f32::from(guard.viewport.size.height),
    );
    (px(y) + guard.viewport.top() - guard.bounds.top()).abs() > px(0.5)
}

const HEADER_SCROLL_DURATION: std::time::Duration = std::time::Duration::from_millis(150);

pub(super) struct ScrollAnimation {
    repo_id: RepoId,
    row: usize,
    row_keys: Rc<[SharedString]>,
    start: f32,
    target: f32,
    last_offset: f32,
    started: Option<std::time::Instant>,
    bounds: Bounds<Pixels>,
    metrics: RowMetrics,
}

fn waiting_for_section_rows(repo: &RepoState, row: &BranchSidebarRow) -> bool {
    fn pending<T>(items: &Loadable<T>) -> bool {
        matches!(items, Loadable::Loading | Loadable::NotLoaded)
    }
    use BranchSidebarRow::*;
    match row {
        SectionHeader {
            section,
            collapsed: false,
            ..
        } => match section {
            BranchSection::Local => pending(&repo.branches),
            BranchSection::Remote => pending(&repo.remote_branches),
        },
        WorktreesHeader {
            collapsed: false, ..
        } => pending(&repo.worktrees),
        SubmodulesHeader {
            collapsed: false, ..
        } => pending(&repo.submodules),
        StashHeader {
            collapsed: false, ..
        } => pending(&repo.stashes),
        TagsHeader {
            collapsed: false, ..
        } => pending(&repo.tags),
        _ => false,
    }
}

fn animated_scroll_offset(start: f32, target: f32, elapsed: std::time::Duration) -> f32 {
    let t = (elapsed.as_secs_f32() / HEADER_SCROLL_DURATION.as_secs_f32()).clamp(0.0, 1.0);
    start + (target - start) * (1.0 - (1.0 - t).powi(3))
}

fn navigation_destination(
    context: &StickyContext,
    tops: &RowTops,
    ix: usize,
    center: bool,
    height: f32,
) -> f32 {
    let mut offset = tops.top(ix).max(0.0);
    for _ in 0..3 {
        let layout = context.layout(height, offset);
        let headers = layout
            .slots
            .iter()
            .map(sidebar_sticky::StickySlot::row)
            .collect::<Vec<_>>();
        offset = sidebar_sticky::navigation_offset(ix, &headers, height, tops, center);
    }
    offset
}

fn keyboard_destination(
    context: &StickyContext,
    tops: &RowTops,
    ix: usize,
    height: f32,
    mut scroll: f32,
) -> f32 {
    let details = matches!(
        context.rows.get(ix + 1),
        Some(BranchSidebarRow::ItemDetails { .. })
    );
    let bottom = tops.bottom(ix + usize::from(details));
    for _ in 0..3 {
        let layout = context.layout(height, scroll);
        let before = layout.slots.partition_point(|slot| slot.row() < ix);
        let after = layout.slots.iter().filter(|slot| slot.row() > ix).count();
        let latest = tops.top(ix) - before as f32 * tops.line();
        let earliest = bottom + after as f32 * tops.line() - height;
        scroll = scroll
            .clamp(earliest.min(latest), latest)
            .clamp(0.0, (tops.total() - height).max(0.0));
    }
    scroll
}

#[derive(Clone)]
pub(super) enum NavigationTarget {
    Keyboard,
    Header(SharedString),
    Branch(BranchMenuTarget),
    RowKey(SharedString),
}

impl SidebarPaneView {
    /// A first click may add offscreen ancestors above this row. Keep its hit
    /// target in place until the pointer leaves or the user changes the view,
    /// so a native double click still reaches the same branch on every OS.
    pub(in crate::view) fn retain_sidebar_click_target(
        &mut self,
        row: usize,
        surface: SidebarRowSurface,
        event: &ClickEvent,
    ) {
        if !matches!(surface, SidebarRowSurface::Tree | SidebarRowSurface::Pins)
            || event.mouse_position().is_none()
        {
            return;
        }
        let Some(context) = &mut self.sticky_context else {
            return;
        };
        let (Some(metrics), Some(tops)) = (context.metrics, context.tops()) else {
            return;
        };
        let handle = self.branches_scroll.0.borrow();
        let viewport = handle.base_handle.bounds();
        let scroll_offset = handle.base_handle.offset();
        let bounds = Bounds::new(
            point(
                viewport.left(),
                viewport.top() + scroll_offset.y + px(tops.top(row)),
            ),
            gpui::size(viewport.size.width, px(tops.bottom(row) - tops.top(row))),
        );
        if bounds.contains(&event.position()) {
            context.click_guard = Some(StickyClickGuard {
                row,
                bounds,
                viewport,
                scroll_offset,
                metrics,
                held: false,
            });
        }
    }

    pub(super) fn clear_sidebar_click_target(&mut self) -> bool {
        self.sticky_context
            .as_mut()
            .and_then(|context| context.click_guard.take())
            .is_some()
    }

    pub(super) fn sidebar_click_target_bounds(&self) -> Option<Bounds<Pixels>> {
        self.sticky_context
            .as_ref()?
            .click_guard
            .map(|guard| guard.bounds)
    }

    pub(in crate::view) fn sidebar_selected_tip(&mut self) -> Option<CommitId> {
        let repo = self.active_repo()?;
        let fingerprint = BranchSidebarFingerprint::from_repo(repo);
        if let Some(cache) = &self.sidebar_selection_cache
            && cache.repo_id == repo.id
            && cache.fingerprint == fingerprint
            && cache.selected == self.selected_branch
        {
            return cache.tip.clone();
        }
        let tip = self
            .selected_branch
            .as_ref()
            .filter(|s| s.repo_id == repo.id)
            .and_then(|s| branch_commit_id(repo, &s.target));
        self.sidebar_selection_cache = Some(SelectionCache {
            repo_id: repo.id,
            fingerprint,
            selected: self.selected_branch.clone(),
            tip: tip.clone(),
        });
        tip
    }

    pub(super) fn update_sticky_context(&mut self, presentation: &SidebarPresentation) {
        // A selected pin can disappear after unpinning, collapsing or filtering.
        // Reconcile once per presentation change, not on every scroll frame.
        if let Some(key) = &self.selected_branch_pin_key
            && !self
                .sticky_context
                .as_ref()
                .is_some_and(|context| Rc::ptr_eq(&context.rows, &presentation.rows))
            && !presentation.row_keys[..presentation.pins.len()].contains(key)
        {
            self.selected_branch_pin_key = None;
        }
        let tip = self.sidebar_selected_tip();
        let Some(repo) = self.active_repo() else {
            return;
        };
        let head = match &repo.head_branch {
            Loadable::Ready(head) if head != "HEAD" => Some(head.as_str()),
            _ => None,
        };
        let selected = self
            .selected_branch()
            .filter(|selected| {
                selected.repo_id == repo.id
                    && tip.is_some()
                    && tip == repo.history_state.selected_commit
            })
            .map(|selected| &selected.target);
        let same_rows = self
            .sticky_context
            .as_ref()
            .is_some_and(|context| Rc::ptr_eq(&context.rows, &presentation.rows));
        let click_guard = self.sticky_context.as_ref().and_then(|context| {
            context.click_guard.filter(|guard| {
                let handle = self.branches_scroll.0.borrow();
                (same_rows || only_rows_below_changed(context, presentation, guard.row))
                    && context.head.as_deref() == head
                    && self.pending_sidebar_navigation.is_none()
                    && guard.viewport == handle.base_handle.bounds()
                    && guard.scroll_offset == handle.base_handle.offset()
            })
        });
        // Rows that changed below the clicked one, as its details opening,
        // move nothing up to it: the guard moves to the new rows as it is.
        let click_guard = if same_rows {
            click_guard
        } else {
            click_guard.map(|guard| StickyClickGuard {
                held: false,
                ..guard
            })
        };
        if same_rows && click_guard.is_some_and(|guard| guard.held) {
            return;
        }
        // A clicked branch counts as selected only once the history selects
        // its tip; until then keep the old paths instead of dropping them.
        let selection_pending = self
            .selected_branch()
            .is_some_and(|selected| selected.repo_id == repo.id)
            && tip.is_some()
            && tip != repo.history_state.selected_commit;
        if same_rows && click_guard.is_some() && selection_pending {
            return;
        }
        if let Some(context) = &self.sticky_context
            && Rc::ptr_eq(&context.rows, &presentation.rows)
            && context.head.as_deref() == head
            && context.selected.as_ref() == selected
            && context.selected_pin_key == self.selected_branch_pin_key
        {
            return;
        }
        let current = head
            .filter(|head| {
                matches!(
                    &repo.branches,
                    Loadable::Ready(branches) if branches.iter().any(|branch| branch.name == *head)
                )
            })
            .map(BranchMenuTarget::local);
        let head = head.map(str::to_owned);
        let anchor = self.sticky_context.as_ref().and_then(|old| {
            if old.anchor.is_some() || Rc::ptr_eq(&old.rows, &presentation.rows) {
                return old.anchor.clone();
            }
            old.capture_anchor(&self.branches_scroll)
        });
        let metrics = self.sticky_context.as_ref().and_then(|old| old.metrics);
        // New rows under a pending click keep the old paths, as unchanged
        // rows do above.
        let (selected, selected_pin_key) = match &self.sticky_context {
            Some(old) if click_guard.is_some() && selection_pending => {
                (old.selected.clone(), old.selected_pin_key.clone())
            }
            _ => (selected.cloned(), self.selected_branch_pin_key.clone()),
        };
        let next = sticky_context_for(
            presentation,
            StickyInputs {
                head: head.clone(),
                current: current.clone(),
                selected,
                selected_pin_key,
                anchor: anchor.clone(),
                metrics,
                click_guard,
            },
        );
        // A guard comes from the old context, so there is one to hold.
        if let Some(guard) = click_guard
            && guard_row_moves(&next, guard)
            && let Some(old) = self.sticky_context.as_mut()
        {
            let guard = StickyClickGuard {
                held: true,
                ..guard
            };
            if same_rows {
                // Cache this decision: waiting for another input must not
                // rebuild the branch paths on each hover/redraw frame.
                old.click_guard = Some(guard);
                return;
            }
            // New rows, such as the clicked row's details: lay them out with
            // the paths that were stuck before, until the pointer leaves.
            let held = sticky_context_for(
                presentation,
                StickyInputs {
                    head,
                    current,
                    selected: old.selected.clone(),
                    selected_pin_key: old.selected_pin_key.clone(),
                    anchor,
                    metrics,
                    click_guard: Some(guard),
                },
            );
            *old = held;
            return;
        }
        self.sticky_context = Some(next);
    }

    /// Keeps row `ix` where it is drawn when the rows next change, such as
    /// its details opening or folding under it.
    pub(super) fn keep_sidebar_row_in_place(&mut self, ix: usize) {
        let scroll = -f32::from(self.branches_scroll.0.borrow().base_handle.offset().y);
        let Some(context) = &mut self.sticky_context else {
            return;
        };
        let Some(tops) = context.tops() else {
            return;
        };
        // At the top nothing above can move it; the list stays put.
        if scroll <= 0.0 || tops.line() <= 0.0 {
            return;
        }
        if let Some(key) = context.row_keys.get(ix).cloned() {
            context.anchor = Some((key, (tops.top(ix) - scroll) / tops.line()));
        }
    }

    #[cfg(test)]
    pub(super) fn sidebar_row_tops_for_test(&self) -> RowTops {
        self.sticky_context
            .as_ref()
            .and_then(StickyContext::tops)
            .expect("the sidebar has drawn its rows")
    }

    pub(super) fn sidebar_row_stuck(&self, ix: usize) -> bool {
        let Some(context) = &self.sticky_context else {
            return false;
        };
        let Some(tops) = context.tops() else {
            return false;
        };
        let handle = self.branches_scroll.0.borrow();
        let height = f32::from(handle.base_handle.bounds().size.height);
        let scroll = -f32::from(handle.base_handle.offset().y);
        let layout = context.layout(height, scroll);
        let Some(rank) = layout.slots.iter().position(|slot| slot.row() == ix) else {
            return false;
        };
        sidebar_sticky::row_y(&tops, ix, rank, layout.slots.len(), scroll, height)
            != tops.top(ix) - scroll
    }

    pub(in crate::view) fn decorated_sidebar_rows(&self) -> Rc<[usize]> {
        let Some(context) = &self.sticky_context else {
            return Rc::from([]);
        };
        let handle = self.branches_scroll.0.borrow();
        let Some(size) = handle.last_item_size else {
            return Rc::from([]);
        };
        context
            .layout(
                f32::from(size.item.height),
                -f32::from(handle.base_handle.offset().y),
            )
            .rows
    }

    pub(in crate::view) fn navigate_sidebar_row(
        &mut self,
        ix: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(key) = self
            .sticky_context
            .as_ref()
            .and_then(|context| context.row_keys.get(ix))
            .cloned()
        {
            self.navigate_sidebar_row_key(key, cx);
        }
    }

    pub(in crate::view) fn navigate_sidebar_row_key(
        &mut self,
        key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_sidebar_navigation = Some(NavigationTarget::RowKey(key));
        self.clear_sidebar_click_target();
        cx.notify();
    }

    pub(in crate::view) fn navigate_sidebar_header(
        &mut self,
        key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_sidebar_navigation = Some(NavigationTarget::Header(key));
        self.clear_sidebar_click_target();
        cx.notify();
    }

    /// The tops the list lays `rows` out at, from the sticky context's cache
    /// when it holds these rows. A metrics change re-anchors the scroll.
    pub(super) fn sidebar_row_tops(
        &mut self,
        presentation: &SidebarPresentation,
        metrics: RowMetrics,
    ) -> RowTops {
        match &mut self.sticky_context {
            Some(context) if Rc::ptr_eq(&context.rows, &presentation.rows) => {
                context.set_metrics(metrics, &self.branches_scroll);
                context
                    .tops()
                    .unwrap_or_else(|| RowTops::new(&presentation.heights, metrics))
            }
            _ => RowTops::new(&presentation.heights, metrics),
        }
    }

    pub(super) fn prepare_sidebar_scroll(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.sticky_context.as_ref().is_some_and(|context| {
            context.click_guard.is_some_and(|guard| {
                guard.viewport != bounds || Some(guard.metrics) != context.metrics
            })
        }) {
            self.clear_sidebar_click_target();
        }
        let Some(presentation) = self.branch_sidebar_presentation_cached() else {
            return;
        };
        let Some(context) = self.sticky_context.as_mut() else {
            return;
        };
        let (Some(metrics), Some(tops)) = (context.metrics, context.tops()) else {
            return;
        };
        let height = f32::from(bounds.size.height);
        let row_height = tops.line();
        let navigation = self.pending_sidebar_navigation.take();
        let target = navigation.as_ref().and_then(|target| match target {
            NavigationTarget::Keyboard => self.keyboard_row.as_ref().map(|cursor| (cursor.index, false)),
            NavigationTarget::Header(key) => presentation
                .structure
                .headers
                .get(key)
                .copied()
                .map(|ix| (ix, false)),
            NavigationTarget::RowKey(key) => presentation.row_keys.iter().position(|candidate| candidate == key).map(|ix| (ix, false)),
            NavigationTarget::Branch(target) => presentation
                .rows
                .iter()
                .rposition(|row| matches!(row, BranchSidebarRow::Branch { target: candidate, .. } if candidate == target))
                .map(|ix| (ix, true)),
        });
        let offset = if let Some((ix, center)) = target {
            context.anchor = None;
            let current = -f32::from(self.branches_scroll.0.borrow().base_handle.offset().y);
            let keyboard = matches!(navigation, Some(NavigationTarget::Keyboard));
            let offset = if keyboard {
                keyboard_destination(context, &tops, ix, height, current)
            } else {
                navigation_destination(context, &tops, ix, center, height)
            };
            self.sidebar_scroll_animation = None;
            let animate = !keyboard
                && !center
                && crate::ui_runtime::current().uses_pane_animations()
                && !cx.reduce_motion()
                && self.collapsed_popover_section.is_none()
                && (current - offset).abs() > 0.5;
            if (animate || matches!(navigation, Some(NavigationTarget::Header(_))))
                && let Some(repo_id) = self.state.active_repo
            {
                self.sidebar_scroll_animation = Some(ScrollAnimation {
                    repo_id,
                    row: ix,
                    row_keys: Rc::clone(&presentation.row_keys),
                    start: current,
                    target: offset,
                    last_offset: current,
                    started: animate.then(std::time::Instant::now),
                    bounds,
                    metrics,
                });
            }
            self.sidebar_scroll_animation.is_none().then_some(offset)
        } else {
            if self.sidebar_scroll_animation.is_some() {
                context.anchor = None;
            }
            context.anchor.take().and_then(|(anchor, y)| {
                presentation
                    .row_keys
                    .iter()
                    .position(|key| key == &anchor)
                    .map(|ix| {
                        (tops.top(ix) - y * row_height).clamp(0.0, (tops.total() - height).max(0.0))
                    })
            })
        };
        let mut offset = offset;
        if let Some(mut animation) = self.sidebar_scroll_animation.take() {
            let current = -f32::from(self.branches_scroll.0.borrow().base_handle.offset().y);
            let valid = self.state.active_repo == Some(animation.repo_id)
                && self.state.sidebar_mode == SidebarMode::Branches
                && bounds == animation.bounds
                && metrics == animation.metrics
                && (current - animation.last_offset).abs() <= 0.5;
            if valid {
                let mut target_exists = true;
                if !Rc::ptr_eq(&animation.row_keys, &presentation.row_keys) {
                    if let Some(ix) = presentation
                        .row_keys
                        .iter()
                        .position(|key| *key == animation.row_keys[animation.row])
                    {
                        animation.row = ix;
                        animation.target =
                            navigation_destination(context, &tops, ix, false, height);
                        animation.row_keys = Rc::clone(&presentation.row_keys);
                    } else {
                        target_exists = false;
                    }
                }
                if target_exists {
                    let elapsed = animation
                        .started
                        .map_or(HEADER_SCROLL_DURATION, |start| start.elapsed());
                    let next = animated_scroll_offset(animation.start, animation.target, elapsed)
                        .clamp(0.0, (tops.total() - height).max(0.0));
                    offset = Some(next);
                    animation.last_offset = next;
                    let moving = elapsed < HEADER_SCROLL_DURATION;
                    if moving {
                        cx.on_next_frame(window, |_, _, cx| cx.notify());
                    }
                    if moving
                        || self.active_repo().is_some_and(|repo| {
                            waiting_for_section_rows(repo, &presentation.rows[animation.row])
                        })
                    {
                        self.sidebar_scroll_animation = Some(animation);
                    }
                }
            }
        }
        if let Some(offset) = offset {
            let mut handle = self.branches_scroll.0.borrow_mut();
            handle.deferred_scroll_to_item = None;
            handle.base_handle.set_offset(point(px(0.0), px(-offset)));
        }
    }

    pub(in crate::view) fn sidebar_ancestor_menu_entries(
        &self,
        section: BranchSection,
    ) -> Vec<(SharedString, SharedString)> {
        let Some(context) = &self.sticky_context else {
            return Vec::new();
        };
        context
            .eligible_rows
            .iter()
            .filter_map(|ix| {
                let row = &context.rows[*ix];
                if sidebar_sticky::owning_section(row) != Some(section) {
                    return None;
                }
                let label = match row {
                    BranchSidebarRow::RemoteHeader { name, .. } => name.clone(),
                    BranchSidebarRow::GroupHeader { path, remote, .. } => match remote {
                        Some(remote) => format!("{remote}/{path}/").into(),
                        None => format!("{path}/").into(),
                    },
                    _ => return None,
                };
                Some((label, sidebar_sticky::header_key(row)?.clone()))
            })
            .collect()
    }

    pub(in crate::view) fn sidebar_pin_overflow_entries(
        &self,
        bottom: bool,
    ) -> Vec<(SharedString, SharedString)> {
        let Some(context) = &self.sticky_context else {
            return Vec::new();
        };
        let cache = context.layout_cache.borrow();
        let Some((_, layout)) = cache.as_ref() else {
            return Vec::new();
        };
        let Some(range) = layout.slots.iter().find_map(|slot| match slot {
            sidebar_sticky::StickySlot::Overflow {
                bottom: edge,
                roots,
                ..
            } if *edge == bottom => Some(roots.clone()),
            _ => None,
        }) else {
            return Vec::new();
        };
        context.pin_roots[range]
            .iter()
            .filter(|ix| layout.rows.binary_search(ix).is_err())
            .filter_map(|ix| {
                let label = match &context.rows[*ix] {
                    BranchSidebarRow::Branch { name, .. } => name.clone(),
                    BranchSidebarRow::GroupHeader { label, .. } => label.clone(),
                    _ => return None,
                };
                Some((label, context.row_keys[*ix].clone()))
            })
            .collect()
    }
}

pub(super) struct StickyRows {
    pub(super) view: Entity<SidebarPaneView>,
}

impl VariableHeightListDecoration for StickyRows {
    fn compute(
        &self,
        _range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.view.update(cx, |this, cx| {
            let Some(presentation) = this.branch_sidebar_presentation_cached() else {
                return div().into_any();
            };
            // The list lays rows out at these tops, so stuck rows share them.
            let Some((context, tops)) = this
                .sticky_context
                .as_ref()
                .and_then(|context| Some((context, context.tops()?)))
            else {
                return div().into_any();
            };
            let layout = context.layout(f32::from(bounds.size.height), -f32::from(scroll_offset.y));
            let compact = context
                .fitted_rows(f32::from(bounds.size.height), tops.line())
                .is_some_and(|rows| rows.len() < context.eligible_rows.len());
            let elements = Self::render_rows(
                this,
                &presentation,
                layout,
                &tops,
                compact,
                bounds,
                scroll_offset,
                window,
                cx,
            );
            div()
                .relative()
                .size_full()
                .children(elements)
                .into_any_element()
        })
    }
}

impl StickyRows {
    #[allow(clippy::too_many_arguments)]
    fn render_rows(
        this: &mut SidebarPaneView,
        presentation: &SidebarPresentation,
        layout: sidebar_sticky::StickyLayout,
        tops: &RowTops,
        compact: bool,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> Vec<AnyElement> {
        let content_inset = ui_scale::design_px_from_percent(
            components::ROW_HIGHLIGHT_INSET_PX,
            ui_scale::current(cx).percent,
        );
        let row_height = px(tops.line());
        let position = |rank, ix| {
            let natural_y = tops.top(ix) + f32::from(scroll_offset.y);
            let y = sidebar_sticky::row_y(
                tops,
                ix,
                rank,
                layout.slots.len(),
                -f32::from(scroll_offset.y),
                f32::from(bounds.size.height),
            );
            (y, y != natural_y)
        };
        let rendered = SidebarPaneView::render_sidebar_rows(
            this,
            layout
                .slots
                .iter()
                .enumerate()
                .filter_map(|(rank, slot)| match slot {
                    sidebar_sticky::StickySlot::Row(ix) => Some((*ix, position(rank, *ix).1)),
                    _ => None,
                }),
            SidebarRowSurface::Sticky { compact },
            presentation.clone(),
            window,
            cx,
        );
        let mut rendered = rendered.into_iter();
        let background = AppTheme::current(cx).colors.surface.chrome;
        layout
            .slots
            .iter()
            .enumerate()
            .map(|(rank, slot)| {
                let ix = slot.row();
                let (y, stuck) = position(rank, ix);
                if let sidebar_sticky::StickySlot::Overflow { bottom, roots, .. } = slot {
                    let bottom = *bottom;
                    let count = roots.len()
                        - layout
                            .rows
                            .iter()
                            .filter(|ix| {
                                presentation.structure.pin_roots[roots.clone()]
                                    .binary_search(ix)
                                    .is_ok()
                            })
                            .count();
                    return div()
                        .id(if bottom {
                            "sidebar_more_pins_bottom"
                        } else {
                            "sidebar_more_pins_top"
                        })
                        .debug_selector(move || {
                            if bottom {
                                "sidebar_more_pins_bottom"
                            } else {
                                "sidebar_more_pins_top"
                            }
                            .to_owned()
                        })
                        .absolute()
                        .left(-scroll_offset.x)
                        .top(px(y) - scroll_offset.y)
                        .w(bounds.size.width)
                        .h(row_height)
                        .bg(background)
                        .block_mouse_except_scroll()
                        .flex()
                        .items_center()
                        .px(content_inset)
                        .text_size(AppTheme::current(cx).ui_text(12.0))
                        .text_color(AppTheme::current(cx).colors.foreground.primary)
                        .child(format!("More pinned items ({count})"))
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(move |this, e: &ClickEvent, window, cx| {
                                let root = this.root_view.clone();
                                let position = e.position();
                                if let Some(repo_id) = this.active_repo_id() {
                                    window.defer(cx, move |window, cx| {
                                        let _ = root.update(cx, |root, cx| {
                                            root.open_popover_at(
                                                PopoverKind::SidebarPinnedOverflow {
                                                    repo_id,
                                                    bottom,
                                                },
                                                position,
                                                window,
                                                cx,
                                            )
                                        });
                                    });
                                }
                            }),
                        )
                        .into_any_element();
                }
                let element = rendered.next().unwrap();
                let header_key = sidebar_sticky::header_key(&presentation.rows[ix]);
                let key = presentation.row_keys[ix].clone();
                let is_header = header_key.is_some();
                let is_selected = this
                    .sticky_context
                    .as_ref()
                    .and_then(|context| context.selected_row.as_ref())
                    .is_some_and(|(row, _)| *row == ix);
                let mut row = div()
                    .id(key)
                    .absolute()
                    .debug_selector(move || {
                        if is_header {
                            format!("sidebar_sticky_header_{ix}")
                        } else if is_selected {
                            "sidebar_sticky_selected_branch".to_string()
                        } else {
                            format!("sidebar_sticky_pin_{ix}")
                        }
                    })
                    .left(-scroll_offset.x)
                    .top(px(y) - scroll_offset.y)
                    .w(bounds.size.width)
                    .h(row_height)
                    .bg(background)
                    .block_mouse_except_scroll()
                    .child(element);
                if compact
                    && let BranchSidebarRow::SectionHeader { section, .. } = &presentation.rows[ix]
                    && this.sticky_context.as_ref().is_some_and(|context| {
                        context.eligible_rows.iter().any(|ix| {
                            sidebar_sticky::owning_section(&context.rows[*ix]) == Some(*section)
                        })
                    })
                    && let Some(repo_id) = this.active_repo_id()
                {
                    let section = *section;
                    row = row.child(
                        div()
                            .id(("sidebar_ancestor_menu", ix))
                            .debug_selector(move || format!("sidebar_ancestor_menu_{ix}"))
                            .absolute()
                            // Keep the control clear of the overlay scrollbar,
                            // even though the row background reaches the edge.
                            .right(content_inset)
                            .top_0()
                            .w(row_height)
                            .h(row_height)
                            .bg(background)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("…")
                            .on_activate(
                                false,
                                controls::ControlActivation::Nested,
                                cx.listener(move |this, e: &ClickEvent, window, cx| {
                                    // The menu reads this pane's active paths when
                                    // opening. Release its click-handler update first.
                                    let root = this.root_view.clone();
                                    let position = e.position();
                                    window.defer(cx, move |window, cx| {
                                        let _ = root.update(cx, |root, cx| {
                                            root.open_popover_at(
                                                PopoverKind::SidebarAncestorMenu {
                                                    repo_id,
                                                    section,
                                                },
                                                position,
                                                window,
                                                cx,
                                            );
                                        });
                                    });
                                }),
                            ),
                    );
                }
                if is_header && stuck && !AppTheme::current(cx).is_dark {
                    let natural_y = tops.top(ix) + f32::from(scroll_offset.y);
                    row = row.child(
                        div()
                            .debug_selector(move || format!("sidebar_sticky_divider_{ix}"))
                            .absolute()
                            .left_0()
                            .right_0()
                            .h(px(1.0))
                            .when(y > natural_y, |line| line.bottom_0())
                            .when(y < natural_y, |line| line.top_0())
                            .bg(AppTheme::current(cx).colors.stroke.subtle),
                    );
                }
                row.into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
#[gpui::test]
fn review_fractional_sidebar_rows_share_the_decoration_geometry(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support::{self, TestBackend};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let state = super::long_list_tests::branch_fixture(18);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    for (scale, display_scale) in [(100, 1.0), (139, 1.25), (139, 1.5), (133, 1.25)] {
        cx.update(|window, app| {
            window.set_scale_factor(display_scale);
            ui_scale::set_default(app, scale);
            view.update(app, |view, cx| view.notify_font_preferences_changed(cx));
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            let pane = pane.read(app);
            let context = pane.sticky_context.as_ref().unwrap();
            let before = context.layout_cache.borrow().as_ref().unwrap().0;
            pane.decorated_sidebar_rows();
            let after = context.layout_cache.borrow().as_ref().unwrap().0;
            assert_eq!(
                before, after,
                "row rendering and decoration disagree at {scale}% / {display_scale}x"
            );
        });
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;

    #[gpui::test]
    fn header_animation_retargets_and_manual_scrolling_cancels(cx: &mut gpui::TestAppContext) {
        use crate::view::test_support::{self, TestBackend};
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        let mut state = super::super::long_list_tests::branch_fixture(10_000);
        Arc::make_mut(&mut state).repos[0].stashes =
            super::super::long_list_tests::fixture(100, CollapsedSidebarSection::Stashes).repos[0]
                .stashes
                .clone();
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
            })
        });
        test_support::redraw(cx);
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(300.0), px(500.0)));
        cx.update(|window, app| {
            pane.update(app, |pane, cx| {
                crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::live(), || {
                    pane.navigate_sidebar_header(
                        branch_sidebar::stash_section_storage_key().into(),
                        cx,
                    );
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    let animation = pane
                        .sidebar_scroll_animation
                        .as_mut()
                        .expect("live header navigation animates");
                    assert!(animation.target > animation.start + 10_000.0);
                    animation.started =
                        Some(std::time::Instant::now() - std::time::Duration::from_millis(50));
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    let offset = -f32::from(pane.branches_scroll.0.borrow().base_handle.offset().y);
                    let animation = pane.sidebar_scroll_animation.as_ref().unwrap();
                    assert!(offset > animation.start && offset < animation.target);

                    pane.navigate_sidebar_header(
                        branch_sidebar::local_section_storage_key().into(),
                        cx,
                    );
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    let animation = pane
                        .sidebar_scroll_animation
                        .as_ref()
                        .expect("second click retargets");
                    assert!((animation.start - offset).abs() < 0.5);
                    assert!(animation.target < animation.start);

                    // A scrollbar changes the actual offset between frames.
                    pane.branches_scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.0), px(-125.0)));
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    assert!(pane.sidebar_scroll_animation.is_none());
                    assert_eq!(
                        pane.branches_scroll.0.borrow().base_handle.offset().y,
                        px(-125.0)
                    );

                    pane.navigate_sidebar_header(
                        branch_sidebar::stash_section_storage_key().into(),
                        cx,
                    );
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    let target = pane.sidebar_scroll_animation.as_ref().unwrap().target;
                    pane.sidebar_scroll_animation.as_mut().unwrap().started =
                        Some(std::time::Instant::now() - std::time::Duration::from_millis(150));
                    pane.prepare_sidebar_scroll(bounds, window, cx);
                    assert!(pane.sidebar_scroll_animation.is_none());
                    assert_eq!(
                        -f32::from(pane.branches_scroll.0.borrow().base_handle.offset().y),
                        target
                    );
                });
                // Deterministic runtime preserves existing exact-offset tests.
                // Worktrees is the first section, so it scrolls to the top.
                pane.navigate_sidebar_header(
                    branch_sidebar::worktrees_section_storage_key().into(),
                    cx,
                );
                pane.prepare_sidebar_scroll(bounds, window, cx);
                assert!(pane.sidebar_scroll_animation.is_none());
                assert_eq!(
                    pane.branches_scroll.0.borrow().base_handle.offset().y,
                    px(0.0)
                );
            })
        });
    }
    #[test]
    fn header_scroll_is_fast_monotonic_and_finishes_at_the_exact_destination() {
        for (start, target) in [(0.0, 24000.0), (24000.0, 0.0)] {
            assert_eq!(
                animated_scroll_offset(start, target, std::time::Duration::ZERO),
                start
            );
            let halfway =
                animated_scroll_offset(start, target, std::time::Duration::from_millis(75));
            assert!(halfway > start.min(target) && halfway < start.max(target));
            assert_eq!(
                animated_scroll_offset(start, target, HEADER_SCROLL_DURATION),
                target
            );
            assert_eq!(
                animated_scroll_offset(start, target, std::time::Duration::from_secs(1)),
                target
            );
        }
    }
}
