//! Failed attempts, counted per key: a login for an account from an
//! address, a request for a reset link, a two-factor code.
//!
//! After `max` failures the key is refused until the window started by
//! the first failure is over. The counts are shared by every worker of the
//! server; keys are kept as SHA-256 digests (no e-mail address in memory),
//! in a bounded map: full of live keys, it refuses the new ones.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

const SHARDS: usize = 16;
/// The keys one shard keeps at most (100,000 in all).
const MAX_KEYS: usize = 100_000 / SHARDS;

#[derive(Clone, Copy)]
struct Entry {
    failures: u32,
    until: Instant,
}

/// The failures of the keys whose digest starts with the same byte.
type Shard = Mutex<HashMap<[u8; 32], Entry>>;

fn shards() -> &'static [Shard] {
    static S: OnceLock<Vec<Shard>> = OnceLock::new();
    S.get_or_init(|| (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect())
}

/// Forgets every failure counted: each test of `facile test` starts from nothing.
pub fn forget() {
    for shard in shards() {
        shard.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// A limit: so many failures in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Throttle {
    pub max: u32,
    pub window: Duration,
}

impl Default for Throttle {
    /// 5 failures, then 15 minutes.
    fn default() -> Self {
        Throttle { max: 5, window: Duration::from_secs(15 * 60) }
    }
}

fn digest(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

fn seconds(wait: Duration) -> u64 {
    (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1)
}

impl Throttle {
    /// `Ok` when the key may try, else the seconds to wait.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: &str, now: Instant) -> Result<(), u64> {
        let d = digest(key);
        let map = shards()[d[0] as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        match map.get(&d) {
            Some(e) if e.until > now && e.failures >= self.max => Err(seconds(e.until - now)),
            _ => Ok(()),
        }
    }

    /// Counts a failure. `false` when the key cannot be counted (the map
    /// is full of live keys): the caller refuses then.
    pub fn hit(&self, key: &str) -> bool {
        self.hit_at(key, Instant::now())
    }

    fn hit_at(&self, key: &str, now: Instant) -> bool {
        let d = digest(key);
        let mut map = shards()[d[0] as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_KEYS && !map.contains_key(&d) {
            map.retain(|_, e| e.until > now);
            if map.len() >= MAX_KEYS {
                return false;
            }
        }
        let e = map.entry(d).or_insert(Entry { failures: 0, until: now + self.window });
        if e.until <= now {
            *e = Entry { failures: 0, until: now + self.window };
        }
        e.failures = e.failures.saturating_add(1);
        true
    }

    /// Forgets the failures of a key (after a success).
    pub fn clear(&self, key: &str) {
        let d = digest(key);
        shards()[d[0] as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()).remove(&d);
    }

    /// The whole of it: a refused key is not even checked; a success
    /// forgets the failures, a failure counts. `Ok(right)`, or the seconds to wait.
    pub fn attempt(&self, key: &str, verify: impl FnOnce() -> bool) -> Result<bool, u64> {
        self.check(key)?;
        if verify() {
            self.clear(key);
            Ok(true)
        } else if self.hit(key) {
            Ok(false)
        } else {
            Err(seconds(self.window))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_failures_then_a_wait() {
        let t = Throttle::default();
        let key = "test|five|ada@example.com|203.0.113.7";
        for _ in 0..5 {
            assert_eq!(t.attempt(key, || false), Ok(false));
        }
        // The sixth try is refused without looking at the password.
        let wait = t.attempt(key, || panic!("not checked")).unwrap_err();
        assert!((1..=15 * 60).contains(&wait), "{wait}");
        // Another address, another account: not concerned.
        assert_eq!(t.check("test|five|ada@example.com|203.0.113.8"), Ok(()));
        assert_eq!(t.check("test|five|bob@example.com|203.0.113.7"), Ok(()));
    }

    #[test]
    fn a_success_forgets_the_failures() {
        let t = Throttle { max: 3, window: Duration::from_secs(60) };
        let key = "test|success";
        for _ in 0..2 {
            assert_eq!(t.attempt(key, || false), Ok(false));
        }
        assert_eq!(t.attempt(key, || true), Ok(true));
        for _ in 0..3 {
            assert_eq!(t.attempt(key, || false), Ok(false));
        }
        assert!(t.check(key).is_err());
    }

    #[test]
    fn the_window_ends() {
        let t = Throttle { max: 2, window: Duration::from_secs(60) };
        let key = "test|window";
        let start = Instant::now();
        assert!(t.hit_at(key, start));
        assert!(t.hit_at(key, start + Duration::from_secs(10)));
        // The wait is what is left of the window the first failure started.
        assert_eq!(t.check_at(key, start + Duration::from_secs(20)), Err(40));
        assert_eq!(t.check_at(key, start + Duration::from_millis(59_500)), Err(1));
        assert_eq!(t.check_at(key, start + Duration::from_secs(60)), Ok(()));
        // A failure after the window starts a new one.
        assert!(t.hit_at(key, start + Duration::from_secs(61)));
        assert_eq!(t.check_at(key, start + Duration::from_secs(62)), Ok(()));
    }

    #[test]
    fn the_counts_are_shared_by_the_threads() {
        let t = Throttle { max: 40, window: Duration::from_secs(60) };
        let threads: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        assert!(t.hit("test|threads"));
                    }
                })
            })
            .collect();
        for th in threads {
            th.join().unwrap();
        }
        assert!(t.check("test|threads").is_err());
    }
}
