use super::{GitCometView, NativeTransfers, active, mark_handled};
use crate::view::test_support::TestBackend;
use gitcomet_state::store::AppStore;
use gpui::{FileTransferOperation, TestAppContext};
use std::sync::Arc;

fn window(cx: &mut TestAppContext) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx))
}

#[gpui::test]
fn dropping_a_drag_task_retires_its_registration(cx: &mut TestAppContext) {
    let (root, cx) = window(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drag");
    std::fs::write(&path, "payload").unwrap();
    cx.update(|_, app| {
        let task = root.update(app, |view, cx| {
            view.prepare_native_drag(vec![path], FileTransferOperation::Move, cx)
        });
        assert!(active(app));
        drop(task);
    });
    cx.run_until_parked();
    cx.update(|_, app| assert!(!active(app)));
}

#[gpui::test]
async fn drag_keeps_the_receipt_and_operation_for_native_completion(cx: &mut TestAppContext) {
    let (root, cx) = window(cx);
    let dir = crate::test_support::canonical_tempdir();
    let path = dir.path().join("drag");
    std::fs::create_dir(&path).unwrap();
    let task = cx.update(|_, app| {
        root.update(app, |view, cx| {
            view.prepare_native_drag(vec![path.clone()], FileTransferOperation::Copy, cx)
        })
    });
    let Some(gpui::ExternalDragPayload::Files(files)) = task.await else {
        panic!("no native drag");
    };
    assert_eq!(files.entries(), &[(path.clone(), true)]);
    assert_eq!(files.operation, FileTransferOperation::Copy);
    cx.update(|_, app| {
        assert!(active(app));
        assert!(mark_handled(&[path], app));
        let transfers = app
            .try_read_global::<NativeTransfers>()
            .expect("NativeTransfers global");
        let (receipt, handled) = &transfers.ready[&files.ownership];
        assert!(*handled);
        assert_eq!(receipt.id.0, files.ownership);
        assert!(!transfers.clipboard.contains(&files.ownership));
    });
}

#[gpui::test]
fn cut_respects_the_clipboard_owner_and_does_not_count_as_an_active_drag(cx: &mut TestAppContext) {
    let (root, cx) = window(cx);
    let dir = crate::test_support::canonical_tempdir();
    let path = dir.path().join("cut");
    std::fs::write(&path, "cut").unwrap();
    cx.update(|_, app| {
        root.update(app, |view, cx| {
            view.prepare_native_cut(vec![path.clone()], cx)
        });
        app.write_to_clipboard(gpui::ClipboardItem::new_string("newer".into()));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(
            app.read_from_clipboard().unwrap().text().as_deref(),
            Some("newer")
        );
        assert!(!active(app));
        assert!(
            app.try_read_global::<NativeTransfers>()
                .expect("NativeTransfers global")
                .ready
                .is_empty()
        );
        root.update(app, |view, cx| {
            view.prepare_native_cut(vec![path.clone()], cx)
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let files = root.update(app, |_, cx| crate::clipboard::read_files(cx).unwrap());
        assert_eq!(files.intent, FileTransferOperation::Move);
        assert_eq!(files.paths, std::slice::from_ref(&path));
        let transfers = app
            .try_read_global::<NativeTransfers>()
            .expect("NativeTransfers global");
        assert!(transfers.clipboard.contains(&files.ownership));
        assert_eq!(transfers.ready[&files.ownership].0.id.0, files.ownership);
        assert!(!active(app));
        assert!(!mark_handled(&[path], app));
    });
}

#[gpui::test]
fn cancellation_after_the_disk_read_suppresses_the_finished_transfer(cx: &mut TestAppContext) {
    let (root, cx) = window(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("finished");
    std::fs::write(&path, "payload").unwrap();
    cx.update(|_, app| {
        let (pending, cancellation) = super::Preparation::start(app);
        let result = root
            .read(app)
            .store
            .filesystem()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .prepare_outbound(pending.id, vec![path], &cancellation);
        assert!(result.is_ok());
        super::cancel_preparing(app);
        assert!(pending.finish(result).is_none());
        assert!(!active(app));
        assert!(
            app.try_read_global::<NativeTransfers>()
                .expect("NativeTransfers global")
                .ready
                .is_empty()
        );
    });
}
