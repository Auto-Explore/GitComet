//! One set of decoded commits per list request. Only completed counts are shared
//! across requests, keyed by the exact history exposed to the walk.
use super::{DivergenceCache, DivergenceKey, ShallowSnapshot};
use gitcomet_core::domain::{DIVERGENCE_COUNT_CAP, UpstreamDivergence};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::history_perf::{self, Work};
use gitcomet_core::services::{CancellationToken, Result};
use gix::ObjectId;
use gix::revision::plumbing::{ahead_behind_counts::Options, merge_base::Flags};
use gix::revwalk::{
    Graph,
    graph::{Commit, IdMap},
    paint::Queue,
};

/// Keep a non-interruptible count small even when the two histories are unrelated.
const DIRECT_COUNT_LIMIT: u32 = 4096;

/// Retain this many decoded commits between compactions, plus pending parents.
const WALK_LIMIT: usize = 32_768;

type RevisionGraph<'r> = Graph<'r, 'static, Commit<Flags>>;

pub(super) struct Batch<'r> {
    repo: &'r gix::Repository,
    cache: &'r DivergenceCache,
    cancellation: Option<&'r CancellationToken>,
    shallow: Option<ShallowSnapshot>,
    graph: Option<RevisionGraph<'r>>,
}

impl<'r> Batch<'r> {
    pub(super) fn new(
        repo: &'r gix::Repository,
        cache: &'r DivergenceCache,
        cancellation: Option<&'r CancellationToken>,
    ) -> Self {
        Self {
            repo,
            cache,
            cancellation,
            shallow: None,
            graph: None,
        }
    }

    pub(super) fn between(
        &mut self,
        local_tip: ObjectId,
        upstream_tip: ObjectId,
    ) -> Result<UpstreamDivergence> {
        self.between_with_limit(local_tip, upstream_tip, WALK_LIMIT)
    }

    pub(super) fn between_with_limit(
        &mut self,
        local_tip: ObjectId,
        upstream_tip: ObjectId,
        graph_limit: usize,
    ) -> Result<UpstreamDivergence> {
        if let Some(token) = self.cancellation {
            token.check_cancelled()?;
        }
        if local_tip == upstream_tip {
            return Ok(UpstreamDivergence::default());
        }
        if self.shallow.is_none()
            && crate::refs::requires_git_history(self.repo, self.cancellation)?
        {
            // Grafts and reftable replacements aren't part of the object
            // store's cache key. Read their current effect directly from Git.
            return self.count_by_git(local_tip, upstream_tip);
        }
        let shallow = match &self.shallow {
            Some(snapshot) => snapshot.clone(),
            None => self
                .shallow
                .insert(super::log::shallow_snapshot(self.repo)?)
                .clone(),
        };
        let key = DivergenceKey {
            local_tip,
            upstream_tip,
            shallow,
            replacements: if self.repo.objects.ignore_replacements {
                Box::default()
            } else {
                self.repo.objects.store_ref().replacements().collect()
            },
        };
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
        let graph = match &mut self.graph {
            Some(graph) => graph,
            None => self
                .graph
                .insert(self.repo.revision_graph().map_err(walk_error)?),
        };
        // Release old comparisons before a long list exhausts the per-walk budget.
        if graph.len() >= graph_limit / 2 {
            graph.clear();
        }
        history_perf::record(Work::DivergenceWalk);
        let counts = if graph.commit_graph().is_some_and(|g| {
            g.num_commits() <= DIRECT_COUNT_LIMIT
                && g.lookup(local_tip).is_some()
                && g.lookup(upstream_tip).is_some()
        }) {
            // The on-disk graph covers the entire walk, including both tips.
            let counts = self
                .repo
                .ahead_behind_counts_with_graph(
                    local_tip,
                    upstream_tip,
                    graph,
                    Options {
                        require_exact: true,
                    },
                )
                .map_err(walk_error)?;
            UpstreamDivergence {
                ahead: counts.ahead,
                behind: counts.behind,
            }
        } else {
            paint(
                graph,
                local_tip,
                upstream_tip,
                self.cancellation,
                graph_limit,
            )?
        };
        if let Some(token) = self.cancellation {
            token.check_cancelled()?;
        }
        let counts = capped(counts);
        self.cache.insert(key, counts);
        Ok(counts)
    }

    fn count_by_git(
        &self,
        local_tip: ObjectId,
        upstream_tip: ObjectId,
    ) -> Result<UpstreamDivergence> {
        let counts = git_counts(
            self.repo.workdir().unwrap_or_else(|| self.repo.git_dir()),
            &local_tip.to_string(),
            &upstream_tip.to_string(),
            self.cancellation.unwrap_or(&CancellationToken::new()),
        )?
        .ok_or_else(|| {
            Error::new(ErrorKind::Backend(
                "git rev-list could not count divergent commits".into(),
            ))
        })?;
        Ok(capped(counts))
    }
}

fn walk_error(error: gix::Error) -> Error {
    Error::new(ErrorKind::Backend(format!("gix divergence: {error}"))).with_source(error)
}

/// Use the same queue as gix's exact ahead/behind query, stepping it here so
/// cancellation and the decoded commit budget apply before the first result.
fn paint(
    graph: &mut RevisionGraph<'_>,
    local: ObjectId,
    upstream: ObjectId,
    cancellation: Option<&CancellationToken>,
    graph_limit: usize,
) -> Result<UpstreamDivergence> {
    const BOTH: Flags = Flags::COMMIT1.union(Flags::COMMIT2);
    graph.reset_commit_data(drop);
    let mut queue = Queue::new(graph.commit_graph(), true, BOTH, Flags::ENQUEUED);
    for (id, side) in [(local, Flags::COMMIT1), (upstream, Flags::COMMIT2)] {
        queue.insert(graph, id, side).map_err(walk_error)?;
        if !graph.contains(&id) {
            return Err(Error::new(ErrorKind::Backend(format!(
                "missing commit {id}"
            ))));
        }
    }

    // Without generations, the exact walk normally visits all shared ancestry.
    // Before reaching any root, every visited commit has a path to the queue.
    // If just one shared commit remains, it is therefore below *all* of them.
    // Its parents cannot change any count, even with arbitrarily skewed dates.
    let mut check_boundary = graph.commit_graph().is_none();
    let mut pending = 2usize;
    let mut touched = vec![local, upstream];
    let mut closed = IdMap::default();
    let mut next_compaction = graph_limit;
    while let Some((_, colors, parents)) = queue.pop(graph) {
        if let Some(token) = cancellation {
            token.check_cancelled()?;
        }
        if graph.len() > next_compaction {
            compact(graph, &mut touched, &mut closed);
            next_compaction = graph.len().saturating_add(graph_limit);
        }
        if check_boundary {
            pending -= 1;
            if pending == 0 && colors == BOTH {
                break;
            }
            check_boundary = !parents.is_empty();
        }
        for parent in parents {
            let mut propagated = colors;
            if !closed.is_empty()
                && let Some(previous) = closed.get(&parent).copied()
            {
                if previous.contains(colors) {
                    continue;
                }
                // A later path has reached a compacted commit from the other
                // side. Reopen it with both colors to repaint its ancestry.
                closed.remove(&parent);
                propagated |= previous;
            }
            touched.push(parent);
            let queued = check_boundary
                && graph
                    .get(&parent)
                    .is_some_and(|c| c.data.contains(Flags::ENQUEUED));
            queue
                .insert(graph, parent, propagated)
                .map_err(walk_error)?;
            if check_boundary && !queued {
                if let Some(commit) = graph.get(&parent) {
                    pending += usize::from(commit.data.contains(Flags::ENQUEUED));
                } else {
                    // A missing parent ends a path just like a shallow root.
                    check_boundary = false;
                }
            }
        }
    }
    // A commit can gain the second color after being popped under clock skew.
    let mut counts = UpstreamDivergence::default();
    let mut count = |flags| {
        let color = flags & BOTH;
        counts.ahead += usize::from(color == Flags::COMMIT1);
        counts.behind += usize::from(color == Flags::COMMIT2);
    };
    graph.reset_commit_data(&mut count);
    closed.into_values().for_each(count);
    Ok(counts)
}

/// Only queued commits need their parents. Keep the colors of the others
/// until the walk ends, including commits whose dates predate both tips.
fn compact(graph: &mut RevisionGraph<'_>, touched: &mut Vec<ObjectId>, closed: &mut IdMap<Flags>) {
    let mut pending = Vec::new();
    for id in touched.drain(..) {
        let Some(commit) = graph.get_mut(&id) else {
            continue;
        };
        let data = std::mem::take(&mut commit.data);
        if data.contains(Flags::ENQUEUED) {
            pending.push((
                id,
                Commit {
                    data,
                    parents: std::mem::take(&mut commit.parents),
                    commit_time: commit.commit_time,
                    generation: commit.generation,
                    corrected_commit_date: commit.corrected_commit_date,
                },
            ));
        } else if !data.is_empty() {
            closed.insert(id, data);
        }
    }
    graph.clear();
    for (id, commit) in pending {
        touched.push(id);
        graph.insert(id, commit);
    }
}

fn capped(mut counts: UpstreamDivergence) -> UpstreamDivergence {
    counts.ahead = counts.ahead.min(DIVERGENCE_COUNT_CAP);
    counts.behind = counts.behind.min(DIVERGENCE_COUNT_CAP);
    counts
}

/// Submodule drift shows the full distance, even past the branch badge cap.
pub(super) fn uncapped_counts(
    workdir: &std::path::Path,
    local: &str,
    upstream: &str,
    cancellation: &CancellationToken,
) -> Result<Option<UpstreamDivergence>> {
    cancellation.check_cancelled()?;
    if let Ok(repo) = crate::open::open_worktree_repo(workdir)
        && !crate::refs::requires_git_history(&repo, Some(cancellation))?
        && let (Ok(a), Ok(b)) = (
            ObjectId::from_hex(local.as_bytes()),
            ObjectId::from_hex(upstream.as_bytes()),
        )
        && a.kind() == repo.object_hash()
        && b.kind() == repo.object_hash()
        && let Ok(mut graph) = repo.revision_graph()
        && let Ok(counts) = paint(&mut graph, a, b, Some(cancellation), WALK_LIMIT)
    {
        return Ok(Some(counts));
    }
    git_counts(workdir, local, upstream, cancellation)
}

/// Git-only histories can also contain clock skew. In particular, when a
/// merge names an older ancestor as its other parent, even Git's symmetric
/// difference can overcount. Positive walks have no date-based exclusions.
fn git_counts(
    workdir: &std::path::Path,
    local: &str,
    upstream: &str,
    cancellation: &CancellationToken,
) -> Result<Option<UpstreamDivergence>> {
    let count = |tips: &[&str]| -> Result<Option<usize>> {
        cancellation.check_cancelled()?;
        let mut cmd = crate::util::git_workdir_cmd_for(workdir);
        cmd.args(["rev-list", "--count", "--end-of-options"])
            .args(tips)
            .arg("--");
        let output =
            crate::util::run_git_background_output(cmd, "git rev-list --count", cancellation)?;
        Ok(output
            .status
            .success()
            .then(|| parse_count(&output.stdout))
            .flatten())
    };
    let Some(union) = count(&[local, upstream])? else {
        return Ok(None);
    };
    let Some(ahead) = count(&[upstream])?.and_then(|n| union.checked_sub(n)) else {
        return Ok(None);
    };
    let Some(behind) = count(&[local])?.and_then(|n| union.checked_sub(n)) else {
        return Ok(None);
    };
    Ok(Some(UpstreamDivergence { ahead, behind }))
}

fn parse_count(stdout: &[u8]) -> Option<usize> {
    std::str::from_utf8(stdout).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rev_list_count_accepts_one_number() {
        assert_eq!(parse_count(b"2\n"), Some(2));
        assert_eq!(parse_count(b"0\r\n"), Some(0));
        assert_eq!(parse_count(b"2\t1\n"), None);
        assert_eq!(parse_count(b"garbage"), None);
    }
}
