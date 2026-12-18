use super::super::core_impl::diff_wrap_byte_ranges_for_file_diff_text;
use super::{
    DiffContentMode, DiffRenderer, DiffViewMode, PagedFileDiffInlineRows, PagedFileDiffRows,
    file_diff,
};
use crate::view::components::ScrollbarMarker;
use crate::view::diff_utils::scrollbar_markers_from_visible_ranges;
use gitcomet_core::domain::DiffRowProvider;
use gitcomet_core::file_diff::{FileDiffLineText, batch_file_slice_reads};
use gitcomet_core::services::CancellationToken;

#[derive(Clone, Copy, PartialEq)]
struct WrapSettings {
    generation: u64,
    layout: DiffViewMode,
    columns: usize,
    tab_width: usize,
    reveal_whitespace: bool,
}

pub(in crate::view::panes::diff) struct WrappedMarkerScan {
    settings: WrapSettings,
    cancellation: CancellationToken,
    result: Option<(usize, Vec<ScrollbarMarker>)>,
}

impl Drop for WrappedMarkerScan {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl WrapSettings {
    fn rows(self, text: &FileDiffLineText) -> usize {
        diff_wrap_byte_ranges_for_file_diff_text(
            self.tab_width,
            text,
            self.columns,
            self.reveal_whitespace,
        )
        .len()
        .max(1)
    }

    fn measure(
        self,
        inline: &PagedFileDiffInlineRows,
        split: &PagedFileDiffRows,
        cancel: &CancellationToken,
    ) -> Option<(usize, Vec<ScrollbarMarker>)> {
        let _batch = batch_file_slice_reads();
        let mut changes = Vec::new();
        let mut total = 0;
        let mut record = |height, flag| {
            if flag != 0 {
                changes.push((total, total + height, flag));
            }
            total += height;
        };
        match self.layout {
            DiffViewMode::Inline => {
                for ix in inline.full_visible_map.visible_source_indices() {
                    if cancel.is_cancelled() {
                        return None;
                    }
                    let height = inline
                        .render_data(ix, DiffContentMode::Full)
                        .map_or(1, |row| self.rows(&row.text));
                    record(height, inline.marker_flag(ix));
                }
            }
            DiffViewMode::Split => {
                for ix in 0..split.len_hint() {
                    if cancel.is_cancelled() {
                        return None;
                    }
                    let height = split.render_data(ix).map_or(1, |row| {
                        row.old
                            .iter()
                            .chain(row.new.iter())
                            .map(|text| self.rows(text))
                            .max()
                            .unwrap_or(1)
                    });
                    record(
                        height,
                        split
                            .visual_kind(ix)
                            .map_or(0, file_diff::file_diff_row_flag),
                    );
                }
            }
        }
        Some((total, scrollbar_markers_from_visible_ranges(total, changes)))
    }
}

impl DiffRenderer {
    pub(in crate::view::panes::diff) fn wrapped_stream_markers(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<(usize, Vec<ScrollbarMarker>)> {
        let (inline_columns, split_columns) = self.diff_wrap_columns(window, cx);
        let settings = WrapSettings {
            generation: self.file_diff_cache_seq,
            layout: self.diff_view,
            columns: match self.diff_view {
                DiffViewMode::Inline => inline_columns,
                DiffViewMode::Split => split_columns,
            },
            tab_width: usize::from(self.effective_tab_size().0),
            reveal_whitespace: self.reveal_whitespace_chars,
        };
        if let Some(scan) = &self.stream.wrapped_markers
            && scan.settings == settings
        {
            return scan.result.clone();
        }
        let inline = self.file_diff_inline_row_provider.clone()?;
        let split = self.file_diff_row_provider.clone()?;
        let cancellation = CancellationToken::new();
        self.stream.wrapped_markers = Some(Box::new(WrappedMarkerScan {
            settings,
            cancellation: cancellation.clone(),
            result: None,
        }));
        cx.spawn(async move |view, cx| {
            let measured = crate::ui_runtime::background_compute_with_priority(
                cx.background_executor(),
                gpui::Priority::Low,
                move || settings.measure(&inline, &split, &cancellation),
            )
            .await;
            if let Some(measured) = measured {
                let _ = view.update(cx, |pane, cx| {
                    if let Some(scan) = &mut pane.stream.wrapped_markers
                        && scan.settings == settings
                    {
                        scan.result = Some(measured);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        None
    }
}
