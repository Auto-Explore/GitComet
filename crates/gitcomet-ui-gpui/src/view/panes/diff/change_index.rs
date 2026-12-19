//! Source-visible ranges survive changes in wrapping. A cursor can look up
//! its neighbours without changing either the ranges or their visual stops.
use super::helpers::state::{DiffVisibleLayoutKey, DiffWrapVisibleCacheKey};
use super::input::DiffSourceId;
use super::{DiffComparison, DiffRenderer, DiffViewMode, Loadable, diff_navigation};
use gitcomet_core::domain::DiffTarget;
use std::cell::{OnceCell, Ref, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

type Ranges = Arc<[Range<usize>]>;

#[cfg(test)]
thread_local! {
    static CHANGE_BUILDS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0,0)) };
}

#[cfg(test)]
pub(super) fn record_source_build() {
    CHANGE_BUILDS.set((CHANGE_BUILDS.get().0 + 1, CHANGE_BUILDS.get().1));
}

#[derive(Default)]
pub(super) struct ChangeIndex {
    // Collected while preparing the paged split patch's visibility map.
    pub(super) patch: Option<Ranges>,
    pub(super) split_visible_flags: Vec<u8>,
    current: RefCell<Option<Projection>>,
}

impl ChangeIndex {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Patch,
    File,
    Collapsed,
    Markdown { seq: u64, ready: bool },
}

#[derive(PartialEq, Eq)]
struct Visibility {
    source: Source,
    repo: Option<DiffSourceId>,
    revs: (u64, u64),
    file_seq: u64,
    comparison: DiffComparison,
    mode: DiffViewMode,
    layout: DiffVisibleLayoutKey,
    visible_len: usize,
}

struct Projection {
    target: Option<DiffTarget>,
    visibility: Visibility,
    ranges: Ranges,
    wrap: Option<DiffWrapVisibleCacheKey>,
    stops: OnceCell<Rc<[usize]>>,
}

impl Projection {
    fn matches(&self, target: Option<&DiffTarget>, visibility: &Visibility) -> bool {
        &self.visibility == visibility
            && self.target.as_ref() == target
            && self.target.as_ref().and_then(DiffTarget::old_file_path)
                == target.and_then(DiffTarget::old_file_path)
    }
}

impl DiffRenderer {
    #[cfg(test)]
    pub(in crate::view) fn take_change_builds(&self) -> (usize, usize) {
        CHANGE_BUILDS.take()
    }

    fn change_visibility(&self) -> Visibility {
        let source = if self.is_rendered_markdown_diff_active() {
            Source::Markdown {
                seq: self.diff_markdown.seq,
                ready: self.diff_markdown.preview.ready().is_some(),
            }
        } else if self.is_file_diff_view_active() {
            Source::File
        } else if self.is_collapsed_diff_projection_active() {
            Source::Collapsed
        } else {
            Source::Patch
        };
        Visibility {
            source,
            repo: self.diff_source_id(),
            revs: self.diff_content_revs(),
            file_seq: self.file_diff_cache_seq,
            comparison: self.diff_comparison(),
            mode: self.diff_view,
            layout: self.diff_visible_layout_key(),
            visible_len: self.diff_source_visible_len(),
        }
    }

    fn visible_file_changes(&self) -> Ranges {
        let blocks = match self.diff_view {
            DiffViewMode::Inline => self
                .file_diff_inline_row_provider
                .as_ref()
                .map(|provider| provider.change_blocks()),
            DiffViewMode::Split => self
                .file_diff_row_provider
                .as_ref()
                .map(|provider| provider.change_blocks()),
        }
        .unwrap_or_else(|| {
            #[cfg(test)]
            record_source_build();
            diff_navigation::change_block_ranges(self.file_diff_row_len(), |row_ix| {
                self.file_diff_row_is_change(row_ix)
            })
            .into()
        });
        if self.diff_visible_indices.is_empty()
            && self
                .diff_visible_inline_map
                .as_ref()
                .is_none_or(|map| map.visible_len() == self.file_diff_row_len())
        {
            return blocks;
        }
        blocks
            .iter()
            .filter_map(|rows| {
                let start = self.diff_source_visible_ix_for_mapped_ix(rows.start)?;
                let last = self.diff_source_visible_ix_for_mapped_ix(rows.end - 1)?;
                Some(start..last + 1)
            })
            .collect()
    }

    fn source_changes(&self, source: Source) -> Ranges {
        match source {
            Source::File => self.visible_file_changes(),
            Source::Markdown { .. } => Arc::default(),
            Source::Collapsed => {
                #[cfg(test)]
                record_source_build();
                self.collapsed_change_blocks().into()
            }
            Source::Patch => self
                .patch_line_kinds
                .changes
                .patch
                .clone()
                .unwrap_or_else(|| {
                    #[cfg(test)]
                    record_source_build();
                    self.patch_change_blocks().into()
                }),
        }
    }

    fn markdown_preview_change_visible_indices(&self) -> Vec<usize> {
        let Loadable::Ready(preview) = &self.diff_markdown.preview else {
            return Vec::new();
        };

        match self.diff_view {
            DiffViewMode::Inline => {
                diff_navigation::change_block_entries(preview.inline.rows.len(), |visible_ix| {
                    preview.inline.rows.get(visible_ix).is_some_and(|row| {
                        row.change_hint != crate::view::markdown_preview::MarkdownChangeHint::None
                    })
                })
            }
            DiffViewMode::Split => {
                let visible_len = preview.old.rows.len().max(preview.new.rows.len());
                diff_navigation::change_block_entries(visible_len, |visible_ix| {
                    preview.old.rows.get(visible_ix).is_some_and(|row| {
                        row.change_hint != crate::view::markdown_preview::MarkdownChangeHint::None
                    }) || preview.new.rows.get(visible_ix).is_some_and(|row| {
                        row.change_hint != crate::view::markdown_preview::MarkdownChangeHint::None
                    })
                })
            }
        }
    }

    fn visual_stops(&self, source: Source, ranges: &[Range<usize>]) -> Rc<[usize]> {
        #[cfg(test)]
        CHANGE_BUILDS.set((CHANGE_BUILDS.get().0, CHANGE_BUILDS.get().1 + 1));
        let stops: Rc<[usize]> = if matches!(source, Source::Markdown { .. }) {
            self.markdown_preview_change_visible_indices().into()
        } else {
            ranges
                .iter()
                .map(|rows| self.diff_visual_ix_for_source_visible_ix(rows.start))
                .collect()
        };
        debug_assert!(stops.is_sorted());
        stops
    }

    fn changes(&self) -> Ref<'_, Projection> {
        let target = self.rendered_diff_target();
        let visibility = self.change_visibility();
        let wrap = self
            .diff_wrap_visible_cache_key
            .filter(|_| self.diff_wrap_projection_active());
        let index = &self.patch_line_kinds.changes.current;
        let mut current = index.borrow_mut();
        if let Some(projected) = current
            .as_mut()
            .filter(|stored| stored.matches(target, &visibility))
        {
            if projected.wrap != wrap {
                projected.stops.take();
                projected.wrap = wrap;
            }
        } else {
            let ranges = self.source_changes(visibility.source);
            *current = Some(Projection {
                target: target.cloned(),
                visibility,
                ranges,
                wrap,
                stops: OnceCell::new(),
            });
        }
        drop(current);
        Ref::map(index.borrow(), |p| p.as_ref().expect("populated above"))
    }

    pub(super) fn change_ranges(&self) -> Ref<'_, [Range<usize>]> {
        Ref::map(self.changes(), |changes| changes.ranges.as_ref())
    }

    fn change_stops<'a>(&self, changes: &'a Projection) -> &'a Rc<[usize]> {
        changes
            .stops
            .get_or_init(|| self.visual_stops(changes.visibility.source, &changes.ranges))
    }

    pub(in crate::view) fn diff_nav_entries(&self) -> Rc<[usize]> {
        self.change_stops(&self.changes()).clone()
    }

    pub(super) fn change_at(&self, target: usize) -> Option<Range<usize>> {
        let changes = self.changes();
        let stops = self.change_stops(&changes);
        let rank = stops.partition_point(|&row| row < target);
        if stops.get(rank) != Some(&target) {
            return None;
        }
        changes.ranges.get(rank).cloned()
    }

    pub(super) fn changes_before(&self, first_row: usize) -> usize {
        self.changes().ranges.partition_point(|rows| {
            self.diff_visual_ix_for_source_visible_ix(rows.end - 1) < first_row
        })
    }

    pub(in crate::view) fn change_arrow_states(&self, stream: bool) -> (bool, bool) {
        if stream {
            return (true, true);
        }
        let entries = self.diff_nav_entries();
        (
            self.diff_nav_prev_target_ix(&entries).is_some(),
            self.diff_nav_next_target_ix(&entries).is_some(),
        )
    }
}
