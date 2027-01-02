use crate::paint_hook::on_prepaint;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{App, Bounds, Pixels, SharedString, Window, div, point, px};

const TOOLTIP_CURSOR_OFFSET_X_PX: f32 = 11.0;
const TOOLTIP_CURSOR_OFFSET_Y_PX: f32 = 17.0;
const TOOLTIP_ANCHOR_GAP_PX: f32 = 12.0;
/// Widest a tooltip grows before its text wraps.
pub(crate) const TOOLTIP_MAX_WIDTH_PX: f32 = 480.0;
/// gpui's default line height (phi), pinned so leading icons can match it.
const TOOLTIP_LINE_HEIGHT_EM: f32 = 1.618;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static VISIBLE_TOOLTIP_TEXT_FOR_TEST: RefCell<Option<SharedString>> = const { RefCell::new(None) };
}

/// Bumped on every mouse-down (see [`dismiss_tooltips_on_mouse_down`]); a
/// visible tooltip bubble compares against the epoch it was built at and
/// renders empty once the epoch moves on, so clicks always hide tooltips.
#[derive(Default)]
pub struct TooltipDismissEpoch(u64);
crate::observed_global_state!(TooltipDismissEpoch);

#[derive(Default)]
pub struct TooltipOverlaySuppression {
    all_windows: bool,
    windows: rustc_hash::FxHashSet<gpui::WindowId>,
}
crate::observed_global_state!(TooltipOverlaySuppression);

pub fn set_tooltips_suppressed_by_overlay(open: bool, cx: &mut App) {
    if cx
        .try_global::<TooltipOverlaySuppression>()
        .is_some_and(|s| s.all_windows)
        != open
    {
        crate::globals::update_default::<TooltipOverlaySuppression, _>(cx, |state| {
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
        crate::globals::update_default::<TooltipOverlaySuppression, _>(cx, |state| {
            if open {
                state.windows.insert(window);
            } else {
                state.windows.remove(&window);
            }
        });
    }
}

pub fn tooltips_suppressed_by_overlay(window: &Window, cx: &App) -> bool {
    cx.try_global::<TooltipOverlaySuppression>()
        .is_some_and(|state| {
            state.all_windows || state.windows.contains(&window.window_handle().window_id())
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
    crate::globals::set(cx, TooltipDismissEpoch(next));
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

impl TooltipTone {
    fn highlight(self, theme: AppTheme) -> gpui::HighlightStyle {
        let color = match self {
            Self::Normal => return gpui::HighlightStyle::default(),
            Self::Title => theme.colors.foreground.emphasis,
            Self::Muted => theme.colors.foreground.secondary,
            Self::Color(color) => color,
        };
        gpui::HighlightStyle {
            color: Some(color.into()),
            font_weight: matches!(self, Self::Title).then_some(gpui::FontWeight::SEMIBOLD),
            ..Default::default()
        }
    }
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

pub trait TooltipCard: 'static {
    fn plain_text(&self) -> SharedString;
    fn render(&self, theme: AppTheme, scale: UiScale) -> gpui::Div;
}

/// The owner's bounds as last painted, kept in its element state: an open card
/// outlives the render that opened it.
type CardAnchor = Rc<Cell<Bounds<Pixels>>>;

enum TooltipBody {
    Text,
    Rich(RichTooltip),
    Card(CardAnchor, Box<dyn TooltipCard>),
}

impl TooltipBody {
    /// gpui checks hover against the frame that opened the tooltip, so a
    /// control that moved from under a still pointer would keep its card.
    fn owner_left_pointer(&self, window: &Window) -> bool {
        matches!(self, Self::Card(anchor, _) if !anchor.get().contains(&window.mouse_position()))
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
            let tooltip = build(cx);
            let content = TooltipContent::plain(tooltip.plain_text());
            tooltip_view(theme, content, TooltipBody::Rich(tooltip), cx).into()
        })
    }

    fn gitcomet_tooltip_card<T: TooltipCard>(
        self,
        theme: AppTheme,
        build: impl Fn() -> T + 'static,
    ) -> Self
    where
        Self: ParentElement,
    {
        let captured = Rc::new(OnceCell::<CardAnchor>::new());
        let for_hover = captured.clone();
        self.child(on_prepaint(move |bounds, window, _| {
            window.with_global_id("card_tooltip".into(), |id, window| {
                window.with_element_state(id, |anchor: Option<CardAnchor>, _| {
                    let anchor = anchor.unwrap_or_default();
                    anchor.set(bounds);
                    let _ = captured.set(anchor.clone());
                    ((), anchor)
                })
            })
        }))
        .tooltip(move |_, cx| {
            let anchor = for_hover.get().expect("tooltip owner has been prepainted");
            let card = build();
            let content = TooltipContent::plain(card.plain_text());
            let body = TooltipBody::Card(anchor.clone(), Box::new(card));
            tooltip_view(theme, content, body, cx).into()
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
        let keys = Rc::<[SharedString]>::from(shortcuts);
        self.tooltip(move |_, cx| {
            let content = Rc::new(RefCell::new(TooltipContent {
                text: text.clone(),
                shortcuts: keys.clone(),
                in_overlay: false,
            }));
            tooltip_view(theme, content, TooltipBody::Text, cx).into()
        })
    }

    fn gitcomet_disabled_tooltip(self, theme: AppTheme, reason: impl Into<SharedString>) -> Self
    where
        Self: ParentElement,
    {
        let reason = reason.into();
        debug_assert!(!reason.trim().is_empty());
        text_tooltip(
            self.aria_disabled(true).aria_description(reason.clone()),
            theme,
            reason,
            Vec::new(),
            true,
        )
    }

    fn gitcomet_read_only_tooltip(self, theme: AppTheme, reason: &'static str) -> Self
    where
        Self: ParentElement,
    {
        text_tooltip(
            self.aria_description(reason),
            theme,
            reason.into(),
            Vec::new(),
            true,
        )
    }

    /// A tooltip whose text can change or go away under a resting pointer:
    /// `text` is asked at each draw. Dialogs show it too, unlike
    /// [`Self::gitcomet_tooltip`].
    fn gitcomet_live_tooltip(
        self,
        theme: AppTheme,
        text: impl Fn() -> Option<SharedString> + 'static,
    ) -> Self
    where
        Self: ParentElement,
    {
        let text = move || text().unwrap_or_default();
        live_text_tooltip(self, theme, text, Vec::new(), true)
    }

    fn gitcomet_control_tooltip(
        self,
        theme: AppTheme,
        disabled_reason: Option<SharedString>,
        tooltip: Option<(SharedString, Vec<SharedString>)>,
    ) -> Self
    where
        Self: ParentElement,
    {
        if let Some(reason) = disabled_reason {
            self.gitcomet_disabled_tooltip(theme, reason)
        } else if let Some((text, shortcuts)) = tooltip {
            text_tooltip(self, theme, text, shortcuts, false)
        } else {
            self
        }
    }
}

thread_local! {
    static BUILDING_OVERLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn with_overlay_tooltips<T>(build: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            BUILDING_OVERLAY.set(self.0);
        }
    }
    let _restore = Restore(BUILDING_OVERLAY.replace(true));
    build()
}

struct TooltipContent {
    text: SharedString,
    shortcuts: Rc<[SharedString]>,
    in_overlay: bool,
}

type CurrentTooltip = Rc<RefCell<TooltipContent>>;

impl TooltipContent {
    fn plain(text: SharedString) -> CurrentTooltip {
        Rc::new(RefCell::new(Self {
            text,
            shortcuts: Rc::from([]),
            in_overlay: false,
        }))
    }
}

fn text_tooltip<E: gpui::StatefulInteractiveElement + ParentElement>(
    element: E,
    theme: AppTheme,
    text: SharedString,
    shortcuts: Vec<SharedString>,
    disabled: bool,
) -> E {
    live_text_tooltip(element, theme, move || text.clone(), shortcuts, disabled)
}

fn live_text_tooltip<E: gpui::StatefulInteractiveElement + ParentElement>(
    element: E,
    theme: AppTheme,
    text: impl Fn() -> SharedString + 'static,
    shortcuts: Vec<SharedString>,
    shown_in_overlay: bool,
) -> E {
    let captured = Rc::new(OnceCell::<CurrentTooltip>::new());
    let for_hover = captured.clone();
    let shortcuts = Rc::from(shortcuts);
    let menu = BUILDING_OVERLAY.get();
    element
        .child(on_prepaint(move |_, window, _| {
            let next = TooltipContent {
                text: text(),
                shortcuts: Rc::clone(&shortcuts),
                in_overlay: shown_in_overlay && (menu || BUILDING_OVERLAY.get()),
            };
            window.with_global_id("control_tooltip".into(), |id, window| {
                window.with_element_state(id, |previous: Option<CurrentTooltip>, _| {
                    let current = if let Some(current) = previous {
                        current.replace(next);
                        current
                    } else {
                        Rc::new(RefCell::new(next))
                    };
                    let _ = captured.set(current.clone());
                    ((), current)
                })
            })
        }))
        .tooltip(move |_, cx| {
            let current = for_hover.get().expect("tooltip owner has been prepainted");
            tooltip_view(theme, current.clone(), TooltipBody::Text, cx).into()
        })
}

fn tooltip_view(
    theme: AppTheme,
    content: CurrentTooltip,
    body: TooltipBody,
    cx: &mut App,
) -> gpui::Entity<TooltipBubbleView> {
    let epoch = current_tooltip_dismiss_epoch(cx);
    cx.new(|cx| {
        let epoch_observer =
            crate::globals::subscribe::<TooltipDismissEpoch, _>(cx, |_, cx| cx.notify());
        let overlay_observer =
            crate::globals::subscribe::<TooltipOverlaySuppression, _>(cx, |_, cx| cx.notify());
        TooltipBubbleView {
            theme,
            content,
            body,
            epoch,
            _epoch_observer: epoch_observer,
            _overlay_observer: overlay_observer,
        }
    })
}

pub fn overlay(element: impl IntoElement) -> impl IntoElement {
    TooltipOverlay(element.into_any_element())
}

struct TooltipOverlay(gpui::AnyElement);

impl gpui::Element for TooltipOverlay {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        with_overlay_tooltips(|| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

impl<T: gpui::StatefulInteractiveElement> GitCometTooltipExt for T {}

struct TooltipBubbleView {
    theme: AppTheme,
    content: CurrentTooltip,
    body: TooltipBody,
    /// Dismiss epoch at build time; a later epoch means a click happened
    /// while this bubble was up, so it must disappear.
    epoch: u64,
    _epoch_observer: gpui::Subscription,
    _overlay_observer: gpui::Subscription,
}

impl Render for TooltipBubbleView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        TooltipLayout {
            bubble: self.bubble(window, cx).into_any_element(),
            anchor: match &self.body {
                TooltipBody::Card(anchor, _) => Some(anchor.get()),
                _ => None,
            },
        }
    }
}

fn card_bubble(
    card: &dyn TooltipCard,
    theme: AppTheme,
    scale: UiScale,
    max_width: Pixels,
) -> gpui::Div {
    div().py(scale.px(TOOLTIP_ANCHOR_GAP_PX)).child(
        crate::components::context_menu_surface(theme, scale)
            .debug_selector(|| "tooltip_bubble".to_owned())
            .max_w(max_width)
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.primary)
            .child(card.render(theme, scale.with_appearance(theme.metrics))),
    )
}

impl TooltipBubbleView {
    fn bubble(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> gpui::Div {
        if current_tooltip_dismiss_epoch(cx) != self.epoch {
            return div();
        }
        let content = self.content.borrow();
        if !content.in_overlay && tooltips_suppressed_by_overlay(window, cx) {
            return div();
        }
        if self.body.owner_left_pointer(window)
            || (matches!(self.body, TooltipBody::Text) && content.text.is_empty())
        {
            return div();
        }

        // Tests read a keyed tooltip as "Label (A / B)".
        #[cfg(any(test, feature = "test-support"))]
        VISIBLE_TOOLTIP_TEXT_FOR_TEST.with(|value| {
            let text = if content.shortcuts.is_empty() {
                content.text.clone()
            } else {
                format!("{} ({})", content.text, content.shortcuts.join(" / ")).into()
            };
            value.replace(Some(text));
        });

        // Offset from the cursor hotspot, scaled so the bubble clears a
        // larger pointer.
        let theme = self.theme;
        let scale = UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(scale);
        let max_width = (window.viewport_size().width - scaled_px(TOOLTIP_CURSOR_OFFSET_X_PX))
            .min(scaled_px(TOOLTIP_MAX_WIDTH_PX))
            .max(px(0.0));
        if let TooltipBody::Card(_, card) = &self.body {
            return card_bubble(card.as_ref(), theme, scale, max_width);
        }
        if let TooltipBody::Rich(rich) = &self.body {
            if rich.is_empty() {
                return div();
            }
            let icon_size = scaled_px(12.0);
            let icon_gap = scaled_px(5.0);
            let line_height = gpui::rems(theme.ui_text(12.0).0 * TOOLTIP_LINE_HEIGHT_EM);
            // Icons keep their own column, one text line tall; the text after
            // them is one paragraph, so a long piece wraps as prose instead of
            // squeezing the pieces beside it.
            let segment = |pieces: &[TooltipPiece]| {
                let mut paragraph = String::new();
                let mut highlights = Vec::new();
                let mut icons = Vec::new();
                for piece in pieces {
                    match piece {
                        TooltipPiece::Icon { path, color } => icons.push(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .h(line_height)
                                .pr(icon_gap)
                                .child(crate::icons::svg_icon(path.clone(), *color, icon_size)),
                        ),
                        TooltipPiece::Text { text, tone } => {
                            let start = paragraph.len();
                            paragraph.push_str(text);
                            highlights.push((start..paragraph.len(), tone.highlight(theme)));
                        }
                    }
                }
                div().flex().items_start().min_w_0().children(icons).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_height(line_height)
                        .child(gpui::StyledText::new(paragraph).with_highlights(highlights)),
                )
            };
            let lines = rich.lines.iter().enumerate().map(|(ix, line)| {
                // An icon after text opens a segment of its own.
                let mut segments = line
                    .chunk_by(|before, after| {
                        !matches!(
                            (before, after),
                            (TooltipPiece::Text { .. }, TooltipPiece::Icon { .. })
                        )
                    })
                    .map(segment)
                    .collect::<Vec<_>>();
                if let [only] = segments.as_mut_slice() {
                    only.style().flex_grow = Some(1.0);
                }
                div()
                    .flex()
                    .flex_wrap()
                    // The title line stands a little apart from its details.
                    .when(ix == 1, |line| line.mt(scaled_px(2.0)))
                    .children(segments)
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
                    .child(div().min_w_0().child(content.text.clone()))
                    .children(crate::components::shortcut_alternatives(
                        content.shortcuts.iter().map(AsRef::as_ref),
                        self.theme.colors.tooltip.foreground,
                        scale,
                    )),
            )
    }
}

/// gpui lays a tooltip out at min-content, where text breaks at every word.
/// This lays the bubble out at max-content instead, so it grows to fit its
/// text and wraps only at its max width.
struct TooltipLayout {
    bubble: gpui::AnyElement,
    anchor: Option<Bounds<Pixels>>,
}

impl gpui::Element for TooltipLayout {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let size = self.bubble.layout_as_root(
            gpui::size(
                gpui::AvailableSpace::MaxContent,
                gpui::AvailableSpace::MinContent,
            ),
            window,
            cx,
        );
        let style = gpui::Style {
            size: size.map(Into::into),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = if let Some(owner) = self.anchor {
            let above = owner.top() - bounds.size.height;
            let top = if above >= px(0.0) {
                above
            } else {
                owner.bottom()
            };
            let limit = window.viewport_size() - bounds.size;
            let position = point(owner.right() - bounds.size.width, top)
                .min(&limit.into())
                .max(&Default::default());
            window.pixel_snap_point(position)
        } else {
            bounds.origin
        };
        self.bubble.prepaint_at(origin, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.bubble.paint(window, cx);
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

#[cfg(test)]
mod tests;
