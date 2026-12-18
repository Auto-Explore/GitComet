use super::super::helpers::state::{
    DiffChangeSides, DiffVisibleLayoutKey, DiffWrapVisibleCacheKey,
};
use super::super::marker_map::EditSpan;
use super::{DiffRenderer, DiffViewMode, Loadable, MeasuredBody, NON_ROW_BODY_ROWS, StreamSection};
use gpui::{App, Pixels, px};

#[derive(PartialEq)]
enum Layout {
    Empty,
    Source {
        generation: u64,
        visible: DiffVisibleLayoutKey,
        wrap: Option<DiffWrapVisibleCacheKey>,
        tab_width: usize,
        pitch: Pixels,
    },
    Markdown {
        revision: (u64, u64, DiffViewMode, u64),
        indexed: bool,
    },
}

#[derive(Default)]
pub(super) struct EditIndex {
    layout: Option<Layout>,
    pub spans: Vec<EditSpan>,
}

impl EditIndex {
    pub(super) fn clear(&mut self) {
        self.layout = None;
        self.spans.clear();
    }

    pub(super) fn empty(&mut self) {
        self.layout = Some(Layout::Empty);
        self.spans.clear();
    }

    pub(super) fn ready(&self) -> bool {
        self.layout.is_some()
    }

    pub(super) fn measure_source(&mut self, pane: &DiffRenderer, pitch: Pixels) {
        let layout = Layout::Source {
            generation: pane.file_diff_cache_seq,
            visible: pane.diff_visible_layout_key(),
            wrap: pane.diff_wrap_visible_cache_key,
            tab_width: pane.display_tab_width,
            pitch,
        };
        if self.layout.as_ref() == Some(&layout) {
            return;
        }

        self.spans.clear();
        let sides_of = pane.diff_row_change_sides_lookup();
        let wrapped = pane.diff_wrap_projection_active();
        let visual = |ix| {
            if wrapped {
                pane.diff_wrap_visible_rows
                    .partition_point(|row| row.source_visible_ix < ix)
            } else {
                ix
            }
        };
        let record = |rows: std::ops::Range<usize>| {
            let mut sides = DiffChangeSides::default();
            for ix in rows.clone() {
                sides = sides.union(sides_of(ix));
                if sides.removed && sides.added {
                    break;
                }
            }
            if sides != DiffChangeSides::default() {
                self.spans.push(EditSpan {
                    top: pitch * visual(rows.start) as f32,
                    bottom: pitch * visual(rows.end) as f32,
                    first: rows.start,
                    end: rows.end,
                    sides,
                });
            }
        };
        if pane.diff_visible_is_file_view {
            pane.visit_file_changes(record);
        } else if pane.is_collapsed_diff_projection_active() {
            pane.visit_collapsed_changes(record);
        }
        self.layout = Some(layout);
    }
}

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
