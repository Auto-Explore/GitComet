use super::*;
use gitcomet_core::services::CancellationToken;
use gitcomet_state::model::{NavRequestId, NavigationTarget};
use gitcomet_state::msg::{InternalMsg, NavigationMsg};
use gitcomet_ui_kit::test_support::VisualTestContext;

#[gpui::test]
fn superseded_back_never_publishes_to_the_root_tabs_or_extensions(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    let store = ready_store(&view, cx, 1);
    let (send, receive) = smol::channel::bounded(1);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let (_poller, _subscription) = cx.update(|window, app| {
        let root = view.read(app);
        let model = root.ui_model.downgrade();
        let observed = Rc::clone(&observed);
        let subscription = root
            .extension_window
            .as_ref()
            .unwrap()
            .host()
            .observe_state(move |host, app| {
                observed
                    .borrow_mut()
                    .push(host.state(app).unwrap().active_repo);
            })
            .unwrap();
        let poller = view.update(app, |_, cx| {
            crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::live(), || {
                Poller::start(Arc::clone(&store), receive, model, window, cx)
            })
        });
        (poller, subscription)
    });
    let publish = |cx: &mut VisualTestContext| {
        send.try_send(StoreEvent::StateChanged).unwrap();
        cx.run_until_parked();
    };
    let navigate = |direction, cx: &mut VisualTestContext| {
        cx.update(|window, app| {
            view.update(app, |root, cx| root.step_timeline(direction, window, cx))
        });
    };
    let visible = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let root = view.read(app);
            (
                root.active_repo_id(),
                root.repo_tabs_bar.read(app).active_repo_id(),
            )
        })
    };

    // The real poller presents the tab switch immediately and batches until the next frame.
    let origin = Some(RepoId(2));
    store.dispatch(activate(2));
    let paused = store.pause_worker_for_test();
    publish(cx);
    assert_eq!(visible(cx), (origin, origin));
    assert_eq!(*observed.borrow(), [origin]);
    drop(paused);

    navigate(ViewNavDir::Back, cx);
    let paused = store.pause_worker_for_test();
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    publish(cx);
    assert_eq!(visible(cx), (origin, origin));

    // Deliver the captured Back on the next frame while its Cancel is still queued.
    navigate(ViewNavDir::Forward, cx);
    cx.update(|window, app| window.run_next_frame_callbacks(app));
    cx.run_until_parked();
    assert_eq!(visible(cx), (origin, origin));
    assert_eq!(*observed.borrow(), [origin]);

    drop(paused);
    let _paused = store.pause_worker_for_test();
    assert_eq!(store.snapshot().active_repo, origin);
    publish(cx);
    cx.advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(visible(cx), (origin, origin));
    assert_eq!(*observed.borrow(), [origin, origin]);
}

#[gpui::test]
fn originless_cancels_reject_all_old_captures_and_allow_worker_updates(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    let lifetime = store.snapshot().repos[0].lifetime();
    let initial = cx.update(|_, app| Arc::clone(&view.read(app).state));
    let mut captures = Vec::new();
    for id in 1..=3 {
        let token = CancellationToken::new();
        let request = NavRequestId(id);
        store.arm_navigation_input(request, token.clone(), None);
        store.dispatch(NavigationMsg::Restore {
            request,
            repo_id: RepoId(1),
            lifetime,
            target: NavigationTarget::KeepHistory,
            stream_file: None,
            cancellation: token,
        });
        reduced(&store);
        let capture = store.snapshot();
        assert_eq!(capture.nav_result.unwrap().request, request);
        captures.push(capture);
    }
    store.interrupt_navigation_input(NavRequestId(3));
    reduced(&store);
    assert_eq!(store.snapshot().nav_result, captures[2].nav_result);
    store.dispatch(Msg::Internal(InternalMsg::HeadBranchLoaded {
        repo_id: RepoId(1),
        result: Ok("after-cancel".into()),
    }));
    reduced(&store);
    let background = store.snapshot();
    let publish = |snapshot, cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            view.update(app, |root, cx| {
                test_support::push_test_state(root, snapshot, cx)
            });
        });
    };
    for old in captures {
        publish(old, cx);
        cx.update(|_, app| assert!(Arc::ptr_eq(&view.read(app).state, &initial)));
    }
    publish(background, cx);
    cx.update(|_, app| {
        assert_eq!(
            view.read(app).active_repo().unwrap().head_branch,
            Loadable::Ready("after-cancel".into())
        );
    });
}
