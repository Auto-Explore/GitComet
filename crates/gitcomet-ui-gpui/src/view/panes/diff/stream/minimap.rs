#[cfg(test)]
mod tests;

use super::super::helpers::state::DiffChangeSide;
use super::super::marker_map::{EditSpan, MapView, Section, set_offset};
use super::{Context, DiffStreamView, LOADED_MARGIN, Pixels, Range, px};
use crate::theme::AppTheme;
use gitcomet_core::domain::FileStatusKind;

/// The stream's map shows about this many typical files at once: the one
/// in view and its loaded neighbours. The span comes from the files' line
/// counts, not from what has loaded, so the map's scale holds while files
/// load and unload.
const MAP_FILES: f32 = 5.;
const MIN_MAP_VIEWPORTS: f32 = 4.;
const MAX_VIEWPORTS_FOR_DISTINCT_HUNKS: f32 = 10.;

/// `MAP_FILES` files of the median estimated height.
pub(super) fn typical_span(estimates: &mut [Pixels]) -> Option<Pixels> {
    if estimates.is_empty() {
        return None;
    }
    let middle = estimates.len() / 2;
    let (_, median, _) =
        estimates.select_nth_unstable_by(middle, |a, b| f32::from(*a).total_cmp(&f32::from(*b)));
    Some(*median * MAP_FILES)
}

impl DiffStreamView {
    pub(super) fn nearby_sections(&self) -> Range<usize> {
        if self.tops.len() != self.sections.len() + 1 || self.search.is_none() {
            return 0..self.sections.len();
        }
        let handle = self.scroll.handle();
        let top = -handle.offset().y;
        let visible = self.visible_at(top, top + handle.bounds().size.height);
        visible.start.saturating_sub(LOADED_MARGIN)
            ..(visible.end + LOADED_MARGIN).min(self.sections.len())
    }

    /// A section whose height will not change when it loads: measured, a
    /// fixed card or viewport, or a one-sided file counted in lines. Files
    /// load nearest first, so a loading file moves only unsettled files
    /// beyond it.
    fn settled(&self, ix: usize) -> bool {
        self.sections.get(ix).is_some_and(|section| {
            section.measured.is_some()
                || self.placeholder(section).is_some()
                || section.display.uses_media_viewport()
                || (section.one_sided()
                    && section.entry.stats.as_ref().is_some_and(|stats| {
                        stats.additions.max(stats.deletions).unwrap_or_default() > 0
                    }))
        })
    }
}

impl MapView for DiffStreamView {
    type Lane = ();

    fn map_handle(&self, _: ()) -> gpui::ScrollHandle {
        self.scroll.handle()
    }

    fn map_theme(&self) -> AppTheme {
        self.theme
    }

    fn map_len(&self) -> usize {
        if self.dimensions.is_some() && self.tops.len() == self.sections.len() + 1 {
            self.sections.len()
        } else {
            0
        }
    }

    fn map_section(&self, ix: usize) -> Section<'_> {
        let section = &self.sections[ix];
        // The map draws only edges that hold still: an estimated file's
        // far edge moves when it loads.
        let settled = self.settled(ix);
        let block = (settled
            && section.one_sided()
            && self.placeholder(section).is_none()
            && !section.display.uses_media_viewport())
        .then_some(match section.entry.kind {
            FileStatusKind::Deleted => DiffChangeSide::Removed,
            _ => DiffChangeSide::Added,
        });
        Section {
            revision: section.view().map_or(0, |id| id.0),
            body: self.tops[ix] + self.dimensions.unwrap().1,
            boundary: (settled || self.settled(ix + 1)).then_some(self.tops[ix + 1]),
            block,
            edits: section.edits(),
            merge: None,
        }
    }

    fn map_sections(&self, start: Pixels, end: Pixels) -> Range<usize> {
        self.visible_at(start, end)
    }

    fn map_pressed(&mut self) {
        self.cancel_navigation();
    }

    fn map_span(&self, viewport: Pixels) -> Option<Pixels> {
        let viewports = (self.sections.len() as f32)
            .sqrt()
            .clamp(MIN_MAP_VIEWPORTS, MAX_VIEWPORTS_FOR_DISTINCT_HUNKS);
        Some(self.map_span.unwrap_or_default().max(viewport * viewports))
    }

    fn map_current(&self, top: Pixels, height: Pixels) -> usize {
        let viewed = self.viewed_section();
        if self.tops.get(viewed + 1).is_some_and(|end| *end > top)
            && self.tops[viewed] < top + height
        {
            viewed
        } else {
            self.top_section(top).min(self.sections.len() - 1)
        }
    }

    fn map_jump(&mut self, ix: usize, edit: EditSpan, cx: &mut Context<Self>) {
        let Some(renderer) = self.sections[ix].renderer().cloned() else {
            return;
        };
        set_offset(
            &self.scroll.handle(),
            self.tops[ix] + self.edit_offset(ix, edit),
        );
        self.note_outside_scroll(cx);
        let section = &self.sections[ix];
        self.active = Some(section.entry.key.clone());
        self.focus_step = self.active.clone();
        self.selection = super::Selection::FollowViewport;
        renderer.update(cx, |pane, cx| {
            pane.focus_map_edit(edit);
            if pane.is_markdown_preview_active()
                && let Some((_, heading, _)) = self.dimensions
            {
                pane.markdown_interaction.reveal.request_in_section(
                    edit.first,
                    self.tops[ix],
                    heading,
                );
            }
            cx.notify();
        });
    }
}

impl DiffStreamView {
    pub(super) fn edit_offset(&self, ix: usize, edit: EditSpan) -> Pixels {
        let Some((pitch, header, viewport)) = self.dimensions else {
            return px(0.);
        };
        let body = viewport - header - self.sections[ix].bottom_gutter;
        let context = (body - pitch).max(px(0.)) * 0.5;
        (edit.top - context).max(px(0.))
    }
}
