use super::super::{cancel_button_labeled, popover_rule, popover_ui_scale};
use super::{AppTheme, PopoverHost};
use crate::ui_scale::UiScale;
use crate::view::components;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, Div, FontWeight, Pixels, ScrollStrategy, UniformListScrollHandle, Window, div, px,
};

#[derive(Default)]
pub(super) struct Table {
    scroll: UniformListScrollHandle,
}

impl Table {
    pub fn top(&self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    pub fn reveal(&self, index: usize) {
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    pub fn rows(
        &self,
        theme: AppTheme,
        count: usize,
        cx: &mut gpui::Context<PopoverHost>,
        render: impl Fn(&mut PopoverHost, usize, &mut gpui::Context<PopoverHost>) -> AnyElement
        + 'static,
    ) -> Div {
        let body = gpui::uniform_list(
            "workspace_sync_rows",
            count,
            cx.processor(move |host, range: std::ops::Range<usize>, _, cx| {
                range.map(|index| render(host, index, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        div()
            .relative()
            .debug_selector(|| "workspace_sync_viewport".into())
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_hidden()
            .child(body)
            .child(
                components::Scrollbar::new("workspace_scrollbar", self.scroll.clone())
                    .render(theme),
            )
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub theme: AppTheme,
    pub scale: UiScale,
    pub width: Pixels,
    height: Pixels,
    title_height: Pixels,
    footer_height: Pixels,
    pub row_height: Pixels,
    pub short: bool,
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
        let height = (window_size.height - scale.px(36.))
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
            title_height: scale.ui_text(40.) + scale.row_height(20., 26.),
            footer_height: components::control_height(scale) + scale.row_height(20., 24.),
            row_height: scale.row_height(48., 54.)
                + (scale.ui_text(18.) - scale.px(18.)).max(px(0.)),
            short: false,
            gap,
            inset,
            narrow,
            stacked,
        }
    }

    pub fn fit_rows(mut self, count: usize, extra: Pixels, footer_detail: bool) -> Self {
        self.row_height += extra;
        let scale = self.scale;
        let detail = if footer_detail && self.stacked {
            scale.ui_text(17.) + scale.px(4.)
        } else {
            px(0.)
        };
        let header = self.heading_height();
        let rules_and_detail = px(2.) + detail;
        let mut fixed = self.title_height + header + self.footer_height + rules_and_detail;
        if fixed + self.row_height * count.min(2) as f32 > self.height {
            self.title_height = scale.ui_text(40.) + scale.px(12.);
            self.footer_height = components::control_height(scale) + scale.px(12.);
            fixed = self.title_height + header + self.footer_height + rules_and_detail;
        }
        if fixed + self.row_height > self.height {
            self.short = true;
            self.height += scale.px(16.);
            self.title_height = components::control_height(scale) + scale.px(4.);
            self.footer_height = self.title_height;
            fixed = self.title_height + self.footer_height + rules_and_detail;
            self.row_height = self.row_height.min((self.height - fixed).max(px(1.)));
        }
        self.footer_height += detail;
        let visible = ((self.height - fixed) / self.row_height)
            .floor()
            .max(1.)
            .min(count as f32);
        self.height = self.height.min(fixed + self.row_height * visible);
        self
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

    fn heading_height(self) -> Pixels {
        self.scale.row_height(28., 32.)
    }

    pub fn heading(self) -> Div {
        self.band()
            .h(self.heading_height())
            .flex_none()
            .text_size(self.scale.ui_text(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.theme.colors.foreground.secondary)
            .bg(self.theme.colors.surface.chrome)
    }

    pub fn title(self, subtitle: String, control: impl IntoElement, choice: Option<Div>) -> Div {
        let text = div()
            .min_w(px(0.))
            .flex_1()
            .flex()
            .flex_col()
            .gap(self.scale.px(2.))
            .when(!self.short, |d| {
                d.child(
                    self.line(16.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .debug_selector(|| "workspace_sync_title".into())
                        .child(crate::menu_labels::WORKSPACE_OVERVIEW),
                )
            })
            .child(
                self.muted()
                    .debug_selector(|| "workspace_overview_summary".into())
                    .id("workspace_overview_summary")
                    .gitcomet_overlay_tooltip(self.theme, subtitle.clone().into())
                    .child(subtitle),
            );
        self.band()
            .flex_none()
            .h(self.title_height)
            .children(choice)
            .child(text)
            .child(control)
    }

    pub fn close(self, cx: &mut gpui::Context<PopoverHost>) -> gpui::Stateful<Div> {
        let close = if self.stacked {
            components::Button::new("workspace_overview_close", "×")
                .style(components::ButtonStyle::Outlined)
                .square(components::control_height(self.scale))
        } else {
            cancel_button_labeled(
                "workspace_overview_close",
                "workspace_overview_close_hint",
                "Close",
                self.theme,
            )
        };
        close
            .on_click(self.theme, cx, |this, _, window, cx| {
                this.close_popover_and_restore_focus(window, cx)
            })
            .when(self.stacked, |button| {
                button
                    .gitcomet_overlay_tooltip(self.theme, "Close (Esc)".into())
                    .aria_label("Close")
            })
    }

    pub fn footer(self) -> Div {
        self.band().flex_none().justify_between()
    }

    pub fn frame(self, title: Div, head: Option<Div>, body: Div, footer: Div) -> Div {
        div()
            .w(self.width)
            .h(self.height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(self.theme.colors.foreground.primary)
            .debug_selector(|| "workspace_overview_dialog".into())
            .child(title)
            .child(popover_rule(self.theme).flex_none())
            .children(head)
            .child(body)
            .child(popover_rule(self.theme).flex_none())
            .child(footer.h(self.footer_height))
    }
}
