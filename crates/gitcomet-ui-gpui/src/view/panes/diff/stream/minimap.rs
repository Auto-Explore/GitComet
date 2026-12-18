#[cfg(test)]
mod tests;

use super::super::helpers::state::DiffChangeSide;
use super::super::marker_map::{EditSpan, MapView, Section, set_offset};
use super::{Context, DiffStreamView, LOADED_MARGIN, Pixels, Range, px};
use crate::theme::AppTheme;
use gitcomet_core::domain::FileStatusKind;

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
        let block = (section.one_sided()
            && self.placeholder(section).is_none()
            && !section.display.uses_media_viewport())
        .then_some(match section.entry.kind {
            FileStatusKind::Deleted => DiffChangeSide::Removed,
            _ => DiffChangeSide::Added,
        });
        Section {
            revision: section.view().map_or(0, |id| id.0),
            body: self.tops[ix] + self.dimensions.unwrap().1,
            boundary: Some(self.tops[ix + 1]),
            block,
            edits: section.edits(),
        }
    }

    fn map_sections(&self, start: Pixels, end: Pixels) -> Range<usize> {
        self.visible_at(start, end)
    }

    fn map_pressed(&mut self) {
        self.cancel_navigation();
    }

    fn map_available(&self, top: Pixels, height: Pixels, _: Pixels) -> Range<Pixels> {
        let visible = self.visible_at(top, top + height);
        let mut start = visible.start;
        let mut end = visible.end;
        let known = |ix: usize| {
            let section = &self.sections[ix];
            self.placeholder(section).is_some()
                || section.display.uses_media_viewport()
                || (section.live.is_some() && section.measured.is_some())
        };
        while start > visible.start.saturating_sub(LOADED_MARGIN) && known(start - 1) {
            start -= 1;
        }
        while end < (visible.end + LOADED_MARGIN).min(self.sections.len()) && known(end) {
            end += 1;
        }
        self.tops[start]..self.tops[end]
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
            pane.clear_diff_text_selection();
            pane.diff_selection_range = None;
            if pane.is_markdown_preview_active() {
                pane.diff_focused_change_block = None;
                pane.diff_selection_anchor = Some(edit.first);
                if let Some((_, heading, _)) = self.dimensions {
                    pane.markdown_interaction.reveal.request_in_section(
                        edit.first,
                        self.tops[ix],
                        heading,
                    );
                }
            } else {
                let target = pane.diff_visual_ix_for_source_visible_ix(edit.first);
                pane.diff_selection_anchor = Some(target);
                pane.diff_focused_change_block =
                    Some(super::super::helpers::state::DiffFocusedChangeBlock {
                        anchor: target,
                        rows: edit.first..edit.end,
                        sides: edit.sides,
                        layout: pane.diff_visible_layout_key(),
                    });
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
