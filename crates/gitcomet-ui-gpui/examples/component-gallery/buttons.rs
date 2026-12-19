use crate::preview::{caption, column, row, section};
use gitcomet_ui_kit::{
    components::*,
    icons::svg_icon,
    theme::{AppTheme, with_alpha},
    tooltip::{GitCometTooltipExt, RichTooltip, TooltipTone},
    ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, FontWeight, ScrollHandle, Window, div};

#[derive(Default)]
pub struct Buttons {
    last_press: Option<String>,
    fetching: bool,
    pinned: bool,
    browsing: bool,
    horizontal: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Plain,
    Icon,
    Selected,
    Disabled,
}

const STYLES: [(ButtonStyle, &str, &str); 6] = [
    (ButtonStyle::Subtle, "Edit", "icons/pencil.svg"),
    (ButtonStyle::Filled, "Create", "icons/plus.svg"),
    (ButtonStyle::Outlined, "Fetch", "icons/cloud.svg"),
    (ButtonStyle::Solid, "Open", "icons/folder.svg"),
    (ButtonStyle::Transparent, "Copy", "icons/copy.svg"),
    (ButtonStyle::Danger, "Delete", "icons/trash.svg"),
];

impl Buttons {
    fn pressed(&mut self, label: impl Into<String>, cx: &mut Context<Self>) {
        self.last_press = Some(label.into());
        cx.notify();
    }

    fn matrix(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let cell = || div().flex_1().min_w_0().flex().items_center();
        let columns = [
            ("Default", Variant::Plain),
            ("With icon", Variant::Icon),
            ("Selected", Variant::Selected),
            ("Disabled", Variant::Disabled),
        ];
        let mut matrix = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .pb_1()
                .child(cell().child(caption(theme, "ButtonStyle")))
                .children(columns.map(|(name, _)| cell().child(caption(theme, name)))),
        );
        for (style, label, icon) in STYLES {
            let name = format!("{style:?}");
            let icon_color = match style {
                ButtonStyle::Filled => theme.colors.accent.foreground,
                ButtonStyle::Danger if !theme.is_dark => theme.colors.status.danger.foreground,
                ButtonStyle::Transparent => theme.colors.foreground.secondary,
                _ => theme.colors.foreground.primary,
            };
            let mut line = div()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme.colors.stroke.subtle)
                .pt_1()
                .child(cell().child(div().font_weight(FontWeight::MEDIUM).child(name.clone())));
            for (variant, state) in columns {
                let mut button = Button::new(format!("sample-{name}-{variant}"), label)
                    .style(style)
                    .selected(state == Variant::Selected)
                    .disabled_when(
                        state == Variant::Disabled,
                        "Disabled buttons explain why on hover.",
                    );
                if state == Variant::Icon {
                    button = button.start_slot(svg_icon(icon, icon_color, scale.px(14.)));
                }
                line =
                    line.child(
                        cell().child(button.on_click(theme, cx, move |this, _, _, cx| {
                            this.pressed(format!("{style:?} · {variant}"), cx);
                        })),
                    );
            }
            matrix = matrix.child(line);
        }
        matrix
    }

    fn states(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let accent = theme.colors.accent.foreground;
        let mut fetch = Button::new("fetch", if self.fetching { "Fetching" } else { "Fetch" })
            .busy(self.fetching);
        fetch = if self.fetching {
            fetch.start_slot(ButtonSlot::spinner("fetch-spinner", accent, scale.px(14.)))
        } else {
            fetch.start_slot(svg_icon("icons/cloud.svg", accent, scale.px(14.)))
        };
        let history = theme.syntax.keyword;
        row()
            .child(fetch.on_click(theme, cx, |this, _, _, cx| {
                this.fetching = !this.fetching;
                this.pressed(
                    if this.fetching {
                        "Fetch started"
                    } else {
                        "Fetch cancelled"
                    },
                    cx,
                );
            }))
            .child(
                Button::new("pin", "Pin")
                    .selected(self.pinned)
                    .start_slot(svg_icon("icons/pin.svg", accent, scale.px(14.)))
                    .on_click(theme, cx, |this, _, _, cx| {
                        this.pinned = !this.pinned;
                        this.pressed(if this.pinned { "Pinned" } else { "Unpinned" }, cx);
                    }),
            )
            .child(
                Button::new("history", "Browse history")
                    .text_color(history)
                    .bg(with_alpha(history, 0.12))
                    .hover_bg(with_alpha(history, 0.22))
                    .open(self.browsing)
                    .selected_bg(with_alpha(history, 0.30))
                    .end_slot(svg_icon("icons/chevron_down.svg", history, scale.px(12.)))
                    .on_click(theme, cx, |this, _, _, cx| {
                        this.browsing = !this.browsing;
                        this.pressed(
                            if this.browsing {
                                "History open"
                            } else {
                                "History closed"
                            },
                            cx,
                        );
                    })
                    .gitcomet_rich_tooltip(theme, move |_| {
                        RichTooltip::default()
                            .icon("icons/history.svg", history)
                            .text("Historical view", TooltipTone::Title)
                            .line()
                            .text("Overrides rest, hover and open colors", TooltipTone::Muted)
                    }),
            )
            .child(
                Button::new("busy-disabled", "Waiting")
                    .busy(true)
                    .disabled_when(true, "Wait for the running action to finish.")
                    .start_slot(svg_icon("icons/clock.svg", accent, scale.px(14.)))
                    .on_click(theme, cx, |this, _, _, cx| this.pressed("Waiting", cx)),
            )
    }

    fn overrides(&self, theme: AppTheme, cx: &mut Context<Self>) -> Div {
        let cases = [
            (
                "Outlined",
                Button::new("outlined", "Outlined").style(ButtonStyle::Outlined),
            ),
            (
                "Fixed border",
                Button::new("fixed-border", "Fixed border")
                    .style(ButtonStyle::Outlined)
                    .no_hover_border(),
            ),
            (
                "Borderless",
                Button::new("borderless", "Borderless")
                    .style(ButtonStyle::Outlined)
                    .borderless(),
            ),
            (
                "No outline",
                Button::new("no-outline", "No outline")
                    .selected(true)
                    .selection_outline(false),
            ),
            ("Skip Tab", Button::new("skip-tab", "Skip Tab").no_focus()),
            (
                "Fixed size",
                Button::new("unscaled", "Fixed size").unscaled(),
            ),
        ];
        row().children(cases.map(|(label, button)| {
            button.on_click(theme, cx, move |this, _, _, cx| this.pressed(label, cx))
        }))
    }

    fn slots(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let accent = theme.colors.accent.foreground;
        let foreground = theme.colors.foreground.primary;
        let shortcut = secondary_shortcut("S");
        row()
            .child(
                Button::new("save", "Save")
                    .style(ButtonStyle::Filled)
                    .start_slot(svg_icon("icons/disk.svg", accent, scale.px(14.)))
                    .separated_end_slot(ButtonSlot::keys(shortcut.clone(), accent, None))
                    .tooltip_keyed("Save changes", vec![shortcut.into()])
                    .on_click(theme, cx, |this, _, _, cx| this.pressed("Save", cx)),
            )
            .child(
                Button::new("changes", "Changes")
                    .style(ButtonStyle::Outlined)
                    .end_slot(ButtonSlot::custom(move |disabled| {
                        div()
                            .text_size(theme.ui_text(12.))
                            .text_color(theme.disabled_color_if(disabled, accent))
                            .child("12")
                    }))
                    .on_click(theme, cx, |this, _, _, cx| this.pressed("Changes", cx)),
            )
            .child(
                Button::new("square", "")
                    .square(control_height(scale))
                    .borderless()
                    .start_slot(svg_icon("icons/cog.svg", foreground, scale.px(15.)))
                    .on_click(theme, cx, |this, _, _, cx| this.pressed("Settings", cx))
                    .gitcomet_tooltip(theme, "Settings".into()),
            )
            .child(
                inline_icon_button(
                    "inline-copy",
                    theme,
                    in_row_control_height(scale),
                    "icons/copy.svg",
                    scale.px(13.),
                    foreground,
                    true,
                )
                .on_activate(
                    false,
                    ControlActivation::Nested,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.pressed("Inline copy", cx)),
                )
                .gitcomet_tooltip(theme, "Copy".into()),
            )
            .child(
                div().w(scale.px(155.)).flex().child(
                    Button::new("truncated", "feature/component-gallery-navigation")
                        .truncate_label()
                        .style(ButtonStyle::Solid)
                        .end_slot(svg_icon(
                            "icons/chevron_down.svg",
                            foreground,
                            scale.px(12.),
                        ))
                        .on_click(theme, cx, |this, _, _, cx| {
                            this.pressed("Truncated label", cx)
                        }),
                ),
            )
    }
}

impl Render for Buttons {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let viewport = div()
            .id("button-styles")
            .overflow_x_scroll()
            .track_scroll(&self.horizontal)
            .child(
                div()
                    .min_w(scale.px(540.))
                    .child(self.matrix(theme, scale, cx)),
            );
        let matrix = div().relative().child(viewport).child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top_full()
                .h(Scrollbar::gutter())
                .child(
                    Scrollbar::horizontal("matrix-scroll", self.horizontal.clone()).render(theme),
                ),
        );
        column()
            .child(section(theme, "Style matrix", "Hover, press or use Tab to compare feedback. Disabled buttons skip the focus order.", matrix))
            .child(div().debug_selector(|| "last-activation".to_string())
                .text_color(theme.colors.accent.foreground).text_size(theme.ui_text(13.))
                .child(self.last_press.as_ref().map_or_else(|| "No button pressed".into(), |label| format!("Last press · {label}"))))
            .child(section(theme, "Persistent states", "Click Fetch, Pin or Browse history to toggle busy, selected and open. Only disabled blocks activation.", self.states(theme, scale, cx)))
            .child(section(theme, "Icons and slots", "The save shortcut has a divider. The change count is a custom slot. The branch label shrinks before its chevron.", self.slots(theme, scale, cx)))
            .child(section(theme, "Caller overrides", "Compare the borders on hover and press. No outline retains selection. Skip Tab stays clickable. Fixed size follows the window chrome as you zoom.", self.overrides(theme, cx)))
    }
}
