use super::{FakeWindowHost, HostRequest};
use crate::{
    ContributionId, HostError, Place, PlaceDecision, PlaceHandler, PlaceRestore, RepositoryHandle,
    RepositoryViewContext, RepositoryViewDescriptor, ViewTarget,
};
use gitcomet_ui_kit::gpui::{AnyView, App, SharedString, Subscription, Window};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

#[cfg(test)]
mod tests;

type Owner = (RepositoryHandle, ContributionId);

#[derive(Default)]
struct ViewPlaces {
    built: Option<AnyView>,
    current: Option<SharedString>,
    known: HashMap<SharedString, Place>,
    declined: HashSet<SharedString>,
}

impl ViewPlaces {
    fn visit(&mut self, place: Place) {
        self.declined.remove(&place.key);
        self.current = Some(place.key.clone());
        self.known.insert(place.key.clone(), place);
    }

    fn refresh(&mut self, place: &Place, initial_root: bool) -> bool {
        if self.current.is_none() && initial_root {
            self.current = Some(place.key.clone());
            self.known.insert(place.key.clone(), place.clone());
            return true;
        }
        let Some(old) = self.known.get_mut(&place.key) else {
            return false;
        };
        *old = place.clone();
        true
    }
}

#[derive(Default)]
pub(super) struct FakePlaces {
    window_close: Option<Subscription>,
    pub(super) registered: HashMap<ContributionId, RepositoryViewDescriptor>,
    owners: HashMap<Owner, ViewPlaces>,
    selected: HashMap<RepositoryHandle, ContributionId>,
    next_request: u64,
    pending: Option<RequestedPlace>,
}

impl FakePlaces {
    fn owner(&mut self, repository: &RepositoryHandle, view: &ContributionId) -> &mut ViewPlaces {
        self.owners
            .entry((repository.clone(), view.clone()))
            .or_default()
    }
}

#[derive(Clone)]
struct RequestedPlace {
    id: u64,
    owner: Owner,
    named: Option<(Place, PlaceHandler)>,
}

impl RequestedPlace {
    fn cancel(&self, host: &FakeWindowHost) {
        if let Some((place, _)) = &self.named {
            host.record(HostRequest::PlaceCancelled {
                repository: self.owner.0.clone(),
                view: self.owner.1.clone(),
                place: place.clone(),
            });
        }
    }
}

struct Reply {
    host: Weak<FakeWindowHost>,
    id: u64,
}

impl Reply {
    fn take_pending(&self) -> Option<(Rc<FakeWindowHost>, RequestedPlace)> {
        let host = self.host.upgrade()?;
        let pending = host
            .places
            .borrow_mut()
            .pending
            .take_if(|pending| pending.id == self.id)?;
        Some((host, pending))
    }

    fn prepare(self, descriptor: RepositoryViewDescriptor, window: &mut Window, cx: &mut App) {
        let Some(host) = self.host.upgrade() else {
            return;
        };
        let pending = || {
            host.places
                .borrow()
                .pending
                .as_ref()
                .filter(|request| request.id == self.id)
                .cloned()
        };
        let Some(request) = pending() else { return };
        let context = host.view_context(&request.owner.0);
        host.ensure_built(&request.owner, &descriptor, &context, window, cx);
        let Some(request) = pending() else { return };
        let Some((place, handler)) = request.named else {
            self.take_pending();
            host.select_target(
                &request.owner.0,
                ViewTarget::Extension(request.owner.1),
                None,
                cx,
            );
            return;
        };
        if !(handler.available)(&context, &place, cx) {
            if self.take_pending().is_some() {
                host.record(HostRequest::PlaceDeclined {
                    repository: context.repository,
                    view: request.owner.1,
                    place,
                });
            }
            return;
        }
        let async_window = window.to_async(cx);
        let restore = PlaceRestore::new(move |decision| {
            async_window
                .spawn(async move |cx| {
                    let _ = cx.update(|window, cx| self.finish(decision, window, cx));
                })
                .detach();
        });
        (handler.restore)(context, &place, restore, window, cx);
    }

    fn finish(self, decision: PlaceDecision, window: &mut Window, cx: &mut App) {
        let Some((host, request)) = self.take_pending() else {
            return;
        };
        let Some((place, _)) = request.named else {
            return;
        };
        let (repository, view) = request.owner;
        match decision {
            PlaceDecision::Show(show) => {
                host.select_target(&repository, ViewTarget::Extension(view), Some(place), cx);
                show(window, cx);
            }
            PlaceDecision::Decline => {
                host.places
                    .borrow_mut()
                    .owner(&repository, &view)
                    .declined
                    .insert(place.key.clone());
                host.record(HostRequest::PlaceDeclined {
                    repository,
                    view,
                    place,
                });
            }
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some((host, pending)) = self.take_pending() {
            pending.cancel(&host);
        }
    }
}

impl FakeWindowHost {
    pub(super) fn watch_window_close(&self, cx: &mut App) {
        let mut places = self.places.borrow_mut();
        places.window_close.get_or_insert_with(|| {
            let host = self.weak.clone();
            cx.on_window_closed(move |cx, closed| {
                if let Some(host) = host.upgrade()
                    && closed == host.window
                {
                    let repositories = host.open.borrow().clone();
                    for repository in repositories {
                        host.close_repository(&repository, cx);
                    }
                }
            })
        });
    }

    pub(super) fn navigation_window_open(&self, cx: &App) -> bool {
        self.places.borrow().window_close.is_none()
            || cx
                .windows()
                .iter()
                .any(|window| window.window_id() == self.window)
    }

    /// Registers the descriptor the fake uses to build a view and prepare named places.
    pub fn register_repository_view(
        &self,
        id: ContributionId,
        descriptor: RepositoryViewDescriptor,
    ) {
        self.places.borrow_mut().registered.insert(id, descriptor);
    }

    /// The last named place this repository's view visited or reported as its root.
    pub fn remembered_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
    ) -> Option<Place> {
        let places = self.places.borrow();
        let owner = places.owners.get(&(repository.clone(), view.clone()))?;
        owner.known.get(owner.current.as_ref()?).cloned()
    }

    /// Whether this place is eligible under the owner's hint and previous declines.
    pub fn place_available(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: &Place,
        cx: &App,
    ) -> bool {
        let Ok(handler) = self.place_handler(view) else {
            return false;
        };
        if !self.open.borrow().contains(repository)
            || self
                .places
                .borrow()
                .owners
                .get(&(repository.clone(), view.clone()))
                .is_some_and(|owner| owner.declined.contains(&place.key))
        {
            return false;
        }
        (handler.available)(&self.view_context(repository), place, cx)
    }

    fn place_handler(&self, view: &ContributionId) -> Result<PlaceHandler, HostError> {
        self.places
            .borrow()
            .registered
            .get(view)
            .and_then(|view| view.places.clone())
            .ok_or(HostError::Unsupported)
    }

    fn view_context(&self, repository: &RepositoryHandle) -> RepositoryViewContext {
        RepositoryViewContext {
            window: self.weak.upgrade().expect("live fake host").host(),
            repository: repository.clone(),
        }
    }

    fn ensure_built(
        &self,
        owner: &Owner,
        descriptor: &RepositoryViewDescriptor,
        context: &RepositoryViewContext,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self
            .places
            .borrow()
            .owners
            .get(owner)
            .is_some_and(|state| state.built.is_some())
        {
            return;
        }
        let built = (descriptor.build)(context.clone(), window, cx);
        if self.open.borrow().contains(&owner.0) {
            self.places
                .borrow_mut()
                .owners
                .entry(owner.clone())
                .or_default()
                .built = Some(built);
        }
    }

    pub(super) fn navigate_to(
        &self,
        repository: &RepositoryHandle,
        target: ViewTarget,
        place: Option<Place>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let ViewTarget::Extension(view) = &target else {
            if place.is_some() {
                return Err(HostError::Unsupported);
            }
            self.cancel_navigation();
            self.select_target(repository, target, None, cx);
            return Ok(());
        };
        let descriptor = self
            .places
            .borrow()
            .registered
            .get(view)
            .cloned()
            .ok_or(HostError::Unsupported)?;
        let owner = (repository.clone(), view.clone());
        let place = place.or_else(|| {
            if self.active.borrow().as_ref() == Some(repository) {
                None
            } else {
                self.remembered_place(repository, view)
            }
        });
        let handle = cx
            .windows()
            .into_iter()
            .find(|handle| handle.window_id() == self.window);
        let named = match (place, descriptor.places.clone()) {
            (Some(place), Some(handler)) if handle.is_some() => Some((place, handler)),
            (Some(_), _) => return Err(HostError::Unsupported),
            (None, _) => None,
        };
        self.cancel_navigation();
        let Some(handle) = handle else {
            self.select_target(repository, target, None, cx);
            return Ok(());
        };
        self.watch_window_close(cx);
        let mut places = self.places.borrow_mut();
        places.next_request += 1;
        let id = places.next_request;
        places.pending = Some(RequestedPlace { id, owner, named });
        let reply = Reply {
            host: self.weak.clone(),
            id,
        };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| reply.prepare(descriptor, window, cx));
        });
        Ok(())
    }

    fn select_target(
        &self,
        repository: &RepositoryHandle,
        target: ViewTarget,
        place: Option<Place>,
        cx: &mut App,
    ) {
        match &target {
            ViewTarget::Extension(view) => {
                self.activate_repository_canvas(repository, cx);
                let mut places = self.places.borrow_mut();
                places.selected.insert(repository.clone(), view.clone());
                if let Some(place) = &place {
                    places.owner(repository, view).visit(place.clone());
                }
            }
            ViewTarget::History => self.select_history(repository, cx),
        }
        self.record(HostRequest::Navigate {
            repository: repository.clone(),
            target,
            place,
        });
    }

    pub(super) fn select_history(&self, repository: &RepositoryHandle, cx: &mut App) {
        self.activate_repository_canvas(repository, cx);
        self.places.borrow_mut().selected.remove(repository);
    }

    pub(super) fn cancel_navigation(&self) {
        if let Some(pending) = self.places.borrow_mut().pending.take() {
            pending.cancel(self);
        }
    }

    pub(super) fn forget_repository_places(&self, repository: &RepositoryHandle) {
        if self.active.borrow().as_ref() == Some(repository)
            || self
                .places
                .borrow()
                .pending
                .as_ref()
                .is_some_and(|pending| &pending.owner.0 == repository)
        {
            self.cancel_navigation();
        }
        let mut places = self.places.borrow_mut();
        places.selected.remove(repository);
        places.owners.retain(|(repo, _), _| repo != repository);
    }

    pub(super) fn visit(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: Place,
    ) -> Result<(), HostError> {
        self.place_handler(view)?;
        if self.active.borrow().as_ref() == Some(repository)
            && !self.shown_overlays.borrow().contains_key(repository)
            && self.places.borrow().selected.get(repository) == Some(view)
        {
            self.cancel_navigation();
        }
        let mut places = self.places.borrow_mut();
        let owner = places.owner(repository, view);
        owner.visit(place.clone());
        self.record(HostRequest::RecordPlace {
            repository: repository.clone(),
            view: view.clone(),
            place,
        });
        Ok(())
    }

    pub(super) fn refresh_place(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
        place: Place,
    ) -> Result<(), HostError> {
        self.place_handler(view)?;
        let mut places = self.places.borrow_mut();
        let pending = places
            .pending
            .as_mut()
            .filter(|p| &p.owner.0 == repository && &p.owner.1 == view)
            .and_then(|p| p.named.as_mut())
            .filter(|(old, _)| old == &place);
        let refreshing_pending = pending.is_some();
        if let Some((old, _)) = pending {
            *old = place.clone();
        }
        let owner = places.owner(repository, view);
        if owner.refresh(&place, !refreshing_pending) || refreshing_pending {
            self.record(HostRequest::UpdatePlace {
                repository: repository.clone(),
                view: view.clone(),
                place,
            });
        }
        Ok(())
    }

    pub(super) fn refresh_availability(
        &self,
        repository: &RepositoryHandle,
        view: &ContributionId,
    ) -> Result<(), HostError> {
        self.place_handler(view)?;
        if let Some(owner) = self
            .places
            .borrow_mut()
            .owners
            .get_mut(&(repository.clone(), view.clone()))
        {
            owner.declined.clear();
        }
        self.record(HostRequest::PlacesChanged {
            repository: repository.clone(),
            view: view.clone(),
        });
        Ok(())
    }
}
