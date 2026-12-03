//! Places: where the user has been inside a repository view, as the window's
//! Back and Forward know them.
//!
//! The window keeps one timeline of places across its repository tabs and
//! their views. A view takes part by telling the host where the user is
//! ([`WindowHost::record_place`](crate::WindowHost::record_place)) and by
//! showing a place again when the host asks ([`PlaceHandler`]). The host
//! remembers the last place each view recorded for each repository, so it
//! never asks a view where it is. A view without a handler is one place,
//! named by its title.

use crate::contributions::RepositoryViewContext;
use gitcomet_ui_kit::gpui::{App, SharedString, Window};
use std::any::Any;
use std::cell::Cell;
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

/// Held by a view while it shows the place the host asked for. Places the
/// view records while it is alive are where the restore landed, so a view
/// that loads first, or lands on the nearest place because the one asked for
/// is gone, takes no step of its own and keeps what Forward leads to.
/// Dropping it ends the restore.
#[derive(Debug)]
pub struct PlaceRestore {
    pending: Rc<Cell<bool>>,
}

impl PlaceRestore {
    #[doc(hidden)]
    pub fn begin() -> (Self, PlaceRestoreWatch) {
        let pending = Rc::new(Cell::new(true));
        let watch = PlaceRestoreWatch(Rc::clone(&pending));
        (Self { pending }, watch)
    }

    /// Ends the restore; the same as dropping it.
    pub fn complete(self) {}
}

impl Drop for PlaceRestore {
    fn drop(&mut self) {
        self.pending.set(false);
    }
}

/// The host's end of a [`PlaceRestore`].
#[doc(hidden)]
#[derive(Debug)]
pub struct PlaceRestoreWatch(Rc<Cell<bool>>);

impl PlaceRestoreWatch {
    pub fn pending(&self) -> bool {
        self.0.get()
    }
}

pub type RestorePlace =
    Rc<dyn Fn(RepositoryViewContext, &Place, PlaceRestore, &mut Window, &mut App)>;
pub type PlaceAvailable = Rc<dyn Fn(&RepositoryViewContext, &Place, &App) -> bool>;

/// How a repository view shows its places again.
#[derive(Clone)]
#[non_exhaustive]
pub struct PlaceHandler {
    /// Shows the place. Called once the host has built and selected the
    /// view.
    pub restore: RestorePlace,
    /// Whether the place can still be shown; Back and Forward pass one that
    /// cannot. Every place is available unless
    /// [`Self::with_availability`] says otherwise.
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
    fn test_place_restore_is_pending_until_dropped_or_completed() {
        let (restore, watch) = PlaceRestore::begin();
        assert!(watch.pending());
        restore.complete();
        assert!(!watch.pending());

        let (restore, watch) = PlaceRestore::begin();
        drop(restore);
        assert!(!watch.pending());
    }
}
