use super::*;

/// Runs `drain` until it reports nothing pending, waiting between runs for a
/// chunk completion instead of polling on a timer. It subscribes before the
/// first run, so a chunk that completes between a run and the wait still
/// wakes it.
async fn drain_prepared_syntax_chunks_until_settled(mut drain: impl FnMut() -> bool) {
    let (woken, wakes) = smol::channel::bounded::<()>(1);
    let _completions = gitcomet_syntax::subscribe_to_prepared_syntax_chunk_completions(move || {
        let _ = woken.try_send(());
    });
    while drain() {
        if wakes.recv().await.is_err() {
            break;
        }
    }
}

impl DiffRenderer {
    pub(in crate::view) fn next_live_syntax_job_id() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
}

impl DiffRenderer {
    pub(in crate::view) fn run_live_syntax_background_compute<O, F, A>(
        &mut self,
        cx: &mut gpui::Context<Self>,
        compute: F,
        apply: A,
    ) -> gpui::Task<()>
    where
        O: Send + 'static,
        F: FnOnce() -> O + Send + 'static,
        A: FnOnce(&mut Self, &mut gpui::Context<Self>, O) + 'static,
    {
        #[cfg(test)]
        let gate = {
            self.live_syntax_background_jobs_started += 1;
            self.live_syntax_background_gate_for_tests.clone()
        };
        cx.spawn(async move |view: gpui::WeakEntity<Self>, cx| {
            let output = crate::ui_runtime::background_compute_with_priority(
                cx.background_executor(),
                gpui::Priority::High,
                compute,
            )
            .await;
            // Hold completed output so edits and destruction race the adoption,
            // rather than merely delaying when computation starts.
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            let _ = view.update(cx, |this, cx| apply(this, cx, output));
        })
    }

    pub(in crate::view) fn ensure_prepared_syntax_chunk_poll(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.viewport_syntax.poll.is_some() {
            return;
        }

        if !crate::ui_runtime::current().uses_background_compute() {
            while self.apply_prepared_syntax_chunk_updates(cx) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.viewport_syntax.poll = None;
            return;
        }

        let task = cx.spawn(
            async move |view: WeakEntity<DiffRenderer>, cx: &mut gpui::AsyncApp| {
                drain_prepared_syntax_chunks_until_settled(|| {
                    view.update(cx, |this, cx| this.apply_prepared_syntax_chunk_updates(cx))
                        .unwrap_or(false)
                })
                .await;
            },
        );
        self.viewport_syntax.poll = Some(task);
    }

    pub(super) fn apply_prepared_syntax_chunk_updates(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let mut applied = false;

        let split_left_applied = self
            .file_diff_split_prepared_syntax_document(DiffTextRegion::SplitLeft)
            .map(rows::drain_completed_prepared_diff_syntax_chunk_builds_for_document)
            .unwrap_or(0);
        if split_left_applied > 0 {
            self.file_diff_style_cache_epochs.bump_left();
            applied = true;
        }

        let split_right_applied = self
            .file_diff_split_prepared_syntax_document(DiffTextRegion::SplitRight)
            .map(rows::drain_completed_prepared_diff_syntax_chunk_builds_for_document)
            .unwrap_or(0);
        if split_right_applied > 0 {
            self.file_diff_style_cache_epochs.bump_right();
            applied = true;
        }

        let worktree_preview_applied = self
            .worktree_preview_prepared_syntax_document()
            .map(rows::drain_completed_prepared_diff_syntax_chunk_builds_for_document)
            .unwrap_or(0);
        if worktree_preview_applied > 0 {
            self.worktree_preview_style_cache_epoch =
                self.worktree_preview_style_cache_epoch.wrapping_add(1);
            applied = true;
        }

        if rows::drain_completed_prepared_diff_syntax_chunk_builds() > 0 {
            applied = true;
        }

        if applied {
            cx.notify();
        }

        let pending = rows::has_pending_prepared_diff_syntax_chunk_builds();
        if !pending {
            self.viewport_syntax.poll = None;
        }
        pending
    }
}

#[cfg(test)]
mod tests;
