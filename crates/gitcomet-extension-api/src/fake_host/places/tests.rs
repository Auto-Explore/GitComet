use crate::fake_host::{FakeWindowHost, HostRequest};
use crate::{
    ContributionId, ExtensionId, HostError, Place, PlaceHandler, PlaceRestore,
    RepositoryViewDescriptor, ViewTarget,
};
use gpui::{Empty, TestAppContext, WindowId, context::AppContextEntity as _};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn id(name: &'static str) -> ContributionId {
    ExtensionId::new("com.example.places")
        .unwrap()
        .contribution(name)
        .unwrap()
}

fn descriptor() -> RepositoryViewDescriptor {
    RepositoryViewDescriptor::new("Reviews", "", |_, _, cx| cx.new(|_| Empty).into())
}

#[gpui::test]
fn only_registered_owners_can_navigate_to_or_report_named_places(cx: &mut TestAppContext) {
    let fake = FakeWindowHost::new(WindowId::from(3));
    let repo = fake.open_repository("repo");
    let host = fake.host();
    let plain = id("plain");
    let missing = id("unknown");
    let place = Place::new("overview", "Review overview");
    fake.register_repository_view(plain.clone(), descriptor());
    cx.update(|cx| {
        for target in [
            ViewTarget::History,
            ViewTarget::Extension(plain.clone()),
            ViewTarget::Extension(missing.clone()),
        ] {
            assert_eq!(
                host.navigate(&repo, target, Some(place.clone()), cx),
                Err(HostError::Unsupported)
            );
        }
        assert_eq!(
            host.navigate(&repo, ViewTarget::Extension(missing.clone()), None, cx),
            Err(HostError::Unsupported)
        );
        for view in [&plain, &missing] {
            assert_eq!(
                host.record_place(&repo, view, place.clone(), cx),
                Err(HostError::Unsupported)
            );
            assert_eq!(
                host.update_place(&repo, view, place.clone(), cx),
                Err(HostError::Unsupported)
            );
            assert_eq!(
                host.places_changed(&repo, view, cx),
                Err(HostError::Unsupported)
            );
        }
        assert!(fake.requests().is_empty());
        host.navigate(&repo, ViewTarget::History, None, cx).unwrap();
        host.navigate(&repo, ViewTarget::Extension(plain.clone()), None, cx)
            .unwrap();
    });
    assert_eq!(
        fake.requests(),
        [
            HostRequest::Navigate {
                repository: repo.clone(),
                target: ViewTarget::History,
                place: None
            },
            HostRequest::Navigate {
                repository: repo,
                target: ViewTarget::Extension(plain),
                place: None
            },
        ]
    );
}

#[gpui::test]
fn updates_name_the_initial_root_and_refresh_metadata_without_visiting_a_new_key(
    cx: &mut TestAppContext,
) {
    let fake = FakeWindowHost::new(WindowId::from(3));
    let repo = fake.open_repository("repo");
    let host = fake.host();
    let view = id("review");
    fake.register_repository_view(
        view.clone(),
        descriptor().with_places(PlaceHandler::new(|_, _, _, _, _| {
            panic!("only reporting places")
        })),
    );
    let root = Place::new("root", "Reviews").with_data(1_u32);
    let refreshed = Place::new("root", "Reviews (2)").with_data(2_u32);
    let detail = Place::new("pull/3", "#3");
    cx.update(|cx| {
        host.navigate(&repo, ViewTarget::Extension(view.clone()), None, cx)
            .unwrap();
        host.update_place(&repo, &view, root.clone(), cx).unwrap();
        host.update_place(&repo, &view, refreshed.clone(), cx)
            .unwrap();
        host.update_place(&repo, &view, detail.clone(), cx).unwrap();
        let current = fake.remembered_place(&repo, &view).unwrap();
        assert_eq!(current.key.as_ref(), "root");
        assert_eq!(current.label.as_ref(), "Reviews (2)");
        assert_eq!(current.data::<u32>(), Some(&2));
        host.record_place(&repo, &view, detail.clone(), cx).unwrap();
        host.update_place(&repo, &view, root.clone(), cx).unwrap();
        assert_eq!(fake.remembered_place(&repo, &view), Some(detail.clone()));
        fake.close_repository(&repo, cx);
        assert!(fake.remembered_place(&repo, &view).is_none());
        assert_eq!(
            host.update_place(&repo, &view, root.clone(), cx),
            Err(HostError::RepositoryClosed)
        );
        assert_eq!(
            host.places_changed(&repo, &view, cx),
            Err(HostError::RepositoryClosed)
        );
    });
    assert!(matches!(fake.requests().as_slice(), [
        HostRequest::Navigate { .. },
        HostRequest::UpdatePlace { place: first, .. },
        HostRequest::UpdatePlace { place: second, .. },
        HostRequest::RecordPlace { place: visited, .. },
        HostRequest::UpdatePlace { place: old, .. },
    ] if first.data::<u32>() == Some(&1) && second.data::<u32>() == Some(&2) && visited == &detail && old.data::<u32>() == Some(&1)));
}

#[gpui::test]
fn a_delayed_show_selects_the_destination_before_running_its_closure(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let repo = fake.open_repository("destination");
    let origin = fake.open_repository("origin");
    let host = fake.host();
    let view = id("review");
    let place = Place::new("pull/3", "#3").with_data(3_u32);
    let held = Rc::new(RefCell::new(None));
    let built = Rc::new(Cell::new(0));
    fake.register_repository_view(
        view.clone(),
        RepositoryViewDescriptor::new("Reviews", "", {
            let built = built.clone();
            move |_, _, cx| {
                built.set(built.get() + 1);
                cx.new(|_| Empty).into()
            }
        })
        .with_places(PlaceHandler::new({
            let held = held.clone();
            let origin = origin.clone();
            let built = built.clone();
            move |context, place, restore, _, cx| {
                assert_eq!(built.get(), 1);
                assert_eq!(
                    context.window.active_repository(cx).unwrap(),
                    Some(origin.clone())
                );
                assert_eq!(place.data::<u32>(), Some(&3));
                held.replace(Some(restore));
            }
        })),
    );
    let target = ViewTarget::Extension(view.clone());
    cx.update(|cx| {
        host.navigate(&repo, target.clone(), Some(place.clone()), cx)
            .unwrap()
    });
    cx.run_until_parked();
    assert!(fake.requests().is_empty());
    assert!(fake.remembered_place(&repo, &view).is_none());
    let updated = Place::new("pull/3", "Renamed review").with_data(4_u32);
    cx.update(|cx| {
        host.update_place(&repo, &view, updated.clone(), cx)
            .unwrap();
        assert!(fake.remembered_place(&repo, &view).is_none());
    });
    let shown = Rc::new(Cell::new(false));
    held.take().unwrap().show({
        let shown = shown.clone();
        let repo = repo.clone();
        move |window, cx| {
            assert_eq!(window.window_handle().window_id(), host.id());
            assert_eq!(host.active_repository(cx).unwrap(), Some(repo));
            shown.set(true);
        }
    });
    cx.run_until_parked();
    assert!(shown.get());
    assert_eq!(
        fake.remembered_place(&repo, &view).unwrap().data::<u32>(),
        Some(&4)
    );
    assert_eq!(
        fake.requests(),
        [
            HostRequest::UpdatePlace {
                repository: repo.clone(),
                view,
                place: updated.clone()
            },
            HostRequest::Navigate {
                repository: repo,
                target,
                place: Some(updated)
            }
        ]
    );
}

#[gpui::test]
fn declining_and_dropping_leave_the_origin_visible_and_only_declines_need_refresh(
    cx: &mut TestAppContext,
) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let repo = fake.open_repository("destination");
    let origin = fake.open_repository("origin");
    let host = fake.host();
    let view = id("review");
    let target = ViewTarget::Extension(view.clone());
    let decline = Place::new("missing", "Missing");
    let cancel = Place::new("cancel", "Cancelled lookup");
    let unavailable = Place::new("hidden", "Hidden");
    fake.register_repository_view(
        view.clone(),
        descriptor().with_places(
            PlaceHandler::new(|_, place, restore, _, _| match place.key.as_ref() {
                "missing" => restore.decline(),
                "cancel" => drop(restore),
                key => panic!("unexpected preparation of {key}"),
            })
            .with_availability(|_, place, _| {
                place.key != "hidden" || place.data::<u32>().is_some()
            }),
        ),
    );
    for place in [&decline, &cancel, &unavailable] {
        cx.update(|cx| {
            host.navigate(&repo, target.clone(), Some(place.clone()), cx)
                .unwrap()
        });
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(host.active_repository(cx).unwrap(), Some(origin.clone())));
    }
    cx.update(|cx| {
        assert!(!fake.place_available(&repo, &view, &decline, cx));
        assert!(fake.place_available(&repo, &view, &cancel, cx));
        assert!(fake.place_available(&repo, &view, &unavailable.clone().with_data(1_u32), cx));
        host.update_place(&repo, &view, Place::new("root", "Review overview"), cx)
            .unwrap();
        assert!(!fake.place_available(&repo, &view, &decline, cx));
        host.places_changed(&origin, &view, cx).unwrap();
        assert!(!fake.place_available(&repo, &view, &decline, cx));
        host.places_changed(&repo, &view, cx).unwrap();
        assert!(fake.place_available(&repo, &view, &decline, cx));
        assert!(!fake.place_available(&repo, &view, &unavailable, cx));
    });
    assert_eq!(
        fake.remembered_place(&repo, &view).unwrap().key.as_ref(),
        "root"
    );
    assert!(matches!(fake.requests().as_slice(), [
        HostRequest::PlaceDeclined { place: first, .. },
        HostRequest::PlaceCancelled { place: second, .. },
        HostRequest::PlaceDeclined { place: third, .. },
        HostRequest::UpdatePlace { .. }, HostRequest::PlacesChanged { .. }, HostRequest::PlacesChanged { .. },
    ] if first == &decline && second == &cancel && third == &unavailable));
}

#[gpui::test]
fn superseded_and_closed_requests_discard_late_show_closures(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let repo = fake.open_repository("destination");
    let origin = fake.open_repository("origin");
    let host = fake.host();
    let view = id("review");
    let held = Rc::new(RefCell::new(None::<PlaceRestore>));
    fake.register_repository_view(
        view.clone(),
        descriptor().with_places(PlaceHandler::new({
            let held = held.clone();
            move |_, _, restore, _, _| {
                held.replace(Some(restore));
            }
        })),
    );
    let start = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            host.navigate(
                &repo,
                ViewTarget::Extension(view.clone()),
                Some(Place::new("pending", "Pending")),
                cx,
            )
            .unwrap()
        });
        cx.run_until_parked();
        held.take().unwrap()
    };
    let superseded = start(cx);
    cx.update(|cx| {
        host.navigate(&origin, ViewTarget::History, None, cx)
            .unwrap()
    });
    superseded.show(|_, _| panic!("superseded"));
    let closed = start(cx);
    cx.update(|cx| fake.close_repository(&repo, cx));
    closed.show(|_, _| panic!("closed"));
    cx.run_until_parked();
    assert!(matches!(
        fake.requests().as_slice(),
        [
            HostRequest::PlaceCancelled { .. },
            HostRequest::Navigate {
                target: ViewTarget::History,
                ..
            },
            HostRequest::PlaceCancelled { .. },
        ]
    ));
    cx.update(|cx| assert_eq!(host.active_repository(cx).unwrap(), Some(origin)));
}

#[gpui::test]
fn updating_a_declining_candidate_never_names_the_initial_root(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let repo = fake.open_repository("destination");
    let origin = fake.open_repository("origin");
    let view = id("review");
    fake.register_repository_view(
        view.clone(),
        descriptor().with_places(PlaceHandler::new(|context, place, restore, _, cx| {
            context
                .window
                .update_place(&context.repository, &id("review"), place.clone(), cx)
                .unwrap();
            restore.decline();
        })),
    );
    let target = ViewTarget::Extension(view.clone());
    let place = Place::new("missing", "Offline");
    cx.update(|cx| {
        fake.host()
            .navigate(&repo, target.clone(), Some(place.clone()), cx)
            .unwrap()
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(fake.host().active_repository(cx).unwrap(), Some(origin));
        assert!(fake.remembered_place(&repo, &view).is_none());
        fake.host().navigate(&repo, target, None, cx).unwrap();
    });
    cx.run_until_parked();
    assert!(matches!(
        fake.requests().last(),
        Some(HostRequest::Navigate { place: None, .. })
    ));
    cx.update(|cx| {
        fake.host()
            .record_place(&repo, &view, Place::new("overview", "Review overview"), cx)
            .unwrap();
        assert!(!fake.place_available(&repo, &view, &place, cx));
        fake.host()
            .record_place(&repo, &view, place.clone(), cx)
            .unwrap();
        assert!(fake.place_available(&repo, &view, &place, cx));
    });
}

#[gpui::test]
fn a_reveal_or_active_overlay_supersedes_preparation_and_only_show_hides_an_overlay(
    cx: &mut TestAppContext,
) {
    use crate::CanvasOverlayVisibility::{Hidden, Shown};
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let repo = fake.open_repository("project");
    let host = fake.host();
    let view = id("review");
    let overlay = id("inspector");
    let events = Rc::new(RefCell::new(Vec::new()));
    fake.register_canvas_overlay(
        overlay.clone(),
        crate::CanvasOverlayDescriptor::new(|_, _, _| panic!("no overlay UI")).on_visibility({
            let events = events.clone();
            move |_, visibility, _| events.borrow_mut().push(visibility)
        }),
    );
    let held = Rc::new(RefCell::new(None));
    fake.register_repository_view(
        view.clone(),
        descriptor().with_places(PlaceHandler::new({
            let held = held.clone();
            move |_, _, restore, _, _| {
                held.replace(Some(restore));
            }
        })),
    );
    let start = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            host.navigate(
                &repo,
                ViewTarget::Extension(view.clone()),
                Some(Place::new("item", "Review item")),
                cx,
            )
            .unwrap()
        });
        cx.run_until_parked();
        held.take().unwrap()
    };
    let replaced = start(cx);
    cx.update(|cx| {
        host.reveal_commit(&repo, &gitcomet_core::domain::CommitId("1234".into()), cx)
            .unwrap()
    });
    replaced.show(|_, _| panic!("reveal superseded the request"));
    let replaced = start(cx);
    cx.update(|cx| host.show_canvas_overlay(&repo, &overlay, cx).unwrap());
    replaced.show(|_, _| panic!("overlay superseded the request"));
    start(cx).decline();
    cx.run_until_parked();
    assert_eq!(*events.borrow(), [Shown]);
    start(cx).show(|_, _| {});
    cx.run_until_parked();
    assert_eq!(*events.borrow(), [Shown, Hidden]);
}

#[gpui::test]
fn closing_the_window_releases_the_cached_view_and_its_host_handle(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let weak = Rc::downgrade(&fake);
    let repo = fake.open_repository("project");
    let view = id("review");
    fake.register_repository_view(
        view.clone(),
        RepositoryViewDescriptor::new("Reviews", "", |context, _, cx| {
            cx.new(|cx| {
                cx.on_release(move |_, _| drop(context)).detach();
                Empty
            })
            .into()
        }),
    );
    cx.update(|cx| {
        fake.host()
            .navigate(&repo, ViewTarget::Extension(view), None, cx)
            .unwrap()
    });
    cx.run_until_parked();
    drop(fake);
    assert!(weak.upgrade().is_some());
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
}
