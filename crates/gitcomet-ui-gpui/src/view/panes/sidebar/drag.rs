//! What the sidebar's lists share while something is dragged over them.
use super::SidebarPaneView;
use crate::kit::{ScrollbarAxis, ScrollbarDriver};
use crate::theme::{AppTheme, with_alpha};
use crate::ui_scale;
use gpui::prelude::*;
use gpui::{Pixels, Point, SharedString, Window, div, px};
use std::time::Duration;

/// How close to an edge of a list a dragged item has to get before the list
/// starts scrolling under it. Design pixels, scaled with the UI.
const SCROLL_EDGE_PX: f32 = 24.0;
/// Speed of that scroll, integrated over elapsed time so it does not depend on
/// how promptly the executor runs the ticks.
const SCROLL_PX_PER_SEC: f32 = 400.0;
/// Ceiling on the gap between two steps, so a stalled frame cannot launch the
/// list across a whole screen at once.
const SCROLL_MAX_STEP: Duration = Duration::from_millis(50);

/// Marks where a dragged item would land. The light fill is weaker so that
/// the rows' secondary text stays readable on it.
pub(super) fn drop_fill(theme: AppTheme) -> gpui::Rgba {
    let alpha = if theme.is_dark { 0.16 } else { 0.08 };
    with_alpha(theme.colors.accent.foreground, alpha)
}

pub(super) fn drop_outline(theme: AppTheme) -> gpui::Rgba {
    let alpha = if theme.is_dark { 0.7 } else { 0.8 };
    with_alpha(theme.colors.accent.foreground, alpha)
}

/// The bubble that follows the pointer.
pub(super) fn preview(
    selector: &'static str,
    label: SharedString,
    icon: Option<(&'static str, gpui::Rgba)>,
    mark: Option<gpui::Div>,
    theme: AppTheme,
    grab_offset: Point<Pixels>,
    cx: &gpui::App,
) -> gpui::Div {
    let scale = ui_scale::current(cx).percent;
    let scaled = |value| ui_scale::design_px_from_percent(value, scale);
    // GPUI subtracts the row's grab offset. Cancel it here so the bubble
    // follows the cursor at a fixed distance, regardless of where we grabbed.
    div()
        .pl(grab_offset.x + scaled(12.0))
        .pt(grab_offset.y + scaled(16.0))
        .child(
            div()
                .debug_selector(move || selector.into())
                .flex()
                .items_center()
                .gap(scaled(6.0))
                .max_w(scaled(320.0))
                .px(scaled(8.0))
                .py(scaled(4.0))
                .rounded(scaled(theme.radii.row.max(6.0)))
                .border_1()
                .border_color(theme.colors.stroke.default)
                .bg(theme.colors.surface.raised)
                .text_color(theme.colors.foreground.primary)
                .text_size(scaled(12.0))
                .when_some(icon, |bubble, (icon, tint)| {
                    bubble.child(crate::view::icons::svg_icon(icon, tint, scaled(14.0)))
                })
                .child(
                    div()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .children(mark),
        )
}

/// A list that scrolls while something is dragged near its edge.
#[derive(Clone, Copy)]
pub(super) enum DragList {
    Files,
    Branches,
}

impl DragList {
    fn takes_drop_at(
        self,
        sidebar: &SidebarPaneView,
        position: Point<Pixels>,
        cx: &mut gpui::App,
    ) -> bool {
        match self {
            Self::Files => sidebar.explorer_takes_drop_at(position, cx),
            Self::Branches => true,
        }
    }

    /// The rows moved under a pointer that may be still.
    fn scrolled(
        self,
        sidebar: &mut SidebarPaneView,
        window: &mut Window,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) {
        match self {
            Self::Files => sidebar.explorer_hover_at(window.mouse_position(), window, cx),
            // GPUI finds the row below the pointer itself.
            Self::Branches => {}
        }
    }
}

impl SidebarPaneView {
    pub(super) fn drag_scroll_handle(&self, list: DragList) -> gpui::ScrollHandle {
        let scroll = match list {
            DragList::Files => &self.file_browser_scroll,
            DragList::Branches => &self.branches_scroll,
        };
        scroll.0.borrow().base_handle.clone()
    }

    fn drag_scroll_direction(
        &self,
        list: DragList,
        position: Point<Pixels>,
        cx: &mut gpui::App,
    ) -> f32 {
        let bounds = self.drag_scroll_handle(list).bounds();
        if !bounds.contains(&position) || !list.takes_drop_at(self, position, cx) {
            return 0.0;
        }
        let edge = ui_scale::design_px_from_percent(SCROLL_EDGE_PX, ui_scale::current(cx).percent);
        if position.y < bounds.top() + edge {
            1.0
        } else if position.y > bounds.bottom() - edge {
            -1.0
        } else {
            0.0
        }
    }

    /// One frame-paced scroll task for the whole list. Further moves update
    /// the pointer; they never restart the scroll clock.
    pub(super) fn scroll_for_drag(
        &mut self,
        list: DragList,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.drag_scroll_direction(list, position, cx) == 0.0 {
            self.drag_scroll_task = None;
            return;
        }
        if self.drag_scroll_task.is_some() {
            return;
        }
        let repo_id = self.active_repo_id();
        let mut previous_tick = cx.background_executor().now();
        self.drag_scroll_task = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                let (send, receive) = futures::channel::oneshot::channel();
                if cx
                    .update(|window, _cx| {
                        window.on_next_frame(move |_, _| {
                            let _ = send.send(());
                        });
                    })
                    .is_err()
                    || receive.await.is_err()
                {
                    break;
                }
                let now = cx.background_executor().now();
                let step = now
                    .saturating_duration_since(previous_tick)
                    .min(SCROLL_MAX_STEP);
                previous_tick = now;
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        if !cx.has_active_drag() || this.active_repo_id() != repo_id {
                            this.clear_drag_state(cx);
                            return false;
                        }
                        this.scroll_step_for_drag(list, step, window, cx)
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
            let _ = view.update_in(cx, |this, _, _| {
                this.drag_scroll_task = None;
            });
        }));
    }

    /// Whether the list can go on scrolling.
    fn scroll_step_for_drag(
        &mut self,
        list: DragList,
        step: Duration,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let direction = self.drag_scroll_direction(list, window.mouse_position(), cx);
        if direction == 0.0 {
            return false;
        }
        let scroll = self.drag_scroll_handle(list);
        let max = ScrollbarDriver::max_offset(&scroll, ScrollbarAxis::Vertical);
        let current = ScrollbarDriver::raw_offset(&scroll, ScrollbarAxis::Vertical);
        if (direction > 0.0 && current >= px(0.0)) || (direction < 0.0 && current <= -max) {
            return false;
        }
        let delta = px(SCROLL_PX_PER_SEC * step.as_secs_f32() * direction);
        let next = (current + delta).clamp(-max, px(0.0));
        if next != current {
            ScrollbarDriver::set_axis_offset(&scroll, ScrollbarAxis::Vertical, next);
            list.scrolled(self, window, cx);
            cx.notify();
        }
        true
    }
}
