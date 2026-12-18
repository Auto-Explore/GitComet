use super::super::helpers::state::DiffChangeSides;
use super::super::marker_map::{EditSpan, Layout};
use super::{Loadable, MeasuredBody, NON_ROW_BODY_ROWS, StreamSection};
use gpui::{App, px};

impl StreamSection {
    pub(super) fn forget_measurement(&mut self) {
        self.measured = None;
        self.bottom_gutter = px(0.);
        self.clear_edits();
    }

    pub(super) fn clear_edits(&mut self) {
        if let Some(live) = &mut self.live {
            live.edits.clear();
        }
    }

    pub(super) fn edits(&self) -> &[EditSpan] {
        self.live.as_ref().map_or(&[], |live| &live.edits.spans)
    }

    pub(super) fn measure_markdown(&mut self, indexed: bool, cx: &mut App) {
        self.bottom_gutter = px(0.);
        let Some(live) = &mut self.live else { return };
        let pane = live.renderer.read(cx);
        if self.measured.is_none() {
            pane.markdown_diff_layout().forget_width();
        }
        let revision = pane.stream_markdown_layout();
        if live.edits.layout == Some(Layout::Markdown { revision, indexed }) {
            return;
        }
        let previously_measured = matches!(self.measured, Some(MeasuredBody::Document(_)))
            && matches!(live.edits.layout, Some(Layout::Markdown { revision: old, .. }) if old.0 == revision.0 && old.1 == revision.1 && old.2 == revision.2);
        if previously_measured
            && indexed
            && matches!(
                live.edits.layout,
                Some(Layout::Markdown { indexed: true, .. })
            )
            && pane
                .markdown_diff_layout()
                .apply_stream_offsets(|ix, top, bottom| {
                    let edit = &mut live.edits.spans[ix];
                    edit.top += top;
                    edit.bottom += bottom;
                })
        {
            live.edits.layout = Some(Layout::Markdown { revision, indexed });
            return;
        }
        live.edits.clear();
        let mut record = |top, bottom, row: usize, flags: u8| {
            live.edits.spans.push(EditSpan {
                top,
                bottom,
                first: row,
                end: row + 1,
                sides: DiffChangeSides {
                    removed: flags & 2 != 0,
                    added: flags & 1 != 0,
                },
            });
        };
        let height = live.renderer.update(cx, |pane, cx| {
            pane.stream_markdown_measurement(if indexed { Some(&mut record) } else { None }, cx)
        });
        let pane = live.renderer.read(cx);
        if let Some(height) = height {
            if !previously_measured {
                self.measured = Some(MeasuredBody::Document(height));
            }
            live.edits.layout = Some(Layout::Markdown {
                revision: pane.stream_markdown_layout(),
                indexed,
            });
        } else if !pane.is_file_preview_active()
            && (!matches!(
                pane.rendered_file_diff_loadable(),
                Some(Loadable::Ready(Some(_)))
            ) || matches!(pane.diff_markdown.preview, Loadable::Error(_)))
        {
            self.measured = Some(MeasuredBody::Rows(NON_ROW_BODY_ROWS));
            live.edits.empty();
        }
    }
}
