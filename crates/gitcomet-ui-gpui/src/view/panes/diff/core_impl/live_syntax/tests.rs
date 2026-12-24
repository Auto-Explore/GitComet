use super::*;
use std::cell::Cell;
use std::future::Future as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

#[derive(Default)]
struct CountingWaker(AtomicUsize);

impl Wake for CountingWaker {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// The drain task waits on the chunk worker, not on a timer: the worker's
/// send of the result it waits for wakes it, before anything else learns
/// the result is ready.
#[test]
fn a_completed_chunk_wakes_the_waiting_drain_without_a_timer() {
    use gitcomet_syntax::{
        PreparedSyntaxLineTokensRequest, drain_completed_prepared_syntax_chunk_builds_for_document,
        has_pending_prepared_syntax_chunk_builds_for_document, inject_prepared_document_data,
        prepare_treesitter_document_in_background_text_with_reparse_seed,
        request_syntax_tokens_for_prepared_document_line,
        subscribe_to_prepared_syntax_chunk_completions,
    };

    gitcomet_syntax::reset_prepared_syntax_cache();
    let document = inject_prepared_document_data(
        prepare_treesitter_document_in_background_text_with_reparse_seed(
            rows::DiffSyntaxLanguage::Rust,
            rows::DiffSyntaxMode::Auto,
            "fn drain_wake_fixture() {}".into(),
            Arc::from([0]),
            None,
            None,
        )
        .expect("a prepared Rust document"),
    );
    let runs = Cell::new(0);
    let drain = || {
        runs.set(runs.get() + 1);
        // The first run finds a chunk still building; later runs drain it.
        runs.get() == 1 || {
            drain_completed_prepared_syntax_chunk_builds_for_document(document);
            has_pending_prepared_syntax_chunk_builds_for_document(document)
        }
    };

    let wakes = Arc::new(CountingWaker::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut task_cx = Context::from_waker(&waker);
    let mut task = std::pin::pin!(drain_prepared_syntax_chunks_until_settled(drain));
    assert!(task.as_mut().poll(&mut task_cx).is_pending());
    assert_eq!(wakes.0.load(Ordering::SeqCst), 0);

    // Subscribed after the waiting task, so every wake reaches the task
    // first and this channel second.
    let (sent, sends) = std::sync::mpsc::channel();
    let _witness = subscribe_to_prepared_syntax_chunk_completions(move || {
        let _ = sent.send(());
    });
    assert_eq!(
        request_syntax_tokens_for_prepared_document_line(document, 0),
        Some(PreparedSyntaxLineTokensRequest::Pending)
    );
    sends
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the chunk completes");
    assert!(
        wakes.0.load(Ordering::SeqCst) >= 1,
        "the completion woke the waiting drain"
    );
    assert_eq!(task.as_mut().poll(&mut task_cx), Poll::Ready(()));
    assert_eq!(runs.get(), 2, "one drain applied the completed chunk");
}
