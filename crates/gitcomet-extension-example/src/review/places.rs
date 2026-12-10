use super::{extension_id, reviews};
use gitcomet_extension_api::{
    ContributionId, Place, PlaceHandler, RefMenuTarget, RepositoryHandle, RepositoryViewContext,
};
use gitcomet_ui_kit::gpui::App;

const OVERVIEW: &str = "overview";

pub(super) fn view_id() -> ContributionId {
    extension_id()
        .contribution("review")
        .expect("valid Review view id")
}

pub(super) fn overview() -> Place {
    Place::new(OVERVIEW, "Review overview")
}

struct CachedReview {
    repository: RepositoryHandle,
    target: RefMenuTarget,
}

fn revision_key(target: &RefMenuTarget) -> Option<String> {
    Some(match target {
        RefMenuTarget::LocalBranch { name } => format!("refs/heads/{name}"),
        RefMenuTarget::RemoteBranch { remote, branch } => format!("refs/remotes/{remote}/{branch}"),
        RefMenuTarget::Commit { id } => format!("commit/{}", id.as_ref()),
        _ => return None,
    })
}

fn with_snapshot(place: Place, repository: &RepositoryHandle, target: &RefMenuTarget) -> Place {
    place.with_data(CachedReview {
        repository: repository.clone(),
        target: target.clone(),
    })
}

fn cached_revision(
    repository: &RepositoryHandle,
    place: &Place,
    cx: &mut App,
) -> Option<RefMenuTarget> {
    let matches_key =
        |target: &RefMenuTarget| revision_key(target).as_deref() == Some(place.key.as_ref());
    if let Some(cached) = place.data::<CachedReview>()
        && &cached.repository == repository
        && matches_key(&cached.target)
    {
        return Some(cached.target.clone());
    }
    reviews(cx)
        .read(cx)
        .pages
        .get(repository)?
        .latest
        .as_ref()
        .filter(|target| matches_key(target))
        .cloned()
}

pub(super) fn handler() -> PlaceHandler {
    PlaceHandler::new(|context, place, restore, _, cx| {
        let repository = context.repository;
        if place.key == OVERVIEW {
            restore.show(move |_, cx| select(&repository, None, cx));
            return;
        }
        let Some(target) = cached_revision(&repository, place, cx) else {
            restore.decline();
            return;
        };
        let snapshot = with_snapshot(place.clone(), &repository, &target);
        let _ = context
            .window
            .update_place(&repository, &view_id(), snapshot, cx);
        restore.show(move |_, cx| select(&repository, Some(target), cx));
    })
}

pub(super) fn visit(context: &RepositoryViewContext, target: Option<RefMenuTarget>, cx: &mut App) {
    let place = match &target {
        Some(target) => {
            let Some(key) = revision_key(target) else {
                return;
            };
            let place = Place::new(key, format!("Review · {}", target.revision()));
            with_snapshot(place, &context.repository, target)
        }
        None => overview(),
    };
    if context
        .window
        .record_place(&context.repository, &view_id(), place, cx)
        .is_ok()
    {
        select(&context.repository, target, cx);
    }
}

fn select(repository: &RepositoryHandle, target: Option<RefMenuTarget>, cx: &mut App) {
    reviews(cx).update(cx, |reviews, cx| {
        reviews
            .pages
            .entry(repository.clone())
            .or_default()
            .selected = target;
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::{RepositoryViewContext, cached_revision, reviews, view_id, visit};
    use crate::review::{ReviewExtension, mark_ref_reviewed};
    use gitcomet_extension_api::fake_host::{FakeWindowHost, HostRequest};
    use gitcomet_extension_api::{Place, RefMenuContext, RefMenuTarget, Registry, ViewTarget};
    use std::rc::Rc;

    fn review_host(window: gpui::WindowId) -> Rc<FakeWindowHost> {
        let fake = FakeWindowHost::new(window);
        let registry = Registry::build(vec![Box::new(ReviewExtension)]).unwrap();
        let (id, descriptor) = registry
            .repository_views()
            .iter()
            .find(|(id, _)| id == &view_id())
            .unwrap();
        fake.register_repository_view(id.clone(), descriptor.clone());
        fake
    }

    #[gpui::test]
    fn a_missing_review_can_open_after_its_owner_caches_it(cx: &mut gpui::TestAppContext) {
        let window = cx.add_window(|_, _| gpui::Empty);
        let fake = review_host(window.window_id());
        let repo = fake.open_repository("reviewed");
        let origin = fake.open_repository("origin");
        let host = fake.host();
        let target = RefMenuTarget::LocalBranch {
            name: "topic".into(),
        };
        let place = Place::new("refs/heads/topic", "Topic review");
        let open = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                host.navigate(
                    &repo,
                    ViewTarget::Extension(view_id()),
                    Some(place.clone()),
                    cx,
                )
                .unwrap()
            });
            cx.run_until_parked();
        };
        open(cx);
        cx.update(|cx| {
            assert_eq!(host.active_repository(cx).unwrap(), Some(origin));
            assert!(!fake.place_available(&repo, &view_id(), &place, cx));
            assert!(
                reviews(cx)
                    .read(cx)
                    .pages
                    .get(&repo)
                    .and_then(|pages| pages.selected.as_ref())
                    .is_none()
            );
        });
        assert!(matches!(
            fake.requests().last(),
            Some(HostRequest::PlaceDeclined { .. })
        ));
        window
            .update(cx, |_, window, cx| {
                mark_ref_reviewed(
                    RefMenuContext {
                        window: host.clone(),
                        repository: repo.clone(),
                        target: target.clone(),
                    },
                    window,
                    cx,
                )
            })
            .unwrap();
        cx.update(|cx| assert!(fake.place_available(&repo, &view_id(), &place, cx)));
        open(cx);
        cx.update(|cx| {
            assert_eq!(host.active_repository(cx).unwrap(), Some(repo.clone()));
            assert_eq!(
                reviews(cx).read(cx).pages[&repo].selected.as_ref(),
                Some(&target)
            );
        });
        assert!(matches!(fake.requests().as_slice(),
            [.., HostRequest::UpdatePlace { place: snapshot, .. }, HostRequest::Navigate { place: Some(shown), .. }]
            if shown == &place && snapshot.label == place.label && shown.data::<super::CachedReview>().is_some()
        ));
        let saved = fake.remembered_place(&repo, &view_id()).unwrap();
        cx.update(|cx| {
            let replacement = RefMenuTarget::RemoteBranch {
                remote: "upstream".into(),
                branch: "topic".into(),
            };
            reviews(cx).update(cx, |reviews, _| {
                reviews.pages.get_mut(&repo).unwrap().latest = Some(replacement)
            });
            assert_eq!(cached_revision(&repo, &saved, cx), Some(target));
            assert!(cached_revision(&repo, &place, cx).is_none());
        });
    }

    #[gpui::test]
    fn a_visited_review_carries_its_offline_snapshot_for_that_repository(
        cx: &mut gpui::TestAppContext,
    ) {
        let window = cx.add_window(|_, _| gpui::Empty);
        let fake = review_host(window.window_id());
        let repository = fake.open_repository("project");
        let other = fake.open_repository("other");
        let context = RepositoryViewContext {
            window: fake.host(),
            repository: repository.clone(),
        };
        let target = RefMenuTarget::LocalBranch {
            name: "topic".into(),
        };
        cx.update(|cx| visit(&context, Some(target.clone()), cx));
        let place = fake.remembered_place(&repository, &view_id()).unwrap();
        cx.update(|cx| {
            visit(&context, None, cx);
            assert!(reviews(cx).read(cx).pages[&repository].latest.is_none());
            assert_eq!(cached_revision(&other, &place, cx), None);
            context
                .window
                .navigate(
                    &repository,
                    ViewTarget::Extension(view_id()),
                    Some(place),
                    cx,
                )
                .unwrap();
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                reviews(cx).read(cx).pages[&repository].selected.as_ref(),
                Some(&target)
            );
        });
    }

    #[test]
    fn local_and_remote_branches_with_the_same_spelling_have_distinct_places() {
        let local = RefMenuTarget::LocalBranch {
            name: "origin/topic".into(),
        };
        let remote = RefMenuTarget::RemoteBranch {
            remote: "origin".into(),
            branch: "topic".into(),
        };
        assert_eq!(local.revision(), remote.revision());
        assert_eq!(
            super::revision_key(&local).as_deref(),
            Some("refs/heads/origin/topic")
        );
        assert_eq!(
            super::revision_key(&remote).as_deref(),
            Some("refs/remotes/origin/topic")
        );
    }
}
