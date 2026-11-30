use super::width_cache_key;
use gpui::Pixels;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct PathAlignmentLayoutKey {
    pub width_key: Option<u32>,
    pub style_key: u64,
}

impl PathAlignmentLayoutKey {
    fn new(max_width: Option<Pixels>, style_key: u64) -> Self {
        Self {
            width_key: max_width.map(width_cache_key),
            style_key,
        }
    }
}

#[derive(Clone, Default)]
pub struct PathTruncationAlignmentGroup(Rc<RefCell<PathAlignmentState>>);

/// The leftmost ellipsis the rows of one render reported, per layout key.
///
/// Rows report while they are measured and read the anchor back when they
/// paint, after every visible row has been measured, so a frame aligns itself
/// and nothing carries over to the next. A list's rows can differ in width
/// (with and without a stat column), hence one anchor per key.
#[derive(Debug, Default)]
struct PathAlignmentState {
    visible_signature: Option<u64>,
    anchors: Vec<(PathAlignmentLayoutKey, Pixels)>,
    /// The key the last report used.
    current: Option<PathAlignmentLayoutKey>,
    #[cfg(any(test, feature = "test-support"))]
    painted_ellipsis: Vec<Pixels>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathAlignmentSnapshot {
    pub visible_signature: Option<u64>,
    pub layout_key: Option<PathAlignmentLayoutKey>,
    pub anchor: Option<Pixels>,
}

impl PathAlignmentState {
    fn anchor(&self, layout_key: PathAlignmentLayoutKey) -> Option<Pixels> {
        self.anchors
            .iter()
            .find(|(key, _)| *key == layout_key)
            .map(|(_, anchor)| *anchor)
    }
}

impl PathTruncationAlignmentGroup {
    pub fn visible_rows(&self, visible_signature: u64) -> Self {
        self.begin_visible_rows(visible_signature);
        self.clone()
    }

    /// Starts a render's rows. gpui's uniform list renders and measures an
    /// item on its own before the visible rows; what that pass reported is
    /// dropped here.
    pub(super) fn begin_visible_rows(&self, visible_signature: u64) {
        let mut state = self.0.borrow_mut();
        state.visible_signature = Some(visible_signature);
        state.anchors.clear();
        state.current = None;
        #[cfg(any(test, feature = "test-support"))]
        state.painted_ellipsis.clear();
    }

    /// Called while a row is measured, with where its own truncation put the
    /// ellipsis.
    pub fn report_natural_ellipsis(
        &self,
        max_width: Option<Pixels>,
        style_key: u64,
        ellipsis_x: Pixels,
    ) {
        let layout_key = PathAlignmentLayoutKey::new(max_width, style_key);
        let mut state = self.0.borrow_mut();
        state.current = Some(layout_key);
        match state.anchors.iter_mut().find(|(key, _)| *key == layout_key) {
            Some((_, anchor)) => *anchor = (*anchor).min(ellipsis_x),
            None => state.anchors.push((layout_key, ellipsis_x)),
        }
    }

    /// The anchor of this render's rows. Complete only once they have all
    /// been measured, so rows read it when they paint.
    pub fn anchor_for_paint(&self, max_width: Option<Pixels>, style_key: u64) -> Option<Pixels> {
        self.0
            .borrow()
            .anchor(PathAlignmentLayoutKey::new(max_width, style_key))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_painted_ellipsis(&self, ellipsis_x: Pixels) {
        self.0.borrow_mut().painted_ellipsis.push(ellipsis_x);
    }

    /// Where each truncated row of the last render painted its ellipsis.
    #[cfg(any(test, feature = "test-support"))]
    pub fn painted_ellipsis_for_test(&self) -> Vec<Pixels> {
        self.0.borrow().painted_ellipsis.clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn snapshot_for_test(&self) -> PathAlignmentSnapshot {
        let state = self.0.borrow();
        PathAlignmentSnapshot {
            visible_signature: state.visible_signature,
            layout_key: state.current,
            anchor: state.current.and_then(|key| state.anchor(key)),
        }
    }
}
