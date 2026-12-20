use super::super::controls::toolbar;
use super::super::onion::OPACITY_STEP;
use super::super::surface::span_mask;
use super::super::swipe::KEY_STEP;
use super::{inputs, source};
use crate::image_preview::{
    CompareMode, Group, ImageSamplingMode, Input, Preferences, SamplingChoice, Span, Zoom,
    overlay_viewport,
};
use gitcomet_ui_kit::test_support::redraw;
use gitcomet_ui_kit::theme::AppTheme;
use gpui::prelude::*;
use gpui::{Bounds, Entity, Modifiers, MouseButton, Window, div, point, px, size};

fn set_compare(compare: CompareMode, cx: &mut gpui::App) {
    Preferences {
        compare,
        ..Preferences::current(cx)
    }
    .set(cx);
}

#[test]
fn compare_mode_and_grid_choices_round_trip() {
    for mode in CompareMode::ALL {
        assert_eq!(CompareMode::parse(Some(mode.key())), mode);
    }
    assert_eq!(
        CompareMode::parse(Some("difference")),
        CompareMode::SideBySide
    );
    assert_eq!(CompareMode::parse(None), CompareMode::SideBySide);

    let prefs = Preferences::default();
    assert!(!prefs.transparency_grid, "the grid starts off");
    let swipe = SamplingChoice::Compare(CompareMode::Swipe).apply(prefs);
    assert_eq!(swipe.compare, CompareMode::Swipe);
    assert!(SamplingChoice::Compare(CompareMode::Swipe).selected(swipe));
    let grid = SamplingChoice::TransparencyGrid(true).apply(swipe);
    assert!(grid.transparency_grid);
    assert_eq!(grid.compare, CompareMode::Swipe, "choices keep the others");
    assert!(
        !grid.resamples(prefs),
        "layout and grid reuse the drawn tiles"
    );
    let pixels = SamplingChoice::Mode(ImageSamplingMode::Pixels).apply(grid);
    assert!(pixels.resamples(grid));
    assert!(
        SamplingChoice::TransparencyGrid(false)
            .disabled_reason(pixels)
            .is_none()
    );
}

#[gpui::test]
fn divider_stays_in_the_view_and_resets_for_another_file(cx: &mut gpui::TestAppContext) {
    let (a, b) = (source(64, 64), source(64, 64));
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.set_inputs("first".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.divider(), 0.5);
        group.set_divider(-0.3, cx);
        assert_eq!(group.divider(), 0.0);
        group.set_divider(1.7, cx);
        assert_eq!(group.divider(), 1.0);
        group.set_divider(f32::NAN, cx);
        assert_eq!(group.divider(), 0.5);
        group.set_divider(0.25, cx);
        group.set_inputs("first".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.divider(), 0.25, "a refresh keeps the divider");
        group.set_inputs("second".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.divider(), 0.5, "another file centers it");
    });
}

#[gpui::test]
fn swipe_needs_two_images_and_a_host_that_lays_it_out(cx: &mut gpui::TestAppContext) {
    let (a, b, c) = (source(64, 64), source(32, 32), source(16, 16));
    cx.update(|cx| set_compare(CompareMode::Swipe, cx));
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.set_inputs("two".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.overlay_pair(), None, "off until the host allows it");
        assert!(!group.swiping());
        group.allow_swipe(true, cx);
        assert_eq!(group.overlay_pair(), Some((0, 1)));
        assert!(group.swiping());

        let one = [
            Input::default(),
            Input {
                source: Some(b.clone()),
                ..Default::default()
            },
            Input::default(),
        ];
        group.set_inputs("added".into(), one, false, cx);
        assert_eq!(group.overlay_pair(), None, "an added image has one side");

        let three = [a.clone(), b.clone(), c.clone()].map(|source| Input {
            source: Some(source),
            ..Default::default()
        });
        group.set_inputs("conflict".into(), three, false, cx);
        assert_eq!(group.overlay_pair(), None, "swipe is for two images");
    });
    cx.update(|cx| set_compare(CompareMode::SideBySide, cx));
    group.update(cx, |group, cx| {
        group.set_inputs("two".into(), inputs(&a, &b), false, cx);
        assert!(group.overlay_pair().is_some());
        assert!(!group.swiping(), "side by side is the saved mode");
    });
}

#[gpui::test]
fn swipe_shares_one_camera_and_fits_the_larger_image(cx: &mut gpui::TestAppContext) {
    let (old, new) = (source(640, 480), source(800, 600));
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.allow_swipe(true, cx);
        group.set_inputs("sizes".into(), inputs(&old, &new), false, cx);
        group.toggle_linked(cx);
        assert!(!group.shares_camera(), "unlinked side by side");
    });
    cx.update(|cx| set_compare(CompareMode::Swipe, cx));
    group.update(cx, |group, cx| {
        assert!(!group.linked, "the saved link choice is kept");
        assert!(group.shares_camera(), "a swipe always shares one camera");
        for side in group.sides.iter_mut().take(2) {
            side.device_size = (400.0, 300.0);
        }
        group.zoom(Zoom::Fit, None, cx);
        let (a, b) = (group.sides[0].camera, group.sides[1].camera);
        assert_eq!(a.scale, 0.5, "Fit uses the larger image");
        assert_eq!((a.scale, a.center), (b.scale, b.center));
        assert_eq!(
            a.origin((400.0, 300.0)),
            b.origin((400.0, 300.0)),
            "both images start at the same top-left corner"
        );
        group.active = 1;
        group.zoom(Zoom::Scale(2.0), None, cx);
        assert_eq!(group.sides[0].camera.scale, 2.0, "zoom moves both");
    });
}

#[test]
fn swipe_spans_meet_on_a_device_pixel_without_a_gap() {
    let bounds = Bounds::new(point(px(10.3), px(4.0)), size(px(333.3), px(200.0)));
    for dpr in [1.0, 1.25, 1.5, 2.0] {
        for divider in [0.0, 0.37, 0.5, 0.913, 1.0] {
            let before = span_mask(bounds, Span::Before(divider), dpr);
            let after = span_mask(bounds, Span::After(divider), dpr);
            assert_eq!(before.left(), bounds.left());
            assert_eq!(after.right(), bounds.right());
            assert_eq!(before.right(), after.left(), "dpr {dpr} divider {divider}");
            if divider > 0.0 && divider < 1.0 {
                let device = f32::from(before.right()) * dpr;
                assert!((device - device.round()).abs() < 1e-3, "{device}");
            }
        }
    }
    assert_eq!(span_mask(bounds, Span::Full, 1.5), bounds);
}

#[gpui::test]
fn an_overlay_uses_the_new_view_size_for_both_sides_in_its_first_frame(
    cx: &mut gpui::TestAppContext,
) {
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.allow_swipe(true, cx);
        group.set_inputs(
            "grow".into(),
            inputs(&source(800, 200), &source(640, 200)),
            false,
            cx,
        );
        group.sides[0].device_size = (400., 300.);
        group.sides[1].device_size = (400., 300.);
        group.layout(0);
        assert_eq!(group.sides[0].camera.scale, 0.5);
    });
    cx.update(|cx| set_compare(CompareMode::Swipe, cx));
    group.update(cx, |group, _| {
        group.sides[1].device_size = (800., 300.);
        group.layout(1);
        for side in &group.sides[..2] {
            assert_eq!(side.camera.scale, 1.);
        }
    });
}

struct SwipeView {
    group: Entity<Group>,
}

impl Render for SwipeView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::gitcomet_dark();
        let content = overlay_viewport(self.group.clone(), theme, cx)
            .unwrap_or_else(|| div().id("side_by_side").size_full().into_any_element());
        div()
            .size(px(800.0))
            .flex()
            .flex_col()
            .child(toolbar(
                self.group.clone(),
                theme,
                cx,
                |_, _, _, _, _, _| {},
                |_, choice, _, cx| choice.apply(Preferences::current(cx)).set(cx),
            ))
            .child(div().flex_1().min_h(px(0.0)).child(content))
    }
}

fn swipe_window(
    cx: &mut gpui::TestAppContext,
    sides: usize,
    allow: bool,
) -> (Entity<Group>, &mut gpui::VisualTestContext) {
    let sources = [source(320, 240), source(400, 300)];
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.allow_swipe(allow, cx);
        group.set_inputs(
            "swipe".into(),
            std::array::from_fn(|side| Input {
                source: (side < sides).then(|| sources[side].clone()),
                ..Default::default()
            }),
            false,
            cx,
        );
        group
    });
    let (_, cx) = cx.add_window_view(|_, cx| {
        cx.observe(&group, |_, _, cx| cx.notify()).detach();
        SwipeView {
            group: group.clone(),
        }
    });
    redraw(cx);
    (group, cx)
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    redraw(cx);
}

#[gpui::test]
fn tab_reaches_each_comparison_slider_without_a_pointer(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    for mode in [CompareMode::Swipe, CompareMode::Onion] {
        window.update(|_, cx| set_compare(mode, cx));
        redraw(window);
        window.update(|window, cx| {
            let side = if mode == CompareMode::Swipe { 1 } else { 0 };
            let focus = group.read(cx).sides[side].focus.clone();
            window.focus(&focus, cx);
            window.focus_next(cx);
        });
        window.simulate_keystrokes("end");
        window.update(|_, cx| {
            let group = group.read(cx);
            let value = if mode == CompareMode::Swipe {
                group.divider()
            } else {
                group.opacity()
            };
            assert_eq!(value, 1.0, "{mode:?} slider must be in the tab order");
        });
    }
}

#[gpui::test]
fn the_completely_hidden_layer_never_requests_tiles(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    for mode in [CompareMode::Swipe, CompareMode::Onion] {
        window.update(|_, cx| set_compare(mode, cx));
        redraw(window);
        window.update(|_, cx| {
            group.update(cx, |group, cx| {
                group.zoom(Zoom::Scale(8.0), None, cx);
            })
        });
        for end in [0, 1] {
            window.update(|_, cx| {
                group.update(cx, |group, cx| {
                    group.set_divider(end as f32, cx);
                    group.set_opacity(end as f32, cx);
                })
            });
            redraw(window);
            window.update(|_, cx| {
                let hidden = if mode == CompareMode::Swipe {
                    end
                } else {
                    1 - end
                };
                let group = group.read(cx);
                assert!(
                    group.sides[hidden].requested.is_empty(),
                    "{mode:?} at {end} requested hidden tiles"
                );
                assert!(!group.sides[1 - hidden].requested.is_empty());
            });
        }
    }
}

#[gpui::test]
fn the_switch_shows_only_for_two_images_and_the_grid_for_every_image(
    cx: &mut gpui::TestAppContext,
) {
    let (_, window) = swipe_window(cx, 2, true);
    assert!(window.debug_bounds("image_compare").is_some());
    assert!(window.debug_bounds("image_grid").is_some());
    assert!(window.debug_bounds("image_link").is_some());

    let (_, window) = swipe_window(cx, 1, true);
    assert!(
        window.debug_bounds("image_compare").is_none(),
        "an added image has nothing to swipe"
    );
    assert!(window.debug_bounds("image_grid").is_some());

    let (_, window) = swipe_window(cx, 2, false);
    assert!(
        window.debug_bounds("image_compare").is_none(),
        "a host that cannot lay out a swipe has no switch"
    );
}

#[gpui::test]
fn the_switch_and_divider_work_by_pointer_and_keyboard(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    assert!(window.debug_bounds("image_swipe").is_none());
    click(window, "image_compare_swipe");
    assert_eq!(
        window.update(|_, cx| Preferences::current(cx).compare),
        CompareMode::Swipe
    );
    assert!(window.debug_bounds("image_swipe").is_some());
    assert!(window.debug_bounds("image_swipe_label_0").is_some());
    assert!(window.debug_bounds("image_swipe_label_1").is_some());
    assert!(
        window.debug_bounds("image_link").is_none(),
        "a swipe cannot be unlinked"
    );

    // Arrow keys move the divider in steps; it stays within the view.
    click(window, "image_swipe_divider");
    window.simulate_keystrokes("right right");
    let divider = window.update(|_, cx| group.read(cx).divider());
    assert!((divider - (0.5 + 2.0 * KEY_STEP)).abs() < 1e-5, "{divider}");
    // Dragging follows the pointer across the view.
    redraw(window);
    let view = window.debug_bounds("image_swipe").unwrap();
    let handle = window.debug_bounds("image_swipe_divider").unwrap().center();
    window.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    let quarter = point(view.left() + view.size.width * 0.25, handle.y);
    window.simulate_mouse_move(quarter, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(quarter, MouseButton::Left, Modifiers::default());
    let divider = window.update(|_, cx| group.read(cx).divider());
    assert!((divider - 0.25).abs() < 0.01, "{divider}");

    // A double-click centers it again.
    redraw(window);
    let handle = window.debug_bounds("image_swipe_divider").unwrap().center();
    window.simulate_event(gpui::MouseDownEvent {
        position: handle,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    window.simulate_mouse_up(handle, MouseButton::Left, Modifiers::default());
    assert_eq!(window.update(|_, cx| group.read(cx).divider()), 0.5);
    window.simulate_keystrokes("end right");
    assert_eq!(window.update(|_, cx| group.read(cx).divider()), 1.0);

    click(window, "image_grid");
    assert!(window.update(|_, cx| Preferences::current(cx).transparency_grid));
}

#[gpui::test]
fn transparency_overlays_the_two_images_with_one_camera(cx: &mut gpui::TestAppContext) {
    let (old, new) = (source(640, 480), source(800, 600));
    cx.update(|cx| set_compare(CompareMode::Onion, cx));
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.set_inputs("onion".into(), inputs(&old, &new), false, cx);
        assert!(!group.overlaid(), "off until the host allows it");
        group.allow_swipe(true, cx);
        assert!(group.overlaid());
        assert!(!group.swiping(), "Transparency is not a swipe");
        group.toggle_linked(cx);
        assert!(group.shares_camera(), "overlaid images share one camera");
        assert_eq!(group.opacity(), 0.5);
        group.set_opacity(1.4, cx);
        assert_eq!(group.opacity(), 1.0);
        group.set_opacity(-1.0, cx);
        assert_eq!(group.opacity(), 0.0);
        group.set_opacity(f32::NAN, cx);
        assert_eq!(group.opacity(), 0.5);
        group.set_opacity(0.8, cx);
        group.set_inputs("another".into(), inputs(&old, &new), false, cx);
        assert_eq!(group.opacity(), 0.5, "another file starts at half");
    });
}

#[gpui::test]
fn the_opacity_slider_works_by_pointer_and_keyboard(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    click(window, "image_compare_onion");
    assert_eq!(
        window.update(|_, cx| Preferences::current(cx).compare),
        CompareMode::Onion
    );
    assert!(window.debug_bounds("image_onion").is_some());
    assert!(window.debug_bounds("image_swipe").is_none());
    assert!(window.debug_bounds("image_link").is_none());

    click(window, "image_onion_opacity");
    let clicked = window.update(|_, cx| group.read(cx).opacity());
    assert!(
        (clicked - 0.5).abs() < 0.05,
        "a click sets it there: {clicked}"
    );
    window.simulate_keystrokes("home right right");
    let opacity = window.update(|_, cx| group.read(cx).opacity());
    assert!((opacity - 2.0 * OPACITY_STEP).abs() < 1e-5, "{opacity}");

    redraw(window);
    let track = window.debug_bounds("image_onion_opacity").unwrap();
    let start = point(track.left() + px(2.0), track.center().y);
    let end = point(track.left() + track.size.width * 0.75, track.center().y);
    window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    let opacity = window.update(|_, cx| group.read(cx).opacity());
    assert!((opacity - 0.75).abs() < 0.03, "{opacity}");

    redraw(window);
    window.simulate_event(gpui::MouseDownEvent {
        position: start,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    window.simulate_mouse_up(start, MouseButton::Left, Modifiers::default());
    assert_eq!(window.update(|_, cx| group.read(cx).opacity()), 0.5);
}
