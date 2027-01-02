use super::super::path_display;
use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::lane_colors::{
    BranchLaneColors, BranchLaneColorsCache, LaneTone, SelectedLaneColors, detached_head, lane_rgba,
};
use crate::view::repository_names;
use gitcomet_core::domain::{DIVERGENCE_COUNT_CAP, HeadTracking};
use gitcomet_extension_api::RepositoryTabEdge;
use gitcomet_state::model::RepoTrackingState;
use gitcomet_state::msg::RepoTabSource;
use layout::{Content, GroupSpan, Header, Slot};
use rustc_hash::FxHasher;
use std::ops::RangeInclusive;
use std::path::Path;

mod drag;
mod layout;
mod status;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

pub(in super::super) struct RepoTabsBarView {
    store: Arc<AppStore>,
    state: Arc<AppState>,
    tab_colors: BranchLaneColorsCache,
    selected_lanes: Entity<SelectedLaneColors>,
    _ui_model_subscription: gpui::Subscription,
    root_view: WeakEntity<GitCometView>,
    open_terminal_repo_ids: FxHashSet<RepoId>,
    external_folder_drag_active: bool,
    external_folder_drag_hovered: bool,
    /// Whether a hovered tab shows its close button. Middle-click and the
    /// context menu close a tab regardless.
    show_close_button: bool,

    hovered_repo_tab: Option<RepoId>,
    /// Left-pressed tab, tracked so its text fade matches the tab's active fill.
    pressed_repo_tab: Option<RepoId>,
    active_context_menu_invoker: Option<SharedString>,
    repo_tab_spinner_delay: Option<RepoTabSpinnerDelayState>,
    repo_tab_spinner_delay_seq: u64,
    /// Show the busy spinner only once a load outlasts the delay.
    uses_spinner_delay: bool,
    notify_fingerprint: u64,
    repo_tab_drag_visual: Option<RepoTabDragVisual>,
    tab_scroll: components::TabBarScroll,
    collapsed: FxHashSet<Arc<Path>>,
    slots: Vec<Slot>,
    group_names: Vec<SharedString>,
    window_width: Pixels,
    /// Active repo the strip last scrolled into view, so a repo the user
    /// switched to is revealed without fighting manual scrolling.
    revealed_repo: Option<RepoId>,
    /// Reveal still owed to a repo, with the frames already spent on it.
    pending_reveal: Option<(RepoId, u8)>,
    /// Timestamp of the last edge-drag auto-scroll step, for pacing the next.
    drag_scroll_tick: Option<Instant>,
    /// What extensions say goes on in each open repository.
    tab_statuses: Option<status::TabStatuses>,
}

#[derive(Clone, Debug)]
struct RepoTabDrag {
    source: RepoTabSource,
    window: gpui::WindowId,
    cursor_offset_x: Rc<Cell<Pixels>>,
    tab_width: Rc<Cell<Pixels>>,
    direction_anchor_x: Rc<Cell<Pixels>>,
    direction: Rc<Cell<i8>>,
}

impl RepoTabDrag {
    fn center_x(&self, cursor_x: Pixels) -> Pixels {
        let width = self.tab_width.get();
        if width == px(0.0) {
            cursor_x
        } else {
            cursor_x - self.cursor_offset_x.get() + width / 2.0
        }
    }

    fn update_direction(&self, cursor_x: Pixels, reversal_threshold: Pixels) -> i8 {
        let (direction, anchor_x) = repo_tab_drag_direction(
            self.direction.get(),
            self.direction_anchor_x.get(),
            cursor_x,
            reversal_threshold,
        );
        self.direction.set(direction);
        self.direction_anchor_x.set(anchor_x);
        direction
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RepoTabDragVisual {
    source: RepoTabSource,
    left: Pixels,
}

struct RepoTabDragCarrier;

impl Render for RepoTabDragCarrier {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // GPUI's drag machinery requires a preview entity. This empty one
        // paints nothing: the real tab remains in the strip and is what reorders.
        div().size(px(1.0))
    }
}

const REPO_TAB_SLIDE_DURATION: Duration = Duration::from_millis(100);
const REPO_TAB_TAKEOVER_BIAS: f32 = 0.25;
/// Ignore tiny pointer reversals while neighbouring tabs are sliding into
/// their new slots. Without this dead band, trackpad noise can reverse the
/// takeover bias every frame and make the same two tabs trade places rapidly.
const REPO_TAB_DIRECTION_REVERSAL_PX: f32 = 12.0;
/// How close to a strip edge a dragged tab has to get before the strip starts
/// scrolling under it.
const REPO_TAB_DRAG_EDGE_PX: f32 = 40.0;
/// Speed of that scroll. Fast enough to cross a full strip in about a second,
/// slow enough to drop the tab on a specific neighbour.
const REPO_TAB_DRAG_SCROLL_PX_PER_SEC: f32 = 700.0;
/// Ceiling on the gap between two auto-scroll steps, so a stalled frame can't
/// launch the strip across several tabs at once.
const REPO_TAB_DRAG_SCROLL_MAX_STEP: Duration = Duration::from_millis(50);
/// Shared label-row geometry. Keeping an explicit line box lets the text,
/// status glyph, and close button all center on the same title-bar axis. Every
/// size here is fixed: the strip lives in the title bar, which stays outside
/// the appearance system (see `chrome::chrome_scale`).
const REPO_TAB_FONT_SIZE_PX: f32 = 13.0;
const REPO_TAB_CONTENT_HEIGHT_PX: f32 = 18.0;
const REPO_TAB_STATUS_SIZE_PX: f32 = components::REPOSITORY_BADGE_SIZE_PX;
/// An extension's status icon, drawn inside the box its edge keeps for it.
const REPO_TAB_STATUS_ICON_SIZE_PX: f32 = 14.0;
const REPO_TAB_LABEL_GAP_PX: f32 = 6.0;
const REPO_TAB_CLOSE_FADE_WIDTH_PX: f32 = 16.0;
pub(in crate::view) const REPO_TAB_SIDE_PADDING_PX: f32 = 14.0;
const WORKTREE_TAB_SIDE_PADDING_PX: f32 = 8.0;
const JOINED_TAB_SIDE_PADDING_PX: f32 = 6.0;
const REPO_TAB_HOVER_BOX_X_OVERHANG_PX: f32 = 4.0;
const REPO_TAB_HOVER_BOX_Y_OVERHANG_PX: f32 = 3.0;
const REPO_TAB_HOVER_BOX_RADIUS_PX: f32 = 4.0;
/// The label plate, overhang included, has to fit the tab it sits in, and it
/// has to cover the close button it shares a hover surface with. Both sides are
/// fixed, so the check belongs in the build rather than in a test run.
const REPO_TAB_HOVER_BOX_HEIGHT_PX: f32 =
    REPO_TAB_CONTENT_HEIGHT_PX + REPO_TAB_HOVER_BOX_Y_OVERHANG_PX * 2.0;
const _: () = assert!(REPO_TAB_HOVER_BOX_HEIGHT_PX >= components::REMOVE_BUTTON_SIZE_PX);
const _: () = assert!(REPO_TAB_HOVER_BOX_HEIGHT_PX < components::Tab::CONTENT_HEIGHT_PX);

/// Returns the drag direction and its new high/low-water mark. A direction is
/// established immediately, but reversing it requires deliberate travel away
/// from the furthest point reached in the current direction.
fn repo_tab_drag_direction(
    direction: i8,
    anchor_x: Pixels,
    cursor_x: Pixels,
    reversal_threshold: Pixels,
) -> (i8, Pixels) {
    match direction {
        1 if cursor_x >= anchor_x => (1, cursor_x),
        1 if anchor_x - cursor_x >= reversal_threshold => (-1, cursor_x),
        1 => (1, anchor_x),
        -1 if cursor_x <= anchor_x => (-1, cursor_x),
        -1 if cursor_x - anchor_x >= reversal_threshold => (1, cursor_x),
        -1 => (-1, anchor_x),
        _ if cursor_x > anchor_x => (1, cursor_x),
        _ if cursor_x < anchor_x => (-1, cursor_x),
        _ => (0, anchor_x),
    }
}

fn repo_tab_text_width(label: SharedString, can_emphasize: bool, window: &mut Window) -> Pixels {
    if label.is_empty() {
        return px(0.0);
    }
    let mut run = window.text_style().to_run(label.len());
    if can_emphasize {
        run.font.weight = gpui::FontWeight::SEMIBOLD;
    }
    window
        .text_system()
        .shape_line(label, px(REPO_TAB_FONT_SIZE_PX), &[run])
        .width
}

/// Hover/pressed plate behind the tab's close action. Same danger tint the
/// picker rows' remove button wears (`components::REMOVE_BUTTON_*`), except it
/// is composited into an opaque fill: this button overlays repository text, so
/// a translucent plate would let the label show through.
#[cfg(test)]
fn repo_tab_close_button_fill(
    theme: AppTheme,
    background: gpui::Rgba,
    pressed: bool,
) -> gpui::Rgba {
    controls::InteractionStyle::destructive(theme).resolved_background(
        background,
        controls::InteractionState::default(),
        if pressed {
            controls::InteractionFeedback::Pressed
        } else {
            controls::InteractionFeedback::Hovered
        },
    )
}

impl GroupSpan {
    fn pinned_offset(self, scroll: &components::TabBarScroll) -> Pixels {
        let viewport = scroll.viewport();
        let Some(header) = scroll.tab_bounds(self.header) else {
            return px(0.0);
        };
        let Some(last) = scroll.tab_bounds(self.last) else {
            return px(0.0);
        };
        let room = viewport.size.width - header.size.width;
        if room < px(components::Tab::MIN_WIDTH_PX + components::Tab::HORIZONTAL_MARGIN_PX)
            || last.right() - header.left() <= viewport.size.width
        {
            return px(0.0);
        }
        (viewport.left() - header.left())
            .min(last.right() - header.right())
            .max(px(0.0))
    }

    fn content_left(self, scroll: &components::TabBarScroll) -> Pixels {
        let viewport = scroll.viewport();
        let Some(header) = scroll.tab_bounds(self.header) else {
            return viewport.left();
        };
        (header.right() + self.pinned_offset(scroll)).max(viewport.left())
    }
}

#[derive(Clone, Copy)]
enum TabMotion {
    Snap,
    Continue,
    Slide,
}

impl TabMotion {
    fn for_layout(
        previous: &[Slot],
        entries: &[layout::Entry<'_>],
        layout_changed: bool,
        resized: bool,
    ) -> Self {
        let before = previous.iter().copied().filter_map(Slot::attachment);
        let mut after = entries.iter().filter_map(|entry| entry.slot.attachment());
        if before.clone().next().is_none() && after.clone().next().is_none() {
            return Self::Slide;
        }
        if resized || previous.len() != entries.len() {
            return Self::Snap;
        }
        if !layout_changed {
            return Self::Continue;
        }
        let mut links: FxHashSet<_> = before.collect();
        if after.any(|link| !links.remove(&link)) || !links.is_empty() {
            Self::Snap
        } else {
            Self::Slide
        }
    }
}

struct RepoTabSlide {
    id: ElementId,
    child: Option<AnyElement>,
    slot: Slot,
    scroll: components::TabBarScroll,
    band: gpui::Rgba,
    motion: TabMotion,
    drag: Option<(usize, Pixels)>,
}

#[derive(Default)]
struct TabPaint {
    clip: Option<gpui::ContentMask<Pixels>>,
    band: Option<Bounds<Pixels>>,
}

impl RepoTabSlide {
    fn drag_offset(&self) -> Option<Pixels> {
        let (source, left) = self.drag?;
        Some(left - self.scroll.tab_bounds(source)?.left())
    }

    fn group_layout(&self, bounds: Bounds<Pixels>, offset: &mut Pixels) -> TabPaint {
        let mut paint = TabPaint::default();
        let Some(group) = self.slot.group else {
            return paint;
        };
        let pin = group.pinned_offset(&self.scroll);
        if matches!(self.slot.source, RepoTabSource::Group(_)) {
            if self.drag.is_none() && pin > px(0.0) {
                *offset = pin;
            }
            if let Some(last) = self.scroll.tab_bounds(group.last) {
                let left = bounds.left() + *offset;
                let right = last.right()
                    + if self.drag.is_some() {
                        *offset
                    } else {
                        px(0.0)
                    };
                paint.band = Some(Bounds::new(
                    point(left, bounds.top() + px(2.0)),
                    gpui::size(
                        (right - left).max(bounds.size.width),
                        bounds.size.height - px(6.0),
                    ),
                ));
            }
        } else if pin > px(0.0) && self.drag.is_none() {
            let viewport = self.scroll.viewport();
            let left = group.content_left(&self.scroll);
            paint.clip = Some(gpui::ContentMask {
                fade_out: Default::default(),
                bounds: Bounds::new(
                    point(left, viewport.top()),
                    gpui::size((viewport.right() - left).max(px(0.0)), viewport.size.height),
                ),
            });
        }
        paint
    }
}

impl IntoElement for RepoTabSlide {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct RepoTabSlideState {
    layout_x: Pixels,
    from_offset_x: Pixels,
    started_at: Instant,
}

impl RepoTabSlideState {
    fn offset_at(&self, now: Instant) -> Pixels {
        let delta = (now.duration_since(self.started_at).as_secs_f32()
            / REPO_TAB_SLIDE_DURATION.as_secs_f32())
        .min(1.0);
        let eased = gpui::ease_out_quint()(delta);
        self.from_offset_x * (1.0 - eased)
    }
}

impl Element for RepoTabSlide {
    type RequestLayoutState = AnyElement;
    type PrepaintState = TabPaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self.child.take().expect("repo tab slide child");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let now = Instant::now();
        let drag_offset = self.drag_offset();
        let layout_x = bounds.left() + self.scroll.scrolled();
        let mut offset_x = window.with_element_state(
            global_id.expect("repo tab slide requires a stable element id"),
            |state: Option<RepoTabSlideState>, window| {
                let mut state = state
                    .filter(|state| match self.motion {
                        TabMotion::Snap => false,
                        TabMotion::Continue => state.layout_x == layout_x,
                        TabMotion::Slide => true,
                    })
                    .unwrap_or(RepoTabSlideState {
                        layout_x,
                        from_offset_x: px(0.0),
                        started_at: now - REPO_TAB_SLIDE_DURATION,
                    });

                let offset_x = if let Some(offset_x) = drag_offset {
                    state.layout_x = layout_x;
                    state.from_offset_x = offset_x;
                    state.started_at = now;
                    offset_x
                } else if state.layout_x != layout_x {
                    let current_offset_x = state.offset_at(now);
                    let previous_visual_x = state.layout_x + current_offset_x;
                    state.layout_x = layout_x;
                    state.from_offset_x = previous_visual_x - layout_x;
                    state.started_at = now;
                    state.from_offset_x
                } else {
                    state.offset_at(now)
                };

                if drag_offset.is_none() && offset_x != px(0.0) {
                    window.request_animation_frame();
                }

                (offset_x, state)
            },
        );

        let paint = self.group_layout(bounds, &mut offset_x);
        window.with_content_mask(paint.clip, |window| {
            window.with_element_offset(point(offset_x, px(0.0)), |window| {
                child.prepaint(window, cx);
            });
        });
        paint
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(band) = prepaint.band {
            window.paint_quad(
                gpui::PaintQuad::new(band)
                    .background(self.band)
                    .corner_radii(px(5.0)),
            );
        }
        window.with_content_mask(prepaint.clip, |window| child.paint(window, cx));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RepoTabSpinnerDelayState {
    repo_id: RepoId,
    show_spinner: bool,
}

struct RepoTabSelection {
    active_color: Option<gpui::Rgba>,
    spans: [Option<RangeInclusive<usize>>; 2],
}

impl RepoTabSelection {
    fn span(&self, ix: usize) -> Option<&RangeInclusive<usize>> {
        self.spans.iter().flatten().find(|span| span.contains(&ix))
    }
}

struct RepoTabLabel {
    name: SharedString,
    initials_color: Option<gpui::Rgba>,
    checkout: Option<SharedString>,
    /// "3 sub": how many tabs are grouped under this one.
    nested: Option<SharedString>,
    tracking: Option<components::RepositoryTracking>,
    status_width: Pixels,
    padding: Pixels,
    natural_width: Pixels,
}

/// The label for `count` tabs grouped under a parent tab.
fn nested_tab_badge(count: usize) -> Option<SharedString> {
    (count > 0).then(|| format!("{count} sub").into())
}

impl RepoTabsBarView {
    fn measure_tab_label(
        &self,
        repo: &RepoState,
        (name, checkout): (SharedString, Option<SharedString>),
        initials_color: Option<gpui::Rgba>,
        ix: usize,
        window: &mut Window,
    ) -> RepoTabLabel {
        let slot = self.slots[ix];
        let in_shared_tab = slot.last > ix || slot.attachment().is_some();
        let tracking = Self::repo_tab_tracking_mark(repo);
        let status_width = tracking.map_or(px(REPO_TAB_STATUS_SIZE_PX), |tracking| {
            components::repository_tracking_box_width(
                tracking,
                crate::view::chrome::chrome_scale(),
                window,
            )
        });
        let mut width = status_width
            + px(REPO_TAB_LABEL_GAP_PX)
            + repo_tab_text_width(name.clone(), in_shared_tab, window);
        let checkout = checkout.map(|folder| {
            let suffix: SharedString = format!("· {folder}").into();
            width += px(REPO_TAB_LABEL_GAP_PX + 2.0)
                + repo_tab_text_width(suffix.clone(), in_shared_tab, window);
            suffix
        });
        let nested = nested_tab_badge(self.state.nested_tab_count(repo.id));
        if let Some(badge) = &nested {
            width += px(REPO_TAB_LABEL_GAP_PX) + repo_tab_text_width(badge.clone(), false, window);
        }
        if self.open_terminal_repo_ids.contains(&repo.id) {
            width += px(REPO_TAB_LABEL_GAP_PX + REPO_TAB_STATUS_SIZE_PX);
        }
        if self
            .extension_status(repo, RepositoryTabEdge::Trailing)
            .is_some()
        {
            width += px(REPO_TAB_LABEL_GAP_PX + REPO_TAB_STATUS_SIZE_PX);
        }
        if in_shared_tab || slot.group.is_some() {
            width = width.ceil() + px(2.0);
        }
        let padding = if in_shared_tab {
            px(JOINED_TAB_SIDE_PADDING_PX)
        } else if slot.group.is_some() {
            px(WORKTREE_TAB_SIDE_PADDING_PX)
        } else {
            px(REPO_TAB_SIDE_PADDING_PX)
        };
        let natural_width = if in_shared_tab {
            let close = px(components::REMOVE_BUTTON_SIZE_PX + REPO_TAB_CLOSE_FADE_WIDTH_PX);
            components::Tab::fitted_width(width.max(status_width + close), padding)
        } else {
            components::Tab::natural_width(width, padding)
        };
        RepoTabLabel {
            name,
            initials_color,
            checkout,
            nested,
            tracking,
            status_width,
            padding,
            natural_width,
        }
    }

    fn notify_fingerprint(state: &AppState) -> u64 {
        let mut hasher = FxHasher::default();
        state.active_repo.hash(&mut hasher);
        state.repo_tab_mode.hash(&mut hasher);
        if state.repo_tab_mode == gitcomet_state::model::RepoTabMode::Grouped
            && state
                .repos
                .iter()
                .filter(|repo| repo.worktrees.ready().is_some())
                .nth(1)
                .is_some()
        {
            for group in state.repo_tab_groups() {
                if group.worktrees.len() > 1 {
                    group
                        .latest_worktrees()
                        .map(|(repo, _)| repo.id)
                        .hash(&mut hasher);
                }
            }
        }
        state.repos.len().hash(&mut hasher);
        for repo in &state.repos {
            repo.id.hash(&mut hasher);
            repo.spec.workdir.hash(&mut hasher);
            repo.tab_common_dir().hash(&mut hasher);
            repo.restored_tab_branch.hash(&mut hasher);
            repo.superprojects.hash(&mut hasher);
            repo.submodules_rev.hash(&mut hasher);
            repo.staged_status_rev.hash(&mut hasher);
            repo.open_rev.hash(&mut hasher);
            repo.can_identify_checkout().hash(&mut hasher);
            repo.accepts_restored_tab_location().hash(&mut hasher);
            repo.awaiting_tab_location().hash(&mut hasher);
            repo.is_backend_parked().hash(&mut hasher);
            repository_names::custom_name(repo).hash(&mut hasher);
            repo.is_linked_worktree.hash(&mut hasher);
            repo.lifetime().hash(&mut hasher);
            repo.head_branch_rev.hash(&mut hasher);
            repo.worktrees_rev.hash(&mut hasher);
            repo.branches_rev.hash(&mut hasher);
            repo.remote_branches_rev.hash(&mut hasher);
            detached_head(repo).hash(&mut hasher);
            repo.feedback.missing_on_disk.hash(&mut hasher);
            Self::repo_tab_tracking(repo)
                .map(|tracking| (tracking, repo.tracking_is_stale()))
                .hash(&mut hasher);
        }
        if let Some(repo_id) = state.active_repo
            && let Some(repo) = state.repos.iter().find(|r| r.id == repo_id)
        {
            match &repo.open {
                Loadable::NotLoaded => 0u8.hash(&mut hasher),
                Loadable::Loading => 1u8.hash(&mut hasher),
                Loadable::Ready(()) => 2u8.hash(&mut hasher),
                Loadable::Error(err) => {
                    3u8.hash(&mut hasher);
                    err.hash(&mut hasher);
                }
            }
        }
        // Busy is left out: it flips on every background refresh, and only
        // the delayed spinner shows it (see `shows_spinner`).
        hasher.finish()
    }

    fn tab_palette(
        &self,
        groups: &[gitcomet_state::model::RepoTabGroup<'_>],
        theme: AppTheme,
        cx: &App,
    ) -> (Option<Arc<BranchLaneColors>>, Option<gpui::Rgba>) {
        let Some(repo) = self
            .state
            .repos
            .iter()
            .find(|repo| Some(repo.id) == self.state.active_repo)
        else {
            return (None, None);
        };
        let lanes = self.selected_lanes.read(cx);
        let selection = lanes.for_repo(repo.id);
        let colors = selection.colors(&self.tab_colors, repo);
        let active = colors
            .current_worktree(repo)
            .map(|index| selection.worktree_color(theme, index));
        if !repo.is_submodule() {
            return (Some(colors), active);
        }
        let active = detached_head(repo)
            .or_else(|| repo.current_local_branch().map(|branch| &branch.target))
            .and_then(|head| selection.commits.commit_color(theme, head))
            .or(active);
        let group = groups.iter().find(|group| {
            group
                .worktrees
                .iter()
                .any(|tree| tree.repo.id != repo.id && tree.contains(repo.id))
        });
        let palette = group.map_or(colors, |group| {
            layout::worktree_palette(group, &self.tab_colors)
        });
        (Some(palette), active)
    }

    fn shows_spinner(&self, repo: &RepoState) -> bool {
        Some(repo.id) == self.active_repo_id()
            && Self::is_repo_busy(repo)
            && self
                .repo_tab_spinner_delay
                .as_ref()
                .is_some_and(|s| s.repo_id == repo.id && s.show_spinner)
    }

    fn active_tab_shows_spinner(&self) -> bool {
        self.state.repos.iter().any(|repo| self.shows_spinner(repo))
    }

    fn is_repo_busy(repo: &RepoState) -> bool {
        // Focus and filesystem refreshes retain the usable primary view.
        // Their checks must not make the whole tab appear to load again.
        // Opening, explicit Reload and history-filter changes replace these
        // values with Loading; pagination has its own explicit pending flag.
        let primary_view_ready = matches!(repo.head_branch, Loadable::Ready(_))
            && matches!(repo.status, Loadable::Ready(_))
            && matches!(repo.history_state.log, Loadable::Ready(_));
        matches!(repo.open, Loadable::Loading)
            || (repo.loads_in_flight.any_foreground_in_flight()
                && (!primary_view_ready || repo.history_state.log_loading_more))
            || repo.local_actions_in_flight > 0
            || repo.pull_in_flight > 0
            || repo.push_in_flight > 0
    }

    fn repo_tab_tracking(repo: &RepoState) -> Option<&HeadTracking> {
        match &repo.tracking {
            RepoTrackingState::Unknown => None,
            RepoTrackingState::Current(snapshot) | RepoTrackingState::Stale(snapshot) => {
                Some(&snapshot.tracking)
            }
        }
    }

    fn repo_tab_tracking_mark(repo: &RepoState) -> Option<components::RepositoryTracking> {
        let divergence = Self::repo_tab_tracking(repo)?.divergence()?;
        components::RepositoryTracking::of(divergence.ahead, divergence.behind)
    }

    fn repo_tab_tooltip(repo: &RepoState) -> SharedString {
        if repo.feedback.missing_on_disk {
            return format!(
                "Repository not found!\n{}",
                path_display::home_relative_display(&repo.spec.workdir)
            )
            .into();
        }

        let detail = match Self::repo_tab_tracking(repo) {
            None if repo.is_submodule() => {
                use crate::view::worktree_checkouts::WorktreeHead;
                let branch = repo.restored_tab_branch.as_deref().map(SharedString::new);
                match WorktreeHead::of(branch.as_ref(), false, Some(repo)) {
                    WorktreeHead::Branch(branch) => {
                        format!("{branch}\nPull and push counts unknown.")
                    }
                    WorktreeHead::Detached => "Detached HEAD".to_owned(),
                    WorktreeHead::Unknown => "Pull and push counts unknown.".to_owned(),
                }
            }
            None => "Pull and push counts unknown.".to_string(),
            Some(HeadTracking::Detached) => "Detached HEAD; no branch to pull or push.".to_string(),
            Some(HeadTracking::Untracked { branch }) => {
                format!("{branch} has no remote upstream.")
            }
            Some(HeadTracking::Tracking {
                branch,
                upstream,
                divergence,
            }) => {
                let upstream = format!("{}/{}", upstream.remote, upstream.branch);
                let commits = |count: usize| match count {
                    1 => "1 commit".to_owned(),
                    DIVERGENCE_COUNT_CAP => format!("at least {count} commits"),
                    count => format!("{count} commits"),
                };
                match divergence.map(|divergence| (divergence.ahead, divergence.behind)) {
                    None => {
                        format!("{branch} tracks {upstream}; pull and push counts are unavailable.")
                    }
                    Some((0, 0)) => format!("{branch} is up to date with {upstream}."),
                    Some((0, behind)) => {
                        format!("{branch} is {} behind {upstream}.", commits(behind))
                    }
                    Some((ahead, 0)) => {
                        format!("{branch} is {} ahead of {upstream}.", commits(ahead))
                    }
                    Some((ahead, behind)) => format!(
                        "{branch} is {} behind and {} ahead of {upstream}.",
                        commits(behind),
                        commits(ahead)
                    ),
                }
            }
        };
        let freshness = if Self::repo_tab_tracking(repo).is_some() && repo.tracking_is_stale() {
            "\nLast known tracking information; it may be out of date."
        } else {
            ""
        };
        format!(
            "{}\n{detail}{freshness}",
            path_display::home_relative_display(&repo.spec.workdir)
        )
        .into()
    }

    fn repo_tab_shows_missing_warning(repo: &RepoState, show_spinner: bool) -> bool {
        repo.feedback.missing_on_disk && !show_spinner
    }

    /// What an extension has going on in `repo`, for that edge of its tab
    /// and for its tooltip.
    fn extension_status(
        &self,
        repo: &RepoState,
        edge: RepositoryTabEdge,
    ) -> Option<&gitcomet_extension_api::RepositoryTabStatus> {
        self.tab_statuses.as_ref()?.of(repo, edge)
    }

    /// Asks the extensions for each open repository's status again, when
    /// their signals or the open repositories moved. Reads the window's
    /// root view for its host, so only from this view's own render.
    fn sync_extension_statuses(&mut self, cx: &App) {
        let Some(statuses) = &mut self.tab_statuses else {
            return;
        };
        let host = self
            .root_view
            .read_with(cx, |root, _| {
                root.extension_window
                    .as_ref()
                    .map(|extension| extension.host())
            })
            .ok()
            .flatten();
        if let Some(host) = host {
            statuses.sync(&self.state, &host, cx);
        }
    }

    fn repo_tab_click_message(
        active_repo: Option<RepoId>,
        repo_id: RepoId,
        navigation_pending: bool,
    ) -> Option<Msg> {
        (active_repo != Some(repo_id) || navigation_pending)
            .then_some(Msg::SetActiveRepo { repo_id })
    }

    fn activate_repo_tab(&self, repo_id: RepoId, cx: &mut gpui::Context<Self>) {
        let _ = self
            .root_view
            .request(RootRequest::ShowRepositoryCanvas, None, cx);
        let pending = self
            .root_view
            .upgrade()
            .is_some_and(|root| root.read(cx).navigation_input_pending(&self.state));
        if let Some(msg) = Self::repo_tab_click_message(self.active_repo_id(), repo_id, pending) {
            self.store.dispatch(msg);
        }
    }

    fn close_repo_tab(&mut self, repo_id: RepoId, cx: &mut gpui::Context<Self>) {
        self.hovered_repo_tab = None;
        self.pressed_repo_tab = None;
        let _ = self.root_view.request(
            RootRequest::CloseRepos {
                repo_ids: vec![repo_id],
                activate_after: None,
            },
            None,
            cx,
        );
        cx.notify();
    }

    pub(in super::super) fn new(
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        root_view: WeakEntity<GitCometView>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let state = Arc::clone(&ui_model.read(cx).state);
        let show_close_button = ui_model
            .read(cx)
            .preferences
            .appearance
            .show_repo_tab_close_button;
        let notify_fingerprint = Self::notify_fingerprint(&state);
        repository_names::lookup_tabs(None, &state, &store, cx);
        gitcomet_ui_kit::globals::subscribe::<repository_names::RepositoryNames, _>(
            cx,
            |this, cx| {
                if this
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo.shared_preferences.is_none())
                {
                    cx.notify();
                }
            },
        )
        .detach();
        let subscription = cx.observe(&ui_model, |this, model, cx| {
            let next = Arc::clone(&model.read(cx).state);
            let next_fingerprint = Self::notify_fingerprint(&next);
            let showed_spinner = this.active_tab_shows_spinner();

            if next_fingerprint != this.notify_fingerprint {
                repository_names::lookup_tabs(Some(&this.state), &next, &this.store, cx);
            }
            this.state = next;
            this.update_repo_tab_spinner_delay(cx);

            if this
                .hovered_repo_tab
                .is_some_and(|id| !this.state.repos.iter().any(|r| r.id == id))
            {
                this.hovered_repo_tab = None;
            }
            if this
                .pressed_repo_tab
                .is_some_and(|id| !this.state.repos.iter().any(|r| r.id == id))
            {
                this.pressed_repo_tab = None;
            }

            if next_fingerprint != this.notify_fingerprint
                || showed_spinner != this.active_tab_shows_spinner()
            {
                this.notify_fingerprint = next_fingerprint;
                cx.notify();
            }
        });

        let mut this = Self {
            store,
            state,
            tab_colors: ui_model.read(cx).branch_lane_colors.clone(),
            selected_lanes: AppUiModel::observe_lane_colors(&ui_model, cx),
            _ui_model_subscription: subscription,
            root_view,
            open_terminal_repo_ids: FxHashSet::default(),
            external_folder_drag_active: false,
            external_folder_drag_hovered: false,
            show_close_button,
            hovered_repo_tab: None,
            pressed_repo_tab: None,
            active_context_menu_invoker: None,
            repo_tab_spinner_delay: None,
            repo_tab_spinner_delay_seq: 0,
            uses_spinner_delay: crate::ui_runtime::current().uses_repo_tab_spinner_delay(),
            notify_fingerprint,
            repo_tab_drag_visual: None,
            tab_scroll: components::TabBarScroll::new(),
            collapsed: FxHashSet::default(),
            slots: Vec::new(),
            group_names: Vec::new(),
            window_width: px(0.0),
            revealed_repo: None,
            pending_reveal: None,
            drag_scroll_tick: None,
            tab_statuses: status::TabStatuses::new(cx),
        };
        this.update_repo_tab_spinner_delay(cx);
        this
    }

    pub(in super::super) fn set_external_folder_drag_active(
        &mut self,
        active: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let hovered = active && self.external_folder_drag_hovered;
        if self.external_folder_drag_active == active
            && self.external_folder_drag_hovered == hovered
        {
            return;
        }
        self.external_folder_drag_active = active;
        self.external_folder_drag_hovered = hovered;
        cx.notify();
    }

    fn set_external_folder_drag_hovered(&mut self, hovered: bool, cx: &mut gpui::Context<Self>) {
        if self.external_folder_drag_hovered == hovered {
            return;
        }
        self.external_folder_drag_hovered = hovered;
        cx.notify();
    }

    pub(in super::super) fn set_show_close_button(
        &mut self,
        show: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.show_close_button == show {
            return;
        }
        self.show_close_button = show;
        cx.notify();
    }

    pub(in super::super) fn set_open_terminal_repo_ids(
        &mut self,
        next: FxHashSet<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.open_terminal_repo_ids == next {
            return;
        }
        self.open_terminal_repo_ids = next;
        cx.notify();
    }

    pub(in super::super) fn set_active_context_menu_invoker(
        &mut self,
        next: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_context_menu_invoker == next {
            return;
        }
        self.active_context_menu_invoker = next;
        cx.notify();
    }

    /// Scrolls a newly activated tab into view. GPUI resolves the request
    /// against the previously measured layout, so the reveal is re-requested
    /// until the tab really is on screen — capped so a tab that can never
    /// satisfy it cannot spin frames forever.
    fn reveal_pending_repo_tab(&mut self, window: &mut Window) {
        const MAX_REVEAL_ATTEMPTS: u8 = 3;

        let Some((repo_id, attempts)) = self.pending_reveal else {
            return;
        };
        let Some(ix) = self
            .slots
            .iter()
            .position(|slot| slot.checkout() == Some(repo_id))
        else {
            self.pending_reveal = None;
            return;
        };
        if attempts >= MAX_REVEAL_ATTEMPTS {
            self.pending_reveal = None;
            return;
        }
        if attempts > 0 && self.tab_scroll.is_measured() {
            if let Some(span) = self.slots[ix].group
                && let (Some(header), Some(last)) = (
                    self.tab_scroll.tab_bounds(span.header),
                    self.tab_scroll.tab_bounds(span.last),
                )
                && last.right() - header.left() <= self.tab_scroll.viewport().size.width
            {
                let viewport = self.tab_scroll.viewport();
                let delta = (header.left() - viewport.left()).min(px(0.0))
                    + (last.right() - viewport.right()).max(px(0.0));
                if !self.tab_scroll.scroll_by(delta) {
                    self.pending_reveal = None;
                    return;
                }
            } else if let Some(span) = self.slots[ix].group
                && let Some(bounds) = self.tab_scroll.tab_bounds(ix)
                && span.pinned_offset(&self.tab_scroll) > px(0.0)
                && bounds.left() < span.content_left(&self.tab_scroll)
            {
                self.tab_scroll.scroll_by(
                    bounds.left()
                        - span.content_left(&self.tab_scroll)
                        - px(components::Tab::HORIZONTAL_MARGIN_PX),
                );
            } else if self.tab_scroll.tab_is_visible(ix) {
                self.pending_reveal = None;
                return;
            } else {
                self.tab_scroll.scroll_to_tab(ix);
            }
        }

        self.pending_reveal = Some((repo_id, attempts + 1));
        window.request_animation_frame();
    }

    /// Scrolls the strip while a dragged tab is held against one of its edges.
    /// The pointer can sit still for as long as it likes, so this runs off the
    /// render loop rather than drag-move events, re-picking the drop target on
    /// every step as tabs slide past underneath.
    fn drive_repo_tab_drag_scroll(&mut self, window: &mut Window) {
        let Some(dragged) = self.repo_tab_drag_visual.map(|drag| drag.source) else {
            self.drag_scroll_tick = None;
            return;
        };

        let viewport = self.tab_scroll.viewport();
        let edge = px(REPO_TAB_DRAG_EDGE_PX);
        let cursor_x = window.mouse_position().x;
        let direction = if cursor_x <= viewport.left() + edge {
            -1.0
        } else if cursor_x >= viewport.right() - edge {
            1.0
        } else {
            0.0
        };

        if direction == 0.0 || !self.tab_scroll.can_scroll(direction) {
            self.drag_scroll_tick = None;
            return;
        }

        let now = Instant::now();
        let step = self
            .drag_scroll_tick
            .map_or(Duration::ZERO, |tick| now.saturating_duration_since(tick))
            .min(REPO_TAB_DRAG_SCROLL_MAX_STEP);
        self.drag_scroll_tick = Some(now);

        let delta = px(REPO_TAB_DRAG_SCROLL_PX_PER_SEC * step.as_secs_f32() * direction);
        let delta = self.drag_scroll_delta(dragged, delta);
        if delta == px(0.0) && !step.is_zero() {
            self.drag_scroll_tick = None;
            return;
        }
        if self.tab_scroll.scroll_by(delta) {
            self.reorder_at(dragged, cursor_x, direction as i8);
        }
        window.request_animation_frame();
    }

    /// The live runtime's spinner delay, for this view only: forcing the
    /// whole runtime live would also start its background work.
    #[cfg(test)]
    pub(in crate::view) fn use_spinner_delay_for_tests(&mut self) {
        self.uses_spinner_delay = true;
    }

    #[cfg(test)]
    pub(in crate::view) fn tab_scroll_for_tests(&self) -> (Pixels, Pixels) {
        (self.tab_scroll.scrolled(), self.tab_scroll.max_scroll())
    }

    #[cfg(test)]
    pub(in crate::view) fn tab_strip_viewport_for_tests(&self) -> Bounds<Pixels> {
        self.tab_scroll.viewport()
    }

    #[cfg(test)]
    pub(in crate::view) fn pressed_repo_tab_for_tests(&self) -> Option<RepoId> {
        self.pressed_repo_tab
    }

    #[cfg(test)]
    pub(in crate::view) fn external_folder_drag_active_for_tests(&self) -> bool {
        self.external_folder_drag_active
    }

    #[cfg(test)]
    pub(in crate::view) fn external_folder_drag_hovered_for_tests(&self) -> bool {
        self.external_folder_drag_hovered
    }

    pub(in crate::view) fn active_repo_id(&self) -> Option<RepoId> {
        self.state.active_repo
    }

    fn clear_repo_tab_drag_visual(&mut self, cx: &mut gpui::Context<Self>) {
        if self.repo_tab_drag_visual.take().is_some() {
            cx.notify();
        }
    }

    fn update_repo_tab_spinner_delay(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(repo_id) = self.active_repo_id() else {
            self.repo_tab_spinner_delay = None;
            return;
        };
        let Some(repo) = self.state.repos.iter().find(|r| r.id == repo_id) else {
            self.repo_tab_spinner_delay = None;
            return;
        };

        if !Self::is_repo_busy(repo) {
            self.repo_tab_spinner_delay = None;
            return;
        }

        let same_repo = self
            .repo_tab_spinner_delay
            .as_ref()
            .is_some_and(|s| s.repo_id == repo_id);
        if same_repo {
            return;
        }

        self.repo_tab_spinner_delay_seq = self.repo_tab_spinner_delay_seq.wrapping_add(1);
        let seq = self.repo_tab_spinner_delay_seq;
        let uses_spinner_delay = self.uses_spinner_delay;
        self.repo_tab_spinner_delay = Some(RepoTabSpinnerDelayState {
            repo_id,
            show_spinner: !uses_spinner_delay,
        });

        if !uses_spinner_delay {
            cx.notify();
            return;
        }

        // The app executor's timer, not smol's: it runs on the test clock.
        let delay = cx.background_executor().timer(Duration::from_millis(100));
        cx.spawn(
            async move |view: WeakEntity<RepoTabsBarView>, cx: &mut gpui::AsyncApp| {
                delay.await;
                let _ = view.update(cx, |this, cx| {
                    if this.repo_tab_spinner_delay_seq != seq {
                        return;
                    }
                    let Some(active_repo_id) = this.active_repo_id() else {
                        return;
                    };
                    if active_repo_id != repo_id {
                        return;
                    }
                    let Some(repo) = this.state.repos.iter().find(|r| r.id == repo_id) else {
                        return;
                    };
                    if !Self::is_repo_busy(repo) {
                        return;
                    }
                    if let Some(state) = this.repo_tab_spinner_delay.as_mut()
                        && state.repo_id == repo_id
                        && !state.show_spinner
                    {
                        state.show_spinner = true;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
    }
}

impl RepoTabsBarView {
    fn close_overlay(
        repo_id: RepoId,
        label_bg: gpui::Rgba,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let close_tooltip: SharedString = "Close repository".into();

        let close_button = div()
            .id(("repo_tab_close", repo_id.0))
            .debug_selector(move || format!("repo_tab_close_{}", repo_id.0))
            .flex()
            .items_center()
            .justify_center()
            .size(px(components::REMOVE_BUTTON_SIZE_PX))
            .rounded(px(theme.radii.row))
            // Fully cover any label ink beneath the button; the sibling
            // ramp transitions into this exact background.
            .bg(label_bg)
            .control_interaction(
                controls::InteractionStyle::destructive(theme).on_surface(label_bg),
                controls::InteractionState::default(),
            )
            .child(svg_icon(
                components::REMOVE_BUTTON_ICON,
                theme.colors.status.danger.foreground,
                px(components::REMOVE_BUTTON_ICON_SIZE_PX),
            ))
            .on_activate(
                false,
                controls::ControlActivation::Nested,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    this.close_repo_tab(repo_id, cx);
                }),
            )
            .gitcomet_tooltip(theme, close_tooltip);
        div()
            .flex()
            .items_center()
            .h(px(components::REMOVE_BUTTON_SIZE_PX))
            .child(
                components::trailing_fade(label_bg, px(REPO_TAB_CLOSE_FADE_WIDTH_PX))
                    .debug_selector(move || format!("repo_tab_close_fade_{}", repo_id.0)),
            )
            .child(close_button)
    }

    fn checkout_badge(
        &self,
        repo: &RepoState,
        measured: &RepoTabLabel,
        label_bg: gpui::Rgba,
        cx: &App,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let repo_id = repo.id;
        let is_active = self.active_repo_id() == Some(repo_id);
        let show_spinner = self.shows_spinner(repo);
        // The spinner and the warning keep the slot as they always have; an
        // extension's leading status takes it from the tracking mark and
        // the badge.
        let extension_status = self
            .extension_status(repo, RepositoryTabEdge::Leading)
            .filter(|_| !show_spinner);
        let status_width = measured.status_width;
        let show_missing_warning = Self::repo_tab_shows_missing_warning(repo, show_spinner);
        let tracking = measured
            .tracking
            .filter(|_| extension_status.is_none() && !show_spinner && !show_missing_warning);
        let show_initials = extension_status.is_none()
            && !show_spinner
            && !show_missing_warning
            && tracking.is_none();
        let status_color = with_alpha(
            theme.colors.foreground.primary,
            if theme.is_dark { 0.72 } else { 0.62 },
        );
        let badge_color = if is_active {
            theme.colors.accent.foreground
        } else {
            status_color
        };
        div()
            .flex_none()
            .h(px(REPO_TAB_STATUS_SIZE_PX))
            .w(status_width)
            .flex()
            .items_center()
            .justify_center()
            .when_some(extension_status, |slot, extension| {
                status::drawn_in(slot, extension, repo_id, RepositoryTabEdge::Leading, theme)
            })
            .when(show_spinner, |d| {
                d.debug_selector(move || format!("repo_tab_busy_spinner_{}", repo_id.0))
                    .child(
                        svg_spinner(
                            ("repo_tab_busy_spinner", repo_id.0),
                            badge_color,
                            px(REPO_TAB_STATUS_SIZE_PX),
                        )
                        .into_any_element(),
                    )
            })
            .when(show_missing_warning, |d| {
                d.child(svg_icon(
                    "icons/warning.svg",
                    theme.colors.status.warning.foreground,
                    px(12.0),
                ))
            })
            .when_some(tracking, |d, tracking| {
                d.child(
                    components::repository_tracking_box(
                        theme,
                        crate::view::chrome::chrome_scale(),
                        tracking,
                        status_width,
                        repo.tracking_is_stale(),
                        label_bg,
                    )
                    .debug_selector(move || format!("repo_tab_tracking_{}", repo_id.0)),
                )
            })
            .when(show_initials, |d| {
                d.child(
                    components::RepositoryBadge::for_name(&measured.name, repo.is_submodule())
                        .render(
                            theme,
                            crate::view::chrome::chrome_scale(),
                            is_active,
                            measured.initials_color,
                        )
                        .debug_selector(move || format!("repo_tab_initials_{}", repo_id.0)),
                )
            })
    }

    fn checkout_label(
        &self,
        repo: &RepoState,
        measured: RepoTabLabel,
        grouped: bool,
        label_bg: gpui::Rgba,
        cx: &App,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let repo_id = repo.id;
        let badge = self.checkout_badge(repo, &measured, label_bg, cx);
        let RepoTabLabel {
            name: label,
            checkout,
            nested,
            ..
        } = measured;
        let keep_suffix = grouped && label.contains('/');
        let text = div()
            .debug_selector(move || format!("repo_tab_label_text_{}", repo_id.0))
            .text_size(px(REPO_TAB_FONT_SIZE_PX))
            .line_height(px(REPO_TAB_CONTENT_HEIGHT_PX))
            .child(label);
        let name = if keep_suffix {
            div()
                .min_w(px(0.0))
                .child(text.truncate().text_ellipsis_start())
        } else {
            components::FadingText::new(text, label_bg).render(crate::view::chrome::chrome_scale())
        };
        div()
            .relative()
            .flex()
            .flex_1()
            .items_center()
            .h(px(REPO_TAB_CONTENT_HEIGHT_PX))
            .gap(px(REPO_TAB_LABEL_GAP_PX))
            .min_w(px(0.0))
            // Idle tabs highlight only their compact content box. The
            // plate overhang adds breathing room around the initials and
            // label without changing tab measurement or hit geometry.
            .child(
                div()
                    .debug_selector(move || format!("repo_tab_hover_box_{}", repo_id.0))
                    .absolute()
                    .top(px(-REPO_TAB_HOVER_BOX_Y_OVERHANG_PX))
                    .bottom(px(-REPO_TAB_HOVER_BOX_Y_OVERHANG_PX))
                    .left(px(-REPO_TAB_HOVER_BOX_X_OVERHANG_PX))
                    .right(px(-REPO_TAB_HOVER_BOX_X_OVERHANG_PX))
                    .rounded(px(REPO_TAB_HOVER_BOX_RADIUS_PX))
                    .bg(label_bg),
            )
            .child(badge)
            .child(
                name.debug_selector(move || format!("repo_tab_label_{}", repo_id.0))
                    .flex_1(),
            )
            .when_some(checkout, |d, checkout| {
                d.child(
                    div()
                        .min_w(px(0.0))
                        .max_w(relative(0.65))
                        .truncate()
                        .text_ellipsis_start()
                        .debug_selector(move || format!("repo_tab_checkout_{}", repo_id.0))
                        .text_size(px(REPO_TAB_FONT_SIZE_PX))
                        .line_height(px(REPO_TAB_CONTENT_HEIGHT_PX))
                        .text_color(theme.colors.foreground.secondary)
                        .child(checkout),
                )
            })
            .when_some(nested, |d, nested| {
                d.child(
                    div()
                        .flex_none()
                        .debug_selector(move || format!("repo_tab_nested_{}", repo_id.0))
                        .text_size(px(REPO_TAB_FONT_SIZE_PX))
                        .line_height(px(REPO_TAB_CONTENT_HEIGHT_PX))
                        .text_color(theme.colors.foreground.secondary)
                        .child(nested),
                )
            })
            .when(self.open_terminal_repo_ids.contains(&repo_id), |d| {
                d.child(
                    div()
                        .flex_none()
                        .debug_selector(move || format!("repo_tab_terminal_{}", repo_id.0))
                        .child(svg_icon(
                            "icons/terminal.svg",
                            theme.colors.accent.foreground,
                            px(REPO_TAB_STATUS_SIZE_PX),
                        )),
                )
            })
            .when_some(
                self.extension_status(repo, RepositoryTabEdge::Trailing),
                |d, extension| {
                    d.child(status::drawn_in(
                        div()
                            .flex_none()
                            .size(px(REPO_TAB_STATUS_SIZE_PX))
                            .flex()
                            .items_center()
                            .justify_center(),
                        extension,
                        repo_id,
                        RepositoryTabEdge::Trailing,
                        theme,
                    ))
                },
            )
    }

    fn tab_selection(&self, active_color: Option<gpui::Rgba>) -> RepoTabSelection {
        let menu = self
            .active_context_menu_invoker
            .as_deref()
            .and_then(|invoker| invoker.strip_prefix("repo_tab_")?.parse().ok().map(RepoId));
        let spans = [self.active_repo_id(), menu].map(|id| {
            let id = id?;
            let mut first = self
                .slots
                .iter()
                .position(|slot| slot.checkout() == Some(id))?;
            while self.slots[first].attachment().is_some() {
                first = self.slots[first].parent?;
            }
            Some(first..=self.slots[first].last)
        });
        RepoTabSelection {
            active_color,
            spans,
        }
    }

    fn render_checkout(
        &self,
        ix: usize,
        tab: layout::Checkout<'_>,
        selection: &RepoTabSelection,
        strip_bg: gpui::Rgba,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = AppTheme::current(cx);
        let repo = tab.repo;
        let repo_id = repo.id;
        let is_active = Some(repo_id) == self.active_repo_id();
        let open = selection.span(ix);
        let joined = open.filter(|span| span.start() != span.end());
        let next = self.slots.get(ix + 1);
        let joined_left = self.slots[ix].attachment().is_some();
        let joined_right = next.is_some_and(|next| next.attachment().is_some());
        let show_inactive_separator = open.is_none()
            && selection.span(ix + 1).is_none()
            && !joined_right
            && next.is_some_and(|next| {
                next.group == self.slots[ix].group && next.checkout().is_some()
            });
        let context_menu_invoker: SharedString = format!("repo_tab_{}", repo_id.0).into();
        let context_menu_active =
            self.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let is_hovered = self.hovered_repo_tab == Some(repo_id);
        let is_pressed = self.pressed_repo_tab == Some(repo_id);
        let label_bg = controls::InteractionStyle::new(theme).resolved_background(
            if open.is_some() {
                theme.colors.surface.chrome
            } else {
                strip_bg
            },
            controls::InteractionState::default().selected(
                is_active || context_menu_active,
                theme.colors.surface.chrome,
            ),
            if is_pressed {
                controls::InteractionFeedback::Pressed
            } else if is_hovered {
                controls::InteractionFeedback::Hovered
            } else {
                controls::InteractionFeedback::Resting
            },
        );

        let grouped = self.slots[ix].group.is_some();
        let initials_color = if is_active {
            selection.active_color
        } else {
            tab.sibling_lane
                .map(|index| lane_rgba(theme, index, LaneTone::Washed))
        };
        let measured = self.measure_tab_label(repo, tab.parts, initials_color, ix, window);
        let mut tab = components::Tab::new(("repo_tab", repo_id.0))
            .selected(is_active || context_menu_active)
            .horizontal_padding(measured.padding)
            .responsive_width(measured.natural_width);
        if is_hovered && self.show_close_button {
            tab = tab.end_slot(Self::close_overlay(repo_id, label_bg, theme, cx));
        }
        let tooltip = self.checkout_tooltip(repo, grouped, &measured.name);
        let tab_label = self
            .checkout_label(repo, measured, grouped, label_bg, cx)
            .when(joined.is_some() && is_active, |label| {
                label.font_weight(gpui::FontWeight::SEMIBOLD)
            });
        let tab = tab.child(tab_label);
        let tab = match joined {
            Some(span) => tab.render_joined(theme, &self.tab_scroll, ix, span),
            None => tab.render(theme),
        };
        tab.relative()
            .when(joined_left, |tab| tab.ml_0())
            .when(joined_right, |tab| tab.mr_0())
            .when(show_inactive_separator, |tab| {
                tab.child(Self::inactive_tab_separator(repo_id, theme))
            })
            .debug_selector(move || format!("repo_tab_{}", repo_id.0))
            .on_hover(cx.listener(move |this, hovering: &bool, _w, cx| {
                if *hovering {
                    this.hovered_repo_tab = Some(repo_id);
                } else if this.hovered_repo_tab == Some(repo_id) {
                    this.hovered_repo_tab = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                    this.pressed_repo_tab = Some(repo_id);
                    cx.notify();
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.hovered_repo_tab = Some(repo_id);
                    let invoker = context_menu_invoker.clone();
                    let anchor = e.position;
                    let _ = this.root_view.request(
                        RootRequest::OpenPopoverAt(
                            (PopoverKind::RepoTabMenu { repo_id }).invoked_by(invoker),
                            anchor,
                        ),
                        Some(window),
                        cx,
                    );
                    cx.notify();
                }),
            )
            .gitcomet_tooltip(theme, tooltip)
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    this.activate_repo_tab(repo_id, cx)
                }),
            )
            .on_aux_click(cx.listener(move |this, e: &ClickEvent, _w, cx| {
                if !e.is_middle_click() {
                    return;
                }

                cx.stop_propagation();
                this.close_repo_tab(repo_id, cx);
            }))
    }

    fn checkout_tooltip(
        &self,
        repo: &RepoState,
        grouped: bool,
        name: &SharedString,
    ) -> SharedString {
        let mut tooltip = Self::repo_tab_tooltip(repo);
        if grouped && !repo.is_submodule() && Self::repo_tab_tracking(repo).is_none() {
            tooltip = format!("{name}\n{tooltip}").into();
        }
        for edge in [RepositoryTabEdge::Trailing, RepositoryTabEdge::Leading] {
            if let Some(line) = self
                .extension_status(repo, edge)
                .and_then(|status| status.tooltip.as_ref())
            {
                tooltip = format!("{line}\n{tooltip}").into();
            }
        }
        tooltip
    }

    fn inactive_tab_separator(repo_id: RepoId, theme: AppTheme) -> gpui::Div {
        div()
            .debug_selector(move || format!("repo_tab_separator_after_{}", repo_id.0))
            .absolute()
            // Paint in the margin the two neighbouring tabs share, so the
            // divider sits in their gap rather than on either tab shape.
            .right(px(-components::Tab::HORIZONTAL_MARGIN_PX))
            .top(px(7.0))
            .w(px(1.0))
            .h(px(16.0))
            .bg(with_alpha(
                components::Tab::outline_color(theme),
                if theme.is_dark { 0.55 } else { 0.50 },
            ))
    }

    fn group_snapshot(
        &self,
        key: &Arc<Path>,
        window: &Window,
        cx: &App,
    ) -> Option<Arc<RepoGroupClose>> {
        let names = repository_names::RepositoryNames::snapshot(cx);
        let workspace =
            crate::workspaces::borrow_workspace_for_window(cx, window.window_handle().window_id());
        layout::group_close(key, &self.state, &names, workspace)
    }

    fn open_group_menu(
        &self,
        key: &Arc<Path>,
        invoker: &SharedString,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(group) = self.group_snapshot(key, window, cx) {
            let menu = PopoverKind::RepoTabGroupMenu(group).invoked_by(invoker.clone());
            let _ =
                self.root_view
                    .request(RootRequest::OpenPopoverAt(menu, anchor), Some(window), cx);
        }
    }

    fn render_header(
        &self,
        ix: usize,
        header: Header,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = AppTheme::current(cx);
        let Header {
            key,
            name,
            count,
            collapsed,
        } = header;
        let id = self.slots[ix].source.repo_id().0;
        let chevron = if collapsed {
            "icons/chevron_right.svg"
        } else {
            "icons/chevron_down.svg"
        };
        let action = if collapsed { "Expand" } else { "Collapse" };
        let tooltip: SharedString = format!(
            "{action} {name} ({count} tabs)\n{}",
            path_display::home_relative_display(&key)
        )
        .into();
        let menu_key = key.clone();
        let keyboard_key = key.clone();
        let close_key = key.clone();
        let invoker: SharedString = format!("repo_tab_group_{id}").into();
        let keyboard_invoker = invoker.clone();
        let menu_open = self.active_context_menu_invoker.as_ref() == Some(&invoker);
        div()
            .id(("repo_tab_group", id))
            .debug_selector(move || format!("repo_tab_group_{id}"))
            .group("repo_tab_header")
            .on_any_mouse_down(|event, window, _| {
                if event.button != MouseButton::Left {
                    window.prevent_default();
                }
            })
            .flex_none()
            .h_full()
            .max_w(px(174.0))
            .ml(px(if ix == 0 { 0.0 } else { 6.0 }))
            .px(px(6.0))
            .pb(px(2.0))
            .flex()
            .items_center()
            .block_mouse_except_scroll()
            .child(
                div()
                    .flex()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(4.0))
                    .h(px(24.0))
                    .px(px(3.0))
                    .rounded(px(theme.radii.row))
                    .when(menu_open, |header| {
                        header.bg(theme.colors.interaction.hover_background)
                    })
                    .group_hover_style("repo_tab_header", move |header| {
                        header.bg(theme.colors.interaction.hover_background)
                    })
                    .text_color(theme.colors.foreground.primary)
                    .text_size(px(REPO_TAB_FONT_SIZE_PX))
                    .line_height(px(REPO_TAB_CONTENT_HEIGHT_PX))
                    .child(
                        svg_icon(chevron, theme.colors.foreground.secondary, px(12.0)).flex_none(),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .when(collapsed, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("repo_tab_group_count_{id}"))
                                .flex_none()
                                .text_color(theme.colors.foreground.secondary)
                                .child(count.to_string()),
                        )
                    }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_group_menu(&menu_key, &invoker, event.position, window, cx);
                }),
            )
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.key == "f10"
                        && key.modifiers.shift
                        && key.modifiers.number_of_modifiers() == 1
                        && let Some(bounds) = this.tab_scroll.tab_bounds(ix)
                        && let Some(span) = this.slots.get(ix).and_then(|slot| slot.group)
                    {
                        cx.stop_propagation();
                        let mut anchor = bounds.bottom_left();
                        anchor.x += span.pinned_offset(&this.tab_scroll);
                        this.open_group_menu(&keyboard_key, &keyboard_invoker, anchor, window, cx);
                    }
                }),
            )
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    cx.stop_propagation();
                    if let Some(group) = this.group_snapshot(&close_key, window, cx) {
                        let _ = this.root_view.request(
                            RootRequest::open_centered(PopoverKind::CloseRepoGroupConfirm(group)),
                            Some(window),
                            cx,
                        );
                    }
                }
            }))
            .control_interaction(
                controls::InteractionStyle::header(theme).pointer_feedback(false),
                controls::InteractionState::default(),
            )
            .cursor_pointer()
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !this.collapsed.remove(&key) {
                        this.collapsed.insert(key.clone());
                    }
                    cx.notify();
                }),
            )
            .gitcomet_tooltip(theme, tooltip)
    }

    fn add_button(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> gpui::Div {
        let root_view = self.root_view.clone();
        div()
            .flex_none()
            // Only the visible control row should intercept title-bar input.
            // A full-height child here blocks window dragging in the blank
            // chrome above the button when the tab row overflows.
            .h(px(components::CONTROL_HEIGHT_PX))
            .self_center()
            .flex()
            .items_center()
            .pl(px(2.0))
            .pr(px(8.0))
            .child(
                components::Button::new("add_repo_menu", "")
                    .start_slot(svg_icon(
                        "icons/plus.svg",
                        theme.colors.foreground.secondary,
                        px(14.0),
                    ))
                    .style(components::ButtonStyle::Transparent)
                    .unscaled()
                    .on_click_with_bounds(theme, cx, move |_this, _e, bounds, window, cx| {
                        cx.stop_propagation();
                        let _ = root_view.request(
                            RootRequest::OpenPopoverForBounds(
                                PopoverKind::AddRepoMenu.into(),
                                bounds,
                            ),
                            Some(window),
                            cx,
                        );
                    })
                    .debug_selector(|| "add_repo_menu".to_string())
                    .block_mouse_except_scroll()
                    .gitcomet_tooltip(theme, "Add repository".into()),
            )
    }

    fn external_drop_target(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id("repo_external_folder_drop_target")
            .debug_selector(|| "repo_external_folder_drop_target".to_string())
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .left_0()
            .when(self.external_folder_drag_active, |target| {
                target
                    .border_1()
                    .border_color(crate::theme::with_alpha(
                        theme.colors.accent.foreground,
                        0.32,
                    ))
                    .bg(crate::theme::with_alpha(
                        theme.colors.accent.foreground,
                        if theme.is_dark { 0.05 } else { 0.035 },
                    ))
            })
            .when(
                self.external_folder_drag_active && self.external_folder_drag_hovered,
                |target| {
                    target
                        .border_2()
                        .border_color(crate::theme::with_alpha(
                            theme.colors.accent.foreground,
                            0.9,
                        ))
                        .bg(crate::theme::with_alpha(
                            theme.colors.accent.foreground,
                            if theme.is_dark { 0.14 } else { 0.1 },
                        ))
                },
            )
            .on_drag_move(cx.listener(
                |this, event: &gpui::DragMoveEvent<gpui::ExternalPaths>, _window, cx| {
                    this.set_external_folder_drag_hovered(
                        event.bounds.contains(&event.event.position),
                        cx,
                    );
                },
            ))
            .can_drop(|dragged, _window, _cx| {
                dragged
                    .downcast_ref::<gpui::ExternalPaths>()
                    .is_some_and(|paths| !paths.paths().is_empty())
            })
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    if let Some(transfer) = window.take_file_drop() {
                        transfer
                            .completion
                            .complete(Some(gpui::FileTransferOperation::Copy));
                    }
                    this.set_external_folder_drag_active(false, cx);
                    let paths = paths.clone();
                    let _ = this.root_view.update(cx, |root, cx| {
                        root.submit_external_drag_payload_after_repo_drop(paths, cx);
                    });
                    cx.notify();
                }),
            )
    }

    fn refresh_slots(&mut self, entries: &[layout::Entry<'_>], window: &mut Window) -> TabMotion {
        let active = self.active_repo_id();
        let slots = entries.iter().map(|entry| entry.slot);
        let group_names = entries.iter().filter_map(|entry| match &entry.content {
            Content::Header(header) => Some(&header.name),
            Content::Checkout(..) => None,
        });
        let renamed = !self.group_names.iter().eq(group_names.clone());
        if renamed {
            self.group_names.clear();
            self.group_names.extend(group_names.cloned());
        }
        let width = window.viewport_size().width;
        let resized = width != self.window_width;
        let layout_changed = !self.slots.iter().copied().eq(slots.clone());
        let motion = TabMotion::for_layout(&self.slots, entries, layout_changed, resized);
        let keep_visible = self.repo_tab_drag_visual.is_none()
            && (renamed || layout_changed || resized)
            && active.is_some_and(|id| {
                self.slots
                    .iter()
                    .position(|slot| slot.checkout() == Some(id))
                    .is_some_and(|ix| self.tab_scroll.tab_is_visible(ix))
            });
        self.window_width = width;
        if layout_changed {
            self.slots.clear();
            self.slots.extend(slots);
        }
        if self.revealed_repo != active || keep_visible {
            self.revealed_repo = active;
            self.pending_reveal = active.map(|repo_id| (repo_id, 0));
        }
        self.reveal_pending_repo_tab(window);
        self.drive_repo_tab_drag_scroll(window);
        motion
    }

    fn slide(
        &self,
        ix: usize,
        tab: gpui::Stateful<gpui::Div>,
        band: gpui::Rgba,
        motion: TabMotion,
        window: &Window,
    ) -> AnyElement {
        let slot = self.slots[ix];
        let kind = if matches!(slot.source, RepoTabSource::Group(_)) {
            "repo_tab_group_slide"
        } else {
            "repo_tab_slide"
        };
        let drag = self.repo_tab_drag_visual.and_then(|drag| {
            let mut source = ix;
            while self.slots[source].source != drag.source {
                source = self.slots[source].parent?;
            }
            Some((source, drag.left))
        });
        #[cfg(test)]
        let tab = tab.when(drag.is_some(), |tab| {
            tab.child(tests::drag_font_probe(window.text_style().font()))
        });
        let tab = tab.when(drag.is_some(), |tab| tab.font(window.text_style().font()));
        let slide = RepoTabSlide {
            id: (kind, slot.source.repo_id().0).into(),
            child: Some(self.draggable(tab, ix, window).into_any_element()),
            slot,
            scroll: self.tab_scroll.clone(),
            band,
            motion,
            drag,
        };
        if drag.is_some() {
            gpui::deferred(slide)
                .priority(1)
                .content_mask(gpui::ContentMask {
                    fade_out: Default::default(),
                    bounds: self.tab_scroll.viewport(),
                })
                .into_any_element()
        } else {
            slide.into_any_element()
        }
    }
}

impl Render for RepoTabsBarView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if self.repo_tab_drag_visual.is_some() && !cx.has_active_drag() {
            self.repo_tab_drag_visual = None;
        }
        self.sync_extension_statuses(cx);
        let theme = AppTheme::current(cx);
        let names = repository_names::RepositoryNames::snapshot(cx);
        let state = self.state.clone();
        let groups = state.repo_tab_groups();
        let (palette, active_color) = self.tab_palette(&groups, theme, cx);
        let (workspace_color, entries) = {
            let workspace = crate::workspaces::borrow_workspace_for_window(
                cx,
                window.window_handle().window_id(),
            );
            let entries = layout::project(
                &groups,
                state.active_repo,
                &names,
                workspace,
                &mut self.collapsed,
                palette.as_deref(),
            );
            (workspace.and_then(|ws| ws.color), entries)
        };
        let strip_bg = crate::view::chrome::title_bar_background(
            theme,
            window.is_window_active(),
            workspace_color,
        );

        let sidebar = theme.colors.sidebar;
        let background = composite_over(theme.colors.surface.chrome, sidebar.background);
        let band = composite_over(background, sidebar.tab_track);
        let mut motion = self.refresh_slots(&entries, window);
        if !window.is_window_active() || cx.reduce_motion() {
            motion = TabMotion::Snap;
        }
        let selection = self.tab_selection(active_color);
        let mut bar = components::TabBar::new("repo_tab_bar").scroll(self.tab_scroll.clone());
        for (ix, entry) in entries.into_iter().enumerate() {
            let bg = if entry.slot.group.is_some() {
                band
            } else {
                strip_bg
            };
            let tab = match entry.content {
                Content::Header(header) => self.render_header(ix, header, cx),
                Content::Checkout(tab) => self.render_checkout(ix, tab, &selection, bg, window, cx),
            };
            bar = bar.tab(self.slide(ix, tab, band, motion, window));
        }
        let bar = bar.tab_end(self.add_button(theme, cx)).render();
        let external_drop_target = self.external_drop_target(theme, cx);
        div()
            .relative()
            .size_full()
            .child(bar)
            .child(external_drop_target)
            .id("repo_tabs_responsive_root")
            .on_drag_move(cx.listener(Self::move_tab))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    if this.pressed_repo_tab.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    if this.pressed_repo_tab.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .can_drop(|dragged, window, _cx| {
                dragged
                    .downcast_ref::<RepoTabDrag>()
                    .is_some_and(|drag| drag.window == window.window_handle().window_id())
            })
            .on_drop(cx.listener(|this, drag: &RepoTabDrag, window, cx| {
                if drag.window == window.window_handle().window_id() {
                    this.hovered_repo_tab = None;
                    this.pressed_repo_tab = None;
                    this.clear_repo_tab_drag_visual(cx);
                    cx.notify();
                }
            }))
    }
}

#[inline(always)]
pub(in crate::view) fn repo_tab_insert_before_for_drag_cursor(
    target_repo_id: RepoId,
    next_repo_id: Option<RepoId>,
    cursor_x: f32,
    tab_center_x: f32,
) -> Option<RepoId> {
    if cursor_x <= tab_center_x {
        Some(target_repo_id)
    } else {
        next_repo_id
    }
}

fn repo_tab_insert_before_for_drop(
    target_repo_id: RepoId,
    next_repo_id: Option<RepoId>,
    pos: Point<Pixels>,
    bounds: Bounds<Pixels>,
    direction: i8,
) -> Option<Option<RepoId>> {
    // Dragged tabs are constrained to the strip visually, so only the
    // horizontal position participates in reordering. This keeps reordering
    // responsive even if the physical pointer strays above or below the bar.
    // Keep the right edge exclusive so adjacent tabs cannot both match.
    if pos.x < bounds.left() || pos.x >= bounds.right() {
        return None;
    }

    let takeover_x = f32::from(bounds.center().x)
        - f32::from(bounds.size.width) * REPO_TAB_TAKEOVER_BIAS * f32::from(direction);
    Some(repo_tab_insert_before_for_drag_cursor(
        target_repo_id,
        next_repo_id,
        f32::from(pos.x),
        takeover_x,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        RepoTabsBarView, repo_tab_close_button_fill, repo_tab_drag_direction,
        repo_tab_insert_before_for_drag_cursor, repo_tab_insert_before_for_drop,
    };
    use crate::view::components::RepositoryTracking;
    use crate::view::repository_names;
    use gitcomet_core::domain::{HeadTracking, RepoSpec, Upstream, UpstreamDivergence};
    use gitcomet_state::model::{
        AppState, RepoId, RepoState, RepoTrackingSnapshot, RepoTrackingState,
    };
    use gitcomet_state::msg::Msg;
    use gpui::{Bounds, point, px, size};
    use std::path::PathBuf;
    use std::time::UNIX_EPOCH;

    pub(super) fn drag_font_probe(font: gpui::Font) -> impl gpui::IntoElement {
        use gpui::Styled as _;
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                assert_eq!(
                    window.text_style().font(),
                    font,
                    "dragging should preserve the font used to paint tab initials"
                );
            },
        )
        .absolute()
    }

    fn repo_state(path: &str) -> RepoState {
        RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from(path),
            },
        )
    }

    #[test]
    fn repo_tab_close_hover_uses_an_opaque_danger_tint() {
        for theme in [
            crate::theme::AppTheme::gitcomet_dark(),
            crate::theme::AppTheme::gitcomet_light(),
        ] {
            let background = theme.colors.surface.chrome;
            let hover = repo_tab_close_button_fill(theme, background, false);
            let pressed = repo_tab_close_button_fill(theme, background, true);
            let danger = theme.colors.status.danger.foreground;
            let distance_to_danger = |color: gpui::Rgba| {
                (color.red - danger.red).abs()
                    + (color.green - danger.green).abs()
                    + (color.blue - danger.blue).abs()
            };

            // Opaque, because the button overlays repository label text.
            assert_eq!(hover.alpha, 1.0, "hover background must be solid");
            assert_eq!(pressed.alpha, 1.0, "pressed background must be solid");
            assert!(
                distance_to_danger(hover) < distance_to_danger(background),
                "hover plate must lean toward the danger colour, like the picker rows' remove button"
            );
            assert!(
                distance_to_danger(pressed) < distance_to_danger(hover),
                "pressed plate must lean further toward danger than hover"
            );
        }
    }

    #[test]
    fn remote_tag_discovery_does_not_keep_the_repository_tab_busy() {
        use gitcomet_state::model::{LoadKind, Loadable};
        let mut repo = repo_state("/tmp/remote-tag-loading");
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        repo.loads_in_flight.request(LoadKind::RemoteTags);
        assert!(!RepoTabsBarView::is_repo_busy(&repo));

        // Local data and user operations still own the tab's progress mark.
        let mut local_load = repo.clone();
        local_load.loads_in_flight.request(LoadKind::Tags);
        assert!(RepoTabsBarView::is_repo_busy(&local_load));
        repo.local_actions_in_flight = 1;
        assert!(RepoTabsBarView::is_repo_busy(&repo));
    }

    #[test]
    fn retained_primary_data_keeps_background_refreshes_out_of_the_tab_spinner() {
        use gitcomet_state::model::{LoadKind, Loadable};
        let mut repo = repo_state("/tmp/focus-refresh");
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        repo.head_branch = Loadable::Ready("main".into());
        repo.status = Loadable::Ready(std::sync::Arc::new(gitcomet_core::domain::RepoStatus {
            staged: Default::default(),
            unstaged: Default::default(),
        }));
        repo.history_state.log =
            Loadable::Ready(std::sync::Arc::new(gitcomet_core::domain::LogPage {
                commits: Vec::new(),
                next_cursor: None,
            }));
        repo.loads_in_flight.request(LoadKind::WorktreeStatus);
        repo.loads_in_flight.request(LoadKind::Tags);
        assert!(!RepoTabsBarView::is_repo_busy(&repo));

        let mut reload = repo.clone();
        reload.status = Loadable::Loading;
        assert!(RepoTabsBarView::is_repo_busy(&reload));
        let mut history_filter = repo.clone();
        history_filter.history_state.log = Loadable::Loading;
        assert!(RepoTabsBarView::is_repo_busy(&history_filter));
        let mut pagination = repo.clone();
        pagination.history_state.log_loading_more = true;
        assert!(RepoTabsBarView::is_repo_busy(&pagination));
        repo.local_actions_in_flight = 1;
        assert!(RepoTabsBarView::is_repo_busy(&repo));
    }

    #[test]
    fn submodule_tooltips_identify_the_checkout_without_tracking_data() {
        use gitcomet_state::model::Loadable;
        let mut repo = repo_state("/tmp/project/lib");
        repo.superprojects = [PathBuf::from("/tmp/project")].into();
        for (head, detail) in [
            ("HEAD", "Detached HEAD"),
            ("fix", "fix\nPull and push counts unknown."),
        ] {
            repo.head_branch = Loadable::Ready(head.into());
            assert_eq!(
                RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
                format!("/tmp/project/lib\n{detail}")
            );
        }
    }

    #[test]
    fn repo_tab_tooltip_reports_unknown_tracking() {
        let repo = repo_state("/tmp/repo");
        assert_eq!(
            RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
            "/tmp/repo\nPull and push counts unknown."
        );
    }

    fn tracked(behind: usize) -> HeadTracking {
        HeadTracking::Tracking {
            branch: "main".into(),
            upstream: Upstream {
                remote: "origin".into(),
                branch: "main".into(),
            },
            divergence: Some(UpstreamDivergence { ahead: 0, behind }),
        }
    }

    #[test]
    fn repo_tab_tracking_distinguishes_known_counts_and_unavailable_tracking() {
        let mut repo = repo_state("/tmp/repo");
        for (tracking, explanation) in [
            (
                HeadTracking::Detached,
                "Detached HEAD; no branch to pull or push.",
            ),
            (
                HeadTracking::Untracked {
                    branch: "main".into(),
                },
                "main has no remote upstream.",
            ),
            (
                HeadTracking::Tracking {
                    branch: "main".into(),
                    upstream: Upstream {
                        remote: "origin".into(),
                        branch: "main".into(),
                    },
                    divergence: None,
                },
                "main tracks origin/main; pull and push counts are unavailable.",
            ),
            (tracked(0), "main is up to date with origin/main."),
        ] {
            repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
                tracking,
                checked_at: UNIX_EPOCH,
            });
            assert_eq!(RepoTabsBarView::repo_tab_tracking_mark(&repo), None);
            assert_eq!(
                RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
                format!("/tmp/repo\n{explanation}")
            );
        }
        repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: tracked(3),
            checked_at: UNIX_EPOCH,
        });
        assert_eq!(
            RepoTabsBarView::repo_tab_tracking_mark(&repo),
            Some(RepositoryTracking::Behind(3))
        );
        assert_eq!(
            RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
            "/tmp/repo\nmain is 3 commits behind origin/main."
        );
        repo.tracking = RepoTrackingState::Stale(RepoTrackingSnapshot {
            tracking: tracked(3),
            checked_at: UNIX_EPOCH,
        });
        // Staleness is the badge colour and the tooltip; the text keeps the
        // badge width stable.
        assert_eq!(
            RepoTabsBarView::repo_tab_tracking_mark(&repo),
            Some(RepositoryTracking::Behind(3))
        );
        assert_eq!(
            RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
            "/tmp/repo\nmain is 3 commits behind origin/main.\nLast known tracking information; it may be out of date."
        );
    }

    #[test]
    fn repo_tab_marks_unpushed_commits_and_drops_the_counts_when_both_sides_wait() {
        let mut repo = repo_state("/tmp/repo");
        for (ahead, behind, mark, detail) in [
            (
                2,
                0,
                RepositoryTracking::Ahead(2),
                "main is 2 commits ahead of origin/main.",
            ),
            (
                2,
                3,
                RepositoryTracking::Diverged,
                "main is 3 commits behind and 2 commits ahead of origin/main.",
            ),
            (
                100_000,
                99_999,
                RepositoryTracking::Diverged,
                "main is 99999 commits behind and at least 100000 commits ahead of origin/main.",
            ),
        ] {
            repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
                tracking: HeadTracking::Tracking {
                    branch: "main".into(),
                    upstream: Upstream {
                        remote: "origin".into(),
                        branch: "main".into(),
                    },
                    divergence: Some(UpstreamDivergence { ahead, behind }),
                },
                checked_at: UNIX_EPOCH,
            });
            assert_eq!(RepoTabsBarView::repo_tab_tracking_mark(&repo), Some(mark));
            assert_eq!(
                RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
                format!("/tmp/repo\n{detail}")
            );
        }
    }

    #[test]
    fn repo_tab_tooltip_keeps_the_exact_count_of_a_capped_mark() {
        let mut repo = repo_state("/tmp/repo");
        repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: tracked(12345),
            checked_at: UNIX_EPOCH,
        });
        assert_eq!(
            RepoTabsBarView::repo_tab_tracking_mark(&repo).map(RepositoryTracking::label),
            Some("↓99+".into())
        );
        assert!(RepoTabsBarView::repo_tab_tooltip(&repo).contains("12345 commits behind"));
        repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: tracked(100_000),
            checked_at: UNIX_EPOCH,
        });
        assert!(
            RepoTabsBarView::repo_tab_tooltip(&repo).contains("at least 100000 commits behind")
        );
    }

    #[test]
    fn custom_name_changes_inactive_tab_and_preserves_linked_checkout() {
        let mut state = AppState::test_default();
        let mut repo = repo_state("/tmp/feature");
        repo.is_linked_worktree = true;
        repo.shared_preferences = Some(gitcomet_state::model::RepositoryPreferencesSnapshot {
            key: repo.repository_key(),
            revision: 1,
            preferences: Default::default(),
        });
        state.repos.push(repo);
        let before = RepoTabsBarView::notify_fingerprint(&state);
        assert_eq!(
            repository_names::tab_parts(&state.repos[0], &Default::default()),
            ("feature".into(), None)
        );
        let snapshot = state.repos[0].shared_preferences.as_mut().unwrap();
        std::sync::Arc::make_mut(&mut snapshot.preferences).custom_name = Some("Comet".into());
        assert_ne!(before, RepoTabsBarView::notify_fingerprint(&state));
        assert_eq!(
            repository_names::tab_parts(&state.repos[0], &Default::default()),
            ("Comet".into(), Some("feature".into()))
        );
        assert_eq!(
            repository_names::display_name(&state.repos[0]).as_ref(),
            "Comet · feature"
        );
        state.repos[0].is_linked_worktree = false;
        assert_eq!(
            repository_names::tab_parts(&state.repos[0], &Default::default()),
            ("Comet".into(), None)
        );
    }

    #[gpui::test]
    fn restored_tabs_show_the_shared_name_before_activation(cx: &mut gpui::TestAppContext) {
        let repo = repo_state("/tmp/feature");
        assert!(repo.shared_preferences.is_none());
        let target = gitcomet_state::store::repository_settings::RepositorySettingsTarget {
            key: repo.repository_key(),
            workdir: repo.spec.workdir.clone(),
            custom_name: Some("Comet".into()),
            linked: true,
        };
        cx.update(|app| {
            repository_names::saved(&target, app);
            let names = repository_names::RepositoryNames::snapshot(app);
            assert_eq!(
                repository_names::tab_parts(&repo, &names),
                ("Comet".into(), Some("feature".into()))
            );
        });
    }

    #[test]
    fn repo_tab_repaints_when_an_inactive_worktrees_lane_changes() {
        let mut state = AppState {
            repos: vec![repo_state("/tmp/repo")],
            ..AppState::test_default()
        };
        let before = RepoTabsBarView::notify_fingerprint(&state);
        state.repos[0].head_branch_rev += 1;
        let switched = RepoTabsBarView::notify_fingerprint(&state);
        assert_ne!(before, switched);
        state.repos[0].worktrees_rev += 1;
        let listed = RepoTabsBarView::notify_fingerprint(&state);
        assert_ne!(switched, listed);
        state.repos[0].detached_head_commit = Some(gitcomet_core::domain::CommitId("new".into()));
        assert_ne!(listed, RepoTabsBarView::notify_fingerprint(&state));
    }

    #[test]
    fn repo_tab_tracking_fingerprint_tracks_inactive_counts_identity_and_effective_freshness() {
        let mut repo = repo_state("/tmp/repo");
        repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: tracked(3),
            checked_at: UNIX_EPOCH,
        });
        let mut state = AppState {
            repos: vec![repo],
            ..AppState::test_default()
        };
        let first = RepoTabsBarView::notify_fingerprint(&state);
        state.repos[0].tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: tracked(12),
            checked_at: UNIX_EPOCH,
        });
        let changed_count = RepoTabsBarView::notify_fingerprint(&state);
        assert_ne!(first, changed_count);
        state.repos[0].auto_fetch.status = gitcomet_state::model::AutoFetchStatus::Running;
        assert_eq!(
            changed_count,
            RepoTabsBarView::notify_fingerprint(&state),
            "a routine background fetch must not repaint the tab strip"
        );
        state.repos[0].auto_fetch.status = gitcomet_state::model::AutoFetchStatus::Failed {
            at: UNIX_EPOCH,
            error: gitcomet_core::error::Error::new(gitcomet_core::error::ErrorKind::Backend(
                "offline".into(),
            )),
        };
        let failed = RepoTabsBarView::notify_fingerprint(&state);
        assert_ne!(changed_count, failed);
        assert_eq!(
            RepoTabsBarView::repo_tab_tracking_mark(&state.repos[0]),
            Some(RepositoryTracking::Behind(12))
        );
        if let RepoTrackingState::Current(snapshot) = &mut state.repos[0].tracking {
            snapshot.tracking = HeadTracking::Tracking {
                branch: "release".into(),
                upstream: Upstream {
                    remote: "upstream".into(),
                    branch: "release".into(),
                },
                divergence: Some(UpstreamDivergence {
                    ahead: 0,
                    behind: 12,
                }),
            };
        }
        assert_ne!(failed, RepoTabsBarView::notify_fingerprint(&state));
        assert!(!RepoTabsBarView::repo_tab_tooltip(&state.repos[0]).contains("origin/main"));
    }

    #[test]
    fn repo_tab_tooltip_reports_missing_repository() {
        let mut repo = repo_state("/tmp/missing-repo");
        repo.feedback_mut().missing_on_disk = true;
        assert_eq!(
            RepoTabsBarView::repo_tab_tooltip(&repo).as_ref(),
            "Repository not found!\n/tmp/missing-repo"
        );
    }

    #[test]
    fn missing_repo_warning_icon_yields_to_spinner() {
        let mut repo = repo_state("/tmp/missing-repo");
        repo.feedback_mut().missing_on_disk = true;
        assert!(RepoTabsBarView::repo_tab_shows_missing_warning(
            &repo, false
        ));
        assert!(!RepoTabsBarView::repo_tab_shows_missing_warning(
            &repo, true
        ));
    }

    #[test]
    fn repo_tab_drag_cursor_prefers_target_on_left_half() {
        assert_eq!(
            repo_tab_insert_before_for_drag_cursor(RepoId(5), Some(RepoId(6)), 12.0, 60.0),
            Some(RepoId(5))
        );
        assert_eq!(
            repo_tab_insert_before_for_drag_cursor(RepoId(5), Some(RepoId(6)), 60.0, 60.0),
            Some(RepoId(5))
        );
    }

    #[test]
    fn repo_tab_drag_cursor_uses_next_repo_on_right_half() {
        assert_eq!(
            repo_tab_insert_before_for_drag_cursor(RepoId(5), Some(RepoId(6)), 60.5, 60.0),
            Some(RepoId(6))
        );
        assert_eq!(
            repo_tab_insert_before_for_drag_cursor(RepoId(5), None, 80.0, 60.0),
            None
        );
    }

    #[test]
    fn repo_tab_rail_drag_ignores_vertical_pointer_position() {
        let bounds = Bounds::new(point(px(20.0), px(40.0)), size(px(100.0), px(34.0)));

        assert_eq!(
            repo_tab_insert_before_for_drop(
                RepoId(5),
                Some(RepoId(6)),
                point(px(30.0), px(-500.0)),
                bounds,
                0,
            ),
            Some(Some(RepoId(5)))
        );
        assert_eq!(
            repo_tab_insert_before_for_drop(
                RepoId(5),
                Some(RepoId(6)),
                point(px(100.0), px(500.0)),
                bounds,
                0,
            ),
            Some(Some(RepoId(6)))
        );
    }

    #[test]
    fn repo_tab_takeover_zone_expands_in_the_drag_direction() {
        let bounds = Bounds::new(point(px(20.0), px(40.0)), size(px(100.0), px(34.0)));

        assert_eq!(
            repo_tab_insert_before_for_drop(
                RepoId(5),
                Some(RepoId(6)),
                point(px(66.0), px(50.0)),
                bounds,
                1,
            ),
            Some(Some(RepoId(6)))
        );
        assert_eq!(
            repo_tab_insert_before_for_drop(
                RepoId(5),
                Some(RepoId(6)),
                point(px(74.0), px(50.0)),
                bounds,
                -1,
            ),
            Some(Some(RepoId(5)))
        );
    }

    #[test]
    fn repo_tab_drag_direction_ignores_small_reversals() {
        let threshold = px(12.0);
        let (direction, anchor) = repo_tab_drag_direction(0, px(100.0), px(110.0), threshold);
        assert_eq!((direction, anchor), (1, px(110.0)));

        let (direction, anchor) = repo_tab_drag_direction(direction, anchor, px(102.0), threshold);
        assert_eq!(
            (direction, anchor),
            (1, px(110.0)),
            "minor pointer noise must not reverse a rightward reorder"
        );

        let (direction, anchor) = repo_tab_drag_direction(direction, anchor, px(98.0), threshold);
        assert_eq!(
            (direction, anchor),
            (-1, px(98.0)),
            "deliberate travel beyond the dead band must still reverse"
        );
    }

    #[test]
    fn repo_tab_click_message_is_none_for_active_repo() {
        assert!(
            RepoTabsBarView::repo_tab_click_message(Some(RepoId(5)), RepoId(5), false).is_none()
        );
    }

    #[test]
    fn repo_tab_click_message_activates_inactive_repo() {
        assert!(matches!(
            RepoTabsBarView::repo_tab_click_message(Some(RepoId(5)), RepoId(6), false),
            Some(Msg::SetActiveRepo { repo_id: RepoId(6) })
        ));
    }
}
