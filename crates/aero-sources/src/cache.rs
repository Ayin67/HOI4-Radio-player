//! Bounded in-memory LRU + TTL cache for remote search responses and resolved artwork references.

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct CacheEntry<T> {
    pub value: T,
    pub stored_at_ms: i64,
    pub last_used: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub expirations: u64,
    pub evictions: u64,
    pub entries: usize,
    pub capacity: usize,
    pub ttl_ms: i64,
    pub last_lookup_ms: f64,
}

#[derive(Debug)]
pub struct TtlLruCache<T> {
    map: HashMap<String, CacheEntry<T>>,
    capacity: usize,
    ttl_ms: i64,
    tick: u64,
    hits: u64,
    misses: u64,
    expirations: u64,
    evictions: u64,
    last_lookup_ms: f64,
}

impl<T: Clone> TtlLruCache<T> {
    pub fn new(capacity: usize, ttl_ms: i64) -> Self {
        Self { map: HashMap::new(), capacity: capacity.max(1), ttl_ms: ttl_ms.max(0), tick: 0, hits: 0, misses: 0, expirations: 0, evictions: 0, last_lookup_ms: 0.0 }
    }
    pub fn capacity(&self) -> usize { self.capacity }
    pub fn ttl_ms(&self) -> i64 { self.ttl_ms }
    pub fn len(&self) -> usize { self.map.len() }
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
    pub fn configure(&mut self, capacity: usize, ttl_ms: i64) {
        self.capacity = capacity.max(1);
        self.ttl_ms = ttl_ms.max(0);
        self.evict_to_fit();
    }
    fn next_tick(&mut self) -> u64 { self.tick = self.tick.wrapping_add(1); self.tick }
    fn expired(&self, e: &CacheEntry<T>, now_ms: i64) -> bool { self.ttl_ms <= 0 || now_ms.saturating_sub(e.stored_at_ms) > self.ttl_ms }

    /// Lookup with real timing of only the cache critical section.
    pub fn get(&mut self, key: &str, now_ms: i64) -> Option<T> {
        self.get_entry(key, now_ms).map(|(v, _)| v)
    }
    /// Lookup returning the value and the time it was stored.
    pub fn get_entry(&mut self, key: &str, now_ms: i64) -> Option<(T, i64)> {
        let started = std::time::Instant::now();
        let result: Option<(T, i64)> = match self.map.get(key) {
            None => None,
            Some(e) if self.expired(e, now_ms) => {
                self.map.remove(key);
                self.expirations += 1;
                None
            }
            Some(e) => Some((e.value.clone(), e.stored_at_ms)),
        };
        match result {
            Some((v, stored)) => {
                self.hits += 1;
                let t = self.next_tick();
                if let Some(e) = self.map.get_mut(key) { e.last_used = t; }
                self.last_lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
                Some((v, stored))
            }
            None => {
                self.misses += 1;
                self.last_lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
                None
            }
        }
    }
    pub fn insert(&mut self, key: String, value: T, now_ms: i64) {
        if self.ttl_ms <= 0 { return; }
        let tick = self.next_tick();
        self.map.insert(key, CacheEntry { value, stored_at_ms: now_ms, last_used: tick });
        self.evict_to_fit();
    }
    fn evict_to_fit(&mut self) {
        while self.map.len() > self.capacity {
            if let Some(victim) = self.map.iter().min_by_key(|(_, e)| e.last_used).map(|(k, _)| k.clone()) {
                self.map.remove(&victim);
                self.evictions += 1;
            } else { break; }
        }
    }
    pub fn clear(&mut self) { self.map.clear(); }
    pub fn stats(&self) -> CacheStats {
        CacheStats { hits: self.hits, misses: self.misses, expirations: self.expirations, evictions: self.evictions, entries: self.map.len(), capacity: self.capacity, ttl_ms: self.ttl_ms, last_lookup_ms: (self.last_lookup_ms * 1000.0).round() / 1000.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lru_evicts_least_recently_used_and_hits_refresh_recency() {
        let mut c: TtlLruCache<u32> = TtlLruCache::new(2, 60_000);
        c.insert("a".into(), 1, 0); c.insert("b".into(), 2, 0);
        assert_eq!(c.get("a", 1), Some(1));
        c.insert("c".into(), 3, 2);
        assert!(c.get("b", 2).is_none()); // b was least recently used
        assert_eq!(c.get("a", 2), Some(1)); assert_eq!(c.get("c", 2), Some(3));
        let s = c.stats(); assert_eq!(s.hits, 3); assert_eq!(s.misses, 1); assert_eq!(s.evictions, 1); assert_eq!(s.entries, 2);
    }
    #[test]
    fn ttl_expiry_and_zero_disables_caching() {
        let mut c: TtlLruCache<u32> = TtlLruCache::new(8, 1_000);
        c.insert("k".into(), 7, 100);
        assert_eq!(c.get("k", 1100), Some(7)); // exactly at TTL boundary still valid
        assert_eq!(c.get("k", 1101), None);
        assert_eq!(c.stats().expirations, 1);
        let mut off: TtlLruCache<u32> = TtlLruCache::new(8, 0);
        off.insert("k".into(), 1, 0); assert_eq!(off.get("k", 0), None);
    }
    #[test]
    fn stays_bounded_and_consistent_under_high_concurrency() {
        let cache = Arc::new(std::sync::Mutex::new(TtlLruCache::<u64>::new(32, 60_000)));
        let mut handles = Vec::new();
        for t in 0..16u64 {
            let c = cache.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..500u64 {
                    let k = format!("key-{}", (t * 37 + i) % 200);
                    let now = i as i64;
                    let got = c.lock().unwrap().get(&k, now);
                    if let Some(v) = got { assert_eq!(v, (t * 37 + i) % 200); }
                    else { c.lock().unwrap().insert(k.clone(), (t * 37 + i) % 200, now); }
                    assert!(c.lock().unwrap().len() <= 32);
                }
            }));
        }
        for h in handles { h.join().unwrap(); }
        let s = cache.lock().unwrap().stats();
        assert!(s.entries <= 32 && s.hits + s.misses == 16 * 500);
        assert!(s.last_lookup_ms >= 0.0);
    }
}
