use super::super::{cancel_button_labeled, popover_rule, popover_ui_scale};
use super::{AppTheme, PopoverHost};
use crate::ui_scale::UiScale;
use crate::view::components;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, Div, FontWeight, ListAlignment, ListOffset, ListState, Pixels, Window, div, px,
};

pub(super) struct Table {
    pub scroll: ListState,
    count: usize,
    height: Pixels,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            scroll: ListState::new(0, ListAlignment::Top, px(0.0)),
            count: 0,
            height: px(0.0),
        }
    }
}

impl Table {
    pub fn top(&self) {
        self.scroll.scroll_to(ListOffset::default());
    }

    pub fn rows(
        &mut self,
        theme: AppTheme,
        count: usize,
        height: Pixels,
        cx: &mut gpui::Context<PopoverHost>,
        render: impl Fn(&mut PopoverHost, usize, &mut gpui::Context<PopoverHost>) -> AnyElement
        + 'static,
    ) -> Div {
        if self.count != count || self.height != height {
            let top = self.scroll.logical_scroll_top();
            self.scroll.reset_with_uniform_height(count, height);
            self.scroll.scroll_to(top);
            self.count = count;
            self.height = height;
        }
        let scroll = self.scroll.clone();
        let body = gpui::list(
            scroll.clone(),
            cx.processor(move |host, index, _, cx| render(host, index, cx)),
        )
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_hidden()
            .child(body)
            .child(components::Scrollbar::new("workspace_scrollbar", scroll).render(theme))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub theme: AppTheme,
    pub scale: UiScale,
    pub width: Pixels,
    pub height: Pixels,
    pub gap: Pixels,
    pub inset: Pixels,
    pub narrow: bool,
    pub stacked: bool,
}

impl Layout {
    pub fn new(window: &Window, cx: &mut gpui::Context<PopoverHost>) -> Self {
        let scale = popover_ui_scale(cx);
        let theme = AppTheme::current(cx);
        let window_size = crate::kit::window_chrome::window_surface_bounds(window).size;
        let width = (window_size.width - scale.px(42.))
            .min(scale.px(960.).max(scale.ui_text(900.)).min(scale.px(1120.)))
            .max(px(1.));
        let height = (window_size.height - scale.px(56.))
            .min(scale.px(720.))
            .max(px(1.));
        let inset = scale.px(14.);
        let gap = scale.px(12.);
        let narrow = width < scale.ui_text(800.).max(scale.px(770.));
        let stacked = width < scale.ui_text(450.).max(scale.px(420.));
        Self {
            theme,
            scale,
            width,
            height,
            gap,
            inset,
            narrow,
            stacked,
        }
    }

    pub fn line(self, size: f32) -> Div {
        div()
            .truncate()
            .min_w(px(0.))
            .text_size(self.scale.ui_text(size))
            .line_height(self.scale.ui_text(size + 5.))
    }

    pub fn muted(self) -> Div {
        self.line(12.)
            .text_color(self.theme.colors.foreground.secondary)
    }

    pub fn band(self) -> Div {
        div()
            .w_full()
            .px(self.inset)
            .flex()
            .items_center()
            .gap(self.gap)
    }

    pub fn heading(self) -> Div {
        self.band()
            .h(self.scale.row_height(28., 32.))
            .flex_none()
            .text_size(self.scale.ui_text(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground.secondary)
            .bg(self.theme.colors.surface.chrome)
    }

    pub fn row_height(self) -> Pixels {
        self.scale.row_height(48., 54.) + (self.scale.ui_text(18.) - self.scale.px(18.)).max(px(0.))
    }

    pub fn title(self, subtitle: String, control: impl IntoElement) -> Div {
        let text = div()
            .min_w(px(0.))
            .flex_1()
            .flex()
            .flex_col()
            .gap(self.scale.px(2.))
            .child(
                self.line(16.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .debug_selector(|| "workspace_sync_title".into())
                    .child(crate::menu_labels::WORKSPACE_OVERVIEW),
            )
            .child(
                self.muted()
                    .debug_selector(|| "workspace_overview_summary".into())
                    .id("workspace_overview_summary")
                    .gitcomet_tooltip(self.theme, subtitle.clone().into())
                    .child(subtitle),
            );
        self.band()
            .flex_none()
            .h(self.title_height())
            .child(text)
            .child(control)
    }

    pub fn close(self, cx: &mut gpui::Context<PopoverHost>) -> gpui::Stateful<Div> {
        let close = if self.stacked {
            components::Button::new("workspace_overview_close", "Close")
                .style(components::ButtonStyle::Outlined)
        } else {
            cancel_button_labeled(
                "workspace_overview_close",
                "workspace_overview_close_hint",
                "Close",
                self.theme,
            )
        };
        close.on_click(self.theme, cx, |this, _, window, cx| {
            this.close_popover_and_restore_focus(window, cx)
        })
    }

    pub fn footer(self) -> Div {
        self.band()
            .flex_none()
            .justify_between()
            .h(self.footer_height())
    }

    fn title_height(self) -> Pixels {
        self.scale.ui_text(40.) + self.scale.row_height(20., 26.)
    }

    fn footer_height(self) -> Pixels {
        components::control_height(self.scale) + self.scale.row_height(20., 24.)
    }

    pub fn frame(
        self,
        title: Div,
        head: Div,
        body: Div,
        footer: Div,
        content_height: Pixels,
    ) -> Div {
        let height = self.height.min(
            content_height
                + self.title_height()
                + self.scale.row_height(28., 32.)
                + self.footer_height()
                + px(2.),
        );
        div()
            .w(self.width)
            .h(height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(self.theme.colors.foreground.primary)
            .debug_selector(|| "workspace_overview_dialog".into())
            .child(title)
            .child(popover_rule(self.theme).flex_none())
            .child(head)
            .child(body)
            .child(popover_rule(self.theme).flex_none())
            .child(footer)
    }
}
