use super::*;
use crate::components::{
    Button, ButtonStyle, InteractiveRowExt, InteractiveRowStyle, SplitButton,
    on_nested_control_click, panel_tab, panel_tab_close,
};
use crate::test_support::{
    assert_color_close, painted_control_quads as paint, solid_background, solid_color,
};
use gpui::{
    Context, FocusHandle, IntoElement, Modifiers, MouseButton, MouseDownEvent, Pixels, Point,
    Render, TestAppContext, VisualTestContext, Window, div,
};

#[derive(Clone, Copy, Debug)]
enum FixtureKind {
    Button(ButtonStyle),
    BoundedButton,
    Row,
    PanelTab,
    Split,
    PaintedRow,
    Menu,
    AppMenu,
    Canvas(MouseButton),
}

struct Fixture {
    theme: AppTheme,
    kind: FixtureKind,
    state: InteractionState,
    explicit_focus: bool,
    before: FocusHandle,
    focus: FocusHandle,
    after: FocusHandle,
    clicks: usize,
    menu_clicks: usize,
    menu_open: bool,
    menu_disabled: bool,
    parent_keys: usize,
    source_clicks: usize,
}

impl Fixture {
    fn new(
        theme: AppTheme,
        kind: FixtureKind,
        explicit_focus: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        // As in the application: the focus ring follows the kit's modality.
        crate::focus_order::install(cx);
        Self {
            theme,
            kind,
            explicit_focus,
            state: InteractionState::default(),
            before: cx.focus_handle().tab_index(0).tab_stop(true),
            focus: cx.focus_handle(),
            after: cx.focus_handle().tab_index(0).tab_stop(true),
            clicks: 0,
            menu_clicks: 0,
            menu_open: false,
            menu_disabled: false,
            parent_keys: 0,
            source_clicks: 0,
        }
    }

    fn button(&self) -> Button {
        let mut button = Button::new("subject", "Action")
            .disabled_when(self.state.disabled, "Open a repository first.")
            .selected(self.state.selected.is_some())
            .open(self.state.open)
            .busy(self.state.busy);
        if let FixtureKind::Button(style) = self.kind {
            button = button.style(style);
        }
        if self.explicit_focus {
            button = button.focus_handle(self.focus.clone());
        }
        button
    }
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let subject = match self.kind {
            FixtureKind::Canvas(button) => {
                let view = cx.entity();
                div()
                    .id("subject")
                    .debug_selector(|| "subject".into())
                    .w(px(100.0))
                    .h(px(28.0))
                    .child(
                        gpui::canvas(
                            |bounds, window, _| {
                                window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                            },
                            move |_, hitbox, window, _| {
                                let view = view.clone();
                                crate::click::on_canvas_click(
                                    window,
                                    "subject".into(),
                                    &hitbox,
                                    button,
                                    true,
                                    move |_, _, app| {
                                        view.update(app, |this, _| this.clicks += 1);
                                    },
                                );
                            },
                        )
                        .size_full(),
                    )
                    .into_any_element()
            }
            FixtureKind::PaintedRow => {
                let paint = crate::interaction_paint::InteractionPaint::new(
                    InteractionStyle::new(theme).on_surface(theme.colors.surface.chrome),
                    self.state,
                );
                paint
                    .apply(
                        div()
                            .id("subject")
                            .debug_selector(|| "subject".to_string())
                            .w(px(100.0))
                            .h(px(28.0))
                            .flex(),
                    )
                    .child(
                        div()
                            .id("painted_mask")
                            .debug_selector(|| "painted_mask".to_string())
                            .w(px(12.0))
                            .h_full()
                            .child(
                                gpui::canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        window.paint_quad(gpui::PaintQuad::new(bounds).background(
                                            paint.background(theme.colors.surface.chrome, window),
                                        ));
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    .child("Row label")
                    .into_any_element()
            }
            FixtureKind::Menu => {
                crate::menu::menu_item("subject", theme, 100, false, self.state.disabled)
                    .debug_selector(|| "subject".to_string())
                    .w(px(100.0))
                    .child("Menu action")
                    .on_menu_activate(
                        self.state.disabled,
                        cx.listener(|this, _, _, _| this.clicks += 1),
                    )
                    .into_any_element()
            }
            FixtureKind::AppMenu => crate::components::ContextMenuEntry::new(
                "subject",
                crate::components::ContextMenuText::new("Menu action"),
            )
            .disabled_reason(self.state.disabled.then_some("Open a repository first."))
            .on_select(theme, 100, cx, |this, _, _, _| this.clicks += 1)
            .debug_selector(|| "subject".to_string())
            .w(px(100.0))
            .into_any_element(),
            FixtureKind::Button(_) => self
                .button()
                .on_click(theme, cx, |this, _, _, _| this.clicks += 1)
                .into_any_element(),
            FixtureKind::BoundedButton => self
                .button()
                .on_click_with_bounds(theme, cx, |this, _, bounds, _, _| {
                    assert!(bounds.size.width > px(0.0));
                    this.clicks += 1;
                })
                .into_any_element(),
            FixtureKind::Row => div()
                .id("subject")
                .debug_selector(|| "subject".to_string())
                .w(px(100.0))
                .h(px(28.0))
                .track_focus(&self.focus)
                .interactive_row(
                    InteractiveRowStyle::new(theme, theme.colors.surface.chrome),
                    self.state,
                )
                .child("Row")
                .on_activate(
                    false,
                    ControlActivation::Composite,
                    cx.listener(|this, _, _, _| this.clicks += 1),
                )
                .into_any_element(),
            FixtureKind::PanelTab => {
                let close = on_nested_control_click(
                    panel_tab_close("close", theme, 100, theme.colors.foreground.secondary),
                    cx,
                    |this, _, _, _| this.menu_clicks += 1,
                );
                panel_tab(
                    "subject",
                    theme,
                    100,
                    "icons/terminal.svg",
                    "Tab",
                    self.state.selected.is_some(),
                )
                .track_focus(&self.focus)
                .child(close)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.clicks += 1),
                )
                .into_any_element()
            }
            FixtureKind::Split => SplitButton::action_menu(
                self.button(),
                Button::new("menu", "v")
                    .open(self.menu_open)
                    .disabled_when(self.menu_disabled, "There are no other actions."),
                theme,
                cx,
                |this, _, _, _| this.clicks += 1,
                |this, _, _, _, cx| {
                    this.menu_clicks += 1;
                    this.menu_open = true;
                    cx.notify();
                },
            )
            .render(theme, 100)
            .into_any_element(),
        };
        div()
            .tab_group()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, _| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    this.parent_keys += 1;
                }
            }))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, _| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    this.parent_keys += 1;
                }
            }))
            .w(px(300.0))
            .h(px(220.0))
            .bg(theme.colors.surface.chrome)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .p(px(12.0))
            .child(
                div()
                    .id("before")
                    .debug_selector(|| "before".to_string())
                    .on_activate(
                        false,
                        ControlActivation::ManagedFocus,
                        cx.listener(|this, _, _, _| this.source_clicks += 1),
                    )
                    .tab_index(0)
                    .track_focus(&self.before)
                    .child("Before"),
            )
            .child(subject)
            .child(
                div()
                    .id("after")
                    .tab_index(0)
                    .track_focus(&self.after)
                    .child("After"),
            )
    }
}

fn themes() -> [AppTheme; 2] {
    [
        AppTheme::from_key(crate::theme::DEFAULT_DARK_THEME_KEY).unwrap(),
        AppTheme::gitcomet_light(),
    ]
}

fn redraw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    crate::test_support::refresh_and_draw(cx);
}

fn leave(cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(point(px(280.0), px(200.0)), None, Modifiers::default());
    redraw(cx);
}

fn mouse_down(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    button: MouseButton,
    first_mouse: bool,
) {
    // GPUI's simulate_mouse_down and simulate_click always set first_mouse to false.
    cx.simulate_event(MouseDownEvent {
        position,
        button,
        click_count: 1,
        first_mouse,
        ..Default::default()
    });
}

#[gpui::test]
fn focusing_click_activates_controls_and_canvas_once(cx: &mut TestAppContext) {
    for (kind, button) in [
        (FixtureKind::Button(ButtonStyle::Subtle), MouseButton::Left),
        (FixtureKind::BoundedButton, MouseButton::Left),
        (FixtureKind::Row, MouseButton::Left),
        (FixtureKind::Split, MouseButton::Left),
        (FixtureKind::Menu, MouseButton::Left),
        (FixtureKind::Menu, MouseButton::Right),
        (FixtureKind::AppMenu, MouseButton::Left),
        (FixtureKind::AppMenu, MouseButton::Right),
        (FixtureKind::Canvas(MouseButton::Left), MouseButton::Left),
        (FixtureKind::Canvas(MouseButton::Right), MouseButton::Right),
    ] {
        let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(themes()[0], kind, false, cx));
        redraw(cx);
        let target = cx.debug_bounds("subject").unwrap().center();
        let outside = point(px(280.0), px(200.0));
        let other_button = if button == MouseButton::Left {
            MouseButton::Right
        } else {
            MouseButton::Left
        };

        for (from, to, release_button) in [
            (target, outside, button),
            (outside, target, button),
            (target, target, other_button),
        ] {
            cx.simulate_mouse_move(from, None, Modifiers::default());
            mouse_down(cx, from, button, true);
            redraw(cx);
            cx.simulate_mouse_move(to, Some(button), Modifiers::default());
            cx.simulate_mouse_up(to, release_button, Modifiers::default());
            cx.simulate_mouse_up(target, button, Modifiers::default());
            cx.update(|_, app| assert_eq!(view.read(app).clicks, 0, "{kind:?}: cancelled click"));
        }

        // Wayland and macOS mark the focusing press; the next press is ordinary.
        for (count, first_mouse) in [true, false].into_iter().enumerate() {
            cx.simulate_mouse_move(target, None, Modifiers::default());
            mouse_down(cx, target, button, first_mouse);
            redraw(cx);
            cx.update(|_, app| assert_eq!(view.read(app).clicks, count, "{kind:?}: press"));
            cx.simulate_mouse_up(target, button, Modifiers::default());
            cx.update(|_, app| {
                assert_eq!(
                    view.read(app).clicks,
                    count + 1,
                    "{kind:?}: completed click"
                );
            });
            cx.simulate_mouse_up(target, button, Modifiers::default());
            cx.update(|_, app| {
                assert_eq!(
                    view.read(app).clicks,
                    count + 1,
                    "{kind:?}: duplicate release"
                );
            });
        }
    }
}

#[test]
fn focusing_click_activates_text_subtarget_once() {
    let mut click = crate::click::SubtargetClick::default();
    let up = gpui::MouseUpEvent {
        button: MouseButton::Left,
        click_count: 1,
        ..Default::default()
    };
    for first_mouse in [true, false] {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            click_count: 1,
            first_mouse,
            ..Default::default()
        };
        click.press(Some("link"), &down);
        let Some(gpui::ClickEvent::Mouse(event)) = click.release(Some(&"link"), &up) else {
            panic!("a completed text-link click must activate, including the focusing click");
        };
        assert_eq!(event.down.first_mouse, first_mouse);
        assert!(click.release(Some(&"link"), &up).is_none());

        click.press(Some("link"), &down);
        assert!(click.release(Some(&"another link"), &up).is_none());
        assert!(click.release(Some(&"link"), &up).is_none());

        click.press(Some("link"), &down);
        assert!(
            click
                .release(
                    Some(&"link"),
                    &gpui::MouseUpEvent {
                        button: MouseButton::Right,
                        ..up.clone()
                    },
                )
                .is_none()
        );
        assert!(click.release(Some(&"link"), &up).is_none());

        click.press(Some("link"), &down);
        click.moved(&gpui::MouseMoveEvent {
            position: point(px(10.0), px(0.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
        assert!(click.release(Some(&"link"), &up).is_none());
    }
}

#[gpui::test]
fn mouse_focus_does_not_latch_control_backgrounds(cx: &mut TestAppContext) {
    for theme in themes() {
        for kind in [
            FixtureKind::Button(ButtonStyle::Filled),
            FixtureKind::Button(ButtonStyle::Outlined),
            FixtureKind::Button(ButtonStyle::Solid),
            FixtureKind::Button(ButtonStyle::Subtle),
            FixtureKind::Button(ButtonStyle::Transparent),
            FixtureKind::Button(ButtonStyle::Danger),
            FixtureKind::BoundedButton,
            FixtureKind::Row,
            FixtureKind::PanelTab,
            FixtureKind::Split,
        ] {
            let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(theme, kind, true, cx));
            leave(cx);
            let resting = paint(cx, "subject");
            let bounds = cx.debug_bounds("subject").unwrap();
            cx.simulate_click(bounds.center(), Modifiers::default());
            leave(cx);
            cx.update(|window, app| assert!(view.read(app).focus.is_focused(window)));
            assert_eq!(
                paint(cx, "subject"),
                resting,
                "mouse focus must not paint a persistent fill"
            );
            // Escape changes input modality without changing the control's
            // semantic state. Only buttons fill under keyboard focus: on a
            // row or tab a fill would read as selection.
            cx.simulate_keystrokes("escape");
            redraw(cx);
            if matches!(kind, FixtureKind::Row | FixtureKind::PanelTab) {
                assert_eq!(
                    paint(cx, "subject"),
                    resting,
                    "keyboard focus must not replace the fill"
                );
            }
            cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(
                point(px(280.0), px(200.0)),
                Some(MouseButton::Left),
                Modifiers::default(),
            );
            cx.simulate_mouse_up(
                point(px(280.0), px(200.0)),
                MouseButton::Left,
                Modifiers::default(),
            );
            redraw(cx);
            assert_eq!(
                paint(cx, "subject"),
                resting,
                "cancelled press must release its styling"
            );
        }
    }
}

const BUTTON_STYLES: [ButtonStyle; 6] = [
    ButtonStyle::Filled,
    ButtonStyle::Outlined,
    ButtonStyle::Solid,
    ButtonStyle::Subtle,
    ButtonStyle::Transparent,
    ButtonStyle::Danger,
];

/// Focus the subject the way Tab would: focused, with the keyboard as the
/// last input.
fn keyboard_focus(view: &gpui::Entity<Fixture>, cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        let focus = view.read(app).focus.clone();
        window.focus(&focus, app);
    });
    cx.simulate_keystrokes("escape");
    redraw(cx);
}

fn painted_fill(quads: &[(gpui::Background, gpui::Background)]) -> Option<Rgba> {
    quads
        .iter()
        .filter_map(|(fill, _)| solid_color(fill))
        .find(|fill| fill.alpha > 0.0)
}

fn painted_border(quads: &[(gpui::Background, gpui::Background)]) -> Option<Rgba> {
    quads
        .iter()
        .filter_map(|(_, border)| solid_color(border))
        .find(|border| border.alpha > 0.0)
}

#[test]
fn the_focus_ring_is_two_pixels_inset_and_yields_its_fill_to_semantic_state() {
    for theme in themes() {
        let tint = theme.colors.interaction.focus_background;
        let style = InteractionStyle::new(theme).focus(StyleRefinement::default().bg(tint));
        let idle = style.focus_refinement(InteractionState::default());
        let ring = idle.box_shadow.clone().unwrap();
        assert_eq!(ring.len(), 1);
        assert!(ring[0].inset);
        assert_eq!(ring[0].spread_radius, px(2.0));
        assert_eq!(ring[0].blur_radius, px(0.0));
        assert_eq!(ring[0].offset, point(px(0.0), px(0.0)));
        assert_eq!(ring[0].color, theme.colors.interaction.focus_ring.into());
        assert!(idle.background.is_some());

        let selected = theme.colors.interaction.selected_background;
        for state in [
            InteractionState::default().selected(true, selected),
            InteractionState::default().open(true),
            InteractionState::default().busy(true),
        ] {
            let focus = style.focus_refinement(state);
            assert!(focus.background.is_none(), "{state:?}");
            assert_eq!(focus.box_shadow, idle.box_shadow, "{state:?}");
        }
    }
}

// GPUI paints a border after its element's inset shadows, so a border left in
// place covers the ring's outer pixel: all of a one-pixel ring.
#[gpui::test]
fn keyboard_focus_swaps_a_buttons_border_for_the_ring(cx: &mut TestAppContext) {
    for theme in themes() {
        for style in BUTTON_STYLES {
            let (view, cx) = cx
                .add_window_view(|_, cx| Fixture::new(theme, FixtureKind::Button(style), true, cx));
            leave(cx);
            keyboard_focus(&view, cx);
            assert_eq!(
                painted_border(&paint(cx, "subject")),
                None,
                "{style:?}: a painted border hides the focus ring"
            );
        }
    }
}

#[gpui::test]
fn keyboard_focus_fills_a_button_as_hover_does(cx: &mut TestAppContext) {
    for theme in themes() {
        for style in BUTTON_STYLES {
            let (view, cx) = cx
                .add_window_view(|_, cx| Fixture::new(theme, FixtureKind::Button(style), true, cx));
            leave(cx);
            let resting = painted_fill(&paint(cx, "subject"));
            let bounds = cx.debug_bounds("subject").unwrap();
            cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
            redraw(cx);
            let hovered = painted_fill(&paint(cx, "subject"));
            assert_ne!(hovered, resting, "{style:?}");
            leave(cx);
            keyboard_focus(&view, cx);
            assert_eq!(painted_fill(&paint(cx, "subject")), hovered, "{style:?}");
        }
    }
}

// GPUI's own keyboard modality ends when the pointer merely moves.
#[gpui::test]
fn keyboard_focus_outlasts_pointer_moves_and_ends_with_a_press(cx: &mut TestAppContext) {
    for theme in themes() {
        for style in BUTTON_STYLES {
            let (view, cx) = cx
                .add_window_view(|_, cx| Fixture::new(theme, FixtureKind::Button(style), true, cx));
            leave(cx);
            let resting = paint(cx, "subject");
            keyboard_focus(&view, cx);
            let focused = paint(cx, "subject");
            assert_ne!(focused, resting, "{style:?}");

            cx.simulate_mouse_move(point(px(260.0), px(180.0)), None, Modifiers::default());
            redraw(cx);
            assert_eq!(
                paint(cx, "subject"),
                focused,
                "{style:?}: a pointer move must not end keyboard focus"
            );

            // A press beside the subject leaves it focused. No forced refresh:
            // the press itself has to redraw the window.
            let beside = point(px(280.0), px(200.0));
            cx.simulate_mouse_down(beside, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(beside, MouseButton::Left, Modifiers::default());
            cx.run_until_parked();
            cx.update(|window, app| assert!(view.read(app).focus.is_focused(window)));
            assert_eq!(
                paint(cx, "subject"),
                resting,
                "{style:?}: a pointer press ends keyboard focus"
            );
        }
    }
}

#[gpui::test]
fn disabled_buttons_share_activation_and_tab_policy(cx: &mut TestAppContext) {
    for explicit in [false, true] {
        for kind in [
            FixtureKind::Button(ButtonStyle::Subtle),
            FixtureKind::BoundedButton,
        ] {
            let (view, cx) =
                cx.add_window_view(|_, cx| Fixture::new(themes()[0], kind, explicit, cx));
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.state = view.state.disabled(true);
                    cx.notify();
                })
            });
            leave(cx);
            let resting = paint(cx, "subject");
            let bounds = cx.debug_bounds("subject").unwrap();
            cx.simulate_click(bounds.center(), Modifiers::default());
            mouse_down(cx, bounds.center(), MouseButton::Left, true);
            cx.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::default());
            leave(cx);
            assert_eq!(paint(cx, "subject"), resting);
            cx.update(|window, app| {
                assert_eq!(view.read(app).clicks, 0);
                let before = view.read(app).before.clone();
                window.focus(&before, app);
                window.focus_next(app);
                assert!(
                    view.read(app).after.is_focused(window),
                    "disabled subject must be skipped by Tab"
                );
            });
        }
    }
}

#[gpui::test]
fn disabling_either_split_segment_leaves_the_other_active(cx: &mut TestAppContext) {
    for (action_disabled, menu_disabled) in [(true, false), (false, true), (true, true)] {
        let (view, cx) = cx.add_window_view(|_, cx| {
            let mut view = Fixture::new(themes()[0], FixtureKind::Split, false, cx);
            view.state = view.state.disabled(action_disabled);
            view.menu_disabled = menu_disabled;
            view
        });
        redraw(cx);
        for id in ["subject", "menu"] {
            let position = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(position, Modifiers::default());
        }
        cx.update(|_, app| {
            assert_eq!(view.read(app).clicks, usize::from(!action_disabled));
            assert_eq!(view.read(app).menu_clicks, usize::from(!menu_disabled));
        });
    }
}

#[gpui::test]
fn split_segments_track_open_and_busy_independently(cx: &mut TestAppContext) {
    for theme in themes() {
        let (view, cx) =
            cx.add_window_view(|_, cx| Fixture::new(theme, FixtureKind::Split, true, cx));
        leave(cx);
        let main_rest = paint(cx, "subject");
        let menu_rest = paint(cx, "menu");
        let menu = cx.debug_bounds("menu").unwrap();
        cx.simulate_click(menu.center(), Modifiers::default());
        leave(cx);
        assert_ne!(paint(cx, "menu"), menu_rest);
        assert_eq!(paint(cx, "subject"), main_rest);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.menu_open = false;
                cx.notify();
            })
        });
        leave(cx);
        assert_eq!(paint(cx, "menu"), menu_rest);
        for in_flight in [2, 1, 0] {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.state = view.state.busy(in_flight > 0);
                    cx.notify();
                })
            });
            redraw(cx);
            assert_eq!(paint(cx, "subject") == main_rest, in_flight == 0);
            assert_eq!(paint(cx, "menu"), menu_rest);
        }
        cx.update(|_, app| {
            assert_eq!(view.read(app).clicks, 0);
            assert_eq!(view.read(app).menu_clicks, 1);
        });
    }
}

#[test]
fn dimmed_disabled_controls_dim_their_fill_without_element_opacity() {
    for theme in themes() {
        let selected = theme.colors.interaction.selected_background;
        let state = InteractionState::default()
            .selected(true, selected)
            .disabled(true);
        let mut dimmed = InteractionStyle::new(theme)
            .dim_when_disabled(true)
            .apply(div().id("dimmed"), state);
        let mut plain = InteractionStyle::new(theme).apply(div().id("plain"), state);

        assert_eq!(dimmed.style().opacity, None);
        assert_eq!(plain.style().opacity, None);
        assert_color_close(
            solid_background(&mut dimmed),
            Some(theme.disabled_color(selected)),
        );
        assert_color_close(solid_background(&mut plain), Some(selected));
        if !theme.is_dark {
            let outline = dimmed.style().box_shadow.clone().unwrap()[0].color;
            assert_color_close(
                solid_color(&outline),
                Some(theme.disabled_color(theme.colors.interaction.selected_indicator)),
            );
        }
    }
}

#[test]
fn interaction_colour_dims_only_disabled_states_of_a_dimming_style() {
    let theme = themes()[0];
    let color = gpui::rgb(0x3388cc);
    let disabled = InteractionState::default().disabled(true);
    let dimmed = InteractionStyle::new(theme).dim_when_disabled(true);

    assert_eq!(dimmed.color(color, disabled), theme.disabled_color(color));
    assert_eq!(dimmed.color(color, InteractionState::default()), color);
    assert_eq!(InteractionStyle::new(theme).color(color, disabled), color);
}

#[test]
fn semantic_state_can_be_cleared_without_losing_selection_under_an_open_menu() {
    let theme = themes()[0];
    let style = InteractionStyle::accent(theme);
    let selected = gpui::rgb(0x123456);
    let state = InteractionState::default()
        .selected(true, selected)
        .open(true);
    assert_eq!(
        style.persistent_fill(state),
        Some(control_open_background(theme))
    );
    assert_eq!(style.persistent_fill(state.open(false)), Some(selected));
    assert_eq!(
        style.persistent_fill(
            state
                .open(false)
                .selected(false, selected)
                .busy(true)
                .busy(false)
        ),
        None
    );
}

#[gpui::test]
fn selected_controls_keep_their_fill_through_pointer_and_keyboard_focus(cx: &mut TestAppContext) {
    for theme in themes() {
        for kind in [
            FixtureKind::Button(ButtonStyle::Subtle),
            FixtureKind::Row,
            FixtureKind::PanelTab,
        ] {
            let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(theme, kind, true, cx));
            leave(cx);
            let resting = paint(cx, "subject");
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.state = view
                        .state
                        .selected(true, theme.colors.interaction.selected_background);
                    cx.notify();
                })
            });
            redraw(cx);
            let selected = paint(cx, "subject");
            assert_ne!(selected, resting);
            let bounds = cx.debug_bounds("subject").unwrap();
            cx.simulate_click(
                point(bounds.left() + px(4.0), bounds.center().y),
                Modifiers::default(),
            );
            redraw(cx);
            assert_eq!(paint(cx, "subject"), selected);
            leave(cx);
            cx.simulate_keystrokes("escape");
            redraw(cx);
            assert_eq!(paint(cx, "subject"), selected);
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.state = InteractionState::default();
                    cx.notify();
                })
            });
            // The subject still has keyboard focus, and a button's focus fill
            // is no longer outranked. A pointer press ends it.
            let beside = point(px(280.0), px(200.0));
            cx.simulate_mouse_down(beside, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(beside, MouseButton::Left, Modifiers::default());
            redraw(cx);
            assert_eq!(paint(cx, "subject"), resting);
        }
    }
}

#[gpui::test]
fn nested_close_consumes_its_press_without_selecting_the_tab(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| Fixture::new(themes()[0], FixtureKind::PanelTab, true, cx));
    redraw(cx);
    let position = cx.debug_bounds("close").unwrap().center();
    cx.simulate_click(position, Modifiers::default());
    cx.update(|_, app| {
        assert_eq!(view.read(app).menu_clicks, 1);
        assert_eq!(
            view.read(app).clicks,
            0,
            "closing a tab must not select it too"
        );
    });
}

#[gpui::test]
fn nested_actions_cancel_on_release_outside_and_support_keyboard(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| Fixture::new(themes()[0], FixtureKind::PanelTab, false, cx));
    redraw(cx);
    let position = cx.debug_bounds("close").unwrap().center();
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
    cx.update(|_, app| assert_eq!(view.read(app).menu_clicks, 0));
    let outside = point(px(280.0), px(200.0));
    cx.simulate_mouse_move(outside, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    redraw(cx);
    cx.update(|_, app| {
        assert_eq!(view.read(app).clicks, 0);
        assert_eq!(view.read(app).menu_clicks, 0);
    });
    // Nested pointer actions preserve the surrounding editor/list focus.
    // Keyboard navigation can explicitly reach the close action inside a tab.
    cx.update(|window, app| {
        let focus = view.read(app).focus.clone();
        window.focus(&focus, app);
        window.focus_next(app);
    });
    redraw(cx);
    cx.simulate_keystrokes("space");
    cx.update(|window, app| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").unwrap(),
            }),
            app,
        );
    });
    redraw(cx);
    cx.update(|_, app| {
        assert_eq!(view.read(app).menu_clicks, 1);
        assert_eq!(view.read(app).clicks, 0);
    });
}

#[gpui::test]
fn focused_actions_consume_activation_keys_before_parent_shortcuts(cx: &mut TestAppContext) {
    for kind in [
        FixtureKind::PanelTab,
        FixtureKind::Button(ButtonStyle::Subtle),
    ] {
        for key in ["space", "enter"] {
            let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(themes()[0], kind, false, cx));
            redraw(cx);
            cx.update(|window, app| {
                let before = view.read(app).before.clone();
                window.focus(&before, app);
                window.focus_next(app);
            });
            redraw(cx);
            cx.simulate_keystrokes(key);
            cx.update(|_, app| {
                assert_eq!(
                    view.read(app).parent_keys,
                    0,
                    "activation key-down reached the parent"
                );
                assert_eq!(view.read(app).clicks + view.read(app).menu_clicks, 0);
            });
            cx.update(|window, app| {
                window.dispatch_event(
                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                        keystroke: gpui::Keystroke::parse(key).unwrap(),
                    }),
                    app,
                );
            });
            cx.update(|_, app| {
                assert_eq!(
                    view.read(app).parent_keys,
                    0,
                    "activation key-up reached the parent"
                );
                assert_eq!(view.read(app).clicks + view.read(app).menu_clicks, 1);
            });
        }
    }
}

#[gpui::test]
fn menu_activation_requires_a_completed_click_on_the_same_entry(cx: &mut TestAppContext) {
    for kind in [FixtureKind::Menu, FixtureKind::AppMenu] {
        let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(themes()[0], kind, false, cx));
        redraw(cx);
        let target = cx.debug_bounds("subject").unwrap().center();
        for button in [MouseButton::Left, MouseButton::Right] {
            cx.simulate_mouse_down(point(px(280.0), px(200.0)), button, Modifiers::default());
            cx.simulate_mouse_move(target, Some(button), Modifiers::default());
            cx.simulate_mouse_up(target, button, Modifiers::default());
            cx.update(|_, app| assert_eq!(view.read(app).clicks, 0));
        }
        for button in [MouseButton::Left, MouseButton::Right] {
            cx.simulate_mouse_down(target, button, Modifiers::default());
            redraw(cx);
            cx.simulate_mouse_up(target, button, Modifiers::default());
        }
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                assert_eq!(view.clicks, 2);
                view.state = view.state.disabled(true);
                cx.notify();
            })
        });
        redraw(cx);
        cx.simulate_click(target, Modifiers::default());
        cx.simulate_mouse_up(target, MouseButton::Right, Modifiers::default());
        cx.update(|_, app| assert_eq!(view.read(app).clicks, 2));
    }
}

#[gpui::test]
fn canvas_decorations_follow_the_whole_row_through_hover_press_and_rerender(
    cx: &mut TestAppContext,
) {
    use palette::IntoColor;
    fn assert_matching_fill(cx: &mut VisualTestContext) {
        let row: gpui::Rgba = paint(cx, "subject")[0].0.as_solid().unwrap().into_color();
        let mask: gpui::Rgba = paint(cx, "painted_mask")[0]
            .0
            .as_solid()
            .unwrap()
            .into_color();
        for (a, b) in [
            (row.red, mask.red),
            (row.green, mask.green),
            (row.blue, mask.blue),
            (row.alpha, mask.alpha),
        ] {
            assert!(
                (a - b).abs() < 0.00001,
                "canvas must match the row: {row:?} vs {mask:?}"
            );
        }
    }
    for theme in themes() {
        let (view, cx) =
            cx.add_window_view(|_, cx| Fixture::new(theme, FixtureKind::PaintedRow, false, cx));
        for state in [
            InteractionState::default(),
            InteractionState::default().selected(true, gpui::rgb(0x345678)),
            InteractionState::default().open(true),
            InteractionState::default().disabled(true),
        ] {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.state = state;
                    cx.notify();
                })
            });
            leave(cx);
            assert_matching_fill(cx);
            let bounds = cx.debug_bounds("subject").unwrap();
            // The pointer is over the label, outside the narrow painted mask.
            let label = point(bounds.right() - px(4.0), bounds.center().y);
            cx.simulate_mouse_move(label, None, Modifiers::default());
            redraw(cx);
            assert_matching_fill(cx);
            cx.simulate_mouse_down(label, MouseButton::Left, Modifiers::default());
            cx.update(|_, app| view.update(app, |_, cx| cx.notify()));
            redraw(cx);
            assert_matching_fill(cx);
            let outside = point(px(280.0), px(200.0));
            cx.simulate_mouse_move(outside, Some(MouseButton::Left), Modifiers::default());
            redraw(cx);
            assert_matching_fill(cx);
            cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
            redraw(cx);
            assert_matching_fill(cx);
        }
    }
}

#[gpui::test]
fn canvas_press_feedback_survives_secondary_button_movement(cx: &mut TestAppContext) {
    for button in [MouseButton::Right, MouseButton::Middle] {
        let (_view, cx) = cx
            .add_window_view(|_, cx| Fixture::new(themes()[0], FixtureKind::PaintedRow, false, cx));
        redraw(cx);
        let at = cx.debug_bounds("subject").unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        redraw(cx);
        let hovered = paint(cx, "painted_mask");
        cx.simulate_mouse_down(at, button, Modifiers::default());
        redraw(cx);
        let pressed = paint(cx, "painted_mask");
        assert_ne!(
            pressed, hovered,
            "a held button must paint pressed feedback"
        );

        let moved = at + point(px(1.0), px(1.0));
        cx.simulate_mouse_move(moved, Some(button), Modifiers::default());
        redraw(cx);
        assert_eq!(paint(cx, "painted_mask"), pressed, "{button:?}: movement");
        cx.simulate_mouse_up(moved, button, Modifiers::default());
        redraw(cx);
        assert_eq!(
            paint(cx, "painted_mask"),
            hovered,
            "release clears feedback"
        );

        cx.simulate_mouse_down(at, button, Modifiers::default());
        cx.simulate_mouse_move(moved, None, Modifiers::default());
        redraw(cx);
        assert_eq!(
            paint(cx, "painted_mask"),
            hovered,
            "a move with no button held clears stranded feedback"
        );
    }
}

#[test]
fn discrete_control_styles_and_activation_are_owned_by_the_interaction_kit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let violations = crate::test_support::source_guards::discrete_control_violations(
        &root,
        &crate::test_support::source_guards::DiscreteControlAllowlist {
            // Editing focus is intentionally different from a discrete action.
            custom_styling: &["interaction.rs", "text_input/render.rs"],
            // The title bar's window drag and the frame's resize band are
            // gestures; its window controls use on_activate.
            release_gestures: &["text_input/render.rs", "window_chrome/title_bar.rs"],
            primary_press: &[
                "text_input/clipboard.rs",
                "text_input/render.rs",
                "window_chrome/title_bar.rs",
            ],
            context_press: &["text_input/clipboard.rs", "text_input/render.rs"],
        },
    );
    assert!(
        violations.is_empty(),
        "Use the shared interaction APIs for discrete controls: {violations:?}"
    );
}

#[test]
fn kit_sources_use_colour_alpha_instead_of_element_opacity() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert_eq!(
        crate::test_support::source_guards::opacity_uses(&root),
        Vec::<(String, usize)>::new(),
        "{}",
        crate::test_support::source_guards::ELEMENT_OPACITY_HINT
    );
}

#[gpui::test]
fn controls_never_transfer_clicks_to_another_element(cx: &mut TestAppContext) {
    for kind in [
        FixtureKind::Button(ButtonStyle::Subtle),
        FixtureKind::BoundedButton,
        FixtureKind::Row,
        FixtureKind::Menu,
        FixtureKind::AppMenu,
        FixtureKind::Split,
    ] {
        let (view, cx) = cx.add_window_view(|_, cx| Fixture::new(themes()[0], kind, false, cx));
        redraw(cx);
        let a = cx.debug_bounds("before").unwrap().center();
        let b = cx.debug_bounds("subject").unwrap().center();
        let outside = point(px(280.0), px(200.0));
        for (from, to) in [(a, b), (b, a), (b, outside), (outside, b)] {
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
            redraw(cx);
            cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
            redraw(cx);
            cx.update(|_, app| {
                assert_eq!(
                    view.read(app).clicks
                        + view.read(app).source_clicks
                        + view.read(app).menu_clicks,
                    0
                )
            });
        }
        cx.simulate_mouse_down(b, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(b, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::default());
        cx.update(|_, app| assert_eq!(view.read(app).clicks, 0, "mismatched buttons must cancel"));
        cx.simulate_click(b, Modifiers::default());
        cx.update(|_, app| {
            assert_eq!(
                view.read(app).clicks,
                1,
                "a completed click must still activate once"
            )
        });
    }
}

#[gpui::test]
fn split_button_segments_cannot_complete_each_others_press(cx: &mut TestAppContext) {
    let (view, cx) =
        cx.add_window_view(|_, cx| Fixture::new(themes()[0], FixtureKind::Split, false, cx));
    redraw(cx);
    let action = cx.debug_bounds("subject").unwrap().center();
    let menu = cx.debug_bounds("menu").unwrap().center();
    for (from, to) in [(action, menu), (menu, action)] {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    }
    cx.update(|_, app| {
        assert_eq!(view.read(app).clicks, 0);
        assert_eq!(view.read(app).menu_clicks, 0);
    });
}

#[gpui::test]
fn disabling_a_pressed_button_cancels_the_pending_action(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        Fixture::new(
            themes()[0],
            FixtureKind::Button(ButtonStyle::Subtle),
            false,
            cx,
        )
    });
    redraw(cx);
    let position = cx.debug_bounds("subject").unwrap().center();
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.state = this.state.disabled(true);
            cx.notify();
        })
    });
    redraw(cx);
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    cx.update(|_, app| assert_eq!(view.read(app).clicks, 0));
}

#[gpui::test]
fn keyboard_activation_cancels_after_focus_changes_and_keeps_modified_shortcuts(
    cx: &mut TestAppContext,
) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        Fixture::new(
            themes()[0],
            FixtureKind::Button(ButtonStyle::Subtle),
            true,
            cx,
        )
    });
    cx.update(|window, app| {
        let focus = view.read(app).focus.clone();
        window.focus(&focus, app);
    });
    redraw(cx);
    cx.simulate_keystrokes("space");
    cx.update(|window, app| {
        let after = view.read(app).after.clone();
        let focus = view.read(app).focus.clone();
        window.focus(&after, app);
        window.focus(&focus, app);
    });
    redraw(cx);
    cx.update(|window, app| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").unwrap(),
            }),
            app,
        )
    });
    cx.update(|_, app| assert_eq!(view.read(app).clicks, 0));
    cx.simulate_keystrokes("ctrl-enter");
    cx.update(|window, app| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("ctrl-enter").unwrap(),
            }),
            app,
        )
    });
    cx.update(|_, app| {
        assert_eq!(view.read(app).clicks, 0);
        assert_eq!(
            view.read(app).parent_keys,
            2,
            "modified activation keys retain their shortcut routing"
        );
    });
}

#[gpui::test]
fn repeated_local_ids_do_not_transfer_nested_click_ownership(cx: &mut TestAppContext) {
    use crate::click::PointerClickExt as _;

    struct NestedFixture {
        parent_clicks: usize,
        child_clicks: usize,
    }
    impl Render for NestedFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("same_id")
                .debug_selector(|| "parent".into())
                .size(px(160.0))
                .p(px(10.0))
                .on_activate(
                    false,
                    ControlActivation::Composite,
                    cx.listener(|this, _, _, _| this.parent_clicks += 1),
                )
                .on_pointer_click(
                    MouseButton::Right,
                    cx.listener(|this, _, _, _| this.parent_clicks += 1),
                )
                .child(
                    div()
                        .id("same_id")
                        .debug_selector(|| "child".into())
                        .size(px(40.0))
                        .on_activate(
                            false,
                            ControlActivation::Action,
                            cx.listener(|this, _, _, _| this.child_clicks += 1),
                        )
                        .on_pointer_click(
                            MouseButton::Right,
                            cx.listener(|this, _, _, _| this.child_clicks += 1),
                        ),
                )
        }
    }
    let (view, cx) = cx.add_window_view(|_, _| NestedFixture {
        parent_clicks: 0,
        child_clicks: 0,
    });
    redraw(cx);
    let child = cx.debug_bounds("child").unwrap().center();
    let parent = cx.debug_bounds("parent").unwrap().center();
    for button in [MouseButton::Left, MouseButton::Right] {
        for (from, to) in [(child, parent), (parent, child)] {
            cx.simulate_mouse_down(from, button, Modifiers::default());
            cx.update(|_, app| view.update(app, |_, cx| cx.notify()));
            redraw(cx);
            cx.simulate_mouse_move(to, Some(button), Modifiers::default());
            cx.simulate_mouse_up(to, button, Modifiers::default());
            cx.update(|_, app| {
                assert_eq!(view.read(app).parent_clicks, 0);
                assert_eq!(view.read(app).child_clicks, 0);
            });
        }
    }
    for button in [MouseButton::Left, MouseButton::Right] {
        for at in [child, parent] {
            cx.simulate_mouse_down(at, button, Modifiers::default());
            cx.simulate_mouse_up(at, button, Modifiers::default());
        }
    }
    cx.update(|_, app| {
        assert_eq!(view.read(app).parent_clicks, 2);
        assert_eq!(view.read(app).child_clicks, 2);
    });
}

#[gpui::test]
fn idle_pointer_moves_leave_the_press_state_alone(cx: &mut TestAppContext) {
    // Clearing the shared press state writes a new global and queues an
    // observer effect; with no press pending there is nothing to clear.
    let (view, cx) =
        cx.add_window_view(|_, cx| Fixture::new(themes()[0], FixtureKind::Row, false, cx));
    redraw(cx);
    let subject = cx.debug_bounds("subject").unwrap();

    crate::click::take_click_state_writes_for_tests();
    for step in 0..5 {
        cx.simulate_mouse_move(
            point(subject.left() + px(2.0 + step as f32), subject.center().y),
            None,
            Modifiers::default(),
        );
    }
    assert_eq!(
        crate::click::take_click_state_writes_for_tests(),
        0,
        "moving over a control with nothing pressed writes no press state"
    );

    cx.simulate_click(subject.center(), Modifiers::default());
    cx.update(|_, app| assert_eq!(view.read(app).clicks, 1, "a click still completes"));
}

fn mouse_click(button: MouseButton, click_count: usize) -> gpui::ClickEvent {
    gpui::ClickEvent::Mouse(gpui::MouseClickEvent {
        down: MouseDownEvent {
            button,
            position: Point::default(),
            modifiers: Modifiers::default(),
            click_count,
            first_mouse: false,
        },
        up: gpui::MouseUpEvent {
            button,
            position: Point::default(),
            modifiers: Modifiers::default(),
            click_count,
        },
    })
}

/// A triple click arrives as a second click and then a third. Only the second
/// is the double click, so its action cannot run twice.
#[test]
fn row_click_ignores_a_third_click() {
    let left = |click_count| RowClick::from_event(&mouse_click(MouseButton::Left, click_count));
    assert_eq!(left(1), Some(RowClick::Single));
    assert_eq!(left(2), Some(RowClick::Double));
    assert_eq!(left(3), None);
    assert_eq!(left(4), None);
}

#[test]
fn row_click_ignores_other_buttons_and_counts_the_keyboard_as_single() {
    assert_eq!(
        RowClick::from_event(&mouse_click(MouseButton::Right, 2)),
        None
    );
    let keyboard = gpui::ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: gpui::KeyboardButton::Enter,
        bounds: gpui::Bounds::default(),
    });
    assert_eq!(RowClick::from_event(&keyboard), Some(RowClick::Single));
}
