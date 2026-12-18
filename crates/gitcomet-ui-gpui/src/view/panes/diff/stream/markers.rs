use super::{
    DiffContentMode, DiffEngine, DiffPreferences, DiffStreamView, ScanWindow, StreamSection,
};
use crate::view::components::{ScrollbarMarker, ScrollbarMarkerKind};
use crate::view::diff_utils::{SCROLLBAR_MARKER_BUCKETS, scrollbar_markers_from_visible_ranges};
use gpui::{App, Pixels, px};
use std::ops::Range;
use std::rc::Rc;

impl StreamSection {
    pub(super) fn forget_measurement(&mut self) {
        self.measured = None;
        self.bottom_gutter = px(0.);
        self.markers = None;
    }

    pub(super) fn record_markers(&mut self, markers: &[ScrollbarMarker]) -> bool {
        if self.markers.as_deref() == Some(markers) {
            return false;
        }
        self.markers = Some(markers.into());
        true
    }

    fn project_markers(
        &self,
        top: Pixels,
        end: Pixels,
        total: Pixels,
    ) -> impl Iterator<Item = ScrollbarMarker> {
        let body = (end - self.bottom_gutter - top).max(px(0.));
        let project = move |fraction: f32| (top + body * fraction) / total;
        self.markers
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(move |marker| ScrollbarMarker {
                start: project(marker.start),
                end: project(marker.end),
                kind: marker.kind,
            })
    }
}

impl DiffStreamView {
    pub(super) fn wants_markers(&self, ix: usize, preferences: &DiffPreferences) -> bool {
        let section = &self.sections[ix];
        section.display.content.unwrap_or(preferences.content_mode) == DiffContentMode::Full
            && !section.one_sided()
            && !section.display.uses_media_viewport()
            && self.placeholder(section).is_none()
    }

    fn pending_markers(&self, ix: usize, preferences: &DiffPreferences) -> bool {
        self.sections[ix].markers.is_none() && self.wants_markers(ix, preferences)
    }

    pub(super) fn marker_window(
        &mut self,
        wanted: &Range<usize>,
        preferences: &DiffPreferences,
        cx: &App,
    ) -> ScanWindow {
        while self.marker_next < self.sections.len()
            && !self.pending_markers(self.marker_next, preferences)
        {
            self.marker_next += 1;
        }
        if self.marker_next >= self.sections.len()
            || wanted.clone().any(|ix| {
                let section = &self.sections[ix];
                self.placeholder(section).is_none()
                    && section
                        .renderer()
                        .is_none_or(|renderer| !renderer.read(cx).stream_file_loaded())
            })
        {
            return ScanWindow::new();
        }
        let limit = if preferences.word_wrap || preferences.engine == DiffEngine::Difftastic {
            1
        } else {
            2
        };
        let pending = (self.marker_next..self.sections.len())
            .filter(|&ix| !wanted.contains(&ix) && self.pending_markers(ix, preferences));
        self.scan_batch(pending.take(limit))
    }

    pub(super) fn stream_markers(
        &mut self,
        tops: &Rc<[Pixels]>,
        header: Pixels,
    ) -> Vec<ScrollbarMarker> {
        if !Rc::ptr_eq(tops, &self.tops) {
            self.scrollbar_markers = None;
        }
        self.scrollbar_markers
            .get_or_insert_with(|| {
                let total = tops.last().copied().unwrap_or_default();
                if total <= px(0.) {
                    return Vec::new();
                }
                compact_markers(self.sections.iter().zip(tops.windows(2)).flat_map(
                    |(section, pair)| section.project_markers(pair[0] + header, pair[1], total),
                ))
            })
            .clone()
    }
}

fn compact_markers(mut markers: impl Iterator<Item = ScrollbarMarker>) -> Vec<ScrollbarMarker> {
    let limit = SCROLLBAR_MARKER_BUCKETS;
    let first: Vec<_> = markers.by_ref().take(limit + 1).collect();
    if first.len() <= limit {
        return first;
    }
    let ranges = first.into_iter().chain(markers).map(|marker| {
        let start = (marker.start * limit as f32) as usize;
        let end = (marker.end * limit as f32).ceil() as usize;
        let flag = match marker.kind {
            ScrollbarMarkerKind::Add => 1,
            ScrollbarMarkerKind::Remove => 2,
            ScrollbarMarkerKind::Modify => 3,
        };
        (start, end.max(start + 1), flag)
    });
    scrollbar_markers_from_visible_ranges(limit, ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_edits_share_buckets_while_sparse_edits_keep_their_positions() {
        let add = ScrollbarMarker {
            start: 0.0001,
            end: 0.0002,
            kind: ScrollbarMarkerKind::Add,
        };
        let remove = ScrollbarMarker {
            start: 0.0003,
            end: 0.0004,
            kind: ScrollbarMarkerKind::Remove,
        };
        assert_eq!(compact_markers([add, remove].into_iter()), [add, remove]);
        let markers = compact_markers((0..SCROLLBAR_MARKER_BUCKETS).flat_map(|ix| {
            let top = ix as f32 / SCROLLBAR_MARKER_BUCKETS as f32;
            [add, remove].map(|marker| ScrollbarMarker {
                start: top + marker.start,
                end: top + marker.end,
                ..marker
            })
        }));
        assert_eq!(
            markers,
            [ScrollbarMarker {
                start: 0.,
                end: 1.,
                kind: ScrollbarMarkerKind::Modify
            }]
        );
    }
}
