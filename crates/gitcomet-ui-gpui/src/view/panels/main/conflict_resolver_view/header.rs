//! Source labels use the widths of the lists below them. The parent owns
//! the drag state and supplies the same resize handles as the body.
use super::{AppTheme, ConflictHSplitResizeHandle, components};
use crate::ui_scale::UiScale;
use gpui::{Div, IntoElement, Pixels, div, prelude::*, px};

pub(super) struct SourceHeader {
    theme: AppTheme,
    height: Pixels,
    minimap: Pixels,
    gutter: Option<Pixels>,
}

impl SourceHeader {
    pub(super) fn new(theme: AppTheme, scale: u32, minimap: Pixels, line_numbers: bool) -> Self {
        let scale = UiScale::from_percent(scale).with_appearance(theme.metrics);
        Self {
            theme,
            height: components::control_height(scale),
            minimap,
            gutter: line_numbers.then(|| crate::view::rows::conflict_line_no_width(scale)),
        }
    }

    fn row(&self) -> Div {
        div()
            .h(self.height)
            .w_full()
            .flex()
            .items_center()
            .when(self.minimap > px(0.0), |d| {
                d.child(div().w(self.minimap).h_full().flex_shrink_0())
            })
    }

    fn cell(&self, id: &'static str, label: &'static str, width: Pixels) -> Div {
        div()
            .debug_selector(move || id.to_string())
            .w(width)
            .min_w(px(0.0))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .text_size(self.theme.ui_text(12.0))
            .text_color(self.theme.colors.foreground.secondary)
            .whitespace_nowrap()
            .when_some(self.gutter, |d, gutter| {
                d.child(div().w(gutter).flex_shrink_0())
            })
            .child(label)
    }

    pub(super) fn three_way<E: IntoElement>(
        self,
        [base, ours, theirs]: [Pixels; 3],
        handle: impl Fn(&'static str, ConflictHSplitResizeHandle) -> E,
    ) -> Div {
        self.row()
            .child(
                self.cell("conflict_header_base", "Base (A, index :1)", base)
                    .flex_shrink_0(),
            )
            .child(handle(
                "conflict_hsplit_handle_first",
                ConflictHSplitResizeHandle::First,
            ))
            .child(
                self.cell("conflict_header_ours", "Local (B, index :2)", ours)
                    .flex_shrink_0(),
            )
            .child(handle(
                "conflict_hsplit_handle_second",
                ConflictHSplitResizeHandle::Second,
            ))
            .child(
                self.cell("conflict_header_theirs", "Remote (C, index :3)", theirs)
                    .flex_grow(1.),
            )
    }

    pub(super) fn two_way(self, [ours, theirs]: [Pixels; 2], handle: impl IntoElement) -> Div {
        self.row()
            .child(
                self.cell("conflict_header_ours", "Local (index :2)", ours)
                    .flex_shrink_0(),
            )
            .child(handle)
            .child(
                self.cell("conflict_header_theirs", "Remote (index :3)", theirs)
                    .flex_grow(1.),
            )
    }
}
