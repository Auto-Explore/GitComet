//! A progress card an extension shows for its own long work, drawn by the
//! host as its cards for fetch and pull are.

use crate::HostedAction;
use gitcomet_ui_kit::gpui::{App, SharedString};
use std::rc::Rc;

/// What a progress card says from its first frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressCardSpec {
    /// The work, such as `Downloading update…`.
    pub title: SharedString,
    /// What it is for, such as a product and version.
    pub subtitle: SharedString,
    /// Stops the work; the card shows it as its one button. The extension
    /// closes the card once the work has stopped.
    pub stop: Option<HostedAction>,
}

/// Where the work stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressUpdate {
    /// The step under way, such as `Receiving`.
    pub phase: SharedString,
    /// How far along, 0 to 100; `None` while that is unknown.
    pub percent: Option<u8>,
    pub detail: Option<ProgressDetail>,
}

/// The measure under a card's bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressDetail {
    /// Items handled so far, with no known total.
    Count(u64),
    /// Bytes moved of a known total. The host writes both as sizes and works
    /// out the speed from successive updates.
    Transfer { done: u64, total: u64 },
}

/// What the host implements behind a [`ProgressCard`].
#[doc(hidden)]
pub trait ProgressCardImpl {
    fn set(&self, update: ProgressUpdate, cx: &mut App);
    fn close(&self, cx: &mut App);
    /// The handle went without [`ProgressCard::close`]: no `App` is at hand,
    /// so the host removes the card when it next paints.
    fn release(&self);
}

/// A card opened with [`WindowHost::progress`](crate::WindowHost::progress).
/// Closing or dropping it removes the card; say how the work ended with
/// [`WindowHost::toast`](crate::WindowHost::toast).
#[must_use = "dropping the handle removes the card"]
pub struct ProgressCard(Rc<dyn ProgressCardImpl>);

impl ProgressCard {
    #[doc(hidden)]
    pub fn new(card: Rc<dyn ProgressCardImpl>) -> Self {
        Self(card)
    }

    /// Replaces what the card shows. Nothing once its window has closed.
    pub fn set(&self, update: ProgressUpdate, cx: &mut App) {
        self.0.set(update, cx);
    }

    /// Removes the card now.
    pub fn close(self, cx: &mut App) {
        self.0.close(cx);
    }
}

impl Drop for ProgressCard {
    fn drop(&mut self) {
        self.0.release();
    }
}
