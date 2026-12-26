//! State and pure helpers shared by the diff renderer's implementations.

use super::*;

pub(in crate::view) mod editor_syntax;
pub(in crate::view) mod line_index;
mod mergetool;
pub(in crate::view) mod presentation;
pub(in crate::view) mod state;

pub(super) use editor_syntax::*;
pub(super) use line_index::*;
pub(super) use mergetool::*;
pub(super) use presentation::*;
pub(super) use state::*;
