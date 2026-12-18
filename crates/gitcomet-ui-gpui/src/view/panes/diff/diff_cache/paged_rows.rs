//! Page traversal shared by split files, inline files and annotated patches.
use super::rows;
use gitcomet_core::domain::DiffRowProvider;
use std::ops::Range;
use std::sync::{Arc, Mutex};

pub(in crate::view) trait PageLoader: DiffRowProvider {
    fn page_size(&self) -> usize;
    fn load_page(&self, index: usize) -> Option<Arc<[Self::RowRef]>>;

    fn page_bounds(&self, index: usize) -> Option<Range<usize>> {
        let start = index.checked_mul(self.page_size())?;
        (start < self.len_hint())
            .then(|| start..start.saturating_add(self.page_size()).min(self.len_hint()))
    }

    fn map_row<R>(&self, index: usize, project: impl FnOnce(&Self::RowRef) -> R) -> Option<R> {
        if index >= self.len_hint() {
            return None;
        }
        let page = self.load_page(index / self.page_size())?;
        page.get(index % self.page_size()).map(project)
    }

    fn row_at(&self, index: usize) -> Option<Self::RowRef> {
        self.map_row(index, Clone::clone)
    }
}

/// A cursor holds only the page currently being read. The page cache can
/// evict it concurrently without invalidating the borrowed rows.
pub(in crate::view) struct PageCursor<'a, P: PageLoader> {
    provider: &'a P,
    remaining: Range<usize>,
    page: Option<Arc<[P::RowRef]>>,
}

impl<'a, P: PageLoader> PageCursor<'a, P> {
    pub(super) fn new(provider: &'a P, start: usize, end: usize) -> Self {
        Self {
            provider,
            remaining: start..end.min(provider.len_hint()),
            page: None,
        }
    }

    /// Consume up to `limit` consecutive rows, stopping at a page boundary.
    /// No lock is held during the callback.
    pub(super) fn visit<R>(
        &mut self,
        limit: usize,
        read: impl FnOnce(&[P::RowRef]) -> R,
    ) -> Option<R> {
        if self.remaining.is_empty() || limit == 0 {
            return None;
        }
        let size = self.provider.page_size();
        let start = self.remaining.start;
        let offset = start % size;
        let count = self.remaining.len().min(limit).min(size - offset);
        if self.page.is_none() {
            self.page = self.provider.load_page(start / size);
        }
        let Some(rows) = self
            .page
            .as_ref()
            .and_then(|page| page.get(offset..offset + count))
        else {
            self.remaining.start = self.remaining.end;
            return None;
        };
        let result = read(rows);
        self.remaining.start += count;
        if offset + count == size || self.remaining.is_empty() {
            self.page = None;
        }
        Some(result)
    }
}

impl<P: PageLoader> Iterator for PageCursor<'_, P> {
    type Item = P::RowRef;

    fn next(&mut self) -> Option<Self::Item> {
        self.visit(1, |rows| rows[0].clone())
    }
}

pub(super) fn cached_page<T>(
    pages: &Mutex<rows::LruCache<usize, Arc<[T]>>>,
    index: usize,
    build: impl FnOnce() -> Option<Arc<[T]>>,
) -> Option<Arc<[T]>> {
    if let Ok(mut pages) = pages.lock()
        && let Some(page) = pages.get(&index)
    {
        return Some(Arc::clone(page));
    }

    // Projection can read from disk. Other windows can access the cache
    // while this page is built.
    let page = build()?;
    if let Ok(mut pages) = pages.lock() {
        pages.put(index, Arc::clone(&page));
    }
    Some(page)
}

#[cfg(test)]
mod tests {
    use super::super::{build_file_diff_cache_rebuild, patch_diff::PagedPatchDiffRows};
    use gitcomet_core::domain::{Diff, DiffArea, DiffRowProvider, DiffTarget, FileDiffText};
    use std::{fmt::Debug, path::Path, sync::Arc};

    fn assert_slices<P: DiffRowProvider>(provider: &P, expected: &[P::RowRef])
    where
        P::RowRef: Debug + PartialEq,
    {
        assert_eq!(provider.len_hint(), 515);
        for (start, end) in [
            (255, 258),
            (256, 257),
            (257, 512),
            (511, usize::MAX),
            (0, 0),
            (256, 256),
            (257, 255),
            (515, 520),
            (usize::MAX, usize::MAX),
            (0, 515),
        ] {
            let slice = provider.slice(start, end).collect::<Vec<_>>();
            assert_eq!(
                slice,
                expected
                    .get(start..end.min(expected.len()))
                    .unwrap_or_default()
            );
        }
        assert!(provider.row(515).is_none());
    }

    #[test]
    fn split_inline_and_patch_windows_match_eager_rows_at_page_edges() {
        let text = (0..515)
            .map(|row| format!("row {row}\n"))
            .collect::<String>();
        let file = FileDiffText::new("file".into(), Some(text.clone().into()), Some(text.into()));
        let built = build_file_diff_cache_rebuild(&file, Path::new(".")).unwrap();
        assert_slices(built.row_provider.as_ref(), &built.rows);
        assert_slices(built.inline_row_provider.as_ref(), &built.inline_rows);

        let patch = format!("@@ -1,514 +1,514 @@\n{}", " context\n".repeat(514));
        let diff = Arc::new(Diff::from_unified(
            DiffTarget::working_tree("file".into(), DiffArea::Unstaged),
            &patch,
        ));
        let provider = PagedPatchDiffRows::new(Arc::clone(&diff), 256);
        assert_slices(&provider, &gitcomet_core::diff::annotate_unified(&diff));
        assert_eq!(provider.cached_page_count(), 3);
    }

    use super::{PageCursor, PageLoader, cached_page, rows};
    use std::{cell::Cell, rc::Rc, sync::Mutex};

    struct CountedRow(usize, Rc<Cell<usize>>);

    impl Clone for CountedRow {
        fn clone(&self) -> Self {
            self.1.set(self.1.get() + 1);
            Self(self.0, self.1.clone())
        }
    }

    struct CountingPages {
        pages: Mutex<rows::LruCache<usize, Arc<[CountedRow]>>>,
        loads: Cell<usize>,
        clones: Rc<Cell<usize>>,
    }

    impl PageLoader for CountingPages {
        fn page_size(&self) -> usize {
            256
        }
        fn load_page(&self, index: usize) -> Option<Arc<[CountedRow]>> {
            self.loads.set(self.loads.get() + 1);
            cached_page(&self.pages, index, || {
                assert!(self.pages.try_lock().is_ok());
                Some(
                    self.page_bounds(index)?
                        .map(|ix| CountedRow(ix, self.clones.clone()))
                        .collect(),
                )
            })
        }
    }

    impl DiffRowProvider for CountingPages {
        type RowRef = CountedRow;
        type SliceIter<'a> = PageCursor<'a, Self>;
        fn len_hint(&self) -> usize {
            515
        }
        fn row(&self, ix: usize) -> Option<Self::RowRef> {
            self.row_at(ix)
        }
        fn slice(&self, start: usize, end: usize) -> Self::SliceIter<'_> {
            PageCursor::new(self, start, end)
        }
    }

    #[test]
    fn sequential_walk_loads_once_per_page_and_borrowed_slices_skip_row_clones() {
        let p = CountingPages {
            pages: Mutex::new(rows::new_lru_cache(1)),
            loads: Cell::default(),
            clones: Rc::default(),
        };
        let owned: Vec<_> = p.slice(255, usize::MAX).map(|row| row.0).collect();
        assert_eq!(owned, (255..515).collect::<Vec<_>>());
        assert_eq!((p.loads.get(), p.clones.get()), (3, 260));
        p.loads.set(0);
        p.clones.set(0);
        let mut cursor = p.slice(255, usize::MAX);
        let mut borrowed = Vec::new();
        let mut sizes = Vec::new();
        while let Some(n) = cursor.visit(usize::MAX, |page| {
            assert_eq!(p.pages.try_lock().unwrap().len(), 1);
            borrowed.extend(page.iter().map(|row| row.0));
            page.len()
        }) {
            sizes.push(n);
        }
        assert_eq!(sizes, [1, 256, 3]);
        assert_eq!(borrowed, owned);
        assert_eq!((p.loads.get(), p.clones.get()), (3, 0));
        assert!(cursor.page.is_none());
        assert_eq!(Rc::strong_count(&p.clones), 1 + 3);
    }
}
