//! One file's history across renames, read in process.
//!
//! The rows are those of `git log --follow`: the commits other than merges that
//! changed the file, newest first, under one name at a time. Where a commit adds
//! the name, Git is asked what the file was renamed or copied from, and the
//! rest of the walk looks for that name.
//!
//! `git log --follow` compares the trees of every commit, because the path it
//! looks for may change on the way. Between two renames it does not, so here the
//! commit-graph's changed-path filters rule most commits out, and any other
//! costs two lookups by name. Git 2.56 also looks for renames between each merge
//! and its parents, which takes many times longer; 2.98 made that optional.

use super::changed_paths::{CommitGraph, PathKey};
use super::walk::DecodeThreadBudget;
use crate::repo::{GixRepo, oid_to_arc_str};
use crate::util::{
    bytes_to_text_preserving_utf8, path_buf_from_git_bytes, push_literal_paths,
    run_git_capture_bytes_within, unix_seconds_to_system_time_or_epoch,
};
use gitcomet_core::domain::{Commit, CommitId};
use gitcomet_core::error::{Error, ErrorKind, GitFailureId};
use gitcomet_core::history_perf::{Work, record_many};
use gitcomet_core::services::{CancellationToken, Result};
use gix::objs::FindExt as _;
use gix::objs::tree::EntryKind;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

/// A name of the file, as trees spell it.
pub(super) type Name = Arc<[u8]>;

/// A commit that changed the followed file.
pub(super) struct FollowedCommit {
    pub(super) id: gix::ObjectId,
    pub(super) change: Change,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum Change {
    Added(Name),
    Modified(Name),
    Deleted(Name),
    Renamed { from: Name, to: Name },
}

impl Change {
    /// The name that the walk looked for when it met the change.
    pub(super) fn name(&self) -> &Name {
        match self {
            Self::Added(name) | Self::Modified(name) | Self::Deleted(name) => name,
            Self::Renamed { to, .. } => to,
        }
    }
}

/// The part of a history to read.
pub(super) struct Span {
    /// The row to start at with its [`Change::name`], if not the newest.
    pub(super) first: Option<(gix::ObjectId, Name)>,
    pub(super) max_count: usize,
    /// How long to wait for Git where the file may have been renamed. It
    /// compares the file with every file of the parent commit, which takes
    /// seconds in a large tree. The span ends there if Git takes longer.
    pub(super) rename_wait: Option<Duration>,
}

impl Span {
    pub(super) const ALL: Self = Self {
        first: None,
        max_count: usize::MAX,
        rename_wait: None,
    };
}

pub(super) struct Followed {
    pub(super) commits: Vec<FollowedCommit>,
    /// Nothing older is left to find.
    pub(super) complete: bool,
}

/// Why a walk gave no answer.
enum Stop {
    /// Git reads this history right, or says what is wrong with it.
    LeaveToGit,
    /// The read was cancelled, or Git timed out.
    Ended(Error),
}

impl From<gix::Error> for Stop {
    fn from(_: gix::Error) -> Self {
        Self::LeaveToGit
    }
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        match error.kind() {
            ErrorKind::Cancelled => Self::Ended(error),
            ErrorKind::Git(failure) if failure.id() == GitFailureId::Timeout => Self::Ended(error),
            _ => Self::LeaveToGit,
        }
    }
}

type Step<T> = std::result::Result<T, Stop>;

fn or_leave_to_git<T>(step: Step<T>) -> Result<Option<T>> {
    match step {
        Ok(value) => Ok(Some(value)),
        Err(Stop::LeaveToGit) => Ok(None),
        Err(Stop::Ended(error)) => Err(error),
    }
}

/// A commit by its place in the graph, or by ID outside it.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Node {
    Graph(u32),
    Outside(gix::ObjectId),
}

/// A commit with at most one parent.
struct Visited {
    node: Node,
    parent: Option<Node>,
}

/// What the walk needs of a commit outside the graph.
struct Outside {
    tree: gix::ObjectId,
    parents: SmallVec<[gix::ObjectId; 1]>,
}

/// Commits from one tip in the order `git log` visits them: by committer time,
/// newest first, equal times in the order they were met.
struct Walk<'a> {
    objects: &'a gix::OdbHandle,
    graph: &'a CommitGraph,
    /// By committer time, then by how many commits were met before.
    queue: BinaryHeap<(u64, Reverse<u64>, Node)>,
    met: u64,
    met_in_graph: Vec<bool>,
    met_outside: FxHashSet<gix::ObjectId>,
    /// The commits outside the graph that are queued or were visited last.
    outside: FxHashMap<gix::ObjectId, Outside>,
    visited_outside: Vec<gix::ObjectId>,
    buffer: Vec<u8>,
}

impl<'a> Walk<'a> {
    fn new(
        objects: &'a gix::OdbHandle,
        graph: &'a CommitGraph,
        tip: gix::ObjectId,
    ) -> gix::Result<Self> {
        let mut walk = Self {
            objects,
            graph,
            queue: BinaryHeap::new(),
            met: 0,
            met_in_graph: vec![false; graph.len() as usize],
            met_outside: FxHashSet::default(),
            outside: FxHashMap::default(),
            visited_outside: Vec::new(),
            buffer: Vec::new(),
        };
        walk.meet(walk.node(tip))?;
        Ok(walk)
    }

    fn node(&self, id: gix::ObjectId) -> Node {
        self.graph.place(&id).map_or(Node::Outside(id), Node::Graph)
    }

    fn meet(&mut self, node: Node) -> gix::Result<()> {
        let time = match node {
            Node::Graph(place) => {
                if std::mem::replace(&mut self.met_in_graph[place as usize], true) {
                    return Ok(());
                }
                self.graph.commit(place).committer_timestamp()
            }
            Node::Outside(id) => {
                if !self.met_outside.insert(id) {
                    return Ok(());
                }
                let commit = self.objects.find_commit(&id, &mut self.buffer)?;
                let outside = Outside {
                    tree: commit.tree(),
                    parents: commit.parents().collect(),
                };
                self.outside.insert(id, outside);
                // Git takes a time before 1970 for one in the far future.
                commit
                    .committer()
                    .map_or(0, |committer| committer.seconds() as u64)
            }
        };
        self.queue.push((time, Reverse(self.met), node));
        self.met += 1;
        Ok(())
    }

    /// Up to `count` more of the commits Git compares with a parent, leaving
    /// out merges. Empty once the walk is over.
    fn visit(&mut self, count: usize) -> Step<Vec<Visited>> {
        for id in self.visited_outside.drain(..) {
            self.outside.remove(&id);
        }
        let mut visited = Vec::new();
        while visited.len() < count
            && let Some((_, _, node)) = self.queue.pop()
        {
            let parents: SmallVec<[Node; 2]> = match node {
                Node::Graph(place) => {
                    let parents = self.graph.parents(place).ok_or(Stop::LeaveToGit)?;
                    parents.into_iter().map(Node::Graph).collect()
                }
                Node::Outside(id) => {
                    self.visited_outside.push(id);
                    let parents = &self.outside[&id].parents;
                    parents.iter().map(|&id| self.node(id)).collect()
                }
            };
            for &parent in &parents {
                self.meet(parent)?;
            }
            if parents.len() < 2 {
                let parent = parents.first().copied();
                visited.push(Visited { node, parent });
            }
        }
        Ok(visited)
    }

    fn id(&self, node: Node) -> gix::ObjectId {
        match node {
            Node::Graph(place) => self.graph.commit(place).id().to_owned(),
            Node::Outside(id) => id,
        }
    }

    fn tree(&self, node: Node) -> gix::Result<gix::ObjectId> {
        Ok(match node {
            Node::Graph(place) => self.graph.commit(place).root_tree_id().to_owned(),
            Node::Outside(id) => match self.outside.get(&id) {
                Some(outside) => outside.tree,
                // A parent with a later date than its child was visited before.
                None => self.objects.find_commit(&id, &mut Vec::new())?.tree(),
            },
        })
    }
}

/// By kind, since Git tells no other modes apart.
type Entry = (EntryKind, gix::ObjectId);

/// What trees hold at one path.
struct Lookup {
    objects: gix::OdbHandle,
    buffer: Vec<u8>,
    /// Answers by tree, for each directory that the path leads through. Most
    /// commits change others, and most parents are the next commit. A subtree
    /// merge makes a directory of what is the root elsewhere, so the answers
    /// for one tree depend on where it is.
    known: Vec<FxHashMap<gix::ObjectId, Option<Entry>>>,
}

/// Root trees that a [`Lookup`] keeps answers for before it starts over.
const KNOWN_ROOTS: usize = 4_096;

impl Lookup {
    fn new(objects: &gix::OdbHandle) -> Self {
        Self {
            objects: objects.clone(),
            buffer: Vec::new(),
            known: Vec::new(),
        }
    }

    fn child(&mut self, tree: &gix::oid, name: &[u8]) -> gix::Result<Option<Entry>> {
        fn find(
            objects: &gix::OdbHandle,
            buffer: &mut Vec<u8>,
            tree: &gix::oid,
            name: &[u8],
        ) -> gix::Result<Option<Entry>> {
            for entry in objects.find_tree_iter(tree, buffer)? {
                let entry = entry?;
                let filename: &[u8] = entry.filename;
                if filename == name {
                    return Ok(Some((entry.mode.kind(), entry.oid.to_owned())));
                }
            }
            Ok(None)
        }
        match find(&self.objects, &mut self.buffer, tree, name) {
            // A lookup can miss while another thread's handle loads a pack
            // index. A clone sees the store as it is now.
            Err(error) if error.is_not_found() => {
                self.objects = self.objects.clone();
                find(&self.objects, &mut self.buffer, tree, name)
            }
            found => found,
        }
    }

    fn entry(&mut self, root: gix::ObjectId, path: &[u8]) -> gix::Result<Option<Entry>> {
        if self
            .known
            .first()
            .is_some_and(|roots| roots.len() >= KNOWN_ROOTS)
        {
            self.known.clear();
        }
        self.entry_below(root, path, 0)
    }

    fn entry_below(
        &mut self,
        tree: gix::ObjectId,
        path: &[u8],
        depth: usize,
    ) -> gix::Result<Option<Entry>> {
        if self.known.len() <= depth {
            self.known.push(FxHashMap::default());
        }
        if let Some(&known) = self.known[depth].get(&tree) {
            return Ok(known);
        }
        let mut names = path.splitn(2, |&byte| byte == b'/');
        let mut found = self.child(&tree, names.next().unwrap_or_default())?;
        if let Some(rest) = names.next() {
            found = match found {
                Some((EntryKind::Tree, directory)) => {
                    self.entry_below(directory, rest, depth + 1)?
                }
                _ => None,
            };
        }
        self.known[depth].insert(tree, found);
        Ok(found)
    }
}

/// A commit whose tree may hold something else at the path than its parent's.
struct Candidate {
    /// Its index among the commits visited.
    at: usize,
    node: Node,
    tree: gix::ObjectId,
    parent_tree: Option<gix::ObjectId>,
}

/// Finds the candidates that changed the path, on helper threads once there are
/// enough of them.
struct Comparer<'a> {
    cancellation: &'a CancellationToken,
    lookups: Vec<Lookup>,
    budget: Option<DecodeThreadBudget>,
}

/// What the parent of a candidate, given by its index, and the candidate hold
/// at a path that it changed.
type Changed = (usize, Option<Entry>, Option<Entry>);

impl Comparer<'_> {
    const PER_THREAD: usize = 64;

    fn changed(&mut self, candidates: &[Candidate], path: &[u8]) -> Step<Vec<Changed>> {
        let cancellation = self.cancellation;
        let compare = |lookup: &mut Lookup, first: usize, share: &[Candidate]| {
            let mut changed = Vec::new();
            for (at, candidate) in share.iter().enumerate() {
                if at % Self::PER_THREAD == 0 {
                    cancellation.check_cancelled()?;
                }
                let after = lookup.entry(candidate.tree, path)?;
                let before = match candidate.parent_tree {
                    Some(tree) => lookup.entry(tree, path)?,
                    None => None,
                };
                if after != before {
                    changed.push((first + at, before, after));
                }
            }
            Ok(changed)
        };
        if candidates.len() <= Self::PER_THREAD {
            return compare(&mut self.lookups[0], 0, candidates);
        }
        let budget = self.budget.get_or_insert_with(DecodeThreadBudget::claim);
        while self.lookups.len() <= budget.helpers() {
            let lookup = Lookup::new(&self.lookups[0].objects);
            self.lookups.push(lookup);
        }
        let share = candidates
            .len()
            .div_ceil(self.lookups.len())
            .max(Self::PER_THREAD);
        let mut changed = Vec::new();
        std::thread::scope(|scope| {
            let threads: Vec<_> = candidates
                .chunks(share)
                .zip(&mut self.lookups)
                .enumerate()
                .map(|(nth, (candidates, lookup))| {
                    scope.spawn(move || compare(lookup, nth * share, candidates))
                })
                .collect();
            for thread in threads {
                let found = thread.join().unwrap_or_else(|panic| {
                    std::panic::resume_unwind(panic);
                });
                changed.extend(found?);
            }
            Ok(changed)
        })
    }

    fn path_changed(&mut self) {
        for lookup in &mut self.lookups {
            lookup.known.clear();
        }
    }
}

/// Git's answer to what the file was before a commit added it.
enum Source {
    Renamed(Name),
    New,
    /// None yet after [`Span::rename_wait`].
    Late,
}

impl GixRepo {
    /// The commits that changed `path`, followed from `from`, or `None` where
    /// Git has to read the history.
    pub(super) fn followed_commits(
        &self,
        path: &Path,
        from: gix::ObjectId,
        span: &Span,
        cancellation: &CancellationToken,
    ) -> Result<Option<Followed>> {
        let followed = or_leave_to_git(self.follow(path, from, span, cancellation))?;
        record_many(Work::FileHistoryWalk, u64::from(followed.is_some()));
        Ok(followed)
    }

    fn follow(
        &self,
        path: &Path,
        from: gix::ObjectId,
        span: &Span,
        cancellation: &CancellationToken,
    ) -> Step<Followed> {
        /// Commits visited before they are compared: few at first, so that a
        /// page that fills early waits for little more than it shows.
        const BATCHES: std::ops::RangeInclusive<usize> = 256..=4_096;
        let cut_short = |commits| Followed {
            commits,
            complete: false,
        };

        let (repo, _) = self.current_history_store()?;
        let repo = repo.to_thread_local();
        if has_altered_commits(&repo) {
            return Err(Stop::LeaveToGit);
        }
        let mut name = tree_path(&repo, path).ok_or(Stop::LeaveToGit)?;
        let graph = CommitGraph::of(&repo);
        let mut walk = Walk::new(&repo.objects, &graph, from)?;
        let mut comparer = Comparer {
            cancellation,
            lookups: vec![Lookup::new(&repo.objects)],
            budget: None,
        };
        let mut first = None;
        if let Some((row, name_there)) = &span.first {
            first = Some(walk.node(*row));
            name = name_there.clone();
        }
        let mut key = PathKey::new(&name);
        let mut commits = Vec::new();
        let mut batch = *BATCHES.start();
        loop {
            cancellation.check_cancelled()?;
            let visited = walk.visit(batch)?;
            if visited.is_empty() {
                break;
            }
            batch = (batch * 2).min(*BATCHES.end());
            let mut rest = &visited[..];
            if let Some(row) = first {
                let Some(at) = rest.iter().position(|visited| visited.node == row) else {
                    continue;
                };
                rest = &rest[at..];
                first = None;
            }
            // Again from below each rename, for the older name.
            'name: loop {
                let candidates = candidates(&walk, rest, &key)?;
                record_many(Work::FileHistoryCompare, candidates.len() as u64);
                for (index, before, after) in comparer.changed(&candidates, &name)? {
                    let candidate = &candidates[index];
                    let entries = [before, after];
                    let is_file =
                        |(kind, _): &Entry| !matches!(kind, EntryKind::Tree | EntryKind::Commit);
                    if !entries.iter().flatten().all(is_file) {
                        // `submodule.<name>.ignore` may hide a change, and Git
                        // lists the files of a directory.
                        return Err(Stop::LeaveToGit);
                    }
                    let id = walk.id(candidate.node);
                    commits.push(FollowedCommit {
                        id,
                        change: match entries {
                            [None, _] => Change::Added(name.clone()),
                            [_, None] => Change::Deleted(name.clone()),
                            _ => Change::Modified(name.clone()),
                        },
                    });
                    if commits.len() >= span.max_count {
                        return Ok(cut_short(commits));
                    }
                    // A root commit has no file to rename.
                    if before.is_some() || candidate.parent_tree.is_none() {
                        continue;
                    }
                    match self.rename_source(&id, &name, span.rename_wait, cancellation)? {
                        Source::New => {}
                        Source::Late => return Ok(cut_short(commits)),
                        Source::Renamed(from) => {
                            let to = std::mem::replace(&mut name, from.clone());
                            if let Some(row) = commits.last_mut() {
                                row.change = Change::Renamed { from, to };
                            }
                            key = PathKey::new(&name);
                            comparer.path_changed();
                            rest = &rest[candidate.at + 1..];
                            continue 'name;
                        }
                    }
                }
                break;
            }
        }
        Ok(Followed {
            commits,
            complete: true,
        })
    }

    /// What `git log --follow` goes on with below `commit`, which adds `name`.
    fn rename_source(
        &self,
        commit: &gix::oid,
        name: &[u8],
        wait: Option<Duration>,
        cancellation: &CancellationToken,
    ) -> Step<Source> {
        let path = path_buf_from_git_bytes(name, "followed path").or(Err(Stop::LeaveToGit))?;
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["log", "--follow", "-n1", "--no-show-signature"])
            .args(["--name-status", "-z", "--format="])
            .arg(commit.to_string());
        push_literal_paths(&mut cmd, [&path]);
        let label = "git log --follow";
        let Some(output) = run_git_capture_bytes_within(cmd, label, wait, cancellation)? else {
            return Ok(Source::Late);
        };
        // `R<score>\0<from>\0<to>\0`, or `A\0<name>\0`.
        let mut fields = output.split(|&byte| byte == 0);
        let status = fields.next().unwrap_or_default().trim_ascii_start();
        Ok(match (status.first(), fields.next()) {
            (Some(b'R' | b'C'), Some(from)) => Source::Renamed(from.into()),
            _ => Source::New,
        })
    }

    /// The rows `git log` prints for these commits, or `None` where Git has to
    /// read them.
    pub(super) fn followed_rows(
        &self,
        followed: &[FollowedCommit],
        cancellation: &CancellationToken,
    ) -> Result<Option<Vec<Commit>>> {
        or_leave_to_git(self.rows(followed, cancellation))
    }

    fn rows(
        &self,
        followed: &[FollowedCommit],
        cancellation: &CancellationToken,
    ) -> Step<Vec<Commit>> {
        let (repo, _) = self.current_history_store()?;
        let repo = repo.to_thread_local();
        let mut buffer = Vec::new();
        let mut author = (Vec::new(), Arc::from(""));
        let mut rows = Vec::with_capacity(followed.len());
        let mut left_to_git = Vec::new();
        for (at, commit) in followed.iter().enumerate() {
            if at % 256 == 0 {
                cancellation.check_cancelled()?;
            }
            let decoded = repo.objects.find_commit(&commit.id, &mut buffer)?;
            rows.push(row(&commit.id, &decoded, &mut author));
            // Git converts a message from another encoding.
            if decoded.encoding.is_some()
                || decoded.author().is_err()
                || decoded.committer().is_err()
            {
                left_to_git.push(at);
            }
        }
        for batch in left_to_git.chunks(256) {
            let mut cmd = self.git_log_rows_cmd();
            cmd.arg("--no-walk=unsorted")
                .args(batch.iter().map(|&at| followed[at].id.to_string()));
            let read = self.git_log_rows(cmd, "git log --no-walk", cancellation)?;
            if read.len() != batch.len() {
                return Err(Stop::LeaveToGit);
            }
            for (&at, row) in batch.iter().zip(read) {
                rows[at] = row;
            }
        }
        Ok(rows)
    }
}

/// Whether Git may see other commits than the recorded ones.
fn has_altered_commits(repo: &gix::Repository) -> bool {
    let store = repo.objects.store_ref();
    !repo.objects.ignore_replacements && store.replacements().next().is_some()
        || !matches!(repo.is_shallow(), Ok(false))
        || repo.common_dir().join("info/grafts").exists()
}

/// The commits of `visited` that may have changed the path.
fn candidates(walk: &Walk<'_>, visited: &[Visited], key: &PathKey) -> gix::Result<Vec<Candidate>> {
    let mut candidates = Vec::new();
    for (at, &Visited { node, parent }) in visited.iter().enumerate() {
        if let Node::Graph(place) = node
            && !walk.graph.may_change(place, key)
        {
            continue;
        }
        candidates.push(Candidate {
            at,
            node,
            tree: walk.tree(node)?,
            parent_tree: parent.map(|parent| walk.tree(parent)).transpose()?,
        });
    }
    Ok(candidates)
}

/// `path` as trees spell it, or `None` if it is not a plain relative path.
fn tree_path(repo: &gix::Repository, path: &Path) -> Option<Name> {
    let mut path = std::borrow::Cow::Borrowed(path);
    // Git on macOS composes the paths it is given.
    if cfg!(target_os = "macos")
        && repo.config_snapshot().boolean("core.precomposeUnicode") == Some(true)
    {
        path = gix::utils::str::precompose_path(path);
    }
    let mut name = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                if !name.is_empty() {
                    name.push(b'/');
                }
                name.extend_from_slice(gix::path::into_bstr(Path::new(part)).ok()?.as_ref());
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!name.is_empty()).then(|| name.into())
}

/// What `git log --pretty=format:%H%P%an%ct%s` prints, as the parser reads it.
fn row(
    id: &gix::oid,
    commit: &gix::objs::CommitRef<'_>,
    last_author: &mut (Vec<u8>, Arc<str>),
) -> Commit {
    let author: &[u8] = commit.author().map_or(&[], |author| author.name);
    if last_author.0 != author {
        *last_author = (
            author.to_vec(),
            bytes_to_text_preserving_utf8(author).into(),
        );
    }
    let seconds = commit
        .committer()
        .map_or(0, |committer| committer.seconds());
    Commit {
        id: CommitId(oid_to_arc_str(id)),
        parent_ids: commit
            .parents()
            .map(|id| CommitId(oid_to_arc_str(&id)))
            .collect(),
        summary: subject(commit.message).into(),
        author: Arc::clone(&last_author.1),
        time: unix_seconds_to_system_time_or_epoch(seconds),
    }
}

/// `%s`: the lines up to the first blank one, joined by spaces.
fn subject(message: &[u8]) -> String {
    // Git reads a message up to its first NUL.
    let message = message.split(|&byte| byte == 0).next().unwrap_or_default();
    let mut subject = Vec::new();
    for line in message.split(|&byte| byte == b'\n') {
        let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\r');
        let end = line.iter().rposition(|byte| !blank(byte));
        match end {
            Some(end) => {
                if !subject.is_empty() {
                    subject.push(b' ');
                }
                subject.extend_from_slice(&line[..=end]);
            }
            None if subject.is_empty() => {}
            None => break,
        }
    }
    let mut subject = bytes_to_text_preserving_utf8(&subject);
    subject.truncate(subject.trim_end().len());
    subject
}

#[cfg(test)]
mod tests {
    use super::subject;

    #[test]
    fn a_subject_is_the_first_paragraph_on_one_line() {
        assert_eq!(subject(b"one\n"), "one");
        assert_eq!(subject(b"\n \t\n one \r\ntwo\t\n\nbody\n"), " one two");
        assert_eq!(subject(b"one\0two\n"), "one");
        assert_eq!(subject(b"caf\xe9\n"), "caf\\xe9");
        assert_eq!(subject(b""), "");
        assert_eq!(subject(b"\n\n"), "");
    }
}
