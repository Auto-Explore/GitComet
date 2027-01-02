use super::{Owner, Panel, SidePanels};
use crate::view::GitCometView;
use gitcomet_state::session::SidePanelPlacement;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Pixels, SharedString, div, px};

#[derive(Default)]
pub(in crate::view) struct PanelRow {
    pub(in crate::view) left_edge: Vec<AnyElement>,
    pub(in crate::view) right_edge: Vec<AnyElement>,
    split_left: Vec<AnyElement>,
    split_right: Vec<AnyElement>,
    pub(in crate::view) edge_dividers: Vec<AnyElement>,
    pub(in crate::view) left_offset: Pixels,
    right_offset: Pixels,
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

    fn push(
        &mut self,
        panel: &Panel,
        width: Pixels,
        divider: gpui::Stateful<gpui::Div>,
        handle_width: Pixels,
    ) {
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
        match panel.placement {
            SidePanelPlacement::SplitLeft => {
                self.split_left.extend([body, divider.into_any_element()])
            }
            SidePanelPlacement::SplitRight => {
                self.split_right.extend([body, divider.into_any_element()])
            }
            SidePanelPlacement::LeftEdge | SidePanelPlacement::RightEdge => {
                let divider = divider.absolute().top_0();
                let divider = if panel.placement.is_left() {
                    self.left_edge.push(body);
                    self.left_offset += width;
                    divider.left(self.left_offset - handle_width / 2.)
                } else {
                    self.right_edge.push(body);
                    self.right_offset += width;
                    divider.right(self.right_offset - handle_width / 2.)
                };
                self.edge_dividers.push(divider.into_any_element());
            }
        }
    }
}

impl GitCometView {
    pub(in crate::view) fn with_side_panels(
        &mut self,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Self, PanelRow, &mut Context<Self>) -> AnyElement + 'static,
    ) -> AnyElement {
        let Some(owner) = self.panel_owner().filter(|owner| {
            self.repositories
                .side_panels
                .read(cx)
                .visible(*owner)
                .next()
                .is_some()
        }) else {
            return build(self, PanelRow::default(), cx);
        };
        let root = cx.entity();
        gpui::container_query(move |size, _, cx| {
            root.update(cx, |root, cx| {
                let (left, right) = root.side_column_widths();
                let space = size.width - left - right - px(2.);
                root.repositories.side_panels.update(cx, |panels, _| {
                    panels.arrange(owner, space, root.ui_scale(), root.pane_resize.is_some());
                });
                let row = root.side_panel_row(root.repositories.side_panels.read(cx), owner, cx);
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
        let handle_width = frame.geometry.divider;
        let beside_card = panels
            .visible(owner)
            .rfind(|(_, panel)| panel.placement == SidePanelPlacement::RightEdge)
            .map(|(id, _)| id);
        row.canvas_width = Some(frame.geometry.canvas);
        for ((id, panel), width) in panels.visible(owner).zip(&frame.geometry.widths) {
            let dragging = frame.resize.as_ref().is_some_and(|r| r.id == id);
            let divider = self.side_panel_divider(
                id,
                &panel.feature,
                handle_width,
                dragging,
                Some(id) != beside_card,
                cx,
            );
            row.push(panel, *width, divider, handle_width);
        }
        row.right_edge.reverse();
        row.split_right.reverse();
        row
    }
}
