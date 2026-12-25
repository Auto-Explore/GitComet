use super::super::comparison::Slider;
use super::super::controls::toolbar;
use super::{inputs, source};
use crate::image_preview::{
    CompareMode, Group, ImageSamplingMode, Input, Preferences, SamplingChoice, Zoom,
    overlay_viewport,
};
use gitcomet_ui_kit::test_support::redraw;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gitcomet_ui_kit::theme::AppTheme;
use gpui::prelude::*;
use gpui::{Entity, Modifiers, MouseButton, Window, div, point, px};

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
        assert_eq!(group.overlay.divider, 0.5);
        group.set_slider(Slider::Divider, -0.3, cx);
        assert_eq!(group.overlay.divider, 0.0);
        group.set_slider(Slider::Divider, 1.7, cx);
        assert_eq!(group.overlay.divider, 1.0);
        group.set_slider(Slider::Divider, f32::NAN, cx);
        assert_eq!(group.overlay.divider, 0.5);
        group.set_slider(Slider::Divider, 0.25, cx);
        group.set_inputs("first".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.overlay.divider, 0.25, "a refresh keeps the divider");
        group.set_inputs("second".into(), inputs(&a, &b), false, cx);
        assert_eq!(group.overlay.divider, 0.5, "another file centers it");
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
        assert!(group.active_overlay().is_none());
        group.allow_overlay(true, cx);
        assert_eq!(group.overlay_pair(), Some((0, 1)));
        assert_eq!(group.active_overlay(), Some((0, 1)));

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
        assert!(
            group.active_overlay().is_none(),
            "side by side is the saved mode"
        );
    });
}

#[gpui::test]
fn swipe_shares_one_camera_and_fits_the_larger_image(cx: &mut gpui::TestAppContext) {
    let (old, new) = (source(640, 480), source(800, 600));
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.allow_overlay(true, cx);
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

#[gpui::test]
fn an_overlay_uses_the_new_view_size_for_both_sides_in_its_first_frame(
    cx: &mut gpui::TestAppContext,
) {
    let group = cx.new(Group::new);
    group.update(cx, |group, cx| {
        group.allow_overlay(true, cx);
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
    width: f32,
}

impl Render for SwipeView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::gitcomet_dark();
        let content = overlay_viewport(self.group.clone(), theme, cx)
            .unwrap_or_else(|| div().id("side_by_side").size_full().into_any_element());
        div()
            .w(px(self.width))
            .h(px(800.))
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
) -> (Entity<Group>, &mut VisualTestContext) {
    swipe_window_at_width(cx, sides, allow, 800.)
}

fn swipe_window_at_width(
    cx: &mut gpui::TestAppContext,
    sides: usize,
    allow: bool,
    width: f32,
) -> (Entity<Group>, &mut VisualTestContext) {
    let sources = [source(320, 240), source(400, 300)];
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.allow_overlay(allow, cx);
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
    let (_, cx) = cx.open_view(|_, cx| {
        cx.observe(&group, |_, _, cx| cx.notify()).detach();
        SwipeView {
            width,
            group: group.clone(),
        }
    });
    redraw(cx);
    (group, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    redraw(cx);
}

#[gpui::test]
fn the_comparison_controls_fit_a_narrow_pane(cx: &mut gpui::TestAppContext) {
    let (_, window) = swipe_window_at_width(cx, 2, true, 220.);
    click(window, "image_compare_onion");
    let view = window.debug_bounds("image_onion").unwrap();
    for control in [
        "image_compare",
        "image_compare_onion",
        "image_grid",
        "image_onion_opacity",
        "image_onion_percent",
    ] {
        let bounds = window.debug_bounds(control).unwrap();
        assert!(
            bounds.left() >= view.left() && bounds.right() <= view.right(),
            "{control} must fit the viewport, got {bounds:?} vs {view:?}"
        );
    }
    let track = window.debug_bounds("image_onion_opacity").unwrap();
    let image = window.debug_bounds("image_viewport").unwrap();
    assert!(
        image.bottom() <= track.top(),
        "the slider must not cover the image"
    );
    assert!(
        track.size.width >= px(72.),
        "leave room to drag, got {track:?}"
    );
}

#[gpui::test]
fn the_last_arrow_step_reaches_the_exact_end_of_each_slider(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    for (mode, selector, steps) in [
        (CompareMode::Swipe, "image_swipe_divider", 50),
        (CompareMode::Onion, "image_onion_opacity", 20),
    ] {
        window.update(|_, cx| set_compare(mode, cx));
        redraw(window);
        click(window, selector);
        let value = |group: &Group| {
            if mode == CompareMode::Swipe {
                group.overlay.divider
            } else {
                group.overlay.opacity
            }
        };
        window.simulate_keystrokes("home");
        for _ in 0..steps {
            window.simulate_keystrokes("right");
        }
        assert_eq!(
            window.update(|_, cx| value(group.read(cx))),
            1.,
            "{mode:?} right"
        );
        for _ in 0..steps {
            window.simulate_keystrokes("left");
        }
        assert_eq!(
            window.update(|_, cx| value(group.read(cx))),
            0.,
            "{mode:?} left"
        );
    }
}

#[gpui::test]
fn pan_and_zoom_work_on_both_halves_of_an_overlay(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    for mode in [CompareMode::Swipe, CompareMode::Onion] {
        window.update(|_, cx| set_compare(mode, cx));
        redraw(window);
        for half in [0.25, 0.75] {
            let view = window.debug_bounds("image_viewport").unwrap();
            let start = point(view.left() + view.size.width * half, view.center().y);
            window.simulate_click(start, Modifiers::default());
            window.simulate_keystrokes("1");
            window.update(|_, cx| {
                let state = group.read(cx);
                assert!(!state.sides[0].camera.fit, "{mode:?} at {half}");
                assert_eq!(state.sides[1].camera.scale, 1.);
                group.update(cx, |group, cx| group.zoom(Zoom::Scale(8.), None, cx));
            });
            redraw(window);
            let before = window.update(|_, cx| group.read(cx).sides[0].camera.center);
            let end = point(start.x + px(25.), start.y + px(4.));
            window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
            window.update(|_, cx| {
                let state = group.read(cx);
                let a = state.sides[0].camera.center;
                assert_ne!(before, a, "{mode:?} at {half}");
                assert_eq!(state.sides[1].camera.center, a);
                assert_eq!(state.overlay.divider, 0.5);
                assert_eq!(state.overlay.opacity, 0.5);
                group.update(cx, |group, cx| group.zoom(Zoom::Fit, None, cx));
            });
            redraw(window);
        }
    }
}

#[gpui::test]
fn changing_mode_while_dragging_releases_the_slider(cx: &mut gpui::TestAppContext) {
    let (group, window) = swipe_window(cx, 2, true);
    window.update(|_, cx| set_compare(CompareMode::Swipe, cx));
    redraw(window);
    let handle = window.debug_bounds("image_swipe_divider").unwrap().center();
    window.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    window.update(|_, cx| set_compare(CompareMode::Onion, cx));
    redraw(window);
    window.simulate_mouse_up(handle, MouseButton::Left, Modifiers::default());
    window.update(|_, cx| set_compare(CompareMode::Swipe, cx));
    redraw(window);
    let other = point(handle.x + px(120.), handle.y);
    window.simulate_mouse_down(other, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(
        point(other.x + px(40.), other.y),
        MouseButton::Left,
        Modifiers::default(),
    );
    window.simulate_mouse_up(other, MouseButton::Left, Modifiers::default());
    assert_eq!(window.update(|_, cx| group.read(cx).overlay.divider), 0.5);
}

#[gpui::test]
fn an_overlay_reports_detail_errors_for_the_passive_side_and_recovers(
    cx: &mut gpui::TestAppContext,
) {
    let (group, window) = swipe_window(cx, 2, true);
    let filtered = super::Source::new(
        gpui::ImageFormat::SVG,
        super::OFFSET_SVG.as_bytes(),
        1024 * 1024,
    )
    .unwrap();
    let raster = source(64, 64);
    for (mode, affected) in [(CompareMode::Swipe, 0), (CompareMode::Onion, 1)] {
        window.update(|_, cx| {
            set_compare(mode, cx);
            group.update(cx, |group, cx| {
                let mut pair = inputs(&filtered, &raster);
                pair.swap(0, affected);
                group.set_inputs(format!("{mode:?}"), pair, false, cx);
                group.zoom(Zoom::Scale(4.), None, cx);
            });
        });
        redraw(window);
        window.run_until_parked();
        redraw(window);
        assert!(window.update(|_, cx| {
            group
                .read(cx)
                .side_error(affected)
                .is_some_and(|e| e.contains("detailed preview limit"))
        }));
        let warning = if affected == 0 {
            "image_detail_error_0"
        } else {
            "image_detail_error_1"
        };
        assert!(
            window.debug_bounds(warning).is_some(),
            "{mode:?} must show the detail warning"
        );
        window.update(|_, cx| group.update(cx, |group, cx| group.zoom(Zoom::Fit, None, cx)));
        redraw(window);
        window.run_until_parked();
        redraw(window);
        assert!(window.update(|_, cx| group.read(cx).side_error(affected).is_none()));
        assert!(window.debug_bounds(warning).is_none());
    }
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
                group.overlay.divider
            } else {
                group.overlay.opacity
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
                    group.set_slider(Slider::Divider, end as f32, cx);
                    group.set_slider(Slider::Opacity, end as f32, cx);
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
    let divider = window.update(|_, cx| group.read(cx).overlay.divider);
    assert!((divider - (0.5 + 0.04)).abs() < 1e-5, "{divider}");
    // Dragging follows the pointer across the view.
    redraw(window);
    let view = window.debug_bounds("image_swipe").unwrap();
    let handle = window.debug_bounds("image_swipe_divider").unwrap().center();
    window.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    let quarter = point(view.left() + view.size.width * 0.25, handle.y);
    window.simulate_mouse_move(quarter, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(quarter, MouseButton::Left, Modifiers::default());
    let divider = window.update(|_, cx| group.read(cx).overlay.divider);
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
    assert_eq!(window.update(|_, cx| group.read(cx).overlay.divider), 0.5);
    window.simulate_keystrokes("end right");
    assert_eq!(window.update(|_, cx| group.read(cx).overlay.divider), 1.0);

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
        assert!(
            group.active_overlay().is_none(),
            "off until the host allows it"
        );
        group.allow_overlay(true, cx);
        assert!(group.active_overlay().is_some());
        assert!(
            group.overlay.mode == CompareMode::Onion,
            "the preview keeps its selected mode"
        );
        group.toggle_linked(cx);
        assert!(group.shares_camera(), "overlaid images share one camera");
        assert_eq!(group.overlay.opacity, 0.5);
        group.set_slider(Slider::Opacity, 1.4, cx);
        assert_eq!(group.overlay.opacity, 1.0);
        group.set_slider(Slider::Opacity, -1.0, cx);
        assert_eq!(group.overlay.opacity, 0.0);
        group.set_slider(Slider::Opacity, f32::NAN, cx);
        assert_eq!(group.overlay.opacity, 0.5);
        group.set_slider(Slider::Opacity, 0.8, cx);
        group.set_inputs("another".into(), inputs(&old, &new), false, cx);
        assert_eq!(group.overlay.opacity, 0.5, "another file starts at half");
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
    let clicked = window.update(|_, cx| group.read(cx).overlay.opacity);
    assert!(
        (clicked - 0.5).abs() < 0.05,
        "a click sets it there: {clicked}"
    );
    window.simulate_keystrokes("home right right");
    let opacity = window.update(|_, cx| group.read(cx).overlay.opacity);
    assert!((opacity - 0.10).abs() < 1e-5, "{opacity}");

    redraw(window);
    let track = window.debug_bounds("image_onion_opacity").unwrap();
    let start = point(track.left() + px(2.0), track.center().y);
    let end = point(track.left() + track.size.width * 0.75, track.center().y);
    window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    let opacity = window.update(|_, cx| group.read(cx).overlay.opacity);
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
    assert_eq!(window.update(|_, cx| group.read(cx).overlay.opacity), 0.5);
}
