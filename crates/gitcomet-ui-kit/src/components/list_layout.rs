//! How a list of changed files arranges them, and the one icon that shows
//! the arrangement and switches it.

use super::{Button, ButtonStyle};
use crate::click::PointerClickExt as _;
use crate::icons::svg_icon;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{
    Context, Div, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Stateful, Window,
};

/// How a list of changed files arranges them.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ListLayout {
    /// One row per path.
    #[default]
    Flat,
    /// Under their folders.
    Tree,
    /// Under group headers: by change kind, or by groups the list is given.
    Groups,
}

impl ListLayout {
    /// Every layout, in the order a click steps through them.
    pub const ALL: [Self; 3] = [Self::Flat, Self::Tree, Self::Groups];

    /// The stable name a preference is saved under.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Tree => "tree",
            Self::Groups => "groups",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.key() == raw)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat list",
            Self::Tree => "Tree",
            Self::Groups => "Groups",
        }
    }

    /// The icon's shape, which is the layout's.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Flat => "icons/menu.svg",
            Self::Tree => "icons/list_tree.svg",
            Self::Groups => "icons/list_groups.svg",
        }
    }

    /// The layout a click on the icon switches to.
    pub const fn next(self) -> Self {
        match self {
            Self::Flat => Self::Tree,
            Self::Tree => Self::Groups,
            Self::Groups => Self::Flat,
        }
    }

    pub fn tooltip(self) -> SharedString {
        format!(
            "Layout: {} — click to switch, right-click to choose",
            self.label()
        )
        .into()
    }
}

pub struct ListLayoutButton {
    id: SharedString,
    layout: ListLayout,
    open: bool,
    disabled_reason: Option<SharedString>,
}

impl ListLayoutButton {
    pub fn new(id: impl Into<SharedString>, layout: ListLayout) -> Self {
        Self {
            id: id.into(),
            layout,
            open: false,
            disabled_reason: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn disabled_reason(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        self.disabled_reason = reason.map(Into::into);
        self
    }

    pub fn render<V: 'static>(
        self,
        theme: AppTheme,
        scale: UiScale,
        cx: &mut Context<V>,
        cycle: impl Fn(&mut V, &mut Context<V>) + 'static,
        menu: impl Fn(&mut V, Point<Pixels>, &mut Window, &mut Context<V>) + 'static,
    ) -> Stateful<Div> {
        let disabled = self.disabled_reason.is_some();
        list_layout_button(self.id, self.layout, theme, scale)
            .open(self.open)
            .disabled_reason(self.disabled_reason)
            .tooltip(self.layout.tooltip())
            .on_click(theme, cx, move |view, event, _, cx| {
                if event.standard_click() {
                    cycle(view, cx);
                }
            })
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !disabled {
                        menu(view, event.position, window, cx);
                    }
                }),
            )
    }
}

pub fn list_layout_button(
    id: impl Into<SharedString>,
    layout: ListLayout,
    theme: AppTheme,
    scale: UiScale,
) -> Button {
    let id = id.into();
    let selector = format!("{id}_{}", layout.key());
    Button::new(id, "")
        .style(ButtonStyle::Transparent)
        .start_slot(
            svg_icon(
                layout.icon(),
                theme.colors.foreground.secondary,
                scale.px(14.0),
            )
            .debug_selector(move || selector),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestWindows as _;

    #[test]
    fn a_click_steps_through_every_layout_and_keys_round_trip() {
        let mut layout = ListLayout::default();
        let mut seen = Vec::new();
        for _ in 0..ListLayout::ALL.len() {
            seen.push(layout);
            layout = layout.next();
        }
        assert_eq!(seen, ListLayout::ALL);
        assert_eq!(layout, ListLayout::Flat, "and back to the start");
        for layout in ListLayout::ALL {
            assert_eq!(ListLayout::from_key(layout.key()), Some(layout));
        }
        assert_eq!(ListLayout::from_key("nested"), None);
        assert_eq!(
            ListLayout::Groups.tooltip().as_ref(),
            "Layout: Groups — click to switch, right-click to choose"
        );
    }

    struct Picker {
        layout: ListLayout,
        menus: u32,
        theme: AppTheme,
        disabled: bool,
    }

    impl gpui::Render for Picker {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            ListLayoutButton::new("layout", self.layout)
                .disabled_reason(self.disabled.then_some("There are no files to show."))
                .render(
                    self.theme,
                    UiScale::from_percent(100),
                    cx,
                    |this, cx| {
                        this.layout = this.layout.next();
                        cx.notify();
                    },
                    |this, _, _, _| this.menus += 1,
                )
        }
    }

    /// The icon's shape follows a click, and a right click asks for the menu
    /// without switching.
    #[gpui::test]
    fn the_icon_follows_the_layout_and_a_right_click_asks_for_the_menu(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = cx.open_view(|_, _| Picker {
            layout: ListLayout::Flat,
            menus: 0,
            theme: AppTheme::gitcomet_dark(),
            disabled: false,
        });
        crate::test_support::redraw(cx);
        assert!(cx.debug_bounds("layout_flat").is_some());

        let center = cx.debug_bounds("layout_flat").unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::default());
        crate::test_support::redraw(cx);
        assert!(cx.debug_bounds("layout_tree").is_some());
        assert!(cx.debug_bounds("layout_flat").is_none());

        let center = cx.debug_bounds("layout_tree").unwrap().center();
        cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::default());
        crate::test_support::redraw(cx);
        assert_eq!(view.read_with(cx, |view, _| view.menus), 1);
        assert_eq!(
            view.read_with(cx, |view, _| view.layout),
            ListLayout::Tree,
            "a right click does not switch"
        );
    }

    #[gpui::test]
    fn layout_keyboard_activation_cycles_once_without_opening_a_menu(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = cx.open_view(|_, _| Picker {
            layout: ListLayout::Flat,
            menus: 0,
            theme: AppTheme::gitcomet_dark(),
            disabled: false,
        });
        crate::test_support::redraw(cx);
        cx.update(|window, app| window.focus_next(app));
        for (key, selector) in [("space", "layout_tree"), ("enter", "layout_groups")] {
            cx.simulate_keystrokes(key);
            cx.update(|window, app| {
                window.dispatch_event(
                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                        keystroke: crate::modifiers::parse_keystroke(key).unwrap(),
                    }),
                    app,
                );
            });
            crate::test_support::redraw(cx);
            assert!(cx.debug_bounds(selector).is_some(), "{key}");
            assert_eq!(view.read_with(cx, |view, _| view.menus), 0);
        }
    }

    #[gpui::test]
    fn disabled_layout_blocks_both_gestures(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Picker {
            layout: ListLayout::Flat,
            menus: 0,
            theme: AppTheme::gitcomet_dark(),
            disabled: true,
        });
        crate::test_support::redraw(cx);
        let center = cx.debug_bounds("layout").unwrap().center();
        for button in [gpui::MouseButton::Left, gpui::MouseButton::Right] {
            cx.simulate_mouse_down(center, button, Default::default());
            cx.simulate_mouse_up(center, button, Default::default());
            crate::test_support::redraw(cx);
            assert!(cx.debug_bounds("layout_flat").is_some());
            assert_eq!(view.read_with(cx, |view, _| view.menus), 0);
        }
    }
}
