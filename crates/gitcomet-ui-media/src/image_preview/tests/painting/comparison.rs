use super::{AppTheme, Group, Harness, Input, Preferences, SceneCapture, Zoom, source};
use crate::image_preview::comparison::Slider;
use crate::image_preview::{CompareMode, Source, overlay_viewport};
use gpui::AppContext as _;
use gpui::{
    BackgroundKind, HeadlessAppContext, IntoElement, Render, TestTextSystem, Window, px, size,
};
use std::sync::Arc;

fn scene() -> (SceneCapture, HeadlessAppContext) {
    let capture = SceneCapture::default();
    let renderer = capture.clone();
    let cx = HeadlessAppContext::with_platform(Arc::new(TestTextSystem), Arc::new(()), move || {
        Some(Box::new(renderer.clone()))
    });
    (capture, cx)
}

#[test]
fn toggling_the_svg_grid_replaces_white_without_resampling() {
    let (_, mut cx) = scene();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"/>"#;
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        let input = Input {
            source: Some(Source::new(gpui::ImageFormat::SVG, svg, 1024).unwrap()),
            ..Default::default()
        };
        group.set_inputs(
            "svg".into(),
            [input, Input::default(), Input::default()],
            false,
            cx,
        );
        group
    });
    let window = cx
        .open_window(size(px(100.), px(100.)), |_, cx| {
            cx.new(|cx| {
                cx.observe(&group, |_, _, cx| cx.notify()).detach();
                Harness {
                    group: group.clone(),
                }
            })
        })
        .unwrap();
    let mut generation = None;
    for transparency_grid in [false, true, false] {
        cx.update(|cx| {
            Preferences {
                transparency_grid,
                ..Default::default()
            }
            .set(cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            let _ = window.draw(cx);
            let quads = gitcomet_ui_kit::test_support::painted_quads(window);
            let white = gpui::Background::from(gpui::white());
            assert_eq!(
                quads.iter().any(|q| q.background == white),
                !transparency_grid
            );
            assert_eq!(
                quads
                    .iter()
                    .any(|q| matches!(q.background.kind(), BackgroundKind::Checkerboard { .. })),
                transparency_grid
            );
            for quad in quads {
                assert_eq!(quad.bounds.size.height.0, 50. * window.scale_factor());
                assert_eq!(quad.bounds.top().0, 25. * window.scale_factor());
            }
            let current = group.read(cx).sides[0]
                .generation
                .load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!(*generation.get_or_insert(current), current);
        })
        .unwrap();
    }
}

struct Overlay(gpui::Entity<Group>);

impl Render for Overlay {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        overlay_viewport(self.0.clone(), AppTheme::gitcomet_dark(), cx).unwrap()
    }
}

#[test]
fn transparency_fades_each_complete_image_and_drops_the_invisible_layer_at_the_ends() {
    let (capture, mut cx) = scene();
    cx.update(|cx| {
        Preferences {
            compare: CompareMode::Onion,
            transparency_grid: true,
            ..Default::default()
        }
        .set(cx)
    });
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.allow_overlay(true, cx);
        let input = |width| Input {
            source: Some(source(width, 64)),
            preview: Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(width, 64),
            )]))),
            frame: 0,
        };
        group.set_inputs(
            "transparent".into(),
            [input(384), input(96), Input::default()],
            false,
            cx,
        );
        group.zoom(Zoom::Scale(1.), None, cx);
        group
    });
    let window = cx
        .open_window(size(px(420.), px(200.)), |_, cx| {
            cx.new(|cx| {
                cx.observe(&group, |_, _, cx| cx.notify()).detach();
                Overlay(group.clone())
            })
        })
        .unwrap();
    for (opacity, expected_widths) in [(0., vec![384.]), (1., vec![96.]), (0.5, vec![96., 384.])] {
        group.update(&mut cx, |group, cx| {
            group.set_slider(Slider::Opacity, opacity, cx)
        });
        let viewport = cx
            .update_window(window.into(), |_, window, cx| {
                let _ = window.draw(cx);
                group.read(cx).sides[0].device_size
            })
            .unwrap();
        cx.capture_screenshot(window.into()).unwrap();
        let sprites = capture.sprites.lock().unwrap();
        let mut widths: Vec<_> = sprites.iter().map(|s| s.bounds.size.width.0).collect();
        widths.sort_by(f32::total_cmp);
        assert_eq!(widths, expected_widths, "opacity {opacity}");
        let quads = capture.quads.lock().unwrap();
        let grids = quads
            .iter()
            .filter(|q| matches!(q.background.kind(), BackgroundKind::Checkerboard { .. }));
        assert_eq!(grids.count(), widths.len());
        let groups = capture.groups.lock().unwrap();
        if opacity == 0.5 {
            assert_eq!(groups.len(), 2);
            assert_eq!(groups[0].opacity, opacity);
            assert!(
                quads.iter().any(|q| {
                    q.order > groups[0].order
                        && q.order < groups[1].order
                        && q.bounds.size.width.0 == viewport.0 as f32
                        && q.bounds.size.height.0 == viewport.1 as f32
                        && q.background == AppTheme::gitcomet_dark().colors.surface.canvas.into()
                }),
                "the new layer must cover transparent and missing pixels before the fade"
            );
        } else {
            assert!(
                groups.is_empty(),
                "a single visible image needs no opacity group"
            );
        }
    }
}

#[test]
fn a_4k_swipe_uses_spare_tiles_and_skips_the_short_edge_of_the_other_image() {
    let (_, mut cx) = scene();
    cx.update(|cx| {
        Preferences {
            compare: CompareMode::Swipe,
            ..Default::default()
        }
        .set(cx)
    });
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.allow_overlay(true, cx);
        group.set_inputs(
            "4k".into(),
            super::super::inputs(&source(120, 68), &source(18, 68)),
            false,
            cx,
        );
        group.zoom(Zoom::Scale(32.), None, cx);
        group
    });
    let window = cx
        .open_window(size(px(1920.), px(1080.)), |_, cx| {
            cx.new(|cx| {
                cx.observe(&group, |_, _, cx| cx.notify()).detach();
                Overlay(group.clone())
            })
        })
        .unwrap();

    for (divider, tiles) in [
        (1., [40, 0]),
        (0.95, [40, 0]),
        (0.2, [10, 0]),
        (0.14, [10, 5]),
        (0., [0, 10]),
    ] {
        group.update(&mut cx, |group, cx| {
            group.set_slider(Slider::Divider, divider, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            let _ = window.draw(cx);
            let state = group.read(cx);
            assert_eq!(state.sides[0].device_size, (3840., 2160.));
            let counts = std::array::from_fn(|i| state.sides[i].requested.len());
            assert_eq!(counts, tiles, "divider {divider}");
        })
        .unwrap();
    }
}

#[test]
fn a_large_panned_grid_uses_two_quads_anchored_to_the_image() {
    let (capture, mut cx) = scene();
    cx.update(|cx| {
        Preferences {
            transparency_grid: true,
            ..Default::default()
        }
        .set(cx)
    });
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        let input = Input {
            source: Some(source(128, 128)),
            ..Default::default()
        };
        group.set_inputs(
            "grid".into(),
            [input, Input::default(), Input::default()],
            false,
            cx,
        );
        group
    });
    let window = cx
        .open_window(size(px(1920.), px(1080.)), |_, cx| {
            cx.new(|_| Harness {
                group: group.clone(),
            })
        })
        .unwrap();
    let dpr = cx
        .update_window(window.into(), |_, window, cx| {
            let _ = window.draw(cx);
            window.scale_factor()
        })
        .unwrap();
    group.update(&mut cx, |group, cx| {
        group.zoom(Zoom::Scale(48.0), None, cx);
        group.pan(0, (-13., -7.), cx);
    });
    cx.update_window(window.into(), |_, window, cx| {
        let _ = window.draw(cx);
    })
    .unwrap();
    cx.capture_screenshot(window.into()).unwrap();

    let quads = capture.quads.lock().unwrap();
    assert_eq!(quads.len(), 2, "one solid fill and one GPU checkerboard");
    let (pattern, square_size) = quads
        .iter()
        .find_map(|q| match q.background.kind() {
            BackgroundKind::Checkerboard { size, .. } => Some((q, size)),
            _ => None,
        })
        .unwrap();
    assert_eq!(square_size, 8.0 * dpr);
    let expected = group.read_with(&cx, |group, _| {
        let side = &group.sides[0];
        side.camera.origin(side.device_size)
    });
    assert_eq!(pattern.bounds.left().0, expected.0 as f32);
    assert_eq!(pattern.bounds.top().0, expected.1 as f32);
    assert_eq!(pattern.content_mask.bounds.size.width.0, 1920.0 * dpr);
    assert_eq!(pattern.content_mask.bounds.size.height.0, 1080.0 * dpr);
    assert!(
        quads
            .iter()
            .any(|q| q.background == AppTheme::gitcomet_dark().colors.surface.raised.into())
    );
}
