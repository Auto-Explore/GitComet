use super::{EffectExecutors, util};
use crate::deep_search::{
    DeepSearchEffect, DeepSearchMsg, DeepSearchScope, DeepSearchTarget, DeepSearchTargetStart,
    DeepSearchUpdate,
};
use crate::msg::Msg;
use crate::report_throttle::ReportThrottle;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::deep_search::{DeepSearchCandidates, DeepSearchRequest};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository, Result};
use std::sync::Arc;

/// How often a running search publishes what it found.
const PUBLISH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Runs on the store's deep-search workers. The search keeps its own
/// cancellation token rather than a repository's load scope, so switching
/// tabs does not stop it; closing the tab or starting another search does.
///
/// Repositories are read one after another, each with every reader. A tab
/// with a backend now lends it; a parked tab's repository is opened for the
/// search alone when its turn comes, without waking the tab.
pub(super) fn schedule(
    executors: EffectExecutors<'_>,
    backend: &Arc<dyn GitBackend>,
    repos: &RepositoryRuntimes,
    tx: StoreWorkerSender,
    work: DeepSearchEffect,
) {
    let handles: Vec<_> = work
        .targets
        .iter()
        .map(|target| repos.repository(&target.repo_id).cloned())
        .collect();
    let backend = Arc::clone(backend);
    executors.deep_search_executor.spawn(move || {
        if tx.is_cancelled() {
            return;
        }
        let (scope, seq) = (work.scope, work.seq);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(work, handles, &*backend, &tx)
        }));
        let result = result.unwrap_or_else(|payload| {
            Err(Error::new(ErrorKind::Backend(format!(
                "Deep search panicked: {}",
                gitcomet_core::panic::payload_message(payload.as_ref()),
            ))))
        });
        util::send_or_log(
            &tx,
            Msg::DeepSearch(DeepSearchMsg::Finished { scope, seq, result }),
        );
    });
}

fn run(
    work: DeepSearchEffect,
    handles: Vec<Option<Arc<dyn GitRepository>>>,
    backend: &dyn GitBackend,
    tx: &StoreWorkerSender,
) -> Result<()> {
    let DeepSearchEffect {
        scope,
        seq,
        mut request,
        targets,
        previous,
        cancellation,
    } = work;
    if let Some(previous) = previous {
        request.within = Some(Arc::new(DeepSearchCandidates::from_chunks(
            previous.chunks.iter().map(|chunk| chunk.as_ref()),
        )));
    }
    let workspace = targets.len() > 1;
    let mut reporter = Reporter {
        tx,
        scope,
        seq,
        update: DeepSearchUpdate::default(),
        throttle: ReportThrottle::new(PUBLISH_INTERVAL),
    };
    for (index, (target, handle)) in targets.into_iter().zip(handles).enumerate() {
        cancellation.check_cancelled()?;
        let result = search_target(
            &request,
            index,
            target.clone(),
            handle,
            backend,
            &cancellation,
            &mut reporter,
        );
        match result {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::Cancelled) => return Err(error),
            // One repository failing does not end a workspace search.
            Err(error) if workspace => reporter
                .update
                .warnings
                .push(format!("Skipped {}: {error}", target.workdir.display())),
            Err(error) => return Err(error),
        }
    }
    reporter.publish();
    Ok(())
}

/// Collects a worker's events and publishes them at most every
/// [`PUBLISH_INTERVAL`].
struct Reporter<'a> {
    tx: &'a StoreWorkerSender,
    scope: DeepSearchScope,
    seq: u64,
    update: DeepSearchUpdate,
    throttle: ReportThrottle,
}

impl Reporter<'_> {
    fn publish(&mut self) {
        if !self.update.is_empty() {
            util::send_or_log(
                self.tx,
                Msg::DeepSearch(DeepSearchMsg::Update {
                    scope: self.scope,
                    seq: self.seq,
                    update: std::mem::take(&mut self.update),
                }),
            );
        }
    }
}

fn search_target(
    request: &DeepSearchRequest,
    index: usize,
    target: DeepSearchTarget,
    handle: Option<Arc<dyn GitRepository>>,
    backend: &dyn GitBackend,
    cancellation: &CancellationToken,
    reporter: &mut Reporter<'_>,
) -> Result<()> {
    let mut request = request.clone();
    if !target.history {
        request.query.sources.messages = false;
        request.query.sources.changes = false;
    }
    // The previous repository's reports go out before this one's start, so
    // a publication never mixes the two.
    reporter.publish();
    reporter.update.started = Some(DeepSearchTargetStart {
        index,
        workdir: target.workdir.clone(),
        sources: request.query.sources,
    });
    if !request.query.sources.any() {
        return Ok(());
    }
    let repo = match handle {
        Some(repo) => repo,
        None => backend.open(&target.workdir)?,
    };
    repo.deep_search(&request, cancellation, &mut |event| {
        reporter.update.record(event);
        if reporter.throttle.due() {
            reporter.publish();
        }
    })
}
