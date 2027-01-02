//! One set of decoded commits per list request. Only completed counts are shared
//! across requests, keyed by the exact history exposed to the walk.
use super::{DivergenceCache, DivergenceKey, ShallowSnapshot};
use gitcomet_core::domain::{DIVERGENCE_COUNT_CAP, UpstreamDivergence};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::history_perf::{self, Work};
use gitcomet_core::services::{CancellationToken, Result};
use gix::ObjectId;
use gix::revision::plumbing::{ahead_behind_counts::Options, merge_base::Flags};
use gix::revwalk::{Graph, graph::Commit, paint::Queue};

/// Keep a non-interruptible count small even when the two histories are unrelated.
const DIRECT_COUNT_LIMIT: u32 = 4096;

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
        self.between_with_limit(local_tip, upstream_tip, DIVERGENCE_COUNT_CAP * 2)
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
            return Ok(capped(counts));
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
        if graph.len() >= DIVERGENCE_COUNT_CAP {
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
        } else if let Some(counts) = paint(
            graph,
            local_tip,
            upstream_tip,
            self.cancellation,
            graph_limit,
        )? {
            counts
        } else {
            // An unusually large union of commits.
            // Keep the iterator's per-side cap and reuse decoded metadata for the return walk.
            graph.clear();
            let mut cache = self.repo.rev_walk_cache();
            let mut count = |tip, hidden| {
                count_unique_commits(self.repo, tip, hidden, self.cancellation, &mut cache)
            };
            UpstreamDivergence {
                ahead: count(local_tip, upstream_tip)?,
                behind: count(upstream_tip, local_tip)?,
            }
        };
        if let Some(token) = self.cancellation {
            token.check_cancelled()?;
        }
        self.cache.insert(key, counts);
        Ok(counts)
    }
}

fn walk_error(error: gix::Error) -> Error {
    Error::new(ErrorKind::Backend(format!("gix divergence: {error}"))).with_source(error)
}

/// Use the same queue as gix's exact ahead/behind query, stepping it here so
/// cancellation and a memory limit apply even before the first result.
fn paint(
    graph: &mut RevisionGraph<'_>,
    local: ObjectId,
    upstream: ObjectId,
    cancellation: Option<&CancellationToken>,
    graph_limit: usize,
) -> Result<Option<UpstreamDivergence>> {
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
    while let Some((_, colors, parents)) = queue.pop(graph) {
        if let Some(token) = cancellation {
            token.check_cancelled()?;
        }
        if graph.len() > graph_limit {
            return Ok(None);
        }
        if check_boundary {
            pending -= 1;
            if pending == 0 && colors == BOTH {
                break;
            }
            check_boundary = !parents.is_empty();
        }
        for parent in parents {
            let queued = check_boundary
                && graph
                    .get(&parent)
                    .is_some_and(|c| c.data.contains(Flags::ENQUEUED));
            queue.insert(graph, parent, colors).map_err(walk_error)?;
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
    graph.reset_commit_data(|flags| {
        let color = flags & BOTH;
        counts.ahead += usize::from(color == Flags::COMMIT1);
        counts.behind += usize::from(color == Flags::COMMIT2);
    });
    Ok(Some(capped(counts)))
}

fn capped(mut counts: UpstreamDivergence) -> UpstreamDivergence {
    counts.ahead = counts.ahead.min(DIVERGENCE_COUNT_CAP);
    counts.behind = counts.behind.min(DIVERGENCE_COUNT_CAP);
    counts
}

/// Commits reachable from `tip` but not from `hidden_tip`, saturating at
/// [`DIVERGENCE_COUNT_CAP`]: past that the exact figure is not worth walking
/// the rest of an unrelated or enormous history for.
fn count_unique_commits<'r>(
    repo: &'r gix::Repository,
    tip: gix::ObjectId,
    hidden_tip: gix::ObjectId,
    cancellation: Option<&CancellationToken>,
    cache: &mut gix::revision::walk::Cache<'r>,
) -> Result<usize> {
    history_perf::record(Work::DivergenceWalk);
    let walk = repo
        .rev_walk([tip])
        .with_hidden([hidden_tip])
        .require_exact(true)
        .with_cache(cache)
        .all()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk: {e}"))))?;

    let mut count = 0usize;
    for info in walk {
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }
        info.map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk item: {e}"))))?;
        count += 1;
        if count >= DIVERGENCE_COUNT_CAP {
            break;
        }
    }
    Ok(count)
}

pub(super) fn git_counts(
    workdir: &std::path::Path,
    local: &str,
    upstream: &str,
    cancellation: &CancellationToken,
) -> Result<Option<UpstreamDivergence>> {
    let mut cmd = crate::util::git_workdir_cmd_for(workdir);
    cmd.args(["rev-list", "--left-right", "--count"])
        .arg(format!("{local}...{upstream}"))
        .arg("--");
    let output = crate::util::run_git_background_output(
        cmd,
        "git rev-list --left-right --count",
        cancellation,
    )?;
    Ok(output
        .status
        .success()
        .then(|| parse_left_right_counts(&output.stdout))
        .flatten())
}

fn parse_left_right_counts(stdout: &[u8]) -> Option<UpstreamDivergence> {
    let mut counts = std::str::from_utf8(stdout).ok()?.split_ascii_whitespace();
    Some(UpstreamDivergence {
        ahead: counts.next()?.parse().ok()?,
        behind: counts.next()?.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn left_right_counts_read_ahead_then_behind() {
        assert_eq!(
            parse_left_right_counts(b"2\t1\n"),
            Some(UpstreamDivergence {
                ahead: 2,
                behind: 1
            })
        );
        assert_eq!(parse_left_right_counts(b"garbage"), None);
    }
}
