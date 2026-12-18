//! Separate binary because the operation trace is process-wide.
#![allow(
    clippy::disallowed_methods,
    reason = "exercise the traced store with a real clock"
)]

use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::op_trace::{self, Stage};
use gitcomet_core::services::{GitBackend, GitRepository};
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{InternalMsg, Msg};
use gitcomet_state::store::AppStore;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

struct Backend;

impl GitBackend for Backend {
    fn open(&self, _: &Path) -> Result<Arc<dyn GitRepository>, Error> {
        Err(Error::new(ErrorKind::Unsupported(
            "unexpected repository open",
        )))
    }
}

#[test]
fn queued_completion_bursts_publish_in_order_with_one_depth_sample_per_receive() {
    op_trace::enable(Instant::now());
    let (store, _events) = AppStore::new_test(Arc::new(Backend));
    for size in [100, 1_000, 10_000] {
        let paused = store.pause_worker_for_test();
        for index in 0..size {
            let _scope = op_trace::scope(index as u64 + 1);
            store.dispatch(Msg::Internal(InternalMsg::TagsLoaded {
                repo_id: RepoId(1),
                result: Ok(Vec::new()),
            }));
        }
        let done = store.barrier_for_test();
        drop(paused);
        done.recv().unwrap();
        let drained = op_trace::drain();
        assert_eq!(drained.dropped, 0);
        let mut starts = vec![0; size];
        let mut publications = Vec::new();
        let mut received = 0;
        let mut oldest_ns = 0;
        for record in drained.records.into_iter().filter(|r| r.op > 0) {
            let index = record.op as usize - 1;
            match record.stage {
                Stage::Dispatch => starts[index] = record.at_ns,
                Stage::Received => {
                    // The final barrier also occupies one deferred slot.
                    assert_eq!(index, received);
                    assert_eq!(record.b as usize, size - index);
                    oldest_ns = oldest_ns.max(record.a);
                    received += 1;
                }
                Stage::Reduced => {
                    assert_eq!(index, publications.len());
                    publications.push(record.at_ns - starts[index]);
                }
                _ => {}
            }
        }
        assert_eq!(received, size);
        assert_eq!(publications.len(), size);
        publications.sort_unstable();
        eprintln!(
            "burst={size} peak_deferred={size} oldest_wait_ns={oldest_ns} dispatch_to_publication_p95_ns={}",
            publications[size * 95 / 100 - 1]
        );
    }
    store.shutdown_for_test().recv().unwrap();
}
