//! An ordered parallel map over blocks of work.
//!
//! Workers claim blocks in order from a shared counter and send each block's
//! result back; the calling thread reorders them and hands them on in block
//! order. Workers stay at most a bounded number of blocks ahead of the
//! oldest unfinished one, so the reorder buffer stays small even when one
//! block is slow (a huge file, a commit touching thousands of files).

use gitcomet_core::services::{CancellationToken, Result};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex};

/// Blocks each worker may run ahead of the next block to hand on.
const LOOKAHEAD_PER_WORKER: usize = 4;

/// Runs `work` over `items` in blocks of `block` items on `workers`
/// threads, each with state from `init`, and calls `emit` on this thread with
/// each block's result and the number of items done so far, in block order.
///
/// Stops early, returning the cancellation error, once `cancellation` is
/// cancelled. A worker error stops the run and is returned.
pub(in crate::repo) fn ordered_blocks<T, S, R>(
    items: &[T],
    block: usize,
    workers: usize,
    cancellation: &CancellationToken,
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, &[T]) -> Result<R> + Sync,
    mut emit: impl FnMut(R, usize),
) -> Result<()>
where
    T: Sync,
    R: Send,
{
    cancellation.check_cancelled()?;
    if items.is_empty() {
        return Ok(());
    }
    let block = block.max(1);
    let blocks = items.len().div_ceil(block);
    let workers = workers.clamp(1, blocks);
    let window = workers * LOOKAHEAD_PER_WORKER;

    let next = AtomicUsize::new(0);
    // The oldest block not yet handed on; workers wait on it to move.
    let handed = Mutex::new(0usize);
    let moved = Condvar::new();
    let (tx, rx) = mpsc::channel::<(usize, Result<R>)>();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let (next, handed, moved, init, work) = (&next, &handed, &moved, &init, &work);
            scope.spawn(move || {
                let mut state = init();
                loop {
                    let ix = next.fetch_add(1, Ordering::Relaxed);
                    if ix >= blocks || cancellation.is_cancelled() {
                        break;
                    }
                    {
                        let mut oldest = handed.lock().unwrap_or_else(|e| e.into_inner());
                        while ix >= *oldest + window && !cancellation.is_cancelled() {
                            oldest = moved
                                .wait_timeout(oldest, std::time::Duration::from_millis(50))
                                .unwrap_or_else(|e| e.into_inner())
                                .0;
                        }
                    }
                    let start = ix * block;
                    let end = (start + block).min(items.len());
                    let result = work(&mut state, &items[start..end]);
                    let failed = result.is_err();
                    if tx.send((ix, result)).is_err() || failed {
                        break;
                    }
                }
            });
        }
        drop(tx);

        let mut waiting = BTreeMap::new();
        let mut want = 0usize;
        let mut outcome = Ok(());
        for (ix, result) in rx {
            if outcome.is_err() {
                continue;
            }
            match result {
                Ok(result) => {
                    waiting.insert(ix, result);
                }
                Err(error) => {
                    outcome = Err(error);
                    // Unblock workers waiting on the window so they can exit.
                    next.store(blocks, Ordering::Relaxed);
                    *handed.lock().unwrap_or_else(|e| e.into_inner()) = blocks;
                    moved.notify_all();
                    continue;
                }
            }
            while let Some(result) = waiting.remove(&want) {
                want += 1;
                emit(result, (want * block).min(items.len()));
            }
            *handed.lock().unwrap_or_else(|e| e.into_inner()) = want;
            moved.notify_all();
        }
        outcome?;
        cancellation.check_cancelled()
    })
}
