//! A tag or stash can sit anywhere on a lane, including outside the log window.
//! Keep node coordinates so two runs of the same colour fade independently.

use super::LaneTone;
use crate::theme::AppTheme;
use crate::view::history_graph::{GraphRow, LaneColorIx, LanePoint};
use crate::view::rows::history_graph_paint::{SelectedLane, node_lane};
use gitcomet_core::domain::CommitId;
use gitcomet_core::history_index::{HistoryIndex, HistoryProjection};
use gitcomet_state::model::RepoId;
use gpui::Rgba;
use rustc_hash::FxHashMap;
use std::sync::{Arc, Weak};

/// Bound the work to find a tagged commit without replaying the graph.
const RUN_LIMIT: u8 = 64;

/// Interleaved branches rarely occupy consecutive rows. Track each column
/// separately, joining only first-parent steps with unchanged colour.
#[derive(Default)]
pub(in crate::view) struct NodeRuns {
    pending: Vec<Option<(LanePoint, u8)>>,
    ends: Vec<LanePoint>,
}

impl NodeRuns {
    pub(in crate::view) fn record(
        &mut self,
        index: &HistoryIndex,
        raw: usize,
        col: u16,
        color: LaneColorIx,
    ) {
        let point = LanePoint {
            row: raw as u32,
            col,
            color,
        };
        let slot = usize::from(col);
        self.pending.resize(self.pending.len().max(slot + 1), None);
        let mut length = 1;
        if let Some((prev, count)) = self.pending[slot] {
            if count < RUN_LIMIT
                && prev.color == color
                && index.parents(prev.row as usize).first() == Some(&point.row)
            {
                length += count;
            } else {
                self.ends.push(prev);
            }
        }
        self.pending[slot] = Some((point, length));
    }

    pub(in crate::view) fn finish(mut self) -> Box<[LanePoint]> {
        self.ends
            .extend(self.pending.into_iter().flatten().map(|(point, _)| point));
        self.ends.sort_unstable_by_key(|point| point.row);
        self.ends.into_boxed_slice()
    }

    /// Endpoints use raw index offsets. Only the original row must be
    /// translated to the log's coordinates, which exclude stash helpers.
    fn node(
        ends: &[LanePoint],
        projection: &HistoryProjection,
        id: &CommitId,
    ) -> Option<LanePoint> {
        let mut raw = projection.index.position(id.as_ref())? as u32;
        let row = projection.visible_position(raw as usize)? as u32;
        for _ in 0..RUN_LIMIT {
            if let Ok(ix) = ends.binary_search_by_key(&raw, |point| point.row) {
                return Some(LanePoint { row, ..ends[ix] });
            }
            raw = *projection.index.parents(raw as usize).first()?;
        }
        None
    }
}

#[derive(Debug)]
pub(in crate::view) enum CommitLanes {
    Paged {
        positions: Arc<FxHashMap<CommitId, usize>>,
        rows: Arc<[GraphRow]>,
    },
    Indexed {
        projection: HistoryProjection,
        nodes: Box<[LanePoint]>,
    },
}

impl CommitLanes {
    pub(in crate::view) fn node(&self, id: &CommitId) -> Option<LanePoint> {
        match self {
            Self::Paged { positions, rows } => {
                let row = *positions.get(id)?;
                let node = rows.get(row)?;
                Some(LanePoint {
                    row: row as u32,
                    col: node.node_col,
                    color: node.node_color_ix,
                })
            }
            Self::Indexed { projection, nodes } => NodeRuns::node(nodes, projection, id),
        }
    }

    pub(in crate::view) fn select(
        self: &Arc<Self>,
        lane: Option<&SelectedLane>,
    ) -> CommitSelection {
        CommitSelection {
            graph: Arc::downgrade(self),
            lane: lane.map(|lane| lane.clone().relative_to(0)),
        }
    }
}

/// A graph belongs to a single window. Publishing graph identities globally
/// would make windows on the same repository continuously invalidate each other.
#[derive(Debug, Default)]
pub(in crate::view) struct SidebarCommitColors(FxHashMap<RepoId, CommitSelection>);

impl SidebarCommitColors {
    pub(in crate::view) fn for_repo(&self, repo: RepoId) -> CommitSelection {
        self.0.get(&repo).cloned().unwrap_or_default()
    }

    pub(in crate::view) fn publish(
        colors: &gpui::Entity<Self>,
        repo: RepoId,
        selection: CommitSelection,
        cx: &mut gpui::App,
    ) {
        if colors.read(cx).0.get(&repo) == Some(&selection) {
            return;
        }
        let colors = colors.clone();
        cx.defer(move |cx| {
            colors.update(cx, |colors, cx| {
                colors.0.retain(|_, entry| entry.graph.strong_count() > 0);
                colors.0.insert(repo, selection);
                cx.notify();
            });
        });
    }
}

/// Sidebar colours must not keep an old log alive.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct CommitSelection {
    graph: Weak<CommitLanes>,
    lane: Option<SelectedLane>,
}

impl PartialEq for CommitSelection {
    fn eq(&self, other: &Self) -> bool {
        self.graph.ptr_eq(&other.graph) && self.lane == other.lane
    }
}

impl Eq for CommitSelection {}

impl CommitSelection {
    /// A remote branch keeps its own badge colour at a shared commit.
    /// A selected merge also lights the chip at each direct parent.
    pub(in crate::view) fn branch_tone(
        &self,
        id: &CommitId,
        color: LaneColorIx,
    ) -> Option<LaneTone> {
        let lane = self.lane.as_ref()?;
        let node = self.graph.upgrade()?.node(id)?;
        let row = node.row as usize;
        let highlighted = lane.covers(row, usize::from(node.col), node.color);
        let selected = lane.chip_color_at(row, node.col, highlighted.then_some(node.color));
        Some(if selected == Some(color) {
            LaneTone::Full
        } else {
            LaneTone::Washed
        })
    }

    pub(in crate::view) fn commit_color(&self, theme: AppTheme, id: &CommitId) -> Option<Rgba> {
        let node = self.graph.upgrade()?.node(id)?;
        let (color, _) = node_lane(
            theme,
            usize::from(node.col),
            node.color,
            node.row as usize,
            self.lane.as_ref(),
        );
        Some(color)
    }
}
