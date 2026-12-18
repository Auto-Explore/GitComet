use super::super::helpers::state::{
    DiffChangeSides, DiffVisibleLayoutKey, DiffWrapVisibleCacheKey,
};
use super::super::{DiffRenderer, DiffViewMode};
use super::{EditSpan, EditTarget};
use gpui::Pixels;
use std::ops::Range;

#[derive(PartialEq)]
pub(in crate::view::panes::diff) enum Layout {
    Empty,
    Merge {
        projection: u64,
        source: Option<u64>,
        pitch: Pixels,
    },
    Source {
        generation: u64,
        patch: Option<u64>,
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
pub(in crate::view::panes::diff) struct EditIndex {
    pub(in crate::view::panes::diff) layout: Option<Layout>,
    pub spans: Vec<EditSpan>,
}

impl EditIndex {
    pub(in crate::view::panes::diff) fn clear(&mut self) {
        self.layout = None;
        self.spans.clear();
    }

    pub(in crate::view::panes::diff) fn empty(&mut self) {
        self.layout = Some(Layout::Empty);
        self.spans.clear();
    }

    pub(in crate::view::panes::diff) fn ready(&self) -> bool {
        self.layout.is_some()
    }

    pub(in crate::view::panes::diff) fn reuse_markdown(
        &mut self,
        pane: &DiffRenderer,
        indexed: bool,
        measured: bool,
    ) -> bool {
        let revision = pane.markdown_edit_layout();
        if self.layout == Some(Layout::Markdown { revision, indexed }) {
            return true;
        }
        if measured
            && indexed
            && self.same_markdown(pane)
            && matches!(self.layout, Some(Layout::Markdown { indexed: true, .. }))
            && pane
                .markdown_diff_layout()
                .apply_change_offsets(|ix, top, bottom| {
                    let edit = &mut self.spans[ix];
                    edit.top += top;
                    edit.bottom += bottom;
                })
        {
            self.layout = Some(Layout::Markdown { revision, indexed });
            return true;
        }
        false
    }

    pub(in crate::view::panes::diff) fn same_markdown(&self, pane: &DiffRenderer) -> bool {
        let Some(Layout::Markdown { revision: old, .. }) = self.layout else {
            return false;
        };
        let revision = pane.markdown_edit_layout();
        (old.0, old.1, old.2) == (revision.0, revision.1, revision.2)
    }

    pub(in crate::view::panes::diff) fn record_markdown(
        &mut self,
        top: Pixels,
        bottom: Pixels,
        row: usize,
        flags: u8,
    ) {
        self.spans.push(EditSpan {
            top,
            bottom,
            first: row,
            target: EditTarget::Source {
                end: row + 1,
                sides: DiffChangeSides {
                    removed: flags & 2 != 0,
                    added: flags & 1 != 0,
                },
            },
        });
    }

    pub(in crate::view::panes::diff) fn measure_source(
        &mut self,
        pane: &DiffRenderer,
        pitch: Pixels,
    ) -> bool {
        let layout = Layout::Source {
            generation: pane.file_diff_syntax_generation,
            patch: pane.diff_cache_content_signature,
            visible: pane.diff_visible_layout_key(),
            wrap: pane.diff_wrap_visible_cache_key,
            tab_width: pane.display_tab_width,
            pitch,
        };
        if self.layout.as_ref() == Some(&layout) {
            return false;
        }

        self.spans.clear();
        let wrapped = pane.diff_wrap_projection_active();
        let visual = |ix| {
            if wrapped {
                pane.diff_wrap_visible_rows
                    .partition_point(|row| row.source_visible_ix < ix)
            } else {
                ix
            }
        };
        let mut record = |rows: Range<usize>, sides: DiffChangeSides| {
            if sides != DiffChangeSides::default() {
                let top = pane.diff_list_index(visual(rows.start));
                let bottom = pane.diff_list_index(visual(rows.end) - 1) + 1;
                self.spans.push(EditSpan {
                    top: pitch * top as f32,
                    bottom: pitch * bottom as f32,
                    first: rows.start,
                    target: EditTarget::Source {
                        end: rows.end,
                        sides,
                    },
                });
            }
        };
        if pane.diff_visible_is_file_view || pane.is_collapsed_diff_projection_active() {
            let sides_of = pane.diff_block_sides_lookup();
            let change = |rows: Range<usize>| {
                let sides = sides_of(rows.clone());
                record(rows, sides);
            };
            if pane.diff_visible_is_file_view {
                pane.visit_file_changes(change);
            } else {
                pane.visit_collapsed_changes(change);
            }
        } else if !pane.is_stream_section() {
            pane.visit_patch_markers(record);
        }
        self.layout = Some(layout);
        true
    }
}
