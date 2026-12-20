use super::{EffectExecutors, util};
use crate::deep_search::{DeepSearchEffect, DeepSearchMsg, DeepSearchUpdate};
use crate::msg::Msg;
use crate::report_throttle::ReportThrottle;
use crate::store::repository_runtime::RepositoryRuntimes;
use crate::store::worker_channel::StoreWorkerSender;
use gitcomet_core::deep_search::DeepSearchCandidates;
use gitcomet_core::error::{Error, ErrorKind};
use std::sync::Arc;

/// How often a running search publishes what it found.
const PUBLISH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Runs on the store's deep-search workers. The search keeps its own
/// cancellation token rather than the repository's load scope, so switching
/// tabs does not stop it; closing the tab or starting another search does.
pub(super) fn schedule(
    executors: EffectExecutors<'_>,
    repos: &RepositoryRuntimes,
    tx: StoreWorkerSender,
    work: DeepSearchEffect,
) {
    let failed = work.clone();
    util::spawn_detached_with_repo_or_else(
        executors.deep_search_executor,
        "deep-search",
        repos,
        work.repo_id,
        tx,
        move |repo, tx| {
            let DeepSearchEffect {
                repo_id,
                seq,
                mut request,
                previous,
                cancellation,
            } = work;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(previous) = previous {
                    request.within = Some(Arc::new(DeepSearchCandidates::from_chunks(
                        previous.chunks.iter().map(|chunk| chunk.as_ref()),
                    )));
                }
                let mut update = DeepSearchUpdate::default();
                let mut throttle = ReportThrottle::new(PUBLISH_INTERVAL);
                let publish = |update: &mut DeepSearchUpdate| {
                    if !update.is_empty() {
                        util::send_or_log(
                            &tx,
                            Msg::DeepSearch(DeepSearchMsg::Update {
                                repo_id,
                                seq,
                                update: std::mem::take(update),
                            }),
                        );
                    }
                };
                let result = repo.deep_search(&request, &cancellation, &mut |event| {
                    update.record(event);
                    if throttle.due() {
                        publish(&mut update);
                    }
                });
                publish(&mut update);
                result
            }));
            let result = result.unwrap_or_else(|payload| {
                Err(Error::new(ErrorKind::Backend(format!(
                    "Deep search panicked: {}",
                    gitcomet_core::panic::payload_message(payload.as_ref()),
                ))))
            });
            util::send_or_log(
                &tx,
                Msg::DeepSearch(DeepSearchMsg::Finished {
                    repo_id,
                    seq,
                    result,
                }),
            );
        },
        move |tx| {
            util::send_or_log(
                &tx,
                Msg::DeepSearch(
                    failed.failed(Error::new(ErrorKind::Backend("Repository closed".into()))),
                ),
            )
        },
    );
}
