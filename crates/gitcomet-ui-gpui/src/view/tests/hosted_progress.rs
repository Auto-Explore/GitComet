//! An extension's progress card in the toast lane.

use super::*;
use crate::view::extension_host;
use gitcomet_extension_api::*;
use gitcomet_ui_kit::test_support::VisualTestContext;
use std::cell::Cell;
use std::rc::Rc;

struct Downloader;

impl Extension for Downloader {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.downloader").unwrap()
    }

    fn register(&self, _: &mut Registrar) {}
}

fn open_window(
    cx: &mut gpui::TestAppContext,
) -> (Entity<GitCometView>, WindowHost, &mut VisualTestContext) {
    let registry = Registry::build(vec![Box::new(Downloader)]).unwrap();
    cx.update(|app| extension_host::install(registry, app));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| extension_host::window_opened(&view, app));
    cx.run_until_parked();
    let host = cx.update(|_, app| view.read(app).extension_window.as_ref().unwrap().host());
    (view, host, cx)
}

fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn spec(stop: Option<HostedAction>) -> ProgressCardSpec {
    ProgressCardSpec {
        title: "Downloading update…".into(),
        subtitle: "Example 1.2.3".into(),
        stop,
    }
}

fn cards(view: &Entity<GitCometView>, cx: &mut VisualTestContext) -> Vec<u64> {
    cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .hosted_progress_for_tests()
            .iter()
            .map(|card| card.id)
            .collect()
    })
}

#[gpui::test]
fn a_card_shows_its_transfer_and_its_stop_runs_the_extensions_action(
    cx: &mut gpui::TestAppContext,
) {
    let (view, host, cx) = open_window(cx);
    let stopped = Rc::new(Cell::new(0));
    let stop = HostedAction::new("Cancel", {
        let stopped = stopped.clone();
        move |_| stopped.set(stopped.get() + 1)
    });
    let card = cx.update(|_, app| host.progress(spec(Some(stop)), app).unwrap());
    cx.run_until_parked();
    test_support::redraw(cx);
    let id = cards(&view, cx)[0];
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_toast_{id}")))
            .is_some()
    );

    cx.update(|_, app| {
        card.set(
            ProgressUpdate {
                phase: "Receiving".into(),
                percent: Some(25),
                detail: Some(ProgressDetail::Transfer {
                    done: 1 << 20,
                    total: 4 << 20,
                }),
            },
            app,
        );
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    for part in ["percent", "bar", "count", "total", "speed"] {
        assert!(
            cx.debug_bounds(selector(format!("hosted_progress_{part}_{id}")))
                .is_some(),
            "{part}"
        );
    }
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_bytes_{id}")))
            .is_none(),
        "both sizes sit in the count cell"
    );

    let button = cx
        .debug_bounds(selector(format!("hosted_progress_stop_{id}")))
        .expect("the stop button");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(stopped.get(), 1);
    assert_eq!(
        cards(&view, cx),
        [id],
        "stopping is the extension's to finish"
    );

    cx.update(|_, app| card.close(app));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cards(&view, cx).is_empty());
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_toast_{id}")))
            .is_none()
    );
}

#[gpui::test]
fn a_dropped_handle_takes_its_card_out_of_the_next_paint(cx: &mut gpui::TestAppContext) {
    let (view, host, cx) = open_window(cx);
    let kept = cx.update(|_, app| host.progress(spec(None), app).unwrap());
    let dropped = cx.update(|_, app| host.progress(spec(None), app).unwrap());
    cx.run_until_parked();
    test_support::redraw(cx);
    let ids = cards(&view, cx);
    assert_eq!(ids.len(), 2);
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_stop_{}", ids[0])))
            .is_none(),
        "no stop without an action"
    );

    drop(dropped);
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_toast_{}", ids[1])))
            .is_none()
    );
    assert!(
        cx.debug_bounds(selector(format!("hosted_progress_toast_{}", ids[0])))
            .is_some()
    );
    drop(kept);
}
