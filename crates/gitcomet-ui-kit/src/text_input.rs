use super::text_model::{TextModel, TextModelSnapshot};
use crate::components::CONTROL_HEIGHT_PX;
use crate::text_truncation::{
    TextTruncationProfile, TruncatedLineLayout, shape_truncated_line_cached,
};
use crate::theme::AppTheme;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, IsZero, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Rgba, ScrollHandle,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, Window, actions, deferred, div, point,
    px, relative, size,
};
use rustc_hash::FxHashMap;
#[cfg(any(test, feature = "benchmarks"))]
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::Hash;
#[cfg(any(test, feature = "benchmarks"))]
use std::hash::Hasher;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DeleteToLineEnd,
        Enter,
        ShiftEnter,
        Left,
        Right,
        Up,
        Down,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        DocumentHome,
        DocumentEnd,
        SelectHome,
        End,
        SelectEnd,
        PageUp,
        SelectPageUp,
        PageDown,
        SelectPageDown,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        ShowCharacterPalette,
    ]
);

/// Height of single-line boxed inputs: a touch taller than the shared control
/// height so the caret keeps a few pixels of air above and below.
const SINGLE_LINE_INPUT_HEIGHT_PX: f32 = CONTROL_HEIGHT_PX + 4.0;

/// The height of a single-line field, for a control that sits beside one.
pub fn single_line_field_height(scale: crate::ui_scale::UiScale) -> gpui::Pixels {
    scale.row_height(SINGLE_LINE_INPUT_HEIGHT_PX, 32.0)
}

const MAX_UNDO_STEPS: usize = 100;
const TEXT_INPUT_GUARD_ROWS: usize = 2;
const TEXT_INPUT_PROVIDER_PREFETCH_GUARD_ROWS: usize = 24;
const TEXT_INPUT_PROVIDER_HIGHLIGHT_CACHE_LIMIT: usize = 4;
const TEXT_INPUT_MAX_LINE_SHAPE_BYTES: usize = 4 * 1024;
const TEXT_INPUT_SHAPE_CACHE_LIMIT: usize = 8 * 1024;
const TEXT_INPUT_TRUNCATION_SUFFIX: &str = "…";
const TEXT_INPUT_WRAP_SYNC_LINE_THRESHOLD: usize = 256;
const TEXT_INPUT_WRAP_FOREGROUND_BUDGET_MS: u64 = 4;
const TEXT_INPUT_WRAP_BACKGROUND_YIELD_EVERY_ROWS: usize = 100;
const TEXT_INPUT_WRAP_DIRTY_SYNC_LINE_LIMIT: usize = 128;
const TEXT_INPUT_WRAP_TAB_STOP_COLUMNS: usize = 4;
const TEXT_INPUT_WRAP_CHAR_ADVANCE_FACTOR: f32 = 0.6;
const TEXT_INPUT_CURSOR_AUTOSCROLL_RETRIES: u8 = 3;
const TEXT_INPUT_STREAMED_HIGHLIGHT_LEGACY_LINE_THRESHOLD: usize = 64;
const TEXT_INPUT_STREAMED_HIGHLIGHT_ESTIMATED_RUNS_PER_VISIBLE_LINE: usize = 2;
const TEXT_INPUT_INLINE_ACTIVE_HIGHLIGHT_CAPACITY: usize = 8;
const TEXT_INPUT_INLINE_TEXT_RUN_CAPACITY: usize = 32;
mod drag;
mod editor_line;
use editor_line::EditorLine;
mod clipboard;
mod commit_message;
mod configuration;
mod editing;
mod element;
mod folds;
mod hard_wrap;
mod highlight;
mod highlight_provider;
mod layout_cache;
mod line_starts;
use line_starts::{LineStartLookup, LineStarts};
mod platform_input;
mod render;
mod row_gaps;
mod selection;
mod shaping;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use shaping::take_wrapped_lines_shaped_for_tests;
mod state;
mod whitespace;
mod wrap;

pub use editing::utf8_edit_delta_between_texts;
pub use row_gaps::{LineGeometry, RowGap};
pub use selection::{past_within_line, scrolled_since};
pub use state::{
    HighlightProvider, HighlightProviderResult, PreparedText, TEXT_INPUT_FIELD_TEXT_INSET_PX,
    TextInput, TextInputChanged, TextInputChrome, TextInputFont, TextInputOptions, TextInputTab,
    UndoCompanion,
};
pub use wrap::WrapProjection;

#[cfg(feature = "benchmarks")]
pub use highlight::{
    benchmark_text_input_runs_legacy_visible_window,
    benchmark_text_input_runs_streamed_visible_window,
};
#[cfg(feature = "benchmarks")]
pub use shaping::benchmark_text_input_shaping_slice;
#[cfg(feature = "benchmarks")]
pub use wrap::benchmark_text_input_wrap_rows_for_line;

#[cfg(test)]
mod drag_autoscroll_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wrap_tests;
