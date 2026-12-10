//! A one-entry cache whose entry expires, for file-manager extensions.
//!
//! The caller passes `now`, so tests control time without sleeping.

use std::time::{Duration, Instant};

/// One cached value for one key, valid for `ttl` after it was stored.
pub struct Expiring<K, V> {
    ttl: Duration,
    entry: Option<(K, V, Instant)>,
}

impl<K: PartialEq, V> Expiring<K, V> {
    /// An empty cache. `const`, so it can sit in a `static Mutex`.
    pub const fn new(ttl: Duration) -> Self {
        Self { ttl, entry: None }
    }

    /// The stored value when `key` matches and `now` is less than `ttl` after it was stored.
    /// A `now` earlier than the stored time counts as fresh.
    pub fn get(&self, key: &K, now: Instant) -> Option<&V> {
        let (k, v, stored_at) = self.entry.as_ref()?;
        (k == key && now.saturating_duration_since(*stored_at) < self.ttl).then_some(v)
    }

    /// Replaces the entry, whatever it held.
    pub fn put(&mut self, key: K, value: V, now: Instant) {
        self.entry = Some((key, value, now));
    }

    /// Drops the entry, so the next lookup misses.
    pub fn clear(&mut self) {
        self.entry = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: Duration = Duration::from_secs(1);

    #[test]
    fn new_cache_is_empty() {
        let cache: Expiring<&str, i32> = Expiring::new(TTL);
        assert_eq!(cache.get(&"a", Instant::now()), None);
    }

    #[test]
    fn value_is_fresh_until_ttl() {
        let t = Instant::now();
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        assert_eq!(cache.get(&"a", t), Some(&1));
        assert_eq!(
            cache.get(&"a", t + TTL - Duration::from_millis(1)),
            Some(&1)
        );
    }

    #[test]
    fn value_expires_at_ttl() {
        let t = Instant::now();
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        assert_eq!(cache.get(&"a", t + TTL), None);
        assert_eq!(cache.get(&"a", t + TTL * 5), None);
    }

    #[test]
    fn other_key_misses() {
        let t = Instant::now();
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        assert_eq!(cache.get(&"b", t), None);
    }

    #[test]
    fn put_replaces_key_and_value() {
        let t = Instant::now();
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        cache.put("b", 2, t);
        assert_eq!(cache.get(&"a", t), None);
        assert_eq!(cache.get(&"b", t), Some(&2));
    }

    #[test]
    fn clear_empties_a_filled_cache() {
        let t = Instant::now();
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        cache.clear();
        assert_eq!(cache.get(&"a", t), None);
    }

    #[test]
    fn earlier_now_counts_as_fresh() {
        let t = Instant::now() + Duration::from_secs(10);
        let mut cache = Expiring::new(TTL);
        cache.put("a", 1, t);
        assert_eq!(cache.get(&"a", t - Duration::from_secs(5)), Some(&1));
    }

    #[test]
    fn usable_in_a_static_mutex() {
        static CACHE: std::sync::Mutex<Expiring<u8, u8>> =
            std::sync::Mutex::new(Expiring::new(Duration::from_secs(1)));
        let t = Instant::now();
        CACHE.lock().unwrap().put(1, 2, t);
        assert_eq!(CACHE.lock().unwrap().get(&1, t), Some(&2));
    }
}
