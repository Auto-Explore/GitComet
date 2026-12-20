//! Batches results into chunks of a useful size before they reach the sink.

use gitcomet_core::deep_search::{
    CHUNK_TARGET_HITS, DeepSearchChunk, DeepSearchEvent, DeepSearchProgress, DeepSearchSource,
};

pub(in crate::repo) struct Emitter<'a> {
    sink: &'a mut dyn FnMut(DeepSearchEvent),
    pending: DeepSearchChunk,
}

impl<'a> Emitter<'a> {
    pub(in crate::repo) fn new(sink: &'a mut dyn FnMut(DeepSearchEvent)) -> Self {
        Self {
            sink,
            pending: DeepSearchChunk::default(),
        }
    }

    /// Queues `chunk` after everything queued before it.
    pub(in crate::repo) fn push(&mut self, chunk: DeepSearchChunk) {
        if chunk.is_empty() {
            return;
        }
        self.pending.append(chunk);
        if self.pending.hit_count() >= CHUNK_TARGET_HITS {
            self.flush();
        }
    }

    pub(in crate::repo) fn progress(
        &mut self,
        source: DeepSearchSource,
        scanned: u64,
        total: Option<u64>,
    ) {
        (self.sink)(DeepSearchEvent::Progress(DeepSearchProgress {
            source,
            scanned,
            total,
        }));
    }

    pub(in crate::repo) fn source_done(&mut self, source: DeepSearchSource) {
        self.flush();
        (self.sink)(DeepSearchEvent::SourceDone(source));
    }

    pub(in crate::repo) fn warn(&mut self, message: String) {
        (self.sink)(DeepSearchEvent::Warning(message));
    }

    pub(in crate::repo) fn finish(&mut self) {
        self.flush();
    }

    fn flush(&mut self) {
        if !self.pending.is_empty() {
            (self.sink)(DeepSearchEvent::Chunk(std::mem::take(&mut self.pending)));
        }
    }
}
