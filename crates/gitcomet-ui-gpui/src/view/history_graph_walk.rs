//! Frontier transitions touch only lanes participating in a row. Dense paint
//! arrays are an optional output used by visible windows and the legacy view.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
struct LiveLane {
    id: u32,
    target: u32,
    born: usize,
    color: LaneColorIx,
    dotted: bool,
}

/// A column with no lane in a checkpoint. Live targets are row indices, which
/// the index keeps below this value.
const NO_LANE: u32 = u32::MAX;
/// A checkpoint stores a lane's dotted flag in its colour byte's top bit.
const CHECKPOINT_DOTTED: u8 = 1 << 7;
const _: () = assert!(LANE_COLOR_PALETTE_SIZE <= CHECKPOINT_DOTTED as usize);

/// A frontier stored one target and one colour per column: five bytes a
/// column, where a list of live lanes spelled out the column and a lane
/// identity for twelve. The identity only ever distinguishes the main lane, so
/// its column is kept instead; every other restored lane gets identity zero,
/// which no walk assigns (identities start at one).
#[derive(Clone, Debug)]
pub(in crate::view) struct GraphCheckpoint {
    targets: Box<[u32]>,
    colors: Box<[LaneColorIx]>,
    main_col: Option<u16>,
    next_id: u32,
    main: Option<u32>,
    main_target: Option<usize>,
    pending: bool,
    reserved: bool,
}

impl GraphCheckpoint {
    #[cfg(any(test, feature = "benchmarks"))]
    pub fn estimated_bytes(&self) -> usize {
        self.targets.len() * std::mem::size_of::<u32>()
            + self.colors.len() * std::mem::size_of::<LaneColorIx>()
    }
    #[cfg(test)]
    pub fn lane_capacity_slack(&self) -> usize {
        0
    }
    #[cfg(test)]
    fn width(&self) -> usize {
        self.targets.len()
    }
    pub fn restore(&self) -> GraphWalk {
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::CheckpointRestore);
        // Sized up front: a wide frontier restores thousands of lanes on every
        // window miss, and growing the map from empty rehashes it a dozen times.
        let live = self
            .targets
            .iter()
            .filter(|&&target| target != NO_LANE)
            .count();
        let mut walk = GraphWalk {
            next_id: self.next_id,
            main: self.main,
            main_target: self.main_target,
            pending: self.pending,
            reserved: self.reserved,
            lanes: Vec::with_capacity(self.targets.len()),
            targets: FxHashMap::with_capacity_and_hasher(live, Default::default()),
            free: BTreeSet::new(),
            colors: [0; LANE_COLOR_PALETTE_SIZE],
        };
        for (col, (&target, &color)) in self.targets.iter().zip(&*self.colors).enumerate() {
            if target == NO_LANE {
                walk.free.insert(col);
                walk.lanes.push(None);
                continue;
            }
            let id = match (self.main_col, self.main) {
                (Some(main_col), Some(main)) if usize::from(main_col) == col => main,
                _ => 0,
            };
            walk.place(
                col,
                LiveLane {
                    id,
                    target,
                    color: color & !CHECKPOINT_DOTTED,
                    dotted: color & CHECKPOINT_DOTTED != 0,
                    born: usize::MAX,
                },
            );
        }
        walk
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(in crate::view) struct GraphTransition {
    pub paint: GraphRow,
    /// Overrides to the preceding row's outgoing lanes, including whiskers.
    pub now: SmallVec<[(usize, LanePaint); 4]>,
    /// Only changed outgoing columns; holes and births update labels and spans.
    pub next: SmallVec<[(usize, LanePaint); 4]>,
    pub next_len: usize,
}

#[cfg(test)]
thread_local! {
    /// Sends every row down the general path, for a test to compare with.
    pub(in crate::view) static PLAIN_STEPS_OFF: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[derive(Debug)]
pub(in crate::view) struct GraphWalk {
    lanes: Vec<Option<LiveLane>>,
    targets: FxHashMap<u32, SmallVec<[usize; 2]>>,
    free: BTreeSet<usize>,
    colors: [u32; LANE_COLOR_PALETTE_SIZE],
    next_id: u32,
    main: Option<u32>,
    main_target: Option<usize>,
    pending: bool,
    /// Nothing has reached the seeded main lane yet, so its run so far is
    /// [`LanePaint::RESERVED`].
    reserved: bool,
}

impl GraphWalk {
    pub fn new(main: Option<(usize, LaneColorIx)>) -> Self {
        let main_target = main.map(|(row, _)| row);
        let mut walk = Self {
            lanes: Vec::new(),
            targets: FxHashMap::default(),
            free: BTreeSet::new(),
            colors: [0; LANE_COLOR_PALETTE_SIZE],
            next_id: 1,
            main: None,
            main_target,
            pending: main_target.is_some(),
            // HEAD on the first row has no run above it.
            reserved: main_target.is_some_and(|target| target > 0),
        };
        if let Some((target, color)) = main {
            walk.place(
                0,
                LiveLane {
                    id: 1,
                    target: target as u32,
                    color,
                    dotted: false,
                    born: usize::MAX,
                },
            );
            walk.main = Some(1);
            walk.next_id = 2;
        }
        walk
    }
    pub fn checkpoint(&self) -> GraphCheckpoint {
        // Trailing holes are trimmed after every step, so the dense width is
        // the frontier's; boxed slices carry no growth slack.
        let targets = self
            .lanes
            .iter()
            .map(|lane| lane.map_or(NO_LANE, |lane| lane.target))
            .collect();
        let colors = self
            .lanes
            .iter()
            .map(|lane| {
                lane.map_or(0, |lane| {
                    lane.color | (u8::from(lane.dotted) * CHECKPOINT_DOTTED)
                })
            })
            .collect();
        let main_col = self.main.and_then(|main| {
            self.lanes
                .iter()
                .position(|lane| lane.is_some_and(|lane| lane.id == main))
                .map(lane_col)
        });
        GraphCheckpoint {
            targets,
            colors,
            main_col,
            next_id: self.next_id,
            main: self.main,
            main_target: self.main_target,
            pending: self.pending,
            reserved: self.reserved,
        }
    }
    fn place(&mut self, col: usize, lane: LiveLane) {
        if col == self.lanes.len() {
            self.lanes.push(Some(lane));
        } else {
            debug_assert!(self.lanes[col].is_none());
            self.lanes[col] = Some(lane);
        }
        self.free.remove(&col);
        self.targets.entry(lane.target).or_default().push(col);
        self.colors[usize::from(lane.color)] += 1;
    }
    fn alloc(&self, prefer: usize) -> usize {
        self.free
            .range(prefer..)
            .next()
            .or_else(|| self.free.first())
            .copied()
            .unwrap_or(self.lanes.len())
    }
    fn color(&self, seed: LaneSeed, priority: &LanePriority, avoid: &[LaneColorIx]) -> LaneColorIx {
        // Until an edge reaches HEAD, column zero is only a placeholder.
        let reserved = self.reserved.then(|| self.lanes[0].unwrap().color);
        priority.assign(seed, |color| {
            self.colors[usize::from(color)] == u32::from(reserved == Some(color))
                && !avoid.contains(&color)
        })
    }
    fn birth(&mut self, col: usize, target: usize, row: usize, color: LaneColorIx, dotted: bool) {
        let id = self.next_id;
        self.next_id += 1;
        self.place(
            col,
            LiveLane {
                id,
                target: target as u32,
                born: row,
                color,
                dotted,
            },
        );
    }
    #[cfg(test)]
    pub fn step(&mut self, row: usize, parents: &[usize], merge: bool, head: bool) -> GraphRow {
        self.transition(row, parents, merge, head, true).paint
    }
    #[cfg(test)]
    pub fn transition(
        &mut self,
        row: usize,
        parents: &[usize],
        merge: bool,
        head: bool,
        materialize: bool,
    ) -> GraphTransition {
        let main = self.main_target.zip(self.lanes.first().copied().flatten());
        self.styled_transition(
            row,
            parents,
            merge,
            materialize,
            GraphRowStyle {
                branch_head: head,
                dotted: false,
                tip_color: None,
            },
            &LanePriority::default(),
            |ix| match main {
                Some((target, lane)) if target == ix => LaneSeed::Branch(lane.color),
                _ => LaneSeed::Commit((ix % LANE_COLOR_PALETTE_SIZE) as LaneColorIx),
            },
        )
    }

    pub fn styled_transition(
        &mut self,
        row: usize,
        parents: &[usize],
        merge: bool,
        materialize: bool,
        style: GraphRowStyle,
        priority: &LanePriority,
        seed: impl Fn(usize) -> LaneSeed,
    ) -> GraphTransition {
        let GraphRowStyle {
            branch_head: head,
            dotted,
            tip_color,
        } = style;
        if materialize {
            gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::PaintRow);
        } else if !head
            && tip_color.is_none()
            && let Some(transition) = self.plain_transition(row, parents, merge, dotted)
        {
            return transition;
        }
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::GraphTransition);
        let mut hits = self.targets.get(&(row as u32)).cloned().unwrap_or_default();
        hits.sort_unstable();
        let had_hits = !hits.is_empty();
        let mut now = SmallVec::new();
        if hits.is_empty() {
            let color = self.color(seed(row), priority, &[]);
            let col = self.alloc(0);
            self.birth(col, row, row, color, false);
            hits.push(col);
            now.push((col, LanePaint::lane(color, false, false)));
        }
        let only_main = hits.len() == 1 && self.main == self.lanes[hits[0]].map(|lane| lane.id);
        let node = hits
            .iter()
            .copied()
            .find(|&col| self.main == self.lanes[col].map(|lane| lane.id))
            .unwrap_or(hits[0]);
        let node_is_main = self.main == self.lanes[node].map(|lane| lane.id);
        let placeholder = self.reserved && node_is_main;
        let incoming = self.lanes[node].unwrap().color;
        let node_color = tip_color.unwrap_or_else(|| {
            hits.iter()
                .filter(|&&col| !placeholder || col != node)
                .map(|&col| self.lanes[col].unwrap().color)
                .min_by_key(|&color| priority.rank(color))
                .unwrap_or_else(|| self.color(seed(row), priority, &[]))
        });
        let recolor = node_color != incoming;
        let force = head
            && had_hits
            && hits.len() == 1
            && parents.len() <= 1
            && !(only_main && recolor)
            && !(self.main_target == Some(row) && only_main);
        let fork_color = force.then(|| self.color(seed(row), priority, &[]));
        let fork = fork_color.and_then(|color| {
            self.lanes
                .get(node + 1)
                .copied()
                .flatten()
                .is_none()
                .then_some((node + 1, color))
        });
        if let Some((col, color)) = fork {
            now.push((col, LanePaint::lane(color, false, false)));
        }
        let adopt = force && !only_main;
        let node_color = if adopt {
            fork_color.unwrap()
        } else {
            node_color
        };
        let reserved_id = self.main.filter(|_| self.reserved);
        let lanes_now = if materialize {
            self.lanes_now(row, fork, reserved_id)
        } else {
            LanePaints::new()
        };
        let pos = hits.iter().position(|&col| col == node).unwrap();
        hits.swap(0, pos);
        let mut joins = GraphEdges::new();
        for &col in hits.iter().skip(1) {
            joins.push(GraphEdge {
                from_col: lane_col(col),
                to_col: lane_col(node),
                color_ix: self.lanes[col].unwrap().color,
            });
        }
        if let Some((col, color)) = fork {
            joins.push(GraphEdge {
                from_col: lane_col(col),
                to_col: lane_col(node),
                color_ix: color,
            });
        }
        let mut changed = self.advance_lanes(
            row,
            &hits,
            parents,
            dotted,
            node_color,
            adopt || (recolor && tip_color.is_some()),
            priority,
            seed,
        );
        if let Some((col, _)) = fork {
            changed.push(col);
        }
        changed.sort_unstable();
        changed.dedup();
        // Below HEAD the main lane is HEAD's own; a merge edge into it keeps
        // this row's continuation reserved, as the edge's elbow draws it.
        let reserved_id = reserved_id.filter(|_| self.main_target != Some(row));
        let outgoing = |slot: Option<LiveLane>| {
            slot.map_or(LanePaint::HOLE, |lane| {
                LanePaint::lane(lane.color, false, lane.born == row)
                    .with_reserved(reserved_id == Some(lane.id))
                    .with_dotted(lane.dotted)
            })
        };
        let next: SmallVec<[(usize, LanePaint); 4]> = changed
            .into_iter()
            .map(|col| (col, outgoing(self.lanes.get(col).copied().flatten())))
            .collect();
        let (lanes_next, from_node_cols) = if materialize {
            // Every lane born this row is a changed column, so the summary
            // needs no second pass over the frontier.
            (
                self.lanes.iter().map(|lane| outgoing(*lane)).collect(),
                next.iter()
                    .filter(|(_, lane)| lane.is_active() && lane.starts_at_node())
                    .map(|(col, _)| lane_col(*col))
                    .collect(),
            )
        } else {
            (LanePaints::new(), FromNodeCols::new())
        };
        let mut edges = GraphEdges::new();
        for &parent in parents.iter().skip(1) {
            if let Some(col) = self.targets.get(&(parent as u32)).and_then(|cols| {
                cols.iter()
                    .copied()
                    .filter(|&col| {
                        let lane = self.lanes[col].unwrap();
                        lane.born != row && !(self.reserved && self.main == Some(lane.id))
                    })
                    .min()
            }) {
                edges.push(GraphEdge {
                    from_col: lane_col(node),
                    to_col: lane_col(col),
                    color_ix: self.lanes[col].unwrap().color,
                });
            }
        }
        self.pending = false;
        GraphTransition {
            paint: GraphRow {
                lanes_now,
                lanes_next,
                joins_in: joins,
                edges_out: edges,
                node_col: lane_col(node),
                node_color_ix: node_color,
                node_dotted: dotted,
                is_merge: merge,
                from_node_cols,
            },
            now,
            next,
            next_len: self.lanes.len(),
        }
    }

    /// The first hit continues down the first parent. At a join the colour
    /// that survives can come from another column, regardless of HEAD.
    fn advance_lanes(
        &mut self,
        row: usize,
        hits: &[usize],
        parents: &[usize],
        dotted: bool,
        node_color: LaneColorIx,
        starts_here: bool,
        priority: &LanePriority,
        seed: impl Fn(usize) -> LaneSeed,
    ) -> SmallVec<[usize; 4]> {
        let node = hits[0];
        let mut changed = SmallVec::from_slice(hits);
        let mut ended: SmallVec<[LaneColorIx; 4]> = SmallVec::new();
        // A reserved column positions HEAD without adding an incoming edge.
        let at_reserved = self.reserved && self.main_target == Some(row);
        self.reserved &= !at_reserved;
        let incoming_count = hits.len() - usize::from(at_reserved);
        self.targets.remove(&(row as u32));
        for &col in hits {
            if let Some(&parent) = parents.first().filter(|_| col == node) {
                let lane = self.lanes[node].as_mut().unwrap();
                lane.target = parent as u32;
                lane.dotted = dotted;
                self.targets.entry(lane.target).or_default().push(node);
                if lane.color != node_color {
                    if !at_reserved {
                        ended.push(lane.color);
                    }
                    self.colors[usize::from(lane.color)] -= 1;
                    self.colors[usize::from(node_color)] += 1;
                    lane.color = node_color;
                }
                if starts_here {
                    lane.born = row;
                }
            } else {
                let lane = self.lanes[col].take().unwrap();
                self.colors[usize::from(lane.color)] -= 1;
                self.free.insert(col);
                ended.push(lane.color);
            }
        }
        for (ix, &parent) in parents.iter().enumerate().skip(1) {
            if self.reserved && self.main_target == Some(parent) {
                if ix >= incoming_count && self.targets[&(parent as u32)].len() > 1 {
                    continue;
                }
                let color = self.color(seed(parent), priority, &ended);
                let lane = self.lanes[0].as_mut().unwrap();
                self.colors[usize::from(lane.color)] -= 1;
                lane.color = color;
                lane.dotted = dotted;
                self.colors[usize::from(color)] += 1;
                self.reserved = false;
                changed.push(0);
                continue;
            }
            let (col, born) = match hits[..incoming_count].get(ix) {
                Some(&col) => (col, usize::MAX),
                None if self.targets.contains_key(&(parent as u32)) => continue,
                None => (self.alloc(node + 1), row),
            };
            let color = self.color(seed(parent), priority, &ended);
            self.birth(col, parent, born, color, dotted);
            changed.push(col);
        }
        while self.lanes.last().is_some_and(Option::is_none) {
            self.free.remove(&(self.lanes.len() - 1));
            self.lanes.pop();
        }
        changed
    }

    /// The lanes as they arrive at `row`, beside the lane a branch head
    /// there forks off.
    fn lanes_now(
        &self,
        row: usize,
        fork: Option<(usize, LaneColorIx)>,
        reserved_id: Option<u32>,
    ) -> LanePaints {
        let len = self.lanes.len().max(fork.map_or(0, |(col, _)| col + 1));
        let mut lanes_now = LanePaints::with_capacity(len);
        for col in 0..len {
            lanes_now.push(self.lanes.get(col).copied().flatten().map_or(
                LanePaint::HOLE,
                |lane| {
                    LanePaint::lane(
                        lane.color,
                        lane.born != row
                            && !(self.pending
                                && self.main_target == Some(row)
                                && self.main == Some(lane.id)),
                        false,
                    )
                    .with_reserved(reserved_id == Some(lane.id))
                    .with_dotted(lane.dotted)
                },
            ));
        }
        if let Some((col, color)) = fork {
            lanes_now[col] = LanePaint::lane(color, false, false);
        }
        lanes_now
    }

    /// [`Self::plain_step`] as the transition the general path gives the row.
    fn plain_transition(
        &mut self,
        row: usize,
        parents: &[usize],
        merge: bool,
        dotted: bool,
    ) -> Option<GraphTransition> {
        let (col, color) = self.plain_step(row, parents, dotted)?;
        // The lane was born at an earlier row, and is not the reserved main
        // lane: that one is met at its own row alone.
        let lane = LanePaint::lane(color, false, false).with_dotted(dotted);
        Some(GraphTransition {
            paint: GraphRow {
                lanes_now: LanePaints::new(),
                lanes_next: LanePaints::new(),
                joins_in: GraphEdges::new(),
                edges_out: GraphEdges::new(),
                node_col: lane_col(col),
                node_color_ix: color,
                node_dotted: dotted,
                is_merge: merge,
                from_node_cols: FromNodeCols::new(),
            },
            now: SmallVec::new(),
            next: SmallVec::from_slice(&[(col, lane)]),
            next_len: self.lanes.len(),
        })
    }

    /// The whole transition of a plain row: one lane arrives at it and it
    /// has one parent, so the lane moves on to the parent, in its column and
    /// colour, which are returned. Not for a row that is painted or a branch
    /// head. Most rows of a history are plain, and the general path spends
    /// several times as long on one. `None`, with nothing changed, for any
    /// other row.
    pub fn plain_step(
        &mut self,
        row: usize,
        parents: &[usize],
        dotted: bool,
    ) -> Option<(usize, LaneColorIx)> {
        let &[parent] = parents else {
            return None;
        };
        let &[col] = self.targets.get(&(row as u32))?.as_slice() else {
            return None;
        };
        if self.reserved && self.main_target == Some(row) {
            return None;
        }
        #[cfg(test)]
        if PLAIN_STEPS_OFF.get() {
            return None;
        }
        gitcomet_core::history_perf::record(gitcomet_core::history_perf::Work::GraphTransition);
        let lane = self.lanes[col].as_mut().unwrap();
        lane.target = parent as u32;
        lane.dotted = dotted;
        let color = lane.color;
        self.targets.remove(&(row as u32));
        self.targets.entry(parent as u32).or_default().push(col);
        self.pending = false;
        Some((col, color))
    }

    /// The columns of the frontier after the last row.
    pub fn width(&self) -> usize {
        self.lanes.len()
    }

    pub(super) fn shared_parent(&self, col: usize, first: bool) -> Option<(u32, bool)> {
        let lane = self.lanes.get(col)?.as_ref()?;
        if first && self.main == Some(lane.id) && self.main_target == Some(lane.target as usize) {
            return None;
        }
        Some((lane.target, lane.dotted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_cost_five_bytes_per_column_and_restore_presized() {
        for width in [1usize, 64, 512, 5261] {
            let mut walk = GraphWalk::new(None);
            for row in 0..width {
                walk.step(row, &[row + width], false, false);
            }
            let checkpoint = walk.checkpoint();
            assert_eq!(checkpoint.width(), width);
            assert_eq!(checkpoint.lane_capacity_slack(), 0, "width={width}");
            assert_eq!(checkpoint.estimated_bytes(), width * 5);
            let restored = checkpoint.restore();
            assert_eq!(restored.lanes.len(), width);
            assert_eq!(
                restored.lanes.capacity(),
                width,
                "restore is sized up front"
            );
            assert!(restored.targets.capacity() >= width);
        }
    }

    /// Holes and the main lane survive the dense layout: a restored walk must
    /// keep producing the original frontier's rows, hole reuse included.
    #[test]
    fn dense_checkpoints_keep_holes_and_the_main_lane() {
        // Six parallel lanes; the lane through column 2 ends at rows 8 and 20
        // and is only re-born six rows later, so the checkpoints at rows 12 and
        // 24 are taken while the frontier has an interior hole. Every eleventh
        // row is a branch head, so head handling crosses restores too.
        let mut walk = GraphWalk::new(Some((3, 0)));
        let mut original = super::super::oracle::OracleGraphWalk::new(Some(3));
        let parents = |row: usize| -> SmallVec<[usize; 4]> {
            let mut parents = SmallVec::new();
            if row != 8 && row != 20 {
                parents.push(row + 6);
            }
            if row.is_multiple_of(15) {
                parents.push(row + 7);
            }
            parents
        };
        for row in 0..300 {
            let parents = parents(row);
            if row.is_multiple_of(12) && row > 0 {
                let checkpoint = walk.checkpoint();
                if row == 12 || row == 24 {
                    assert!(
                        checkpoint.targets.contains(&NO_LANE),
                        "row {row}: the lane ended six rows earlier must still be a hole"
                    );
                }
                assert!(
                    checkpoint.main_col.is_some(),
                    "row {row}: the seeded main lane follows first parents throughout"
                );
                walk = checkpoint.restore();
            }
            let expected = original.step(row, &parents, parents.len() > 1, row % 11 == 0);
            let actual = walk.step(row, &parents, parents.len() > 1, row % 11 == 0);
            assert_eq!(actual, expected, "row={row}");
        }
    }

    /// A row's parents, whether it hides a parent and whether it is a branch
    /// head, from a history of mostly plain rows with every other kind among
    /// them.
    fn mixed_row(
        random: &mut u64,
        row: usize,
        count: usize,
        width: usize,
    ) -> (SmallVec<[usize; 4]>, bool, bool) {
        let mut below = |limit: usize| {
            *random ^= *random << 13;
            *random ^= *random >> 7;
            *random ^= *random << 17;
            (*random >> 11) as usize % limit
        };
        let wanted = match below(20) {
            0 => 0,
            1 | 2 => 2,
            3 => 3,
            _ => 1,
        };
        let mut parents: SmallVec<[usize; 4]> = SmallVec::new();
        for _ in 0..wanted {
            let parent = row + 1 + below(width);
            if parent < count && !parents.contains(&parent) {
                parents.push(parent);
            }
        }
        let merge = parents.len() > 1 || below(10) == 0;
        (parents, merge, below(10) == 0)
    }

    #[test]
    fn a_plain_row_takes_the_transition_of_the_general_path() {
        let (mut plain, mut plain_first, mut plain_at_main, mut all) = (0, 0, 0, 0);
        for seed in 1..=6u64 {
            for (width, main) in [(1, None), (2, Some(0)), (6, Some(7)), (40, Some(301))] {
                let count = 3_000;
                let mut random = (seed * 8 + width as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let mut walk = GraphWalk::new(main.map(|row| (row, 0)));
                let mut general = GraphWalk::new(main.map(|row| (row, 0)));
                for row in 0..count {
                    let (parents, merge, head) = mixed_row(&mut random, row, count, width);
                    // Painted rows among the others, as a window is among
                    // the rows replayed up to it.
                    let materialize = (row + seed as usize).is_multiple_of(5);
                    assert_eq!(
                        format!("{:?}", walk.checkpoint()),
                        format!("{:?}", general.checkpoint()),
                        "seed={seed} width={width} row={row}"
                    );
                    assert_eq!(walk.targets.len(), general.targets.len());
                    if row % 256 == 0 {
                        walk = walk.checkpoint().restore();
                        general = general.checkpoint().restore();
                    }
                    all += 1;
                    if !materialize && !head {
                        let mut probe = walk.checkpoint().restore();
                        if probe.plain_step(row, &parents, false).is_some() {
                            plain += 1;
                            plain_first += usize::from(row == 0);
                            plain_at_main += usize::from(main == Some(row));
                        }
                    }
                    let actual = walk.transition(row, &parents, merge, head, materialize);
                    PLAIN_STEPS_OFF.set(true);
                    let expected = general.transition(row, &parents, merge, head, materialize);
                    PLAIN_STEPS_OFF.set(false);
                    assert_eq!(actual, expected, "seed={seed} width={width} row={row}");
                }
            }
        }
        assert!(plain * 3 > all, "{plain} of {all} rows were plain");
        // Where the walk's own flags change.
        assert!(plain_first > 0 && plain_at_main > 0);
    }

    #[test]
    fn transitions_and_restored_checkpoints_match_original_frontier() {
        for width in [1, 8, 64, 512, 5261] {
            // Every lane fills after `width` rows; the rest reuses freed lanes
            // and crosses a checkpoint.
            let count = width + 2 * width.min(512) + 2200;
            let mut walk = GraphWalk::new(Some((width / 2, 0)));
            let mut original = super::super::oracle::OracleGraphWalk::new(Some(width / 2));
            let mut no_paint = GraphWalk::new(Some((width / 2, 0)));
            let mut random = 0x92e2a972u64;
            for row in 0..count {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let mut parents: SmallVec<[usize; 4]> = SmallVec::new();
                if row + width < count {
                    parents.push(row + width);
                }
                if row % 7 == 0 && row + 1 < count {
                    parents.push(row + 1);
                }
                if row % 13 == 0 && row + 1 < count {
                    parents.push(row + 1 + random as usize % (count - row - 1));
                }
                let head = row % 31 == 0;
                if row % 1024 == 0 {
                    walk = walk.checkpoint().restore();
                    no_paint = no_paint.checkpoint().restore();
                }
                let expected = original.step(row, &parents, parents.len() > 1, head);
                let actual = walk.step(row, &parents, parents.len() > 1, head);
                assert_eq!(actual, expected, "width={width} row={row}");
                let transition = no_paint.transition(row, &parents, parents.len() > 1, head, false);
                assert!(transition.paint.lanes_now.is_empty());
                assert!(transition.paint.lanes_next.is_empty());
                assert_eq!(transition.paint.joins_in, expected.joins_in);
                assert_eq!(transition.paint.edges_out, expected.edges_out);
                assert_eq!(transition.paint.node_col, expected.node_col);
                assert_eq!(transition.paint.node_color_ix, expected.node_color_ix);
            }
        }
    }
}
