use super::*;

pub(super) fn preferred_scroll_master_index<const N: usize>(max_scrolls: [Pixels; N]) -> usize {
    let mut preferred_ix = 0usize;
    for ix in 1..N {
        if max_scrolls[ix] > max_scrolls[preferred_ix] {
            preferred_ix = ix;
        }
    }
    preferred_ix
}

pub(super) fn clamp_raw_scroll_y(raw_y: Pixels, max_scroll: Pixels) -> Pixels {
    let max_scroll = max_scroll.max(px(0.0));
    raw_y.clamp(-max_scroll, px(0.0))
}

pub(super) fn compute_synced_scroll_offsets<const N: usize>(
    offsets: [Pixels; N],
    max_scrolls: [Pixels; N],
    last_synced: [Pixels; N],
    preferred_ix: usize,
) -> [Pixels; N] {
    if N == 0 {
        return offsets;
    }
    if offsets.iter().all(|offset| *offset == offsets[0]) {
        return offsets;
    }

    let preferred_ix = preferred_ix.min(N.saturating_sub(1));
    let mut changed_count = 0usize;
    let mut sole_changed_ix = preferred_ix;
    let mut preferred_changed = false;
    let mut largest_changed_ix = preferred_ix;

    for ix in 0..N {
        // GPUI clamps explicit offsets during paint, after this synchronizer
        // runs. If a pane's maximum changed between frames, treat the painted
        // clamp of our previous target as unchanged rather than fresh user
        // input from that follower.
        let last_at_current_max = clamp_raw_scroll_y(last_synced[ix], max_scrolls[ix]);
        if offsets[ix] == last_at_current_max {
            continue;
        }

        if changed_count == 0 || max_scrolls[ix] > max_scrolls[largest_changed_ix] {
            largest_changed_ix = ix;
        }
        if ix == preferred_ix {
            preferred_changed = true;
        }
        sole_changed_ix = ix;
        changed_count += 1;
    }

    if changed_count == 0 {
        // Nothing moved since the last sync — leave the offsets exactly as they
        // are. Re-driving everyone onto `preferred_ix` here would let a
        // transient flip in which handle is "widest" yank a clamped follower to
        // a different offset with no user input, which reads as a horizontal
        // snap-back. Realignment happens on the next real scroll instead.
        return offsets;
    }

    let master_ix = if changed_count == 1 {
        sole_changed_ix
    } else if preferred_changed {
        preferred_ix
    } else {
        largest_changed_ix
    };
    let master_y = offsets[master_ix];

    std::array::from_fn(|ix| clamp_raw_scroll_y(master_y, max_scrolls[ix]))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SyncedScrollAxis {
    Horizontal,
    Vertical,
}

impl SyncedScrollAxis {
    const fn includes(self, mode: DiffScrollSync) -> bool {
        match self {
            Self::Horizontal => mode.includes_horizontal(),
            Self::Vertical => mode.includes_vertical(),
        }
    }

    const fn offset_component(self, offset: Point<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => offset.x,
            Self::Vertical => offset.y,
        }
    }

    const fn max_scroll_component(self, max_offset: Size<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => max_offset.width,
            Self::Vertical => max_offset.height,
        }
    }

    fn with_offset_component(self, offset: Point<Pixels>, value: Pixels) -> Point<Pixels> {
        match self {
            Self::Horizontal => point(value, offset.y),
            Self::Vertical => point(offset.x, value),
        }
    }
}

pub(super) fn snapshot_synced_scroll_offsets<const N: usize>(
    handles: &[ScrollHandle; N],
    axis: SyncedScrollAxis,
) -> [Pixels; N] {
    std::array::from_fn(|ix| axis.offset_component(handles[ix].offset()))
}

pub(super) fn sync_synced_scroll_offsets<const N: usize>(
    handles: &[ScrollHandle; N],
    last_synced: &mut [Pixels; N],
    axis: SyncedScrollAxis,
) {
    let offsets: [Point<Pixels>; N] = std::array::from_fn(|ix| handles[ix].offset());
    let max_scrolls: [Pixels; N] = std::array::from_fn(|ix| {
        axis.max_scroll_component(handles[ix].max_offset().into())
            .max(px(0.0))
    });
    let offset_components: [Pixels; N] =
        std::array::from_fn(|ix| axis.offset_component(offsets[ix]));
    let targets = compute_synced_scroll_offsets(
        offset_components,
        max_scrolls,
        *last_synced,
        preferred_scroll_master_index(max_scrolls),
    );

    if axis == SyncedScrollAxis::Horizontal && std::env::var_os("GC_SCROLL_DEBUG").is_some() {
        let f = |arr: &[Pixels; N]| {
            arr.iter()
                .map(|p| format!("{:.0}", f32::from(*p)))
                .collect::<Vec<_>>()
                .join(",")
        };
        eprintln!(
            "[hsync] off=[{}] max=[{}] last=[{}] -> tgt=[{}]",
            f(&offset_components),
            f(&max_scrolls),
            f(last_synced),
            f(&targets),
        );
    }

    for ix in 0..N {
        if axis.offset_component(offsets[ix]) != targets[ix] {
            handles[ix].set_offset(axis.with_offset_component(offsets[ix], targets[ix]));
        }
    }
    *last_synced = targets;
}

pub(super) fn maybe_sync_synced_scroll_offsets<const N: usize>(
    handles: &[ScrollHandle; N],
    last_synced: &mut [Pixels; N],
    axis: SyncedScrollAxis,
    mode: DiffScrollSync,
) {
    if axis.includes(mode) {
        sync_synced_scroll_offsets(handles, last_synced, axis);
    } else {
        *last_synced = snapshot_synced_scroll_offsets(handles, axis);
    }
}

impl DiffRenderer {
    pub(super) fn diff_split_scroll_handles(&self) -> [ScrollHandle; 2] {
        self.diff_list_handles().map(uniform_list_base_handle)
    }

    pub(in crate::view) fn conflict_source_scrolls(&self) -> [&UniformListScrollHandle; 3] {
        [
            &self.conflict_resolver_diff_scroll,
            &self.conflict_preview_ours_scroll,
            &self.conflict_preview_theirs_scroll,
        ]
    }

    pub(in crate::view) fn sync_diff_split_scroll(&mut self) {
        let handles = self.diff_split_scroll_handles();
        maybe_sync_synced_scroll_offsets(
            &handles,
            &mut self.diff_split_last_synced_y,
            SyncedScrollAxis::Vertical,
            self.diff_scroll_sync,
        );
        maybe_sync_synced_scroll_offsets(
            &handles,
            &mut self.diff_split_last_synced_x,
            SyncedScrollAxis::Horizontal,
            self.diff_scroll_sync,
        );
    }

    /// A stream section's split columns scroll sideways together, as the
    /// preference says; the stream scrolls their rows.
    pub(in crate::view) fn sync_stream_split_scroll(&mut self) {
        maybe_sync_synced_scroll_offsets(
            &self.diff_split_scroll_handles(),
            &mut self.diff_split_last_synced_x,
            SyncedScrollAxis::Horizontal,
            self.diff_scroll_sync,
        );
    }

    /// The rendered previews of a conflict's sides scroll together, as the
    /// preference says.
    pub(in crate::view) fn sync_conflict_preview_scroll(&mut self) {
        let handles = self.conflict_source_scrolls().map(uniform_list_base_handle);
        maybe_sync_synced_scroll_offsets(
            &handles,
            &mut self.conflict_preview_last_synced_y,
            SyncedScrollAxis::Vertical,
            self.diff_scroll_sync,
        );
        maybe_sync_synced_scroll_offsets(
            &handles,
            &mut self.conflict_preview_last_synced_x,
            SyncedScrollAxis::Horizontal,
            self.diff_scroll_sync,
        );
    }

    pub(in crate::view) fn main_pane_content_width(&self) -> Pixels {
        if let Some(width) = self.measured_content_width {
            return width;
        }

        super::pane_content_width_for_layout_from_non_main_width(
            self.last_window_size.width,
            self.layout_side_panes_width,
        )
    }

    /// The main pane's width in a main window `total` wide, from the side
    /// panes as they are now.
    pub(in crate::view) fn layout_content_width(&self, total: Pixels, cx: &App) -> Pixels {
        let width = self
            .live_side_panes_width(cx)
            .unwrap_or(self.layout_side_panes_width);
        super::pane_content_width_for_layout_from_non_main_width(total, width)
    }

    /// The diff's columns as it lays them out.
    pub(in crate::view) fn diff_columns(&self) -> DiffColumns {
        self.diff_columns_for(self.diff_view)
    }

    /// The columns the diff lays out in `mode`.
    pub(in crate::view) fn diff_columns_for(&self, mode: DiffViewMode) -> DiffColumns {
        let width = self.main_pane_content_width();
        let gutter =
            self.diff_vertical_scrollbar_gutter_for_column(DiffHorizontalScrollColumn::Primary);
        match mode {
            DiffViewMode::Inline => DiffColumns {
                split: width,
                widths: [width; 2],
                gutters: [gutter; 2],
                shared_gutter: px(0.0),
            },
            DiffViewMode::Split => {
                // Columns that scroll together share the left one's
                // scrollbar, past the right column.
                let synced = self.diff_scroll_sync.includes_vertical();
                let shared_gutter = if synced { gutter } else { px(0.0) };
                let split = (width - shared_gutter).max(px(0.0));
                let (left, right) =
                    crate::view::diff_split_column_widths(split, self.diff_split_ratio);
                DiffColumns {
                    split,
                    widths: [left, right],
                    gutters: if synced {
                        [px(0.0); 2]
                    } else {
                        [
                            gutter,
                            self.diff_vertical_scrollbar_gutter_for_column(
                                DiffHorizontalScrollColumn::SplitRight,
                            ),
                        ]
                    },
                    shared_gutter,
                }
            }
        }
    }
}

/// A diff's columns: an inline diff's one, given for both sides, or a
/// split's two, each with the vertical scrollbar it keeps at its right.
#[derive(Clone, Copy, Debug)]
pub(in crate::view) struct DiffColumns {
    /// The width the columns divide: a split's, less the scrollbar they
    /// share.
    pub(in crate::view) split: Pixels,
    /// Each column's width, its own scrollbar's included.
    pub(in crate::view) widths: [Pixels; 2],
    /// The scrollbar each column keeps at its right.
    pub(in crate::view) gutters: [Pixels; 2],
    /// The scrollbar a split's columns share, when they scroll together.
    pub(in crate::view) shared_gutter: Pixels,
}

impl DiffColumns {
    /// What each column has for its rows: its width less its scrollbar,
    /// never below nothing.
    pub(in crate::view) fn row_widths(&self) -> [Pixels; 2] {
        [0, 1].map(|side| (self.widths[side] - self.gutters[side]).max(px(0.0)))
    }
}
