use crate::theme::AppTheme;
use gpui::prelude::*;
use gpui::{AnyView, App, SharedString, Window, div, px};

const TOOLTIP_CURSOR_OFFSET_X_PX: f32 = 11.0;
const TOOLTIP_CURSOR_OFFSET_Y_PX: f32 = 17.0;
#[cfg(any(test, feature = "test-support"))]
use std::cell::RefCell;

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static VISIBLE_TOOLTIP_TEXT_FOR_TEST: RefCell<Option<SharedString>> = const { RefCell::new(None) };
}

/// Bumped on every mouse-down (see [`dismiss_tooltips_on_mouse_down`]); a
/// visible tooltip bubble compares against the epoch it was built at and
/// renders empty once the epoch moves on, so clicks always hide tooltips.
#[derive(Default)]
pub struct TooltipDismissEpoch(u64);

impl gpui::Global for TooltipDismissEpoch {}

/// True while a popover / context menu is open. The overlay's anchor stays
/// hovered after the opening click, so its tooltip would re-show painted on
/// top of the open surface; bubbles render empty while this is set.
#[derive(Default)]
pub struct TooltipOverlaySuppression {
    all_windows: bool,
    windows: rustc_hash::FxHashSet<gpui::WindowId>,
}

impl gpui::Global for TooltipOverlaySuppression {}

pub fn set_tooltips_suppressed_by_overlay(open: bool, cx: &mut App) {
    if cx
        .try_global::<TooltipOverlaySuppression>()
        .is_some_and(|s| s.all_windows)
        != open
    {
        cx.update_default_global::<TooltipOverlaySuppression, _>(|state, _| {
            state.all_windows = open
        });
    }
}

pub fn set_window_tooltips_suppressed(window: gpui::WindowId, open: bool, cx: &mut App) {
    if cx
        .try_global::<TooltipOverlaySuppression>()
        .is_some_and(|s| s.windows.contains(&window))
        != open
    {
        cx.update_default_global::<TooltipOverlaySuppression, _>(|state, _| {
            if open {
                state.windows.insert(window);
            } else {
                state.windows.remove(&window);
            }
        });
    }
}

pub fn tooltips_suppressed_by_overlay(cx: &App) -> bool {
    cx.try_global::<TooltipOverlaySuppression>()
        .is_some_and(|state| {
            state.all_windows
                || cx
                    .current_window_id()
                    .is_some_and(|id| state.windows.contains(&id))
        })
}

pub fn current_tooltip_dismiss_epoch(cx: &App) -> u64 {
    cx.try_global::<TooltipDismissEpoch>()
        .map(|epoch| epoch.0)
        .unwrap_or(0)
}

/// Hides every visible gpui-managed tooltip bubble. Registered on window
/// roots via `capture_any_mouse_down` so it runs for clicks anywhere.
pub fn dismiss_tooltips_on_mouse_down(cx: &mut App) {
    dismiss_tooltips(cx);
}

/// Retracts existing bubbles when a keyboard action opens an overlay too.
pub fn dismiss_tooltips(cx: &mut App) {
    let next = current_tooltip_dismiss_epoch(cx).wrapping_add(1);
    cx.set_global(TooltipDismissEpoch(next));
}

/// How a piece of tooltip text reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TooltipTone {
    /// The bubble's own text colour.
    Normal,
    /// Bold, for the thing the tooltip is about.
    Title,
    /// Quieter, for detail such as a path.
    Muted,
    /// A colour of its own, to make one fact stand out.
    Color(gpui::Rgba),
}

/// One piece of a tooltip line.
#[derive(Clone, Debug, PartialEq)]
pub enum TooltipPiece {
    Icon {
        path: SharedString,
        color: gpui::Rgba,
    },
    Text {
        text: SharedString,
        tone: TooltipTone,
    },
}

/// A tooltip of several lines, each made of icons and styled text, such as a
/// row's name in bold over its details in muted or status colours.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichTooltip {
    lines: Vec<Vec<TooltipPiece>>,
}

impl RichTooltip {
    /// Starts a new line.
    pub fn line(mut self) -> Self {
        self.lines.push(Vec::new());
        self
    }

    /// Adds an icon to the current line.
    pub fn icon(self, path: impl Into<SharedString>, color: gpui::Rgba) -> Self {
        self.piece(TooltipPiece::Icon {
            path: path.into(),
            color,
        })
    }

    /// Adds text to the current line.
    pub fn text(self, text: impl Into<SharedString>, tone: TooltipTone) -> Self {
        self.piece(TooltipPiece::Text {
            text: text.into(),
            tone,
        })
    }

    fn piece(mut self, piece: TooltipPiece) -> Self {
        match self.lines.last_mut() {
            Some(line) => line.push(piece),
            None => self.lines.push(vec![piece]),
        }
        self
    }

    /// The text alone, a line per line, for tests and screen readers.
    pub fn plain_text(&self) -> SharedString {
        self.lines
            .iter()
            .map(|line| {
                line.iter()
                    .filter_map(|piece| match piece {
                        TooltipPiece::Text { text, .. } => Some(text.as_ref()),
                        TooltipPiece::Icon { .. } => None,
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(Vec::is_empty)
    }
}

pub trait GitCometTooltipExt: gpui::StatefulInteractiveElement + Sized {
    fn gitcomet_tooltip(self, theme: AppTheme, text: SharedString) -> Self {
        self.gitcomet_tooltip_keyed(theme, text, Vec::new())
    }

    /// A tooltip of styled lines; see [`RichTooltip`]. `build` runs only when
    /// the tooltip opens, so a list of rows pays for the one being hovered,
    /// and reads the state current at that moment. An empty result shows
    /// nothing.
    fn gitcomet_rich_tooltip(
        self,
        theme: AppTheme,
        build: impl Fn(&mut App) -> RichTooltip + 'static,
    ) -> Self {
        self.tooltip(move |_window, cx| {
            let tooltip = std::rc::Rc::new(build(cx));
            let epoch = current_tooltip_dismiss_epoch(cx);
            AnyView::from(cx.new(|cx| {
                let epoch_observer = cx.observe_global::<TooltipDismissEpoch>(|_, cx| cx.notify());
                let overlay_observer =
                    cx.observe_global::<TooltipOverlaySuppression>(|_, cx| cx.notify());
                TooltipBubbleView {
                    theme,
                    text: tooltip.plain_text(),
                    rich: Some(tooltip.clone()),
                    shortcuts: Vec::new().into(),
                    epoch,
                    _epoch_observer: epoch_observer,
                    _overlay_observer: overlay_observer,
                }
            }))
        })
    }

    /// A tooltip naming the control and its keyboard shortcuts, each drawn
    /// as keycaps after the label; alternatives (`["F2", "Shift+F7"]`) are
    /// separated by a slash. Keys within one shortcut are joined by `+`.
    fn gitcomet_tooltip_keyed(
        self,
        theme: AppTheme,
        text: SharedString,
        shortcuts: Vec<SharedString>,
    ) -> Self {
        let shortcuts: std::rc::Rc<[SharedString]> = shortcuts.into();
        self.tooltip(move |_window, cx| {
            let epoch = current_tooltip_dismiss_epoch(cx);
            AnyView::from(cx.new(|cx| {
                let epoch_observer = cx.observe_global::<TooltipDismissEpoch>(|_, cx| cx.notify());
                let overlay_observer =
                    cx.observe_global::<TooltipOverlaySuppression>(|_, cx| cx.notify());
                TooltipBubbleView {
                    theme,
                    text: text.clone(),
                    rich: None,
                    shortcuts: shortcuts.clone(),
                    epoch,
                    _epoch_observer: epoch_observer,
                    _overlay_observer: overlay_observer,
                }
            }))
        })
    }
}

impl<T: gpui::StatefulInteractiveElement> GitCometTooltipExt for T {}

struct TooltipBubbleView {
    theme: AppTheme,
    text: SharedString,
    /// Drawn instead of `text` when set; `text` is then its plain form.
    rich: Option<std::rc::Rc<RichTooltip>>,
    shortcuts: std::rc::Rc<[SharedString]>,
    /// Dismiss epoch at build time; a later epoch means a click happened
    /// while this bubble was up, so it must disappear.
    epoch: u64,
    _epoch_observer: gpui::Subscription,
    _overlay_observer: gpui::Subscription,
}

impl Render for TooltipBubbleView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if current_tooltip_dismiss_epoch(cx) != self.epoch {
            return div();
        }
        if tooltips_suppressed_by_overlay(cx) {
            return div();
        }

        // Tests read a keyed tooltip as "Label (A / B)".
        #[cfg(any(test, feature = "test-support"))]
        VISIBLE_TOOLTIP_TEXT_FOR_TEST.with(|value| {
            let text = if self.shortcuts.is_empty() {
                self.text.clone()
            } else {
                format!("{} ({})", self.text, self.shortcuts.join(" / ")).into()
            };
            value.replace(Some(text));
        });

        // Offset from the cursor hotspot, scaled so the bubble clears a
        // larger pointer.
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let max_width =
            (window.viewport_size().width - scaled_px(TOOLTIP_CURSOR_OFFSET_X_PX)).max(px(0.0));
        let theme = self.theme;
        if let Some(rich) = &self.rich {
            if rich.is_empty() {
                return div();
            }
            let icon_size = scaled_px(12.0);
            let lines = rich.lines.iter().enumerate().map(|(ix, line)| {
                div()
                    .flex()
                    .items_center()
                    .gap(scaled_px(5.0))
                    .min_w_0()
                    // The title line stands a little apart from its details.
                    .when(ix == 1, |line| line.mt(scaled_px(2.0)))
                    .children(line.iter().map(|piece| {
                        match piece {
                            TooltipPiece::Icon { path, color } => {
                                crate::icons::svg_icon(path.clone(), *color, icon_size)
                                    .flex_none()
                                    .into_any_element()
                            }
                            TooltipPiece::Text { text, tone } => {
                                let base = div().min_w_0().child(text.clone());
                                match tone {
                                    TooltipTone::Normal => base,
                                    TooltipTone::Title => base
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme.colors.foreground.emphasis),
                                    TooltipTone::Muted => {
                                        base.text_color(theme.colors.foreground.secondary)
                                    }
                                    TooltipTone::Color(color) => base.text_color(*color),
                                }
                                .into_any_element()
                            }
                        }
                    }))
            });
            return div()
                .max_w(window.viewport_size().width)
                .pl(scaled_px(TOOLTIP_CURSOR_OFFSET_X_PX))
                .pt(scaled_px(TOOLTIP_CURSOR_OFFSET_Y_PX))
                .child(
                    div()
                        .debug_selector(|| "tooltip_bubble".to_owned())
                        .max_w(max_width)
                        .px_2()
                        .py(scaled_px(6.0))
                        .bg(theme.colors.surface.raised)
                        .border_1()
                        .border_color(theme.colors.stroke.default)
                        .rounded(px(theme.radii.popover))
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.primary)
                        .flex()
                        .flex_col()
                        .gap(scaled_px(3.0))
                        .children(lines),
                );
        }
        div()
            .max_w(window.viewport_size().width)
            .pl(scaled_px(TOOLTIP_CURSOR_OFFSET_X_PX))
            .pt(scaled_px(TOOLTIP_CURSOR_OFFSET_Y_PX))
            .child(
                div()
                    .debug_selector(|| "tooltip_bubble".to_owned())
                    .max_w(max_width)
                    .px_2()
                    .py_1()
                    .bg(self.theme.colors.tooltip.background)
                    .border_1()
                    .border_color(self.theme.colors.stroke.default)
                    .rounded(px(self.theme.radii.row))
                    .text_size(self.theme.ui_text(12.0))
                    .text_color(self.theme.colors.tooltip.foreground)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(scaled_px(6.0))
                    .child(div().min_w_0().child(self.text.clone()))
                    .children(
                        self.shortcuts
                            .iter()
                            .enumerate()
                            .flat_map(|(ix, shortcut)| {
                                let fg = self.theme.colors.tooltip.foreground;
                                let separator = (ix > 0).then(|| {
                                    div()
                                        .text_color(crate::theme::with_alpha(fg, 0.6))
                                        .child("/")
                                        .into_any_element()
                                });
                                separator.into_iter().chain(std::iter::once(
                                    crate::components::shortcut_keys_compact(
                                        shortcut,
                                        fg,
                                        crate::ui_scale::UiScale::current(cx),
                                    )
                                    .into_any_element(),
                                ))
                            }),
                    ),
            )
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn clear_visible_tooltip_text_for_test() {
    VISIBLE_TOOLTIP_TEXT_FOR_TEST.with(|value| {
        value.replace(None);
    });
}

#[cfg(any(test, feature = "test-support"))]
pub fn tooltip_text_for_test() -> Option<SharedString> {
    VISIBLE_TOOLTIP_TEXT_FOR_TEST.with(|value| value.borrow().clone())
}
