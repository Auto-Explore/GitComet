use super::ShallowSnapshot;
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::history_perf::{Work, record};
use gitcomet_core::services::{CancellationToken, Result};
use gix::objs::FindExt as _;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::collections::hash_map::Entry;

#[derive(Default)]
struct Node {
    pending_parents: usize,
    children: SmallVec<[usize; 1]>,
}

pub(in crate::repo) struct ReplayOrder<'a> {
    pub(in crate::repo) cancellation: CancellationToken,
    shallow: &'a ShallowSnapshot,
    selected: Vec<CommitId>,
    rows: FxHashMap<gix::ObjectId, usize>,
    nodes: Vec<Node>,
    pending: Vec<(gix::ObjectId, usize)>,
}

impl<'a> ReplayOrder<'a> {
    pub(in crate::repo) fn new(shallow: &'a ShallowSnapshot) -> Self {
        Self {
            cancellation: gitcomet_core::git_operation::current()
                .map(|operation| operation.cancellation().clone())
                .unwrap_or_default(),
            shallow,
            selected: Vec::new(),
            rows: FxHashMap::default(),
            nodes: Vec::new(),
            pending: Vec::new(),
        }
    }

    pub(in crate::repo) fn select(&mut self, id: CommitId, commit: &gix::Commit<'_>) -> Result<()> {
        if self.rows.insert(commit.id, self.nodes.len()).is_some() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "duplicate commit in replay order: {id}"
            ))));
        }
        self.selected.push(id);
        if self.shallow.0.binary_search(&commit.id).is_ok() {
            self.nodes.push(Node::default());
        } else {
            self.add_node(commit.parent_ids().map(|parent| parent.detach()));
        }
        Ok(())
    }

    fn add_node(&mut self, parents: impl Iterator<Item = gix::ObjectId>) {
        let row = self.nodes.len();
        let start = self.pending.len();
        self.pending.extend(parents.map(|parent| (parent, row)));
        self.nodes.push(Node {
            pending_parents: self.pending.len() - start,
            children: SmallVec::new(),
        });
    }

    fn parent_row(
        &mut self,
        parent: gix::ObjectId,
        objects: &impl gix::objs::Find,
        buffer: &mut Vec<u8>,
    ) -> Result<usize> {
        let row = match self.rows.entry(parent) {
            Entry::Occupied(entry) => return Ok(*entry.get()),
            Entry::Vacant(entry) => *entry.insert(self.nodes.len()),
        };
        if self.shallow.0.binary_search(&parent).is_ok() {
            self.nodes.push(Node::default());
        } else {
            record(Work::LogWalkObjectRead);
            let commit = objects.find_commit_iter(&parent, buffer).map_err(|error| {
                Error::new(ErrorKind::Backend(format!(
                    "gix traverse ancestor {parent}: {error}"
                )))
            })?;
            self.add_node(commit.parent_ids());
        }
        Ok(row)
    }

    pub(in crate::repo) fn finish(
        mut self,
        objects: &impl gix::objs::Find,
    ) -> Result<Vec<CommitId>> {
        self.cancellation.check_cancelled()?;
        if self.selected.len() < 2 {
            return Ok(self.selected);
        }
        let mut buffer = Vec::new();
        while let Some((parent, child)) = self.pending.pop() {
            self.cancellation.check_cancelled()?;
            let row = self.parent_row(parent, objects, &mut buffer)?;
            self.nodes[row].children.push(child);
        }
        self.ordered()
    }

    fn ordered(mut self) -> Result<Vec<CommitId>> {
        let priority = |row| (row >= self.selected.len(), Reverse(row));
        let mut ready = BinaryHeap::new();
        for (row, node) in self.nodes.iter().enumerate() {
            self.cancellation.check_cancelled()?;
            if node.pending_parents == 0 {
                ready.push(priority(row));
            }
        }
        let mut ordered = Vec::with_capacity(self.selected.len());
        while let Some((_, Reverse(row))) = ready.pop() {
            self.cancellation.check_cancelled()?;
            if let Some(id) = self.selected.get(row) {
                ordered.push(id.clone());
            }
            for child in std::mem::take(&mut self.nodes[row].children) {
                let node = &mut self.nodes[child];
                node.pending_parents -= 1;
                if node.pending_parents == 0 {
                    ready.push(priority(child));
                }
            }
        }
        if ordered.len() != self.selected.len() {
            return Err(Error::new(ErrorKind::Backend(
                "commit graph contains a cycle while ordering replay commits".to_string(),
            )));
        }
        Ok(ordered)
    }
}
