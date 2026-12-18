//! Settings page building blocks: cards, headings, and the label/value rows a
//! settings page is made of, plus the navigation item that selects a page.
//!
//! Rows are plain elements; callers attach activation (`on_activate`) where a
//! row does something.

use crate::icons::svg_icon;
use crate::interaction::{ControlInteractionExt, InteractionState, InteractionStyle};
use crate::theme::{AppTheme, mix_rgba, with_alpha};
use crate::tooltip::GitCometTooltipExt as _;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{AnyElement, Div, FontWeight, Rgba, SharedString, Stateful, div, px};

const TOGGLE_TRACK_WIDTH_PX: f32 = 28.0;
const TOGGLE_TRACK_COMFORTABLE_WIDTH_PX: f32 = 36.0;
const TOGGLE_TRACK_HEIGHT_PX: f32 = 16.0;
const TOGGLE_TRACK_COMFORTABLE_HEIGHT_PX: f32 = 20.0;
const TOGGLE_TRACK_INSET_PX: f32 = 2.0;
const TOGGLE_KNOB_SIZE_PX: f32 = 12.0;
const TOGGLE_KNOB_COMFORTABLE_SIZE_PX: f32 = 16.0;
/// Width of the navigation column that lists settings pages.
pub const SETTINGS_NAV_COLUMN_WIDTH_PX: f32 = 200.0;

/// The two row heights used by settings lists. Round once per row so the
/// scroll viewport and its rows still agree at fractional zoom.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsOptionLayout {
    SingleLine,
    TwoLines,
}

impl SettingsOptionLayout {
    pub fn height(self, scale: UiScale) -> gpui::Pixels {
        (super::control_height_md(scale) + self.detail_height(scale)).ceil()
    }

    fn detail_height(self, scale: UiScale) -> gpui::Pixels {
        match self {
            Self::SingleLine => px(0.0),
            Self::TwoLines => scale.px(2.0) + scale.ui_text(16.0),
        }
    }
}

/// Virtualized options have a fixed number of lines. Static choices can
/// let the description wrap when there is less room for it.
pub enum SettingsOptionDetail {
    None,
    Inline(SharedString),
    SecondLine(SharedString),
    Description(SharedString),
}

impl From<Option<SharedString>> for SettingsOptionDetail {
    fn from(detail: Option<SharedString>) -> Self {
        detail.map_or(Self::None, Self::SecondLine)
    }
}

/// One choice in a settings list, with an optional detail.
pub fn settings_option_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    detail: impl Into<SettingsOptionDetail>,
    selected: bool,
    disabled_reason: Option<SharedString>,
    theme: AppTheme,
    ui_scale: impl Into<UiScale>,
) -> Stateful<Div> {
    option_row(
        id.into(),
        label.into(),
        detail.into(),
        OptionMark::Choice(selected),
        disabled_reason,
        theme,
        ui_scale.into(),
    )
}

/// A list entry that can be enabled independently of its neighbours.
/// The entire row owns activation, including clicks on the checkbox.
pub fn settings_checkbox_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    checked: bool,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    option_row(
        id.into(),
        label.into(),
        SettingsOptionDetail::SecondLine(detail.into()),
        OptionMark::Checkbox(checked),
        None,
        theme,
        scale,
    )
}

enum OptionMark {
    Choice(bool),
    Checkbox(bool),
}

fn option_mark(id: &SharedString, mark: OptionMark, theme: AppTheme, scale: UiScale) -> Div {
    let slot = div()
        .size(scale.px(16.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    let accent = theme.colors.accent;
    match mark {
        OptionMark::Choice(selected) => slot.when(selected, |d| {
            d.child(svg_icon(
                "icons/check.svg",
                accent.foreground,
                scale.px(14.0),
            ))
        }),
        OptionMark::Checkbox(checked) => super::checkbox_mark(
            id,
            checked.into(),
            InteractionState::default(),
            theme,
            scale,
        ),
    }
}

fn option_row(
    id: SharedString,
    label: SharedString,
    detail: SettingsOptionDetail,
    mark: OptionMark,
    disabled_reason: Option<SharedString>,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    let disabled = disabled_reason.is_some();
    let selected = matches!(mark, OptionMark::Choice(true));
    let marker = option_mark(&id, mark, theme, scale);
    let selected_bg = with_alpha(
        theme.colors.accent.foreground,
        if theme.is_dark { 0.16 } else { 0.10 },
    );
    let wrap = matches!(detail, SettingsOptionDetail::Description(_));
    let (layout, detail) = match detail {
        SettingsOptionDetail::None => (SettingsOptionLayout::SingleLine, None),
        SettingsOptionDetail::Inline(text) => (SettingsOptionLayout::SingleLine, Some(text)),
        SettingsOptionDetail::SecondLine(text) | SettingsOptionDetail::Description(text) => {
            (SettingsOptionLayout::TwoLines, Some(text))
        }
    };
    let stacked = layout == SettingsOptionLayout::TwoLines;
    let height = layout.height(scale);
    let line_height = scale.ui_text(20.0);
    let padding = (height - line_height - layout.detail_height(scale)) * 0.5;

    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .w_full()
        .when(!wrap, |d| d.h(height))
        .py(padding)
        .flex_none()
        .pl_2()
        // Keep text clear of the scrollbar without cutting off the row fill.
        .pr(scale.px(8.0) + crate::Scrollbar::gutter(crate::ScrollbarAxis::Vertical))
        .flex()
        .items_start()
        .gap_2()
        .control_interaction(
            InteractionStyle::new(theme).selection_outline(false),
            InteractionState::default()
                .selected(selected, selected_bg)
                .disabled(disabled),
        )
        // Center the mark on the label, even with a second line.
        .gitcomet_control_tooltip(theme, disabled_reason, None)
        .child(marker.mt((line_height - scale.px(16.0)) * 0.5))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .when(stacked, |d| d.flex_col().gap(scale.px(2.0)))
                .when(!stacked, |d| d.items_center().gap_2())
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(theme.ui_text(14.0))
                        .line_height(theme.ui_text(20.0))
                        .text_color(
                            theme.disabled_color_if(disabled, theme.colors.foreground.primary),
                        )
                        .truncate()
                        .child(label),
                )
                .when_some(detail, |this, detail| {
                    this.child(
                        div()
                            .min_w(px(0.0))
                            .when(!stacked, |d| d.flex_1())
                            .text_size(theme.ui_text(12.0))
                            .line_height(theme.ui_text(16.0))
                            .text_color(
                                theme
                                    .disabled_color_if(disabled, theme.colors.foreground.secondary),
                            )
                            .when(!wrap, |d| d.truncate())
                            .child(detail),
                    )
                }),
        )
}

pub fn settings_row_separator_color(theme: AppTheme) -> Rgba {
    mix_rgba(
        theme.colors.surface.canvas,
        theme.colors.stroke.subtle,
        if theme.is_dark { 0.14 } else { 0.10 },
    )
}

pub fn settings_dropdown_background(theme: AppTheme) -> Rgba {
    if theme.is_dark {
        mix_rgba(
            theme.colors.surface.raised,
            theme.colors.surface.canvas,
            0.58,
        )
    } else {
        mix_rgba(
            theme.colors.surface.raised,
            theme.colors.stroke.default,
            0.16,
        )
    }
}

pub fn settings_dropdown_border_color(theme: AppTheme) -> Rgba {
    if theme.is_dark {
        with_alpha(theme.colors.stroke.default, 0.98)
    } else {
        theme.colors.stroke.default
    }
}

fn selector(id: &SharedString, part: &str) -> impl Fn() -> String + 'static {
    let selector = format!("{id}_{part}");
    move || selector.clone()
}

/// The shell every label/value row shares: padding, separator, and overflow.
fn row_shell(id: &SharedString, theme: AppTheme) -> Stateful<Div> {
    let debug = id.to_string();
    div()
        .id(id.clone())
        .debug_selector(move || debug.clone())
        .w_full()
        .px_2()
        .pt_1()
        .pb_3()
        .flex()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(settings_row_separator_color(theme))
        .overflow_hidden()
}

fn row_label(id: &SharedString, label: SharedString, theme: AppTheme) -> Div {
    div()
        .debug_selector(selector(id, "label"))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .child(
            div()
                .text_size(theme.ui_text(14.0))
                .line_clamp(1)
                .whitespace_nowrap()
                .overflow_hidden()
                .child(label),
        )
}

fn card_shell(id: SharedString) -> Stateful<Div> {
    let debug = id.to_string();
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap_2()
}

fn card_title(title: SharedString, theme: AppTheme) -> Div {
    div()
        .px_2()
        .text_size(theme.ui_text(18.0))
        .font_weight(FontWeight::BOLD)
        .text_color(theme.colors.foreground.primary)
        .child(title)
}

/// A titled group of rows.
pub fn settings_card(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    theme: AppTheme,
) -> Stateful<Div> {
    card_shell(id.into()).child(card_title(title.into(), theme).pb_2())
}

/// A card whose title row ends in one compact action.
pub fn settings_card_with_action(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    action: impl IntoElement,
    theme: AppTheme,
) -> Stateful<Div> {
    card_shell(id.into()).child(
        div()
            .w_full()
            .min_w(px(0.0))
            .pb_2()
            .flex()
            .items_center()
            .gap_2()
            .child(
                card_title(title.into(), theme)
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .overflow_hidden(),
            )
            .child(div().flex_none().pr_2().child(action)),
    )
}

pub fn settings_subsection_heading(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .w_full()
        .min_w(px(0.0))
        .px_2()
        .pt(ui_scale.px(24.0))
        .pb_2()
        .flex()
        .items_baseline()
        .gap_2()
        .child(
            div()
                .flex_none()
                .text_size(theme.ui_text(14.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.colors.foreground.primary)
                .child(title.into()),
        )
        .children(hint.map(|hint| {
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(theme.ui_text(13.0))
                .text_color(theme.colors.foreground.secondary)
                .truncate()
                .child(hint)
        }))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsNoteTone {
    Secondary,
    Primary,
    Warning,
    Danger,
}

/// A line of explanation among a page's rows: a status, a hint, a problem.
pub fn settings_note(
    text: impl Into<SharedString>,
    tone: SettingsNoteTone,
    theme: AppTheme,
) -> Div {
    let color = match tone {
        SettingsNoteTone::Secondary => theme.colors.foreground.secondary,
        SettingsNoteTone::Primary => theme.colors.foreground.primary,
        SettingsNoteTone::Warning => theme.colors.status.warning.foreground,
        SettingsNoteTone::Danger => theme.colors.status.danger.foreground,
    };
    div()
        .min_w(px(0.0))
        .text_size(theme.ui_text(13.0))
        .text_color(color)
        .child(text.into())
}

/// A bordered container for option lists and details below a row.
pub fn settings_detail_container(id: impl Into<SharedString>, theme: AppTheme) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .border_1()
        .border_color(settings_dropdown_border_color(theme))
        .bg(settings_dropdown_background(theme))
        .overflow_hidden()
}

/// A row that opens a list of choices; `value` is the current choice.
pub fn settings_summary_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    expanded: bool,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    settings_summary_row_with_value_prefix(id, label, None, value, expanded, theme, ui_scale)
}

/// A summary row whose value leads with a small visual, such as a theme orb.
pub fn settings_summary_row_with_value_prefix(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    prefix: Option<AnyElement>,
    value: impl Into<SharedString>,
    expanded: bool,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    row_shell(&id, theme)
        .control_interaction(InteractionStyle::new(theme), InteractionState::default())
        .child(row_label(&id, label.into(), theme))
        .child(
            div()
                .debug_selector(selector(&id, "value"))
                .min_w(px(0.0))
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .overflow_hidden()
                .children(prefix.map(|prefix| div().flex_shrink_0().child(prefix)))
                .child(
                    div()
                        .min_w(px(0.0))
                        .line_clamp(1)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(value.into()),
                )
                .child(div().flex_shrink_0().child(svg_icon(
                    if expanded {
                        "icons/chevron_down.svg"
                    } else {
                        "icons/arrow_right.svg"
                    },
                    theme.colors.foreground.secondary,
                    ui_scale.px(12.0),
                ))),
        )
}

/// A row with an on/off switch; the whole row is the click target.
pub fn settings_toggle_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    toggle_row(
        id.into(),
        label.into(),
        enabled,
        InteractionState::default(),
        theme,
        ui_scale,
    )
}

pub fn settings_disabled_toggle_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    reason: impl Into<SharedString>,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    toggle_row(
        id.into(),
        label.into(),
        enabled,
        InteractionState::default().disabled(true),
        theme,
        ui_scale,
    )
    .gitcomet_disabled_tooltip(theme, reason)
}

fn toggle_row(
    id: SharedString,
    label: SharedString,
    enabled: bool,
    state: InteractionState,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    let interaction = InteractionStyle::new(theme).dim_when_disabled(true);
    let color = |color| interaction.color(color, state);
    let separator = color(settings_row_separator_color(theme));
    let text = color(theme.colors.foreground.primary);
    let track_fill = color(if enabled {
        theme.colors.accent.foreground
    } else {
        with_alpha(
            theme.colors.foreground.secondary,
            if theme.is_dark { 0.35 } else { 0.30 },
        )
    });
    let knob_fill = color(gpui::rgba(0xFFFFFFF2));
    row_shell(&id, theme)
        .border_color(separator)
        .text_color(text)
        .control_interaction(interaction, state)
        .child(row_label(&id, label, theme))
        .child(
            div()
                .debug_selector(selector(&id, "value"))
                .flex_none()
                .flex()
                .items_center()
                .child(
                    // Toggle-switch visual; the whole row stays the click
                    // target, so this carries no handlers of its own.
                    div()
                        .debug_selector(selector(&id, "track"))
                        .w(ui_scale
                            .row_height(TOGGLE_TRACK_WIDTH_PX, TOGGLE_TRACK_COMFORTABLE_WIDTH_PX))
                        .h(ui_scale
                            .row_height(TOGGLE_TRACK_HEIGHT_PX, TOGGLE_TRACK_COMFORTABLE_HEIGHT_PX))
                        .rounded(px(theme.radii.pill))
                        .flex()
                        .items_center()
                        .p(ui_scale.px(TOGGLE_TRACK_INSET_PX))
                        .bg(track_fill)
                        .when(enabled, |track| track.justify_end())
                        .when(!enabled, |track| track.justify_start())
                        .child(
                            div()
                                .debug_selector(selector(&id, "knob"))
                                .size(ui_scale.row_height(
                                    TOGGLE_KNOB_SIZE_PX,
                                    TOGGLE_KNOB_COMFORTABLE_SIZE_PX,
                                ))
                                .rounded(px(theme.radii.pill))
                                .bg(knob_fill),
                        ),
                ),
        )
}

/// A read-only row: a label and a monospace value, text or an element such
/// as a selectable read-only input.
pub fn settings_info_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    value: impl IntoElement,
    theme: AppTheme,
) -> Stateful<Div> {
    let id = id.into();
    row_shell(&id, theme)
        .child(row_label(&id, label.into(), theme))
        .child(
            div()
                .debug_selector(selector(&id, "value"))
                .min_w(px(0.0))
                .flex()
                .items_center()
                .justify_end()
                .overflow_hidden()
                .child(
                    div()
                        .min_w(px(0.0))
                        .max_w_full()
                        .text_size(theme.ui_text(14.0))
                        .font_family(crate::bundled_fonts::UI_MONOSPACE_FONT_FAMILY)
                        .text_color(theme.colors.foreground.secondary)
                        .line_clamp(1)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(value),
                ),
        )
}

/// A row that opens an external page; `value` names where it goes.
pub fn settings_link_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    div()
        .id(id.clone())
        .debug_selector(move || debug.clone())
        .w_full()
        .px_2()
        .pt_1()
        .pb_3()
        .flex()
        .flex_col()
        .items_stretch()
        .gap_0p5()
        .border_b_1()
        .border_color(settings_row_separator_color(theme))
        .control_interaction(InteractionStyle::new(theme), InteractionState::default())
        .child(
            div()
                .debug_selector(selector(&id, "label"))
                .min_w(px(0.0))
                .text_size(theme.ui_text(14.0))
                .child(label.into()),
        )
        .child(
            div()
                .debug_selector(selector(&id, "value"))
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_start()
                .gap_2()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.accent.foreground)
                .child(div().flex_1().min_w(px(0.0)).child(value.into()))
                .child(div().flex_shrink_0().child(svg_icon(
                    "icons/open_external.svg",
                    theme.colors.accent.foreground,
                    ui_scale.px(13.0),
                ))),
        )
}

/// A settings page in the navigation column. The caller attaches activation.
pub fn settings_nav_item(
    id: impl Into<SharedString>,
    icon: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: AppTheme,
    ui_scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    let icon_color = if selected {
        theme.colors.accent.foreground
    } else {
        theme.colors.foreground.secondary
    };
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .w_full()
        .flex_none()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(theme.radii.row))
        .overflow_hidden()
        .control_interaction(
            InteractionStyle::new(theme),
            InteractionState::default()
                .selected(selected, theme.colors.interaction.pressed_background),
        )
        .child(
            div()
                .flex_shrink_0()
                .child(svg_icon(icon.into(), icon_color, ui_scale.px(15.0))),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(theme.ui_text(14.0))
                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                .text_color(theme.colors.foreground.primary)
                .truncate()
                .child(label.into()),
        )
}

#[cfg(test)]
mod option_row_tests {
    use super::*;

    struct Options {
        theme: AppTheme,
        locked: bool,
    }

    impl gpui::Render for Options {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let scale = UiScale::from_percent(100);
            div()
                .w(px(320.0))
                .child(settings_option_row(
                    "option_on",
                    "On",
                    Some("Detail".into()),
                    true,
                    self.locked
                        .then_some("Wait for the setting to save.".into()),
                    self.theme,
                    scale,
                ))
                .child(settings_option_row(
                    "option_off",
                    "Off",
                    None,
                    false,
                    None,
                    self.theme,
                    scale,
                ))
        }
    }

    #[gpui::test]
    fn option_unlocking_clears_the_reason_under_a_stationary_pointer(
        cx: &mut gpui::TestAppContext,
    ) {
        let theme = AppTheme::gitcomet_dark();
        let (view, cx) = cx.add_window_view(|_, _| Options {
            theme,
            locked: true,
        });
        crate::test_support::redraw(cx);
        assert_eq!(
            crate::test_support::hover_tooltip(cx, "option_on").as_deref(),
            Some("Wait for the setting to save.")
        );
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.locked = false;
                cx.notify();
            });
        });
        crate::tooltip::clear_visible_tooltip_text_for_test();
        crate::test_support::redraw(cx);
        assert_eq!(crate::tooltip::tooltip_text_for_test(), None);
    }

    #[gpui::test]
    fn the_selected_option_row_alone_is_filled(cx: &mut gpui::TestAppContext) {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.add_window_view(|_, _| Options {
            theme,
            locked: false,
        });
        crate::test_support::redraw(cx);
        let selected = with_alpha(theme.colors.accent.foreground, 0.16);
        let fill_of = |cx: &mut gpui::VisualTestContext, selector| {
            crate::test_support::painted_control_quads(cx, selector)
                .into_iter()
                .map(|(fill, _)| fill)
                .collect::<Vec<_>>()
        };
        assert!(fill_of(cx, "option_on").contains(&selected.into()));
        assert!(!fill_of(cx, "option_off").contains(&selected.into()));
        assert_eq!(
            cx.debug_bounds("option_on").unwrap().size.width,
            cx.debug_bounds("option_off").unwrap().size.width
        );
    }
}

#[cfg(test)]
mod toggle_row_tests {
    use super::*;
    use crate::test_support::{assert_color_close, painted_control_quads, redraw, solid_color};
    use palette::IntoColor;

    struct Toggles {
        theme: AppTheme,
    }

    impl gpui::Render for Toggles {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let scale = UiScale::from_percent(100);
            let theme = self.theme;
            div()
                .w(px(320.0))
                .child(settings_toggle_row("live_on", "On", true, theme, scale))
                .child(settings_disabled_toggle_row(
                    "disabled_on",
                    "On",
                    true,
                    "This setting is managed by the environment.",
                    theme,
                    scale,
                ))
                .child(settings_toggle_row("live_off", "Off", false, theme, scale))
                .child(settings_disabled_toggle_row(
                    "disabled_off",
                    "Off",
                    false,
                    "This setting is managed by the environment.",
                    theme,
                    scale,
                ))
        }
    }

    #[gpui::test]
    fn a_disabled_toggle_row_paints_its_switch_dimmed(cx: &mut gpui::TestAppContext) {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.add_window_view(|_, _| Toggles { theme });
        redraw(cx);
        for id in ["disabled_on", "disabled_off"] {
            assert_eq!(
                crate::test_support::hover_tooltip(cx, id).as_deref(),
                Some("This setting is managed by the environment.")
            );
        }
        let fill = |cx: &mut gpui::VisualTestContext, selector| {
            painted_control_quads(cx, selector)
                .first()
                .and_then(|(fill, _)| solid_color(fill))
        };
        for (live_selector, disabled_selector) in [
            ("live_on_track", "disabled_on_track"),
            ("live_on_knob", "disabled_on_knob"),
            ("live_off_track", "disabled_off_track"),
            ("live_off_knob", "disabled_off_knob"),
        ] {
            let live = fill(cx, live_selector);
            assert!(live.is_some(), "{live_selector}");
            assert_color_close(
                fill(cx, disabled_selector),
                live.map(|color| theme.disabled_color(color)),
            );
        }
    }

    #[test]
    fn a_disabled_toggle_row_dims_its_label_without_element_opacity() {
        let theme = AppTheme::gitcomet_dark();
        let scale = UiScale::from_percent(100);
        let mut live = settings_toggle_row("live", "Live", true, theme, scale);
        let mut disabled = settings_disabled_toggle_row(
            "disabled",
            "On",
            true,
            "This setting is fixed.",
            theme,
            scale,
        );
        let text = |row: &mut Stateful<Div>| row.style().text.color.map(|c| c.into_color());

        assert_eq!(disabled.style().opacity, None);
        assert_color_close(text(&mut live), Some(theme.colors.foreground.primary));
        assert_color_close(
            text(&mut disabled),
            Some(theme.disabled_color(theme.colors.foreground.primary)),
        );
    }
}
