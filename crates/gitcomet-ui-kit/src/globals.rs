//! App-wide state lives in gpui global entities, stored by type.
//!
//! No global is ever notified: a notify invalidates every view that read the
//! global during a draw, in every window. State that views watch is declared
//! with [`observed_global_state!`](crate::observed_global_state) and emits
//! [`Changed`] after each write; all other state is declared with
//! [`global_state!`](crate::global_state) and writes silently. Read with
//! `cx.try_read_global::<T>()`.
//!
//! Only this module touches the entity behind a global: a handle to it is all
//! a notify needs, so clippy bans gpui's entity-returning global methods
//! everywhere else.
#![allow(
    clippy::disallowed_methods,
    reason = "the one module that stores and fetches global entities"
)]

use gpui::prelude::*;
use gpui::{App, Context, EventEmitter, Subscription};

/// Emitted by observed state after each write.
pub struct Changed;

/// State stored as a global entity. Declared by one of this module's macros.
pub trait GlobalState: 'static + Sized {
    /// Runs after each write made through this module.
    fn written(cx: &mut Context<Self>);
}

/// [`GlobalState`] whose writes emit [`Changed`].
pub trait ObservedState: GlobalState + EventEmitter<Changed> {}

/// [`GlobalState`] nothing subscribes to, so it can be [removed](remove).
pub trait SilentState: GlobalState {}

/// Declares state nothing subscribes to.
#[macro_export]
macro_rules! global_state {
    ($state:ty) => {
        impl $crate::globals::SilentState for $state {}
        impl $crate::globals::GlobalState for $state {
            fn written(_: &mut $crate::gpui::Context<Self>) {}
        }
    };
}

/// Declares state that views subscribe to with [`globals::subscribe`](subscribe).
#[macro_export]
macro_rules! observed_global_state {
    ($state:ty) => {
        impl $crate::gpui::EventEmitter<$crate::globals::Changed> for $state {}
        impl $crate::globals::ObservedState for $state {}
        impl $crate::globals::GlobalState for $state {
            fn written(cx: &mut $crate::gpui::Context<Self>) {
                cx.emit($crate::globals::Changed);
            }
        }
    };
}

/// Stores `value` as the `T` state, in place when one is stored already so its
/// subscribers stay attached.
pub fn set<T: GlobalState>(cx: &mut App, value: T) {
    match cx.get_global_by_type::<T>() {
        Some(entity) => entity.update(cx, |state, cx| {
            *state = value;
            T::written(cx);
        }),
        None => {
            let entity = cx.new(|_| value);
            cx.insert_global_by_type(entity.clone());
            entity.update(cx, |_, cx| T::written(cx));
        }
    }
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
    let entity = cx.get_global_by_type::<T>()?;
    Some(entity.update(cx, |state, cx| {
        let (result, wrote) = f(state);
        if wrote {
            T::written(cx);
        }
        result
    }))
}

/// Runs `f` on the `T` state, storing `T::default()` first when none is.
pub fn update_default<T: GlobalState + Default, R>(cx: &mut App, f: impl FnOnce(&mut T) -> R) -> R {
    let entity = cx.get_global_or_insert_default::<T>();
    entity.update(cx, |state, cx| {
        let result = f(state);
        T::written(cx);
        result
    })
}

/// Reads the `T` state through `f`, storing `T::default()` first when none is.
pub fn read_default<T: GlobalState + Default, R>(cx: &mut App, f: impl FnOnce(&T) -> R) -> R {
    let entity = cx.get_global_or_insert_default::<T>();
    f(entity.read(cx))
}

/// Removes the `T` state. Its value drops once nothing else holds the entity.
/// Observed state cannot be removed: storing it again would make a new entity
/// and leave every subscriber on the old one.
pub fn remove<T: SilentState>(cx: &mut App) {
    cx.extract_globals_of_type::<T>(|_, _| true);
}

/// Calls `f` after each write to the `T` state, storing `T::default()` first
/// when none is.
pub fn subscribe<T, V>(
    cx: &mut Context<V>,
    mut f: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription
where
    T: ObservedState + Default,
    V: 'static,
{
    let entity = cx.get_global_or_insert_default::<T>();
    cx.subscribe(&entity, move |view, _, _: &Changed, cx| f(view, cx))
}

/// [`subscribe`] for a caller that is not a view.
pub fn on_change<T>(cx: &mut App, mut f: impl FnMut(&mut App) + 'static) -> Subscription
where
    T: ObservedState + Default,
{
    let entity = cx.get_global_or_insert_default::<T>();
    cx.subscribe(&entity, move |_, _: &Changed, cx| f(cx))
}

#[cfg(test)]
mod tests;
