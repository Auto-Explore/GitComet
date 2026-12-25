use super::*;
use gitcomet_ui_kit::test_support::SceneCapture;
use gitcomet_ui_kit::theme::AppTheme;
use gpui::Entity;
use gpui::IntoElement;
use gpui::Render;
use gpui::Window;
use gpui::div;
use gpui::px;
use std::sync::Arc;
use std::sync::Mutex;

mod comparison;

fn tile_key(source: &Source, output: (u32, u32)) -> TileKey {
    TileKey {
        source: source.id,
        frame: 0,
        output,
        sampling: filter::Sampling::Nearest,
        backing: None,
        column: 0,
        row: 0,
    }
}

struct CloseCacheOnDraw(Arc<Cache>);
impl Render for CloseCacheOnDraw {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.0.close(cx);
        div().size_full()
    }
}

#[test]
fn image_preview_lifecycle_evicted_and_closed_tiles_leave_the_window_atlas() {
    for close in [false, true] {
        let mut cx = SceneCapture::default().app();
        cx.update(|cx| {
            Preferences {
                mode: ImageSamplingMode::Pixels,
                ..Default::default()
            }
            .set(cx)
        });
        let source = source(64, 64);
        let key = tile_key(&source, (64, 64));
        let group = cx.new(|cx| {
            let mut group = Group::new(cx);
            group.set_inputs(
                "painted".into(),
                [
                    Input {
                        source: Some(source.clone()),
                        ..Default::default()
                    },
                    Input::default(),
                    Input::default(),
                ],
                false,
                cx,
            );
            group.zoom(Zoom::Scale(1.0), None, cx);
            group
        });
        let cache = group.read_with(&cx, |group, _| group.cache.clone());
        cache
            .render(&source, &[key], &AtomicU64::new(0), 0)
            .unwrap();
        let painted = cache.peek(&key).unwrap();
        let window = cx
            .open_headless_window(gpui::size(px(64.0), px(64.0)), |_, cx| {
                cx.new(|_| Harness {
                    group: group.clone(),
                })
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, app| {
            let _ = window.draw(app);
            assert!(
                window.has_image_atlas_entry(&painted),
                "the test painted a real atlas entry"
            );
        })
        .unwrap();
        if close {
            cx.update_window(window.into(), |_, window, app| {
                window.replace_root(app, |_, _| CloseCacheOnDraw(cache.clone()));
                let _ = window.draw(app);
            })
            .unwrap();
        } else {
            for width in 65..65 + cache::TILE_COUNT as u32 {
                cache
                    .render(
                        &source,
                        &[tile_key(&source, (width, 64))],
                        &AtomicU64::new(0),
                        0,
                    )
                    .unwrap();
            }
            assert!(cache.peek(&key).is_none(), "the painted tile was evicted");
            group.update(&mut cx, |group, cx| {
                group.set_inputs("empty".into(), Default::default(), false, cx)
            });
            cx.update_window(window.into(), |_, window, app| {
                let _ = window.draw(app);
            })
            .unwrap();
        }
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, _| {
            assert!(!window.has_image_atlas_entry(&painted), "cleanup during drawing must release the active window's GPU allocation; close={close}");
        }).unwrap();
    }
}

struct ZoomLabelProbe {
    group: Entity<Group>,
    labels: Arc<Mutex<Vec<String>>>,
    target: String,
    input: Input,
}
impl Render for ZoomLabelProbe {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.group.update(cx, |group, cx| {
            group.set_inputs(
                self.target.clone(),
                [self.input.clone(), Input::default(), Input::default()],
                false,
                cx,
            );
        });
        self.labels
            .lock()
            .unwrap()
            .push(self.group.read(cx).zoom_label());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar(
                self.group.clone(),
                AppTheme::gitcomet_dark(),
                cx,
                |_, _, _, _, _, _| {},
                |_, _, _, _| {},
            ))
            .child(div().flex_1().min_h(px(0.0)).child(ImageViewport {
                group: self.group.clone(),
                side: 0,
                theme: AppTheme::gitcomet_dark(),
            }))
    }
}

#[test]
fn image_preview_lifecycle_cached_fit_updates_the_rendered_zoom_label() {
    let mut cx = gpui::TestAppContext::builder()
        .with_assets(Arc::new(gitcomet_ui_kit::assets::KitAssets))
        .build();
    cx.update(|cx| {
        Preferences {
            mode: ImageSamplingMode::Pixels,
            ..Default::default()
        }
        .set(cx)
    });
    let first = source(200, 100);
    let second = source(1000, 1000);
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.set_inputs(
            "first".into(),
            [
                Input {
                    source: Some(first.clone()),
                    ..Default::default()
                },
                Input::default(),
                Input::default(),
            ],
            false,
            cx,
        );
        group
    });
    let cache = group.read_with(&cx, |group, _| group.cache.clone());
    for (source, output) in [
        (&first, (250, 125)),
        (&first, (500, 250)),
        (&second, (160, 160)),
        (&second, (320, 320)),
    ] {
        cache
            .render(source, &[tile_key(source, output)], &AtomicU64::new(0), 0)
            .unwrap();
    }
    let labels = Arc::new(Mutex::new(Vec::new()));
    let window = cx.open_window(gpui::size(px(250.0), px(180.0)), |_, cx| {
        cx.observe(&group, |_, _, cx| cx.notify()).detach();
        ZoomLabelProbe {
            group: group.clone(),
            labels: labels.clone(),
            target: "first".into(),
            input: Input {
                source: Some(first.clone()),
                ..Default::default()
            },
        }
    });
    for _ in 0..3 {
        cx.run_until_parked_with_frame();
    }
    for source in [second, first] {
        labels.lock().unwrap().clear();
        window
            .update(&mut cx, |probe, _, cx| {
                probe.target = "second".into();
                probe.input = Input {
                    source: Some(source),
                    ..Default::default()
                };
                cx.notify();
            })
            .unwrap();
        // The first switch resets the target; the second updates the same
        // target's dimensions. Neither needs a tile worker notification.
        for _ in 0..3 {
            cx.run_until_parked_with_frame();
        }
        let expected = group.read_with(&cx, |group, _| {
            assert!(
                group.sides[0].task.is_none(),
                "cached tiles cannot provide a later worker notification"
            );
            group.zoom_label()
        });
        assert_ne!(expected, "Fit · 100%");
        assert_eq!(
            labels.lock().unwrap().last(),
            Some(&expected),
            "the toolbar must repaint after the viewport determines its fit scale"
        );
    }
}

#[test]
fn playing_image_preview_preserves_texture_mapping_across_tiles_and_panning() {
    let capture = SceneCapture::default();
    let mut cx = capture.app();
    let source = source(6000, 40);
    let preview = Arc::new(gpui::RenderImage::new(vec![
        image::Frame::new(image::RgbaImage::new(1920, 12)),
        image::Frame::new(image::RgbaImage::new(1920, 12)),
    ]));
    let group = cx.new(|cx| {
        let mut group = Group::new(cx);
        group.set_inputs(
            "animated".into(),
            [
                Input {
                    source: Some(source),
                    preview: Some(preview),
                    frame: 1,
                },
                Input::default(),
                Input::default(),
            ],
            false,
            cx,
        );
        group
    });
    let window = cx
        .open_headless_window(gpui::size(px(1024.0), px(128.0)), |_, cx| {
            cx.new(|_| Harness {
                group: group.clone(),
            })
        })
        .unwrap();
    let dpr = cx
        .update_window(window.into(), |_, window, app| {
            let _ = window.draw(app);
            window.scale_factor()
        })
        .unwrap();
    group.update(&mut cx, |group, cx| group.zoom(Zoom::Scale(64.0), None, cx));
    for pan in [0.0, -13.0, -201.0] {
        group.update(&mut cx, |group, cx| group.pan(0, (pan, 0.0), cx));
        cx.update_window(window.into(), |_, window, app| {
            let _ = window.draw(app);
        })
        .unwrap();
        cx.capture_screenshot(window.into()).unwrap();
        let sprites = capture.polychrome_sprites();
        assert_eq!(sprites.len(), 1, "one preview covers every visible tile");
        for sprite in sprites.iter() {
            assert_eq!(
                sprite.tile.bounds.size,
                gpui::size(gpui::DevicePixels(1920), gpui::DevicePixels(12)),
                "each clipped preview must retain its complete atlas rectangle"
            );
            assert_eq!(sprite.bounds.size.width.0, 6000.0 * 64.0);
            assert_eq!(sprite.bounds.size.height.0, 40.0 * 64.0);
        }
        let masked_area: f32 = sprites
            .iter()
            .map(|sprite| {
                let bounds = sprite.bounds.intersect(&sprite.content_mask.bounds);
                bounds.size.width.0 * bounds.size.height.0
            })
            .sum();
        assert_eq!(
            masked_area,
            1024.0 * 128.0 * dpr * dpr,
            "clipped previews cover the viewport exactly once"
        );
    }
}
