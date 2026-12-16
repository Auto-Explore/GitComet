use super::{Owner, Panel, PanelId, SidePanels};
use crate::view::{GitCometView, ResizeDividerDrag, components};
use gitcomet_state::session::SidePanelPlacement;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, CursorStyle, DragMoveEvent, MouseButton, MouseDownEvent, Pixels,
    SharedString, div, px,
};

#[derive(Default)]
pub(in crate::view) struct PanelRow {
    pub(in crate::view) left_edge: Vec<AnyElement>,
    pub(in crate::view) right_edge: Vec<AnyElement>,
    split_left: Vec<AnyElement>,
    split_right: Vec<AnyElement>,
    pub(in crate::view) left_offset: Pixels,
    pub(in crate::view) canvas_width: Option<Pixels>,
}

impl PanelRow {
    pub(in crate::view) fn wrap_canvas(&mut self, canvas: AnyElement) -> AnyElement {
        if self.split_left.is_empty()
            && self.split_right.is_empty()
            && self.left_edge.is_empty()
            && self.right_edge.is_empty()
        {
            return canvas;
        }
        div()
            .size_full()
            .flex()
            .min_w_0()
            .children(self.split_left.drain(..))
            .child(
                div()
                    .debug_selector(|| "repository_canvas".to_string())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(canvas),
            )
            .children(self.split_right.drain(..))
            .into_any_element()
    }

    fn push(&mut self, panel: &Panel, width: Pixels, divider: AnyElement, gap: Pixels) {
        let target = match panel.placement {
            SidePanelPlacement::LeftEdge => {
                self.left_offset += width + gap;
                &mut self.left_edge
            }
            SidePanelPlacement::RightEdge => &mut self.right_edge,
            SidePanelPlacement::SplitLeft => &mut self.split_left,
            SidePanelPlacement::SplitRight => &mut self.split_right,
        };
        let feature = panel.feature.clone();
        let body = div()
            .id(SharedString::from(format!("side_panel_{feature}")))
            .debug_selector(move || format!("side_panel_{feature}"))
            .flex_none()
            .w(width)
            .h_full()
            .overflow_hidden()
            .child((panel.mount)())
            .into_any_element();
        target.extend([body, divider]);
    }
}

impl GitCometView {
    pub(in crate::view) fn with_side_panels(
        &mut self,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Self, PanelRow, &mut Context<Self>) -> AnyElement + 'static,
    ) -> AnyElement {
        let Some(owner) = self
            .panel_owner()
            .filter(|owner| self.side_panels.read(cx).visible(*owner).next().is_some())
        else {
            return build(self, PanelRow::default(), cx);
        };
        let root = cx.entity();
        gpui::container_query(move |size, _, cx| {
            root.update(cx, |root, cx| {
                let space =
                    size.width - root.sidebar_render_width - root.details_render_width - px(2.);
                root.side_panels.update(cx, |panels, _| {
                    panels.arrange(owner, space, root.ui_scale());
                });
                let row = root.side_panel_row(root.side_panels.read(cx), owner, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(build(root, row, cx))
            })
        })
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn side_panel_row(&self, panels: &SidePanels, owner: Owner, cx: &Context<Self>) -> PanelRow {
        let mut row = PanelRow::default();
        let Some(frame) = &panels.frame else {
            return row;
        };
        let gap = frame.geometry.divider;
        row.canvas_width = Some(frame.geometry.canvas);
        for ((id, panel), width) in panels.visible(owner).zip(&frame.geometry.widths) {
            let dragging = frame.resize.as_ref().is_some_and(|r| r.id == id);
            let divider = self.side_panel_divider(id, &panel.feature, gap, dragging, cx);
            row.push(panel, *width, divider, gap);
        }
        row.right_edge.reverse();
        row.split_right.reverse();
        row
    }

    fn end_side_panel_resize(&mut self, id: PanelId, cx: &mut Context<Self>) {
        if self
            .side_panels
            .update(cx, |panels, _| panels.finish_resize(id))
        {
            self.schedule_ui_settings_persist(cx);
            cx.notify();
        }
    }

    fn side_panel_divider(
        &self,
        id: PanelId,
        feature: &str,
        width: Pixels,
        dragging: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name: SharedString = format!("side_panel_divider_{feature}").into();
        let selector = name.clone();
        div()
            .id(name.clone())
            .debug_selector(move || selector.to_string())
            .group(name.clone())
            .w(width)
            .h_full()
            .flex_none()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(components::resize_grip(
                self.theme,
                self.ui_scale(),
                name,
                components::ResizeGripAxis::Vertical,
                dragging,
                Some(self.theme.colors.stroke.default),
            ))
            .on_resize_drag(id)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    root.side_panels
                        .update(cx, |panels, _| panels.start_resize(id, event.position.x));
                    cx.notify();
                }),
            )
            .on_drag_move(
                cx.listener(move |root, event: &DragMoveEvent<PanelId>, _, cx| {
                    if *event.drag(cx) == id
                        && root
                            .side_panels
                            .update(cx, |panels, _| panels.drag(id, event.event.position.x))
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |root, _, _, cx| root.end_side_panel_resize(id, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |root, _, _, cx| root.end_side_panel_resize(id, cx)),
            )
            .into_any_element()
    }
}
