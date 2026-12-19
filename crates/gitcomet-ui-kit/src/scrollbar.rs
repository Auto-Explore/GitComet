use crate::theme::AppTheme;
use gpui::prelude::*;
use gpui::{
    Bounds, CursorStyle, DispatchPhase, ElementId, FocusHandle, Hitbox, HitboxBehavior, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, ScrollHandle,
    UniformListScrollHandle, canvas, div, point, px, size,
};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub const SCROLLBAR_GUTTER_PX: f32 = 16.0;
const SCROLLBAR_THUMB_THICKNESS_PX: f32 = 6.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarMarkerKind {
    Add,
    Remove,
    Modify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarAxis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MinimapEvent {
    Press(gpui::Point<Pixels>),
    Drag(gpui::Point<Pixels>),
    Release(gpui::Point<Pixels>),
    Cancel,
}

pub trait ScrollbarMinimap {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut gpui::Window, cx: &gpui::App);
    fn input(&self, event: MinimapEvent, cx: &mut gpui::App);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarMarker {
    /// Start of the marker as a fraction of total content height in `[0, 1]`.
    pub start: f32,
    /// End of the marker as a fraction of total content height in `[0, 1]`.
    pub end: f32,
    pub kind: ScrollbarMarkerKind,
}

/// Trait abstracting the scroll model a scrollbar drives.
///
/// Implementations exist for:
/// - GPUI `ScrollHandle`
/// - GPUI `UniformListScrollHandle`
/// - Alacritty terminal scroll model
pub trait ScrollbarDriver: 'static {
    /// Invalidate a custom viewport after an input gesture changes its driver.
    fn interaction_changed(&self, _cx: &mut gpui::App) {}
    /// Logical lists can describe their extent without converting millions of
    /// rows to an imprecise `Pixels` coordinate. Both fractions are in [0, 1].
    fn logical_metrics(&self, _axis: ScrollbarAxis) -> Option<(f64, f64)> {
        None
    }
    /// Maximum scroll extent in pixels for the given axis.
    fn max_offset(&self, axis: ScrollbarAxis) -> Pixels;

    /// Current scroll position as a signed pixel offset.
    /// Sign convention: negative values represent "reversed" scroll direction
    /// (e.g. newer content at higher offsets).
    fn raw_offset(&self, axis: ScrollbarAxis) -> Pixels;

    /// Set the scroll position for the given axis.
    fn set_axis_offset(&self, axis: ScrollbarAxis, offset: Pixels);

    /// Lifecycle: called when a scrollbar drag starts.
    fn drag_started(&self, _axis: ScrollbarAxis) {}

    /// Lifecycle: called when a scrollbar drag ends.
    fn drag_ended(&self, _axis: ScrollbarAxis) {}
}

// ---------------------------------------------------------------------------
// Scrollbar driver implementations for GPUI scroll handles
// ---------------------------------------------------------------------------

impl ScrollbarDriver for ScrollHandle {
    fn max_offset(&self, axis: ScrollbarAxis) -> Pixels {
        match axis {
            ScrollbarAxis::Vertical => self.max_offset().y.max(px(0.0)),
            ScrollbarAxis::Horizontal => self.max_offset().x.max(px(0.0)),
        }
    }

    fn raw_offset(&self, axis: ScrollbarAxis) -> Pixels {
        match axis {
            ScrollbarAxis::Vertical => self.offset().y,
            ScrollbarAxis::Horizontal => self.offset().x,
        }
    }

    fn set_axis_offset(&self, axis: ScrollbarAxis, offset: Pixels) {
        let current = self.offset();
        match axis {
            ScrollbarAxis::Vertical => self.set_offset(point(current.x, offset)),
            ScrollbarAxis::Horizontal => self.set_offset(point(offset, current.y)),
        }
    }

    fn drag_started(&self, _axis: ScrollbarAxis) {}

    fn drag_ended(&self, _axis: ScrollbarAxis) {}
}

impl ScrollbarDriver for UniformListScrollHandle {
    fn max_offset(&self, axis: ScrollbarAxis) -> Pixels {
        match axis {
            ScrollbarAxis::Vertical => self
                .0
                .borrow()
                .last_item_size
                .map(|size| (size.contents.height - size.item.height).max(px(0.0)))
                .unwrap_or_else(|| self.0.borrow().base_handle.max_offset().y),
            ScrollbarAxis::Horizontal => self
                .0
                .borrow()
                .last_item_size
                .map(|size| (size.contents.width - size.item.width).max(px(0.0)))
                .unwrap_or_else(|| self.0.borrow().base_handle.max_offset().x),
        }
    }

    fn raw_offset(&self, axis: ScrollbarAxis) -> Pixels {
        let base = self.0.borrow().base_handle.clone();
        match axis {
            ScrollbarAxis::Vertical => base.offset().y,
            ScrollbarAxis::Horizontal => base.offset().x,
        }
    }

    fn set_axis_offset(&self, axis: ScrollbarAxis, offset: Pixels) {
        let base = self.0.borrow().base_handle.clone();
        let current = base.offset();
        match axis {
            ScrollbarAxis::Vertical => base.set_offset(point(current.x, offset)),
            ScrollbarAxis::Horizontal => base.set_offset(point(offset, current.y)),
        }
    }

    fn drag_started(&self, _axis: ScrollbarAxis) {}

    fn drag_ended(&self, _axis: ScrollbarAxis) {}
}

impl ScrollbarDriver for ListState {
    fn max_offset(&self, axis: ScrollbarAxis) -> Pixels {
        match axis {
            // `list` virtualizes vertically only.
            ScrollbarAxis::Vertical => self.max_offset_for_scrollbar().y.max(px(0.0)),
            ScrollbarAxis::Horizontal => px(0.0),
        }
    }

    fn raw_offset(&self, axis: ScrollbarAxis) -> Pixels {
        match axis {
            // Negative y = scrolled down, matching the driver's sign convention.
            ScrollbarAxis::Vertical => self.scroll_px_offset_for_scrollbar().y,
            ScrollbarAxis::Horizontal => px(0.0),
        }
    }

    fn set_axis_offset(&self, axis: ScrollbarAxis, offset: Pixels) {
        if axis == ScrollbarAxis::Vertical {
            self.set_offset_from_scrollbar(point(px(0.0), offset));
        }
    }

    fn drag_started(&self, _axis: ScrollbarAxis) {
        self.scrollbar_drag_started();
    }

    fn drag_ended(&self, _axis: ScrollbarAxis) {
        self.scrollbar_drag_ended();
    }
}

// ---------------------------------------------------------------------------
// Scrollbar component
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Scrollbar {
    id: ElementId,
    driver: Arc<dyn ScrollbarDriver>,
    axis: ScrollbarAxis,
    markers: Vec<ScrollbarMarker>,
    minimap: Option<(Pixels, Rc<dyn ScrollbarMinimap>)>,
    /// Zero when the minimap stands in for the track and thumb.
    track_width: Pixels,
    always_visible: bool,
    max_thumb_length: Option<Pixels>,
    /// Focused by a press on the bar, which consumes the press before the
    /// scrolled content could take focus itself.
    focus_on_press: Option<FocusHandle>,
    #[cfg(any(test, feature = "test-support"))]
    debug_selector: Option<&'static str>,
}

#[derive(Clone)]
enum ScrollbarDrag {
    Thumb(Pixels),
    Minimap(Rc<dyn ScrollbarMinimap>),
}

fn finish_drag(
    interaction: &gpui::Entity<ScrollbarInteractionState>,
    driver: &dyn ScrollbarDriver,
    axis: ScrollbarAxis,
    release: Option<gpui::Point<Pixels>>,
    cx: &mut gpui::App,
) -> bool {
    if interaction.read(cx).drag.is_none() {
        return false;
    }
    match interaction.update(cx, |state, _| state.drag.take()) {
        Some(ScrollbarDrag::Minimap(map)) => {
            map.input(
                release.map_or(MinimapEvent::Cancel, MinimapEvent::Release),
                cx,
            );
        }
        Some(ScrollbarDrag::Thumb(_)) => {
            driver.drag_ended(axis);
            driver.interaction_changed(cx);
        }
        None => return false,
    }
    true
}

struct ScrollbarInteractionState {
    drag: Option<ScrollbarDrag>,
    showing: bool,
    hide_task: Option<gpui::Task<()>>,
    last_scroll: Pixels,
    thumb_visible: bool,
    /// Some GPUI scroll surfaces report positive offsets while others report negative offsets.
    /// Track the observed sign so the thumb moves/drag-scrolls in the correct direction.
    offset_sign: i8,
}

impl Default for ScrollbarInteractionState {
    fn default() -> Self {
        Self {
            drag: None,
            showing: false,
            hide_task: None,
            last_scroll: px(0.0),
            thumb_visible: false,
            offset_sign: -1,
        }
    }
}

#[derive(Clone, Debug)]
struct ScrollbarPrepaintState {
    interaction_bounds: Bounds<Pixels>,
    track_bounds: Bounds<Pixels>,
    thumb_bounds: Bounds<Pixels>,
    thumb_hit_bounds: Bounds<Pixels>,
    cursor_hitbox: Hitbox,
    scroll: Pixels,
}

impl ScrollbarPrepaintState {
    fn new(
        driver: &dyn ScrollbarDriver,
        axis: ScrollbarAxis,
        interaction_bounds: Bounds<Pixels>,
        map_width: Pixels,
        max_thumb_length: Option<Pixels>,
        window: &mut gpui::Window,
    ) -> Option<Self> {
        let bounds = Bounds::new(
            point(
                interaction_bounds.left() + map_width,
                interaction_bounds.top(),
            ),
            size(
                interaction_bounds.size.width - map_width,
                interaction_bounds.size.height,
            ),
        );
        let margin = px(4.0);
        let max_offset = driver.max_offset(axis);
        if max_offset <= px(0.0) {
            return None;
        }
        let viewport_size = match axis {
            ScrollbarAxis::Vertical => bounds.size.height,
            ScrollbarAxis::Horizontal => bounds.size.width,
        };
        let scroll = driver.raw_offset(axis).abs().min(max_offset);

        let mut metrics = if let Some((position, visible)) = driver.logical_metrics(axis) {
            let track = (viewport_size - margin * 2.0).max(px(0.0));
            let length = (track * visible.clamp(0.0, 1.0) as f32)
                .max(px(24.0))
                .min(track);
            ThumbMetrics {
                length,
                thickness: px(SCROLLBAR_THUMB_THICKNESS_PX),
                offset: margin + (track - length) * position.clamp(0.0, 1.0) as f32,
            }
        } else {
            thumb_metrics(viewport_size, max_offset, scroll)?
        };

        if let Some(limit) = max_thumb_length {
            metrics = capped_thumb_metrics(metrics, viewport_size, margin, limit);
        }

        let (track_bounds, thumb_bounds) = match axis {
            ScrollbarAxis::Vertical => {
                let track_h = (viewport_size - margin * 2.0).max(px(0.0));
                let track_bounds = Bounds::new(
                    point(bounds.left(), bounds.top() + margin),
                    size(bounds.size.width, track_h),
                );

                let thumb_x = bounds.right() - margin - metrics.thickness;
                let thumb_bounds = Bounds::new(
                    point(thumb_x, bounds.top() + metrics.offset),
                    size(metrics.thickness, metrics.length),
                );
                (track_bounds, thumb_bounds)
            }
            ScrollbarAxis::Horizontal => {
                let track_w = (viewport_size - margin * 2.0).max(px(0.0));
                let track_bounds = Bounds::new(
                    point(bounds.left() + margin, bounds.top()),
                    size(track_w, bounds.size.height),
                );

                let thumb_y = bounds.bottom() - margin - metrics.thickness;
                let thumb_bounds = Bounds::new(
                    point(bounds.left() + metrics.offset, thumb_y),
                    size(metrics.length, metrics.thickness),
                );
                (track_bounds, thumb_bounds)
            }
        };

        let thumb_hit_bounds = expanded_thumb_hit_bounds(bounds, thumb_bounds, axis);
        let cursor_hitbox =
            window.insert_hitbox(interaction_bounds, HitboxBehavior::BlockMouseExceptScroll);

        Some(Self {
            interaction_bounds,
            track_bounds,
            thumb_bounds,
            thumb_hit_bounds,
            cursor_hitbox,
            scroll,
        })
    }
}

impl Scrollbar {
    pub fn new(id: impl Into<ElementId>, driver: impl ScrollbarDriver) -> Self {
        Self {
            id: id.into(),
            driver: Arc::new(driver),
            axis: ScrollbarAxis::Vertical,
            markers: Vec::new(),
            minimap: None,
            track_width: px(SCROLLBAR_GUTTER_PX),
            always_visible: true,
            max_thumb_length: None,
            focus_on_press: None,
            #[cfg(any(test, feature = "test-support"))]
            debug_selector: None,
        }
    }

    pub fn horizontal(id: impl Into<ElementId>, driver: impl ScrollbarDriver) -> Self {
        Self {
            axis: ScrollbarAxis::Horizontal,
            ..Self::new(id, driver)
        }
    }

    pub fn markers(mut self, markers: Vec<ScrollbarMarker>) -> Self {
        self.markers = markers;
        self
    }

    pub fn minimap(mut self, width: Pixels, map: Rc<dyn ScrollbarMinimap>) -> Self {
        assert_eq!(self.axis, ScrollbarAxis::Vertical);
        self.minimap = Some((width, map));
        self
    }

    /// The minimap alone, with no track or thumb beside it.
    pub fn minimap_instead_of_track(self, width: Pixels, map: Rc<dyn ScrollbarMinimap>) -> Self {
        Self {
            track_width: px(0.0),
            ..self.minimap(width, map)
        }
    }

    /// Cap a provisional thumb without changing the scroll range it controls.
    pub fn max_thumb_length(mut self, length: Pixels) -> Self {
        self.max_thumb_length = Some(length.max(px(24.0)));
        self
    }

    /// Focus `handle` (the list this bar scrolls) when the bar is pressed, as
    /// a press on the list itself would.
    pub fn focus_on_press(mut self, handle: FocusHandle) -> Self {
        self.focus_on_press = Some(handle);
        self
    }

    /// Show the thumb only while scrolling or hovering the track, fading it
    /// out afterwards.
    pub fn auto_hide(mut self) -> Self {
        self.always_visible = false;
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_selector(mut self, selector: &'static str) -> Self {
        self.debug_selector = Some(selector);
        self
    }

    pub fn render(self, theme: AppTheme) -> impl IntoElement {
        let driver = self.driver.clone();
        let axis = self.axis;
        let (map_width, map) = match self.minimap {
            Some((width, map)) => (width, Some(map)),
            None => (px(0.0), None),
        };
        let markers = self.markers;
        let id = self.id.clone();
        let always_visible = self.always_visible;
        let max_thumb_length = self.max_thumb_length;
        let focus_on_press = self.focus_on_press;

        let prepaint_driver = driver.clone();
        let paint = canvas(
            move |bounds, window, _cx| {
                ScrollbarPrepaintState::new(
                    &*prepaint_driver,
                    axis,
                    bounds,
                    map_width,
                    max_thumb_length,
                    window,
                )
            },
            move |bounds, prepaint, window, cx| {
                let interaction = window.use_keyed_state(
                    (id.clone(), "scrollbar_interaction"),
                    cx,
                    |_window, _cx| ScrollbarInteractionState::default(),
                );
                let view = window.current_view(); // gestures dirty this view only
                let thumb_visible = prepaint.is_some();
                if interaction.read(cx).thumb_visible != thumb_visible {
                    interaction.update(cx, |interaction, cx| {
                        interaction.thumb_visible = thumb_visible;
                        cx.notify();
                    });
                }

                let map_replaced = matches!(
                    &interaction.read(cx).drag,
                    Some(ScrollbarDrag::Minimap(pressed)) if map.as_ref().is_none_or(|current| !Rc::ptr_eq(pressed, current))
                );
                if !thumb_visible || map_replaced {
                    finish_drag(&interaction, &*driver, axis, None, cx);
                }
                let Some(prepaint) = prepaint else {
                    return;
                };
                let capture_phase = if interaction.read(cx).drag.is_some() {
                    DispatchPhase::Capture
                } else {
                    DispatchPhase::Bubble
                };

                let map_bounds = Bounds::new(bounds.origin, size(map_width, bounds.size.height));
                if let Some(map) = &map {
                    map.paint(map_bounds, window, cx);
                }
                let margin = px(4.0);
                if self.track_width > px(0.0) && axis == ScrollbarAxis::Vertical {
                    let track_h = prepaint.track_bounds.size.height.max(px(0.0));

                    let thumb_x = prepaint.thumb_bounds.origin.x;
                    let marker_w = px(4.0);
                    let marker_x = (thumb_x - margin - marker_w).max(prepaint.track_bounds.left());

                    for marker in &markers {
                        let start = marker.start.clamp(0.0, 1.0);
                        let end = marker.end.clamp(0.0, 1.0);
                        if end <= start {
                            continue;
                        }

                        let y0 = prepaint.track_bounds.top() + track_h * start;
                        let y1 = prepaint.track_bounds.top() + track_h * end;
                        let min_h = px(2.0);
                        let h = (y1 - y0).max(min_h);

                        let (left, right) = marker_colors(theme, marker.kind);
                        if let Some(left) = left {
                            window.paint_quad(
                                PaintQuad::new(gpui::Bounds::new(
                                    point(marker_x, y0),
                                    size(marker_w / 2.0, h),
                                ))
                                .background(left),
                            );
                        }
                        if let Some(right) = right {
                            window.paint_quad(
                                PaintQuad::new(gpui::Bounds::new(
                                    point(marker_x + marker_w / 2.0, y0),
                                    size(marker_w / 2.0, h),
                                ))
                                .background(right),
                            );
                        }
                    }
                }

                let hovered = prepaint.cursor_hitbox.is_hovered(window)
                    && (map.is_none() || window.mouse_position().x >= map_bounds.right());
                let is_dragging = matches!(interaction.read(cx).drag, Some(ScrollbarDrag::Thumb(_)));

                let scroll = prepaint.scroll;
                let show = if always_visible {
                    true
                } else {
                    let scrolled = interaction.read(cx).last_scroll != scroll;
                    if scrolled {
                        interaction.update(cx, |state, _cx| {
                            state.last_scroll = scroll;
                            state.showing = true;
                            state.hide_task.take();
                        });
                    }

                    // Auto-hide: show on hover/drag, then hide after a delay.
                    let state = interaction.read(cx);
                    let show = hovered || is_dragging || state.showing;
                    let should_schedule_hide =
                        !hovered && !is_dragging && state.showing && state.hide_task.is_none();
                    let _ = state;

                    if hovered || is_dragging {
                        interaction.update(cx, |state, _cx| {
                            state.showing = true;
                            state.hide_task.take();
                        });
                    } else if should_schedule_hide {
                        interaction.update(cx, |state, cx| {
                            state.hide_task.take();
                            // App executor, not `smol::Timer`: that one fires on
                            // the async-io thread and aborts gpui tests.
                            let delay = cx.background_executor().timer(Duration::from_millis(1000));
                            let task = cx.spawn(
                                async move |state: gpui::WeakEntity<ScrollbarInteractionState>,
                                            cx: &mut gpui::AsyncApp| {
                                    delay.await;
                                    let _ = state.update(cx, |s, cx| {
                                        if s.drag.is_none() {
                                            s.showing = false;
                                            cx.notify();
                                        }
                                        s.hide_task = None;
                                    });
                                },
                            );
                            state.hide_task = Some(task);
                        });
                    }

                    show
                };
                let thumb_color = if is_dragging {
                    theme.colors.accent.foreground
                } else if hovered {
                    theme.colors.scrollbar.thumb_hover
                } else {
                    theme.colors.scrollbar.thumb
                };

                if self.track_width > px(0.0) && show {
                    window.paint_quad(
                        PaintQuad::new(prepaint.thumb_bounds)
                            .background(thumb_color)
                            .corner_radii(px(SCROLLBAR_THUMB_THICKNESS_PX / 2.0)),
                    );
                }

                if interaction.read(cx).drag.is_some() {
                    window.set_window_cursor_style(CursorStyle::Arrow);
                } else {
                    window.set_cursor_style(CursorStyle::Arrow, &prepaint.cursor_hitbox);
                }

                let interaction_bounds = prepaint.interaction_bounds;
                let track_bounds = prepaint.track_bounds;
                let thumb_bounds = prepaint.thumb_bounds;
                let thumb_hit_bounds = prepaint.thumb_hit_bounds;
                let thumb_size = match axis {
                    ScrollbarAxis::Vertical => thumb_bounds.size.height,
                    ScrollbarAxis::Horizontal => thumb_bounds.size.width,
                };

                window.on_mouse_event({
                    let interaction = interaction.clone();
                    let driver = driver.clone();
                    let map = map.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != capture_phase || event.button != MouseButton::Left {
                            return;
                        }
                        if finish_drag(&interaction, &*driver, axis, None, cx) {
                            cx.notify(view);
                        }
                        if !interaction_bounds.contains(&event.position) {
                            return;
                        }

                        let max_offset = driver.max_offset(axis);
                        if max_offset <= px(0.0) {
                            return;
                        }

                        crate::press_gesture::claim_press(cx);
                        crate::text_selection_owner::preserve(cx);
                        if let Some(focus) = focus_on_press.as_ref() {
                            window.focus(focus, cx);
                        }

                        if let Some(map) = &map
                            && event.position.x < map_bounds.right()
                        {
                            interaction
                                .update(cx, |state, _| state.drag = Some(ScrollbarDrag::Minimap(map.clone())));
                            map.input(MinimapEvent::Press(event.position), cx);
                            cx.notify(view);
                            cx.stop_propagation();
                            return;
                        }
                        if thumb_hit_bounds.contains(&event.position) {
                            driver.drag_started(axis);
                            let grab = match axis {
                                ScrollbarAxis::Vertical => event.position.y - thumb_bounds.origin.y,
                                ScrollbarAxis::Horizontal => {
                                    event.position.x - thumb_bounds.origin.x
                                }
                            };
                            interaction.update(cx, |state, _cx| {
                                state.drag = Some(ScrollbarDrag::Thumb(grab));
                                if !always_visible {
                                    state.showing = true;
                                    state.hide_task.take();
                                }
                            });
                        } else {
                            interaction.update(cx, |state, _cx| {
                                state.drag = None;
                                if !always_visible {
                                    state.showing = true;
                                    state.hide_task.take();
                                }
                            });
                            let sign = interaction.read(cx).offset_sign;
                            let new_offset = compute_click_offset(
                                axis,
                                clamped_track_axis_position(event.position, track_bounds, axis),
                                track_bounds,
                                thumb_size,
                                thumb_size / 2.0,
                                max_offset,
                                sign,
                            );
                            driver.set_axis_offset(axis, new_offset);
                        }

                        driver.interaction_changed(cx);
                        cx.notify(view);
                        cx.stop_propagation();
                    }
                });

                window.on_mouse_event({
                    let interaction = interaction.clone();
                    let driver = driver.clone();
                    move |event: &MouseMoveEvent, phase, _window, cx| {
                        if phase != capture_phase {
                            return;
                        }
                        if !event.dragging() {
                            if finish_drag(&interaction, &*driver, axis, None, cx) {
                                cx.notify(view);
                            }
                            return;
                        }
                        let grab = match interaction.read(cx).drag.clone() {
                            Some(ScrollbarDrag::Minimap(map)) => {
                                map.input(MinimapEvent::Drag(event.position), cx);
                                cx.notify(view);
                                cx.stop_propagation();
                                return;
                            }
                            Some(ScrollbarDrag::Thumb(grab)) => grab,
                            None => return,
                        };

                        let max_offset = driver.max_offset(axis);
                        if max_offset <= px(0.0) {
                            return;
                        }

                        let sign = interaction.read(cx).offset_sign;
                        let event_pos = match axis {
                            ScrollbarAxis::Vertical => event.position.y,
                            ScrollbarAxis::Horizontal => event.position.x,
                        };
                        let new_offset = compute_click_offset(
                            axis,
                            event_pos,
                            track_bounds,
                            thumb_size,
                            grab,
                            max_offset,
                            sign,
                        );
                        driver.set_axis_offset(axis, new_offset);
                        if !always_visible {
                            interaction.update(cx, |state, _cx| state.showing = true);
                        }
                        driver.interaction_changed(cx);
                        cx.notify(view);
                        cx.stop_propagation();
                    }
                });

                window.on_mouse_event({
                    let interaction = interaction.clone();
                    let driver = driver.clone();
                    move |event: &MouseUpEvent, phase, _window, cx| {
                        if phase != capture_phase || event.button != MouseButton::Left {
                            return;
                        }
                        if !finish_drag(&interaction, &*driver, axis, Some(event.position), cx) {
                            return;
                        }
                        cx.notify(view);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let base = div().absolute().right_0().bottom_0().child(paint);
        #[cfg(any(test, feature = "test-support"))]
        let base = match (self.debug_selector, &self.id) {
            (Some(selector), _) => base.debug_selector(|| selector.to_string()),
            (None, ElementId::Name(name)) => base.debug_selector(|| name.to_string()),
            _ => base,
        };
        let base = base.id(self.id);
        match axis {
            ScrollbarAxis::Vertical => base.top_0().w(self.track_width + map_width),
            ScrollbarAxis::Horizontal => base.left_0().h(Self::gutter()),
        }
    }

    pub fn gutter() -> Pixels {
        px(SCROLLBAR_GUTTER_PX)
    }

    pub fn visible_gutter(driver: &impl ScrollbarDriver, axis: ScrollbarAxis) -> Pixels {
        if driver.max_offset(axis) > px(0.0) {
            Self::gutter()
        } else {
            px(0.0)
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Scrollbar {
    pub fn thumb_visible_for_test(handle: &ScrollHandle, viewport_h_fallback: Pixels) -> bool {
        let viewport_h = viewport_h_fallback;
        let max_offset = handle.max_offset().y.max(px(0.0));
        let raw_offset_y = handle.offset().y;
        let scroll_y = if raw_offset_y < px(0.0) {
            (-raw_offset_y).max(px(0.0)).min(max_offset)
        } else {
            raw_offset_y.max(px(0.0)).min(max_offset)
        };
        thumb_metrics(viewport_h, max_offset, scroll_y).is_some()
    }
}

// ---------------------------------------------------------------------------
// Thumb metrics
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct ThumbMetrics {
    pub offset: Pixels,
    pub length: Pixels,
    pub thickness: Pixels,
}

fn capped_thumb_metrics(
    mut metrics: ThumbMetrics,
    viewport: Pixels,
    margin: Pixels,
    limit: Pixels,
) -> ThumbMetrics {
    let track = (viewport - margin * 2.0).max(px(0.0));
    let travel = (track - metrics.length).max(px(0.0));
    let fraction = if travel > px(0.0) {
        ((metrics.offset - margin) / travel).clamp(0.0, 1.0)
    } else {
        0.0
    };
    metrics.length = metrics.length.min(limit.max(px(24.0))).min(track);
    metrics.offset = margin + (track - metrics.length) * fraction;
    metrics
}

// ---------------------------------------------------------------------------
// Render helpers
// ---------------------------------------------------------------------------

fn marker_colors(
    theme: AppTheme,
    kind: ScrollbarMarkerKind,
) -> (Option<gpui::Rgba>, Option<gpui::Rgba>) {
    let mut add = theme.colors.diff.added.foreground;
    let mut rem = theme.colors.diff.removed.foreground;
    let alpha = if theme.is_dark { 0.70 } else { 0.55 };
    add.alpha = alpha;
    rem.alpha = alpha;

    match kind {
        ScrollbarMarkerKind::Add => (Some(add), Some(add)),
        ScrollbarMarkerKind::Remove => (Some(rem), Some(rem)),
        ScrollbarMarkerKind::Modify => (Some(rem), Some(add)),
    }
}

fn expanded_thumb_hit_bounds(
    gutter_bounds: Bounds<Pixels>,
    thumb_bounds: Bounds<Pixels>,
    axis: ScrollbarAxis,
) -> Bounds<Pixels> {
    match axis {
        ScrollbarAxis::Vertical => Bounds::new(
            point(gutter_bounds.left(), thumb_bounds.top()),
            size(gutter_bounds.size.width, thumb_bounds.size.height),
        ),
        ScrollbarAxis::Horizontal => Bounds::new(
            point(thumb_bounds.left(), gutter_bounds.top()),
            size(thumb_bounds.size.width, gutter_bounds.size.height),
        ),
    }
}

fn clamped_track_axis_position(
    position: gpui::Point<Pixels>,
    track_bounds: Bounds<Pixels>,
    axis: ScrollbarAxis,
) -> Pixels {
    match axis {
        ScrollbarAxis::Vertical => position
            .y
            .max(track_bounds.top())
            .min(track_bounds.bottom()),
        ScrollbarAxis::Horizontal => position
            .x
            .max(track_bounds.left())
            .min(track_bounds.right()),
    }
}

/// The scroll offset that puts the thumb under `event_pos` (along `axis`),
/// grabbed `thumb_offset` from its start; `sign` < 0 negates it.
pub fn compute_click_offset(
    axis: ScrollbarAxis,
    event_pos: Pixels,
    track_bounds: Bounds<Pixels>,
    thumb_size: Pixels,
    thumb_offset: Pixels,
    max_offset: Pixels,
    sign: i8,
) -> Pixels {
    let (track_start, track_len) = match axis {
        ScrollbarAxis::Vertical => (track_bounds.origin.y, track_bounds.size.height),
        ScrollbarAxis::Horizontal => (track_bounds.origin.x, track_bounds.size.width),
    };
    let viewport_size = track_len.max(px(0.0));
    if viewport_size <= px(0.0) || max_offset <= px(0.0) {
        return px(0.0);
    }

    let max_thumb_start = (viewport_size - thumb_size).max(px(0.0));
    let thumb_start = (event_pos - track_start - thumb_offset)
        .max(px(0.0))
        .min(max_thumb_start);

    let pct = if max_thumb_start > px(0.0) {
        thumb_start / max_thumb_start
    } else {
        0.0
    };

    let scroll = (max_offset * pct).max(px(0.0)).min(max_offset);
    if sign < 0 { -scroll } else { scroll }
}

/// Thumb length and offset along a track of `viewport` for a scroll position.
pub fn thumb_metrics(viewport: Pixels, max_offset: Pixels, scroll: Pixels) -> Option<ThumbMetrics> {
    if viewport <= px(0.0) || max_offset <= px(0.0) {
        return None;
    }
    let content = viewport + max_offset;
    let margin = px(4.0);
    let track = (viewport - margin * 2.0).max(px(0.0));
    let length = ((viewport * (viewport / content)).max(px(24.0))).min(track);
    let available = (track - length).max(px(0.0));
    Some(ThumbMetrics {
        offset: margin + available * (scroll / max_offset),
        length,
        thickness: px(SCROLLBAR_THUMB_THICKNESS_PX),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gutter_follows_overflow_on_each_axis() {
        let list = UniformListScrollHandle::default();
        let viewport = size(px(120.0), px(60.0));
        let gutter = px(SCROLLBAR_GUTTER_PX);
        for (contents, horizontal, vertical) in [
            (viewport, px(0.0), px(0.0)),
            (size(px(121.0), px(60.0)), gutter, px(0.0)),
            (size(px(120.0), px(61.0)), px(0.0), gutter),
            (size(px(121.0), px(61.0)), gutter, gutter),
        ] {
            list.0.borrow_mut().last_item_size = Some(gpui::ItemSize {
                item: viewport,
                contents,
            });
            let visible = |axis| Scrollbar::visible_gutter(&list, axis);
            assert_eq!(visible(ScrollbarAxis::Horizontal), horizontal);
            assert_eq!(visible(ScrollbarAxis::Vertical), vertical);
        }
    }

    #[test]
    fn capped_history_thumb_preserves_drag_mapping_and_endpoints() {
        let viewport = px(600.0);
        let max_offset = px(200.0);
        for fraction in [0.0, 0.25, 0.5, 1.0] {
            let uncapped = thumb_metrics(viewport, max_offset, max_offset * fraction).unwrap();
            let capped = capped_thumb_metrics(uncapped, viewport, px(4.0), px(48.0));
            assert_eq!(capped.length, px(48.0));
            let track = Bounds::new(point(px(0.0), px(4.0)), size(px(16.0), px(592.0)));
            let offset = compute_click_offset(
                ScrollbarAxis::Vertical,
                capped.offset + px(17.0),
                track,
                capped.length,
                px(17.0),
                max_offset,
                -1,
            );
            assert!((f32::from(offset) + f32::from(max_offset) * fraction).abs() < 0.001);
        }
        let long = thumb_metrics(viewport, px(1_000_000.0), px(0.0)).unwrap();
        assert_eq!(
            capped_thumb_metrics(long, viewport, px(4.0), px(48.0)).length,
            px(24.0)
        );
        let short_track = thumb_metrics(px(20.0), px(100.0), px(0.0)).unwrap();
        assert_eq!(
            capped_thumb_metrics(short_track, px(20.0), px(4.0), px(48.0)).length,
            px(12.0)
        );
    }

    /// Each axis reads its own track origin and length: a wide, short track
    /// must map along x, never along its 16px height.
    #[test]
    fn click_offset_follows_the_axis_of_the_track() {
        let wide = Bounds::new(point(px(100.0), px(7.0)), size(px(400.0), px(16.0)));
        let tall = Bounds::new(point(px(7.0), px(100.0)), size(px(16.0), px(400.0)));
        for (axis, track) in [
            (ScrollbarAxis::Horizontal, wide),
            (ScrollbarAxis::Vertical, tall),
        ] {
            let offset_at = |pos: f32| {
                compute_click_offset(axis, px(pos), track, px(100.0), px(0.0), px(900.0), 1)
            };
            assert_eq!(offset_at(100.0), px(0.0), "{axis:?} start");
            assert_eq!(offset_at(250.0), px(450.0), "{axis:?} middle");
            assert_eq!(offset_at(400.0), px(900.0), "{axis:?} end");
        }
    }

    #[test]
    fn thumb_metrics_none_without_overflow() {
        assert!(thumb_metrics(px(100.0), px(0.0), px(0.0)).is_none());
    }

    #[test]
    fn scrollbar_thumb_alpha_in_range() {
        for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
            for c in [
                theme.colors.scrollbar.thumb,
                theme.colors.scrollbar.thumb_hover,
                theme.colors.scrollbar.thumb_pressed,
            ] {
                assert!(c.alpha >= 0.0 && c.alpha <= 1.0);
            }
        }
    }

    #[test]
    fn vertical_thumb_hit_bounds_cover_full_gutter_width() {
        let gutter_bounds = Bounds::new(point(px(100.0), px(20.0)), size(px(16.0), px(120.0)));
        let thumb_bounds = Bounds::new(
            point(px(106.0), px(40.0)),
            size(px(SCROLLBAR_THUMB_THICKNESS_PX), px(24.0)),
        );

        assert_eq!(
            expanded_thumb_hit_bounds(gutter_bounds, thumb_bounds, ScrollbarAxis::Vertical),
            Bounds::new(point(px(100.0), px(40.0)), size(px(16.0), px(24.0)))
        );
    }
}
