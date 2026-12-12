//! Places: where the user has been inside a repository view, as the window's
//! Back and Forward know them.
//!
//! The window keeps one timeline of places across its repository tabs and
//! their views. A view reports visits with [`WindowHost::record_place`](crate::WindowHost::record_place)
//! and refreshes the current place with [`WindowHost::update_place`](crate::WindowHost::update_place).
//! Its [`PlaceHandler`] prepares a requested place before the host selects it.
//! A view without a handler is one place, named by its title.
//!
//! History's own visits belong to the host. A contribution can keep data with
//! one through [`WindowHost::update_history_visit`](crate::WindowHost::update_history_visit),
//! and its [`HistoryVisitHandler`] gets that data back when Back or Forward
//! returns there.

use crate::contributions::RepositoryViewContext;
use gitcomet_ui_kit::gpui::{App, SharedString, Window};
use std::any::Any;
use std::fmt;
use std::rc::Rc;

/// One place inside a repository view.
#[derive(Clone)]
pub struct Place {
    /// What makes it this place: recording a place whose key equals the
    /// current one's records nothing new.
    pub key: SharedString,
    /// The name Back and Forward list it under.
    pub label: SharedString,
    /// Whatever the view needs to show the place again.
    pub data: Option<Rc<dyn Any>>,
}

impl Place {
    pub fn new(key: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            data: None,
        }
    }

    pub fn with_data(mut self, data: impl Any) -> Self {
        self.data = Some(Rc::new(data));
        self
    }

    /// The data the place was recorded with, when it is a `T`.
    pub fn data<T: Any>(&self) -> Option<&T> {
        self.data.as_ref()?.downcast_ref()
    }
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place")
            .field("key", &self.key)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Places are the same place when their keys are.
impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Place {}

/// Applies the prepared content after the host selects the destination.
pub type ShowPlace = Box<dyn FnOnce(&mut Window, &mut App)>;

/// The owner's response to a request for a named place.
pub enum PlaceDecision {
    Show(ShowPlace),
    Decline,
}

/// The owner's single decision about a requested place. Dropping it cancels the request.
#[must_use = "dropping the restore cancels the request"]
pub struct PlaceRestore(Box<dyn FnOnce(PlaceDecision)>);

impl PlaceRestore {
    pub fn new(decide: impl FnOnce(PlaceDecision) + 'static) -> Self {
        Self(Box::new(decide))
    }

    pub fn show(self, show: impl FnOnce(&mut Window, &mut App) + 'static) {
        (self.0)(PlaceDecision::Show(Box::new(show)));
    }

    pub fn decline(self) {
        (self.0)(PlaceDecision::Decline);
    }
}

impl fmt::Debug for PlaceRestore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlaceRestore").finish_non_exhaustive()
    }
}

pub type RestorePlace =
    Rc<dyn Fn(RepositoryViewContext, &Place, PlaceRestore, &mut Window, &mut App)>;
pub type PlaceAvailable = Rc<dyn Fn(&RepositoryViewContext, &Place, &App) -> bool>;

/// How a repository view shows its places again.
#[derive(Clone)]
#[non_exhaustive]
pub struct PlaceHandler {
    /// Prepares the place before selection. The host can build the view offscreen.
    /// Put changes to the displayed view in the closure passed to [`PlaceRestore::show`].
    pub restore: RestorePlace,
    /// A cheap owner hint for the host's navigation controls. Defaults to true.
    /// Preparation can still decline a place that passed this hint.
    pub available: PlaceAvailable,
}

impl PlaceHandler {
    pub fn new(
        restore: impl Fn(RepositoryViewContext, &Place, PlaceRestore, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            restore: Rc::new(restore),
            available: Rc::new(|_, _, _| true),
        }
    }

    pub fn with_availability(
        mut self,
        available: impl Fn(&RepositoryViewContext, &Place, &App) -> bool + 'static,
    ) -> Self {
        self.available = Rc::new(available);
        self
    }
}

pub type RestoreHistoryVisit = Rc<dyn Fn(RepositoryViewContext, &dyn Any, &mut Window, &mut App)>;

/// How a contribution restores what it kept with a History visit.
#[derive(Clone)]
#[non_exhaustive]
pub struct HistoryVisitHandler {
    /// Gets the data the contribution last kept with the visit that Back,
    /// Forward or the history menu returned to, after the window shows it and
    /// state observers have run.
    pub restore: RestoreHistoryVisit,
}

impl HistoryVisitHandler {
    pub fn new(
        restore: impl Fn(RepositoryViewContext, &dyn Any, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            restore: Rc::new(restore),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_places_with_one_key_are_the_same_place_whatever_they_carry() {
        let first = Place::new("pull/7", "#7").with_data(7_u32);
        let renamed = Place::new("pull/7", "#7 · src/app.rs").with_data("other");
        assert_eq!(first, renamed);
        assert_ne!(first, Place::new("pull/8", "#7"));
    }

    #[test]
    fn test_place_data_is_read_back_by_its_type() {
        let place = Place::new("pull/7", "#7").with_data(7_u32);
        assert_eq!(place.data::<u32>(), Some(&7));
        assert_eq!(place.data::<String>(), None);
        assert_eq!(Place::new("pull/7", "#7").data::<u32>(), None);
    }

    #[test]
    fn only_the_receiver_can_apply_a_show_decision() {
        let (send, receive) = std::sync::mpsc::channel();
        let decide = send.clone();
        PlaceRestore::new(move |decision| decide.send(decision).unwrap())
            .show(|_, _| panic!("the host discarded this closure"));
        assert!(matches!(receive.try_recv(), Ok(PlaceDecision::Show(_))));
        PlaceRestore::new(move |decision| send.send(decision).unwrap()).decline();
        assert!(matches!(receive.try_recv(), Ok(PlaceDecision::Decline)));
    }

    #[test]
    fn dropping_a_restore_disconnects_the_receiver_without_a_decision() {
        let (send, receive) = std::sync::mpsc::channel();
        let restore = PlaceRestore::new(move |decision| send.send(decision).unwrap());
        assert!(matches!(
            receive.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        drop(restore);
        assert!(matches!(
            receive.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }
}
