use super::*;
use crate::view::image_preview::{ImageViewport, Source, Zoom};
use std::sync::atomic::AtomicU64;

struct Harness {
    group: Entity<Group>,
}
impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(ImageViewport {
            group: self.group.clone(),
            side: 0,
            theme: AppTheme::gitcomet_dark(),
        })
    }
}

/// Runs `inspect` while a view renders, the only time GPUI loads an image.
fn in_render<R: 'static>(
    cx: &mut gitcomet_ui_kit::test_support::VisualTestContext,
    inspect: impl FnOnce(&mut Window, &mut App) -> R + 'static,
) -> R {
    struct Once<F>(Option<F>);
    impl<F: FnOnce(&mut Window, &mut App) + 'static> Render for Once<F> {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            if let Some(inspect) = self.0.take() {
                inspect(window, cx);
            }
            gpui::Empty
        }
    }
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sent = std::rc::Rc::clone(&result);
    let run = move |window: &mut Window, app: &mut App| {
        *sent.borrow_mut() = Some(inspect(window, app));
    };
    let view = cx.update(|_, app| app.new(|_| Once(Some(run))));
    crate::view::test_support::inspect_render(cx, |window, app| {
        let mut view = view.into_any_element();
        view.layout_as_root(gpui::size(px(1.0), px(1.0)).into(), window, app);
    });
    result.take().expect("the view rendered")
}

#[gpui::test]
fn image_preview_svg_conflict_keeps_encoded_fallback(cx: &mut gpui::TestAppContext) {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="1100" height="300">
        <defs><filter id="blur"><feGaussianBlur stdDeviation="2"/></filter></defs>
        <rect width="1100" height="300" fill="#c86432" filter="url(#blur)"/>
    </svg>"##;
    let source = Source::new(gpui::ImageFormat::SVG, svg, 128 * 1024 * 1024).unwrap();
    let decoded = source.decode(0, &AtomicU64::new(0), 0).unwrap().unwrap();
    assert!(
        decoded.for_output((4400, 1200)).is_err(),
        "400% exceeds the SVG detail limit"
    );
    let encoded = Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::PNG,
        crate::view::diff_utils::rasterize_svg_preview_png(svg).unwrap(),
    ));
    let expected = image::load_from_memory(encoded.bytes()).unwrap().to_rgba8();
    let mut expected_center = expected.get_pixel(550, 150).0;
    expected_center.swap(0, 2);
    assert!(expected_center[0] < 128 && expected_center[3] == 255);
    let (store, events) = AppStore::new_test(Arc::new(crate::view::test_support::TestBackend));
    let (root, cx) = GitCometView::open_test_window(cx, store, events);
    // Let the encoded asset finish loading before checking the handoff to
    // the image viewport, so a missing fallback fails deterministically.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let image = Arc::clone(&encoded);
        if in_render(cx, |window, app| {
            image.get_render_image(window, app).is_some()
        }) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "encoded preview did not load"
        );
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let renderer = cx.update(|_, app| root.read(app).diff_renderer.clone());
    let group = in_render(cx, move |window, app| {
        renderer.update(app, |pane, cx| {
            pane.conflict_resolver.image_preview.sources[0] = Some(source);
            pane.conflict_resolver.image_preview.images.base =
                Loadable::Ready(Some(ConflictPreviewImage::Encoded(encoded)));
            pane.prepare_conflict_image_preview(window, cx)
        })
    });
    cx.update(|window, app| {
        window.replace_root(app, |_, _| Harness {
            group: group.clone(),
        });
        group.update(app, |group, cx| group.zoom(Zoom::Scale(4.0), None, cx));
        let preview = group.read(app).side_preview(0).expect(
            "encoded SVG conflict preview must remain renderable when detail rendering fails",
        );
        assert_eq!(
            preview.size(0),
            gpui::size(gpui::DevicePixels(1100), gpui::DevicePixels(300))
        );
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        crate::view::test_support::redraw(cx);
        cx.run_until_parked();
        if cx.update(|_, app| group.read(app).side_error(0).is_some()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "SVG detail request did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    cx.update(|_, app| {
        let group = group.read(app);
        assert!(
            group
                .side_error(0)
                .unwrap()
                .contains("detailed preview limit")
        );
        let preview = group
            .side_preview(0)
            .expect("fallback survives the detail error");
        let center = (150 * 1100 + 550) * 4;
        assert_eq!(
            &preview.as_bytes(0).unwrap()[center..center + 4],
            &expected_center,
            "fallback preserves the encoded, filtered preview pixels"
        );
    });
}
