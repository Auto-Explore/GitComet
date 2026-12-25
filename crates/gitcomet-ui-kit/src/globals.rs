//! App-wide state lives in gpui globals, stored by type.
//!
//! gpui tells a global's observers of every mutable access to it, whether or
//! not that access wrote. State that views watch is therefore declared with
//! [`observed_global_state!`](crate::observed_global_state) and announces its
//! writes through a [`Changed`] marker global; all other state is declared with
//! [`global_state!`](crate::global_state) and writes silently. Read with
//! `cx.try_global::<T>()`.
//!
//! Only this module writes a global: a write made directly reaches no
//! subscriber, so clippy bans gpui's own global writes and observers everywhere
//! else.
#![allow(
    clippy::disallowed_methods,
    reason = "the one module that writes and observes globals"
)]

use gpui::{App, Context, Global, Subscription};
use std::marker::PhantomData;

/// Stored after each write to the observed state `T`, for its subscribers.
pub struct Changed<T>(PhantomData<T>);

impl<T: 'static> Global for Changed<T> {}

/// Tells `T`'s subscribers of a write. Called by the macros of this module.
#[doc(hidden)]
pub fn announce<T: ObservedState>(cx: &mut App) {
    cx.set_global(Changed::<T>(PhantomData));
}

/// State stored as a gpui global. Declared by one of this module's macros.
pub trait GlobalState: Global + Sized {
    /// Runs after each write made through this module.
    fn written(cx: &mut App);
}

/// [`GlobalState`] whose writes reach the callbacks given to [`subscribe`] and
/// [`on_change`].
pub trait ObservedState: GlobalState {}

/// [`GlobalState`] nothing subscribes to, so it can be [removed](remove).
pub trait SilentState: GlobalState {}

/// Declares state nothing subscribes to.
#[macro_export]
macro_rules! global_state {
    ($state:ty) => {
        impl $crate::gpui::Global for $state {}
        impl $crate::globals::SilentState for $state {}
        impl $crate::globals::GlobalState for $state {
            fn written(_: &mut $crate::gpui::App) {}
        }
    };
}

/// Declares state that views subscribe to with [`globals::subscribe`](subscribe).
#[macro_export]
macro_rules! observed_global_state {
    ($state:ty) => {
        impl $crate::gpui::Global for $state {}
        impl $crate::globals::ObservedState for $state {}
        impl $crate::globals::GlobalState for $state {
            fn written(cx: &mut $crate::gpui::App) {
                $crate::globals::announce::<Self>(cx);
            }
        }
    };
}

/// Stores `value` as the `T` state.
pub fn set<T: GlobalState>(cx: &mut App, value: T) {
    cx.set_global(value);
    T::written(cx);
}

/// Runs `f` on the `T` state, if one is stored.
pub fn update<T: GlobalState, R>(cx: &mut App, f: impl FnOnce(&mut T) -> R) -> Option<R> {
    update_if(cx, |state| (f(state), true))
}

/// Runs `f` on the `T` state, if one is stored. `f` returns its result and
/// whether it wrote: subscribers hear only of a write.
pub fn update_if<T: GlobalState, R>(
    cx: &mut App,
    f: impl FnOnce(&mut T) -> (R, bool),
) -> Option<R> {
    if !cx.has_global::<T>() {
        return None;
    }
    let (result, wrote) = f(cx.global_mut::<T>());
    if wrote {
        T::written(cx);
    }
    Some(result)
}

/// Runs `f` on the `T` state, storing `T::default()` first when none is.
pub fn update_default<T: GlobalState + Default, R>(cx: &mut App, f: impl FnOnce(&mut T) -> R) -> R {
    let result = f(cx.default_global::<T>());
    T::written(cx);
    result
}

/// Reads the `T` state through `f`, storing `T::default()` first when none is.
pub fn read_default<T: GlobalState + Default, R>(cx: &mut App, f: impl FnOnce(&T) -> R) -> R {
    store_default::<T>(cx);
    f(cx.global::<T>())
}

/// Removes the `T` state. Observed state cannot be removed: its subscribers
/// would not hear of it.
pub fn remove<T: SilentState>(cx: &mut App) {
    if cx.has_global::<T>() {
        cx.remove_global::<T>();
    }
}

/// Calls `f` after the writes of each update to the `T` state, storing
/// `T::default()` first when none is.
pub fn subscribe<T, V>(
    cx: &mut Context<V>,
    f: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription
where
    T: ObservedState + Default,
    V: 'static,
{
    store_default::<T>(cx);
    cx.observe_global::<Changed<T>>(f)
}

/// [`subscribe`] for a caller that is not a view.
pub fn on_change<T>(cx: &mut App, f: impl FnMut(&mut App) + 'static) -> Subscription
where
    T: ObservedState + Default,
{
    store_default::<T>(cx);
    cx.observe_global::<Changed<T>>(f)
}

fn store_default<T: GlobalState + Default>(cx: &mut App) {
    if !cx.has_global::<T>() {
        cx.set_global(T::default());
    }
}

#[cfg(test)]
mod tests;
