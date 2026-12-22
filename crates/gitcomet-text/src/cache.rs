//! LRU caches that count hits, misses, evictions and clears, and a recency
//! queue for caches that keep their own entry maps.
use rustc_hash::FxHasher;
use std::hash::BuildHasherDefault;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LruCacheMetrics {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub clears: u64,
}

#[derive(Debug)]
pub struct InstrumentedLruCache<
    K: std::hash::Hash + Eq,
    V,
    S: std::hash::BuildHasher = lru::DefaultHasher,
> {
    cache: lru::LruCache<K, V, S>,
    metrics: LruCacheMetrics,
}

impl<K: std::hash::Hash + Eq, V> InstrumentedLruCache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            cache: lru::LruCache::new(non_zero_lru_capacity(cap)),
            metrics: LruCacheMetrics::default(),
        }
    }
}

impl<K: std::hash::Hash + Eq, V, S: std::hash::BuildHasher> InstrumentedLruCache<K, V, S> {
    pub fn with_hasher(cap: usize, hash_builder: S) -> Self {
        Self {
            cache: lru::LruCache::with_hasher(non_zero_lru_capacity(cap), hash_builder),
            metrics: LruCacheMetrics::default(),
        }
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        let value = self.cache.get(key);
        if value.is_some() {
            self.metrics.hits = self.metrics.hits.saturating_add(1);
        } else {
            self.metrics.misses = self.metrics.misses.saturating_add(1);
        }
        value
    }

    /// `get`, for a value that is updated where it is kept.
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let value = self.cache.get_mut(key);
        if value.is_some() {
            self.metrics.hits = self.metrics.hits.saturating_add(1);
        } else {
            self.metrics.misses = self.metrics.misses.saturating_add(1);
        }
        value
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.cache.peek(key)
    }

    pub fn put(&mut self, key: K, value: V) -> Option<V> {
        let will_evict =
            self.cache.peek(&key).is_none() && self.cache.len() >= self.cache.cap().get();
        let previous = self.cache.put(key, value);
        if will_evict {
            self.metrics.evictions = self.metrics.evictions.saturating_add(1);
        }
        previous
    }

    /// Evict the least recently used entry, for callers enforcing a byte
    /// budget in addition to the entry limit.
    pub fn pop_lru(&mut self) -> Option<(K, V)> {
        let evicted = self.cache.pop_lru();
        if evicted.is_some() {
            self.metrics.evictions = self.metrics.evictions.saturating_add(1);
        }
        evicted
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.metrics.clears = self.metrics.clears.saturating_add(1);
    }

    pub fn metrics(&self) -> LruCacheMetrics {
        self.metrics
    }
}

fn non_zero_lru_capacity(cap: usize) -> NonZeroUsize {
    NonZeroUsize::new(cap).expect("LRU cache capacity must be > 0")
}

pub type LruCache<K, V> = InstrumentedLruCache<K, V>;
/// LRU cache backed by FxHasher for fast hashing of u64 keys (text layout caches).
pub type FxLruCache<K, V> = InstrumentedLruCache<K, V, BuildHasherDefault<FxHasher>>;

pub fn new_lru_cache<K: std::hash::Hash + Eq, V>(cap: usize) -> LruCache<K, V> {
    InstrumentedLruCache::new(cap)
}

/// Create a new FxHasher-backed LRU cache with the given capacity.
pub fn new_fx_lru_cache<K: std::hash::Hash + Eq, V>(cap: usize) -> FxLruCache<K, V> {
    InstrumentedLruCache::with_hasher(cap, BuildHasherDefault::default())
}

/// A VecDeque-backed recency queue for caches that keep their own entry maps
/// and only need the touch/evict-order half of an LRU.
#[derive(Clone, Debug)]
pub struct LruTouchQueue<K> {
    order: std::collections::VecDeque<K>,
}

impl<K> Default for LruTouchQueue<K> {
    fn default() -> Self {
        Self {
            order: std::collections::VecDeque::new(),
        }
    }
}

impl<K: Eq> LruTouchQueue<K> {
    pub fn touch(&mut self, key: K) {
        if self.order.back() == Some(&key) {
            return;
        }
        if let Some(pos) = self.order.iter().position(|existing| *existing == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }

    pub fn remove(&mut self, key: &K) -> bool {
        if let Some(pos) = self.order.iter().position(|existing| existing == key) {
            self.order.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn back(&self) -> Option<&K> {
        self.order.back()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn clear(&mut self) {
        self.order.clear();
    }

    pub fn pop_oldest(&mut self) -> Option<K> {
        self.order.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_eviction_observes_recency_and_counts_only_removed_entries() {
        let mut cache = new_fx_lru_cache(3);
        cache.put(1, "first");
        cache.put(2, "second");
        cache.put(3, "third");
        assert_eq!(cache.get(&1), Some(&"first"));
        assert_eq!(cache.pop_lru(), Some((2, "second")));
        assert_eq!(cache.pop_lru(), Some((3, "third")));
        assert_eq!(cache.pop_lru(), Some((1, "first")));
        assert_eq!(cache.pop_lru(), None);
        assert!(cache.is_empty());
        assert_eq!(cache.metrics().hits, 1);
        assert_eq!(cache.metrics().evictions, 3);
    }

    #[test]
    fn a_value_updated_in_place_is_kept_counted_and_made_most_recent() {
        let mut cache = new_fx_lru_cache(2);
        cache.put(1, vec![1]);
        cache.put(2, vec![2]);
        cache.get_mut(&1).expect("present").push(10);
        assert_eq!(cache.get_mut(&3), None);
        assert_eq!(cache.peek(&1), Some(&vec![1, 10]));
        assert_eq!((cache.metrics().hits, cache.metrics().misses), (1, 1));
        // Key 1 was touched last, so key 2 is the one a third entry evicts.
        cache.put(3, vec![3]);
        assert_eq!(cache.peek(&2), None);
        assert_eq!(cache.peek(&1), Some(&vec![1, 10]));
    }
}
