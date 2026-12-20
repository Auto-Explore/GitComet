use super::branch_sidebar::{self, BranchMenuTarget, BranchSection, BranchSidebarRow, RowHeight};
use gpui::{Pixels, SharedString, px};
use rustc_hash::FxHashMap;
use std::{ops::Range, rc::Rc};

#[derive(Clone, Debug)]
pub(super) enum StickySlot {
    Row(usize),
    Overflow {
        row: usize,
        bottom: bool,
        roots: Range<usize>,
    },
}

impl StickySlot {
    pub(super) fn row(&self) -> usize {
        match self {
            Self::Row(row) | Self::Overflow { row, .. } => *row,
        }
    }
}

/// The device-snapped heights rows are drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowMetrics {
    pub(super) line: f32,
    pub(super) section: f32,
    pub(super) section_gap: f32,
    /// One line of an item's details, and the gap under the last one.
    pub(super) details_line: f32,
    pub(super) details_gap: f32,
}

impl RowMetrics {
    const CARD_LINES: f32 = 2.0;

    fn height(&self, height: RowHeight) -> f32 {
        match height {
            RowHeight::Line => self.line,
            RowHeight::Section => self.section,
            RowHeight::SectionGap => self.section_gap,
            RowHeight::Card => self.line * Self::CARD_LINES,
            RowHeight::Details { lines } => self.details_line * f32::from(lines) + self.details_gap,
        }
    }
}

/// Where each row starts: `top(ix)` is row `ix`'s top and `top(len)` the
/// list's content height. Built once per row list and metrics.
#[derive(Clone)]
pub(in crate::view) struct RowTops {
    tops: Rc<[Pixels]>,
    line: f32,
}

impl RowTops {
    pub(super) fn new(heights: &[RowHeight], metrics: RowMetrics) -> Self {
        let mut tops = Vec::with_capacity(heights.len() + 1);
        // Summed in f64 so a long list does not drift from its rows.
        let mut top = 0.0_f64;
        tops.push(px(0.0));
        for height in heights {
            top += f64::from(metrics.height(*height));
            tops.push(px(top as f32));
        }
        Self {
            tops: tops.into(),
            line: metrics.line,
        }
    }

    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) fn uniform(count: usize, line: f32) -> Self {
        Self {
            tops: (0..=count).map(|ix| px(ix as f32 * line)).collect(),
            line,
        }
    }

    pub(super) fn line(&self) -> f32 {
        self.line
    }

    pub(super) fn height(&self, row: usize) -> f32 {
        self.bottom(row) - self.top(row)
    }

    pub(super) fn stack_height(&self, rows: impl Iterator<Item = usize>) -> f32 {
        rows.map(|row| self.height(row)).sum()
    }

    pub(super) fn stacked_above(&self, rows: impl Iterator<Item = usize>, scroll: f32) -> f32 {
        let mut height = 0.0;
        for row in rows {
            if self.top(row) - scroll > height {
                break;
            }
            height += self.height(row);
        }
        height
    }

    pub(super) fn sticky_positions<'a>(
        &'a self,
        rows: impl Iterator<Item = usize> + Clone + 'a,
        scroll: f32,
        height: f32,
    ) -> impl Iterator<Item = f32> + 'a {
        let slack = (height - self.stack_height(rows.clone())).max(0.0);
        let mut before = 0.0;
        rows.map(move |row| {
            let y = (self.top(row) - scroll).clamp(before, before + slack);
            before += self.height(row);
            y
        })
    }

    pub(super) fn top(&self, row: usize) -> f32 {
        f32::from(self.tops[row.min(self.tops.len() - 1)])
    }

    pub(super) fn bottom(&self, row: usize) -> f32 {
        self.top(row + 1)
    }

    pub(super) fn total(&self) -> f32 {
        self.top(self.tops.len() - 1)
    }

    /// The first row whose top is at or below `y`.
    pub(super) fn first_at(&self, y: f32) -> usize {
        self.tops[..self.tops.len() - 1].partition_point(|top| f32::from(*top) < y)
    }

    pub(super) fn offsets(&self) -> Rc<[Pixels]> {
        Rc::clone(&self.tops)
    }
}

#[derive(Clone, Default)]
pub(super) struct StickyLayout {
    pub(super) rows: Rc<[usize]>,
    pub(super) slots: Vec<StickySlot>,
    pub(super) positions: Rc<[f32]>,
}

/// Only inspect the viewport's neighboring pin roots and the small sticky
/// budget. Hundreds of thousands of offscreen pins cost two binary searches.
pub(super) fn fit_pins(
    base: &[usize],
    pins: &[usize],
    selected: Option<usize>,
    scroll: f32,
    height: f32,
    tops: &RowTops,
) -> StickyLayout {
    let row_height = tops.line();
    if row_height <= 0.0 {
        return StickyLayout::default();
    }
    let base_top = tops.stacked_above(base.iter().copied(), scroll);
    let mut base_bottom = 0.0;
    for &row in base.iter().rev() {
        if tops.bottom(row) - scroll < height - base_bottom {
            break;
        }
        base_bottom += tops.height(row);
    }
    let top = pins.partition_point(|row| tops.top(*row) < scroll + base_top);
    let bottom = pins
        .partition_point(|row| tops.bottom(*row) <= scroll + height - base_bottom)
        .max(top);
    let remaining = (height - tops.stack_height(base.iter().copied())).max(0.0);
    let budget = ((height / row_height / 3.0).floor() as usize)
        .saturating_sub(usize::from(selected.is_some_and(|row| base.contains(&row))))
        .min(((remaining / row_height).floor() as usize).saturating_sub(1));
    let count = top + pins.len() - bottom;
    let controls = usize::from(top > 0) + usize::from(bottom < pins.len());
    let overflowing = count > budget;
    let mut chosen = Vec::new();
    if count > 0 && (!overflowing || budget >= controls) {
        let available = if overflowing {
            budget - controls
        } else {
            budget
        };
        if let Some(selected) = selected
            && let Ok(ix) = pins.binary_search(&selected)
            && (ix < top || ix >= bottom)
            && available > 0
        {
            chosen.push(selected);
        }
        let mut above = top;
        let mut below = bottom;
        while chosen.len() < available && (above > 0 || below < pins.len()) {
            let choose_top = above > 0
                && (below == pins.len()
                    || scroll - tops.top(pins[above - 1])
                        <= tops.top(pins[below]) - scroll - height);
            let row = if choose_top {
                above -= 1;
                pins[above]
            } else {
                let row = pins[below];
                below += 1;
                row
            };
            if !chosen.contains(&row) {
                chosen.push(row);
            }
        }
    }
    let mut slots: Vec<_> = base
        .iter()
        .chain(&chosen)
        .copied()
        .map(StickySlot::Row)
        .collect();
    if overflowing && budget >= controls {
        for (range, bottom_edge) in [(0..top, false), (bottom..pins.len(), true)] {
            let kept = chosen
                .iter()
                .filter(|row| pins[range.clone()].binary_search(row).is_ok())
                .count();
            if range.len() > kept {
                let row = if bottom_edge {
                    pins[range.end - 1]
                } else {
                    pins[range.start]
                };
                slots.push(StickySlot::Overflow {
                    row,
                    bottom: bottom_edge,
                    roots: range,
                });
            }
        }
    }
    slots.sort_by_key(|slot| {
        (
            slot.row(),
            match slot {
                StickySlot::Overflow { bottom: false, .. } => 0,
                StickySlot::Row(_) => 1,
                _ => 2,
            },
        )
    });
    slots.dedup_by(|a, b| matches!((&a, &b), (StickySlot::Row(a), StickySlot::Row(b)) if a == b));
    let rows = slots
        .iter()
        .filter_map(|slot| {
            if let StickySlot::Row(row) = slot {
                Some(*row)
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .into();
    let positions = tops
        .sticky_positions(slots.iter().map(StickySlot::row), scroll, height)
        .collect();
    StickyLayout {
        rows,
        slots,
        positions,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SidebarRowSurface {
    Tree,
    Sticky { compact: bool },
    Pins,
    Rail,
}

#[derive(Default)]
pub(super) struct SidebarStructure {
    pub(super) sections: Vec<usize>,
    pub(super) headers: FxHashMap<SharedString, usize>,
    pub(super) pin_roots: Vec<usize>,
}

pub(super) fn header_key(row: &BranchSidebarRow) -> Option<&SharedString> {
    header_fold(row).map(|(key, _)| key)
}

pub(super) fn header_fold(row: &BranchSidebarRow) -> Option<(&SharedString, bool)> {
    match row {
        BranchSidebarRow::SectionHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::ContributionHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::WorktreesHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::SubmodulesHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::AnnexHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::StashHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::ShelfHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::TagsHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::RemoteHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::GroupHeader {
            collapse_key,
            collapsed,
            ..
        }
        | BranchSidebarRow::ContributionGroup {
            collapse_key,
            collapsed,
            ..
        } => Some((collapse_key, *collapsed)),
        _ => None,
    }
}

pub(super) fn row_key(row: &BranchSidebarRow) -> SharedString {
    match row {
        BranchSidebarRow::ContributionItem { key, .. } => key.clone(),
        BranchSidebarRow::ContributionCaption { section, .. } => {
            format!("caption:{section}").into()
        }
        BranchSidebarRow::Branch { target, .. } => format!("branch:{target:?}").into(),
        BranchSidebarRow::WorktreeItem { path, .. } => {
            format!("worktree:{}", path.display()).into()
        }
        BranchSidebarRow::SubmoduleItem { path, .. } => {
            format!("submodule:{}", path.display()).into()
        }
        BranchSidebarRow::AnnexRepositoryItem { uuid, .. } => format!("annex:{uuid}").into(),
        BranchSidebarRow::StashItem { stash, .. } => {
            branch_sidebar::stash_row_key(&stash.key).into()
        }
        BranchSidebarRow::ShelfItem { id, .. } => format!("shelf:{id}").into(),
        BranchSidebarRow::TagItem { name, .. } => format!("tag:{name}").into(),
        // The list keys a details row by its item's key; this is a fallback.
        BranchSidebarRow::ItemDetails { .. } => "details".into(),
        _ => header_key(row)
            .cloned()
            .unwrap_or_else(|| format!("{row:?}").into()),
    }
}

impl SidebarStructure {
    #[cfg(test)]
    pub(super) fn new(rows: &[BranchSidebarRow]) -> Self {
        Self::with_pins(rows, 0)
    }

    pub(super) fn with_pins(rows: &[BranchSidebarRow], pins: usize) -> Self {
        let mut result = Self::default();
        for (ix, row) in rows.iter().enumerate() {
            if ix < pins {
                if matches!(
                    row,
                    BranchSidebarRow::Branch { depth: 0, .. }
                        | BranchSidebarRow::GroupHeader { depth: 0, .. }
                ) {
                    result.pin_roots.push(ix);
                }
                continue;
            }
            if let Some(key) = header_key(row) {
                result.headers.insert(key.clone(), ix);
                if branch_sidebar::is_top_level_collapse_key(key) {
                    result.sections.push(ix);
                }
            }
        }
        result
    }

    /// Only called when the presentation or active branch identities change.
    /// A closed ancestor suppresses the entire path, including its remote.
    pub(super) fn active_path(
        &self,
        rows: &[BranchSidebarRow],
        target: &BranchMenuTarget,
        search: &super::sidebar_search::SidebarSearch,
    ) -> Vec<usize> {
        let (name, remote) = match target {
            BranchMenuTarget::Local { name } => {
                if !search.matches_ref(name) {
                    return Vec::new();
                }
                (name.as_str(), None)
            }
            BranchMenuTarget::Remote { remote, branch } => {
                if !search.matches_remote(remote, branch) {
                    return Vec::new();
                }
                (branch.as_str(), Some(remote.as_str()))
            }
        };
        let mut path = Vec::new();
        if let Some(remote) = remote {
            let key = branch_sidebar::remote_header_storage_key(remote);
            if let Some(&ix) = self.headers.get(key.as_str()) {
                if matches!(
                    rows[ix],
                    BranchSidebarRow::RemoteHeader {
                        collapsed: true,
                        ..
                    }
                ) {
                    return Vec::new();
                }
                path.push(ix);
            }
        }
        for end in name
            .match_indices('/')
            .map(|(ix, _)| ix)
            .chain(std::iter::once(name.len()))
        {
            let key = match remote {
                Some(remote) => branch_sidebar::remote_group_storage_key(remote, &name[..end]),
                None => branch_sidebar::local_group_storage_key(&name[..end]),
            };
            if let Some(&ix) = self.headers.get(key.as_str()) {
                if matches!(
                    rows[ix],
                    BranchSidebarRow::GroupHeader {
                        collapsed: true,
                        ..
                    }
                ) {
                    return Vec::new();
                }
                path.push(ix);
            }
        }
        path
    }
}

/// Reserve a body row. Compact ancestor groups before giving up the selected
/// branch, then fall back to section headers or ordinary scrolling.
pub(super) fn fitted_rows<'a>(
    all: &'a [usize],
    priority: &'a [usize],
    sections: &'a [usize],
    height: f32,
    tops: &RowTops,
) -> &'a [usize] {
    let fits = |rows: &[usize]| tops.stack_height(rows.iter().copied()) + tops.line() <= height;
    if tops.line() <= 0.0 || !fits(sections) {
        &[]
    } else if fits(all) {
        all
    } else if fits(priority) {
        priority
    } else {
        sections
    }
}

pub(super) fn navigation_offset(
    row: usize,
    headers: &[usize],
    height: f32,
    tops: &RowTops,
    center: bool,
) -> f32 {
    let before = headers.partition_point(|ix| *ix < row);
    let top = tops.stack_height(headers[..before].iter().copied());
    let target_y = if center {
        let after = tops.stack_height(headers.iter().copied().filter(|ix| *ix > row));
        let own = tops.height(row);
        top + (height - top - after - own).max(0.0) / 2.0
    } else {
        top
    };
    (tops.top(row) - target_y).clamp(0.0, (tops.total() - height).max(0.0))
}

pub(super) fn same_row(a: &BranchSidebarRow, b: &BranchSidebarRow) -> bool {
    match (a, b) {
        (
            BranchSidebarRow::Branch { target: a, .. },
            BranchSidebarRow::Branch { target: b, .. },
        ) => a == b,
        (
            BranchSidebarRow::WorktreeItem { path: a, .. },
            BranchSidebarRow::WorktreeItem { path: b, .. },
        )
        | (
            BranchSidebarRow::SubmoduleItem { path: a, .. },
            BranchSidebarRow::SubmoduleItem { path: b, .. },
        ) => a == b,
        (
            BranchSidebarRow::StashItem { stash: a, .. },
            BranchSidebarRow::StashItem { stash: b, .. },
        ) => a.key == b.key,
        (BranchSidebarRow::ShelfItem { id: a, .. }, BranchSidebarRow::ShelfItem { id: b, .. }) => {
            a == b
        }
        (BranchSidebarRow::TagItem { name: a, .. }, BranchSidebarRow::TagItem { name: b, .. }) => {
            a == b
        }
        (
            BranchSidebarRow::AnnexRepositoryItem { uuid: a, .. },
            BranchSidebarRow::AnnexRepositoryItem { uuid: b, .. },
        ) => a == b,
        _ => header_key(a).is_some() && header_key(a) == header_key(b),
    }
}

pub(super) fn owning_section(row: &BranchSidebarRow) -> Option<BranchSection> {
    match row {
        BranchSidebarRow::GroupHeader { section, .. } => Some(*section),
        BranchSidebarRow::RemoteHeader { .. } => Some(BranchSection::Remote),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_collapsed_pinned_groups_remain_sticky_and_count_toward_overflow() {
        let rows: Vec<_> = (0..20)
            .map(|ix| BranchSidebarRow::GroupHeader {
                label: format!("feat-{ix}").into(),
                count: 1,
                path: format!("feat-{ix}").into(),
                remote: None,
                section: BranchSection::Local,
                depth: 0,
                collapsed: true,
                collapse_key: format!("group:local:feat-{ix}").into(),
            })
            .collect();
        let structure = SidebarStructure::with_pins(&rows, rows.len());
        assert_eq!(structure.pin_roots.len(), 20);
        let tops = RowTops::uniform(rows.len(), 24.0);
        let layout = fit_pins(&[], &structure.pin_roots, None, 600.0, 480.0, &tops);
        assert!(
            layout.slots.iter().any(
                |slot| matches!(slot, StickySlot::Overflow { roots, .. } if roots.len() == 20)
            )
        );
    }

    #[test]
    fn many_pins_fit_both_edges_without_covering_the_body() {
        let pins: Vec<_> = (0..100_000).collect();
        let tops = RowTops::uniform(100_200, 24.0);
        for height in [24.0, 72.0, 180.0, 480.0, 1200.0] {
            for scroll in [0.0, 240.0, 5000.0, 2_400_000.0] {
                let sections = [100_000, 100_100];
                let base = fitted_rows(&sections, &sections, &sections, height, &tops);
                let layout = fit_pins(base, &pins, Some(0), scroll, height, &tops);
                assert!(layout.slots.len() < (height / 24.0) as usize);
                assert!(layout.slots.len() - base.len() <= (height / 72.0) as usize);
                let mut previous = -24.0;
                for &y in layout.positions.iter() {
                    assert!(y >= previous + 24.0);
                    previous = y;
                }
                if height == 480.0 && scroll == 5000.0 {
                    assert!(layout.rows.contains(&0), "selected pin has priority");
                    for edge in [false, true] {
                        assert!(layout.slots.iter().any(|slot| matches!(slot, StickySlot::Overflow { bottom, .. } if *bottom == edge)));
                    }
                }
            }
        }
    }

    #[test]
    fn dual_edge_headers_stay_ordered_and_clicks_reveal_content() {
        let headers = [0, 2, 80, 122, 180, 199, 260];
        for row_height in [24.0, 32.0, 37.0, 46.25] {
            let tops = RowTops::uniform(400, row_height);
            for height in [12.0 * row_height, 31.0 * row_height] {
                for step in 0..1200 {
                    let scroll = step as f32 * 0.25 * row_height;
                    let mut previous = -row_height;
                    for y in tops.sticky_positions(headers.into_iter(), scroll, height) {
                        assert!(y >= previous + row_height - 0.001);
                        assert!(y >= 0.0 && y + row_height <= height + 0.001);
                        previous = y;
                    }
                }
                for (rank, row) in headers.into_iter().enumerate() {
                    let scroll = navigation_offset(row, &headers, height, &tops, false);
                    assert_eq!(row as f32 * row_height - scroll, rank as f32 * row_height);
                }
            }
        }
    }

    #[test]
    fn rows_taller_than_a_line_move_everything_below_them() {
        use branch_sidebar::RowHeight;
        let rows = [
            RowHeight::Line,
            RowHeight::Details { lines: 1 },
            RowHeight::Details { lines: 2 },
            RowHeight::Card,
            RowHeight::Line,
        ];
        let heights = rows.to_vec();
        let tops = RowTops::new(
            &heights,
            RowMetrics {
                line: 24.0,
                section: 36.0,
                section_gap: 10.0,
                details_line: 20.0,
                details_gap: 6.0,
            },
        );
        assert_eq!(
            (0..=rows.len()).map(|ix| tops.top(ix)).collect::<Vec<_>>(),
            [0.0, 24.0, 50.0, 96.0, 144.0, 168.0]
        );
        assert_eq!(tops.total(), 168.0);
        assert_eq!(tops.first_at(24.0), 1);
        assert_eq!(tops.first_at(25.0), 2);
        assert_eq!(tops.first_at(500.0), rows.len());
        // Below the viewport the row sticks to its bottom line; in view it
        // sits at its own top.
        assert_eq!(
            tops.sticky_positions([4].into_iter(), 50.0, 100.0).next(),
            Some(76.0)
        );
        assert_eq!(
            tops.sticky_positions([4].into_iter(), 120.0, 100.0).next(),
            Some(24.0)
        );
        // Navigating to the card puts its top under one stuck header.
        assert_eq!(navigation_offset(3, &[0], 60.0, &tops, false), 72.0);
    }

    #[test]
    fn section_and_branch_stacks_reserve_their_actual_heights() {
        use RowHeight::{Line, Section};
        let tops = RowTops::new(
            &[Section, Line, Line, Line, Line, Line, Section, Line],
            RowMetrics {
                line: 30.0,
                section: 36.0,
                section_gap: 10.0,
                details_line: 22.0,
                details_gap: 6.0,
            },
        );
        let stack = [0, 1, 6];
        let sections = [0, 6];
        assert_eq!(
            fitted_rows(&stack, &sections, &sections, 132.0, &tops),
            stack
        );
        assert_eq!(
            fitted_rows(&stack, &sections, &sections, 131.0, &tops),
            sections
        );
        assert!(fitted_rows(&stack, &sections, &sections, 101.0, &tops).is_empty());
        assert_eq!(
            tops.sticky_positions(stack.into_iter(), 25.0, 132.0)
                .collect::<Vec<_>>(),
            [0.0, 36.0, 96.0]
        );
        assert_eq!(navigation_offset(4, &stack, 132.0, &tops, true), 60.0);
    }

    #[test]
    fn short_viewports_compact_paths_then_use_ordinary_scrolling() {
        let tops = RowTops::uniform(31, 24.0);
        let all = [0, 2, 3, 8, 10, 20, 30];
        let priority = [0, 3, 8, 10, 20, 30];
        let sections = [0, 8, 10, 20, 30];
        assert_eq!(fitted_rows(&all, &priority, &sections, 192.0, &tops), all);
        assert_eq!(
            fitted_rows(&all, &priority, &sections, 168.0, &tops),
            priority
        );
        assert_eq!(
            fitted_rows(&all, &priority, &sections, 144.0, &tops),
            sections
        );
        assert!(fitted_rows(&all, &priority, &sections, 143.0, &tops).is_empty());
    }
}
