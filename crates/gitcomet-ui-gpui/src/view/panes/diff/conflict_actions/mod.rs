//! What a [`DiffRenderer`](super::DiffRenderer) does about a conflicted file:
//! follow the store's copy of it, and show its merge.

mod fingerprint;
mod merging;
mod searching;
mod sync;

pub(super) use merging::ShownMerge;
