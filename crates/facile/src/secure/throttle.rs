//! Failed attempts, counted per key: a login for an account from an
//! address, a request for a reset link, a two-factor code.
//!
//! After `max` failures the key is refused until the window started by
//! the first failure is over.
//!
//! Where the counts live follows the database of the application:
//!
//! - with a database several instances of the application can share
//!   (everything but `memory://`), in its key-value store ([`crate::kv`]:
//!   a Nuage DB server's, Redis, or the table `facile_kv`), under
//!   `facile:throttle:<digest>`, each counter expiring with its window:
//!   the instances behind a load balancer count together;
//! - with `memory://`, in this process, shared by every worker of the
//!   server, in a bounded map: full of live keys, it refuses the new ones.
//!
//! Keys are kept as SHA-256 digests: no e-mail address in memory nor in
//! the store.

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
    /// What tells, in the memory of this process, the counts of an
    /// application from another's (several are loaded by the tests). The
    /// store of a database needs none: it is the application's own, and
    /// the instances that share it must name their keys alike.
    pub scope: u64,
}

impl Default for Throttle {
    /// 5 failures, then 15 minutes.
    fn default() -> Self {
        Throttle::new(5, Duration::from_secs(15 * 60))
    }
}

fn digest(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

fn seconds(wait: Duration) -> u64 {
    (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1)
}

/// What starts the keys of the counters in the key-value store.
pub const STORE_PREFIX: &str = "facile:throttle:";

/// Whether the counts go in the key-value store of this thread's database:
/// one that several instances of the application can share.
fn in_store() -> bool {
    crate::orm::kind() != "memory"
}

/// The key of a counter in the store.
fn store_key(key: &str) -> String {
    let mut name = String::with_capacity(STORE_PREFIX.len() + 64);
    name.push_str(STORE_PREFIX);
    for byte in digest(key) {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

/// What a key may do: `Ok(failures counted so far)` when it may try, else
/// `Err(seconds to wait)`.
pub type Checked = Result<u32, u64>;

impl Throttle {
    pub fn new(max: u32, window: Duration) -> Throttle {
        Throttle { max, window, scope: 0 }
    }

    /// The digest of a key in the memory of this process.
    fn local(&self, key: &str) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(self.scope.to_le_bytes());
        h.update(key.as_bytes());
        h.finalize().into()
    }

    fn window_ms(&self) -> u64 {
        (self.window.as_millis().min(u64::MAX as u128) as u64).max(1)
    }

    /// Whether the key may try (see [`Checked`]). An error is the store's
    /// (the database does not answer): nothing was decided.
    pub fn check(&self, key: &str) -> Result<Checked, String> {
        if in_store() {
            self.check_in_store(&store_key(key))
        } else {
            Ok(self.check_at(key, Instant::now()))
        }
    }

    /// One read of the store for a key that may try; the time left is only
    /// asked for a key that is refused.
    fn check_in_store(&self, name: &str) -> Result<Checked, String> {
        let failures = match crate::kv::get(name)? {
            Some(count) => count.trim().parse::<u64>().unwrap_or(0).min(u32::MAX as u64) as u32,
            None => return Ok(Ok(0)),
        };
        if failures < self.max {
            return Ok(Ok(failures));
        }
        Ok(match crate::kv::ttl(name)? {
            Some(ms) => Err(seconds(Duration::from_millis(ms))),
            // The counter ended meanwhile; or it has no end (never written so
            // here): it is given one, so that the key is not refused for good.
            None if crate::kv::expire(name, Some(self.window_ms()))? => Err(seconds(self.window)),
            None => Ok(0),
        })
    }

    fn check_at(&self, key: &str, now: Instant) -> Checked {
        let d = self.local(key);
        let map = shards()[d[0] as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        match map.get(&d) {
            Some(e) if e.until > now && e.failures >= self.max => Err(seconds(e.until - now)),
            Some(e) if e.until > now => Ok(e.failures),
            _ => Ok(0),
        }
    }

    /// Counts a failure. `false` when the key cannot be counted (the map
    /// is full of live keys): the caller refuses then.
    pub fn hit(&self, key: &str) -> Result<bool, String> {
        if in_store() {
            // One step for the store: the counter this makes ends with the window.
            crate::kv::incr(&store_key(key), 1, Some(self.window_ms()))?;
            return Ok(true);
        }
        Ok(self.hit_at(key, Instant::now()))
    }

    fn hit_at(&self, key: &str, now: Instant) -> bool {
        let d = self.local(key);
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
    pub fn clear(&self, key: &str) -> Result<(), String> {
        if in_store() {
            crate::kv::delete(&store_key(key))?;
            return Ok(());
        }
        let d = self.local(key);
        shards()[d[0] as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()).remove(&d);
        Ok(())
    }

    /// After a success: forgets the failures [`check`](Self::check) counted.
    /// A key without any costs nothing (the store is not asked again).
    pub fn succeeded(&self, key: &str, failures: u32) -> Result<(), String> {
        if failures > 0 {
            self.clear(key)?;
        }
        Ok(())
    }

    /// The whole of it: a refused key is not even checked; a success
    /// forgets the failures, a failure counts. `Ok(right)`, or the seconds
    /// to wait; the error outside is the store's.
    pub fn attempt(&self, key: &str, verify: impl FnOnce() -> bool) -> Result<Result<bool, u64>, String> {
        let failures = match self.check(key)? {
            Ok(failures) => failures,
            Err(wait) => return Ok(Err(wait)),
        };
        Ok(if verify() {
            self.succeeded(key, failures)?;
            Ok(true)
        } else if self.hit(key)? {
            Ok(false)
        } else {
            Err(seconds(self.window))
        })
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
            assert_eq!(t.attempt(key, || false), Ok(Ok(false)));
        }
        // The sixth try is refused without looking at the password.
        let wait = t.attempt(key, || panic!("not checked")).unwrap().unwrap_err();
        assert!((1..=15 * 60).contains(&wait), "{wait}");
        // Another address, another account: not concerned.
        assert_eq!(t.check("test|five|ada@example.com|203.0.113.8"), Ok(Ok(0)));
        assert_eq!(t.check("test|five|bob@example.com|203.0.113.7"), Ok(Ok(0)));
    }

    #[test]
    fn a_success_forgets_the_failures() {
        let t = Throttle::new(3, Duration::from_secs(60));
        let key = "test|success";
        for _ in 0..2 {
            assert_eq!(t.attempt(key, || false), Ok(Ok(false)));
        }
        assert_eq!(t.check(key), Ok(Ok(2)));
        assert_eq!(t.attempt(key, || true), Ok(Ok(true)));
        assert_eq!(t.check(key), Ok(Ok(0)));
        for _ in 0..3 {
            assert_eq!(t.attempt(key, || false), Ok(Ok(false)));
        }
        assert!(t.check(key).unwrap().is_err());
    }

    #[test]
    fn two_applications_of_a_process_count_apart() {
        let one = Throttle { scope: 1, ..Throttle::new(1, Duration::from_secs(60)) };
        let two = Throttle { scope: 2, ..one };
        assert_eq!(one.hit("test|scope"), Ok(true));
        assert!(one.check("test|scope").unwrap().is_err());
        assert_eq!(two.check("test|scope"), Ok(Ok(0)));
    }

    #[test]
    fn the_window_ends() {
        let t = Throttle::new(2, Duration::from_secs(60));
        let key = "test|window";
        let start = Instant::now();
        assert!(t.hit_at(key, start));
        assert!(t.hit_at(key, start + Duration::from_secs(10)));
        // The wait is what is left of the window the first failure started.
        assert_eq!(t.check_at(key, start + Duration::from_secs(20)), Err(40));
        assert_eq!(t.check_at(key, start + Duration::from_millis(59_500)), Err(1));
        assert_eq!(t.check_at(key, start + Duration::from_secs(60)), Ok(0));
        // A failure after the window starts a new one.
        assert!(t.hit_at(key, start + Duration::from_secs(61)));
        assert_eq!(t.check_at(key, start + Duration::from_secs(62)), Ok(1));
    }

    #[test]
    fn the_counts_are_shared_by_the_threads() {
        let t = Throttle::new(40, Duration::from_secs(60));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        assert_eq!(t.hit("test|threads"), Ok(true));
                    }
                })
            })
            .collect();
        for th in threads {
            th.join().unwrap();
        }
        assert!(t.check("test|threads").unwrap().is_err());
    }

    /// With a database that instances can share, the counts are in its
    /// key-value store: another process, which has nothing of this one's
    /// memory, reads them there.
    #[cfg(feature = "sqlite")]
    #[test]
    fn with_a_shared_database_the_counts_are_in_its_store() {
        let file = std::env::temp_dir().join(format!("facile-throttle-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let url = format!("sqlite://{}", file.display());
        let t = Throttle::new(3, Duration::from_secs(60));
        let key = "test|store|ada@example.com|203.0.113.7";
        let on_a_connection = |f: Box<dyn FnOnce() + Send>| {
            let url = url.clone();
            std::thread::spawn(move || {
                crate::orm::open(&url).unwrap();
                f()
            })
            .join()
            .unwrap()
        };
        on_a_connection(Box::new(move || {
            assert_eq!(t.check(key), Ok(Ok(0)));
            for _ in 0..3 {
                assert_eq!(t.attempt(key, || false), Ok(Ok(false)));
            }
            // In the store under a digest: the address is not written there.
            let keys = crate::kv::keys("").unwrap();
            assert_eq!(keys, [store_key(key)]);
            assert!(keys[0].starts_with("facile:throttle:") && keys[0].len() == 16 + 64 && !keys[0].contains("ada"), "{keys:?}");
            assert_eq!(crate::kv::get(&keys[0]), Ok(Some("3".into())));
            // The counter ends with the window its first failure started.
            assert!(matches!(crate::kv::ttl(&keys[0]), Ok(Some(ms)) if ms > 50_000 && ms <= 60_000));
        }));
        // What this process remembers is not what counts: another server is
        // another scope (the memory of the process is not wiped, other
        // tests count there at the same time).
        let t = Throttle { scope: 99, ..t };
        on_a_connection(Box::new(move || {
            let wait = t.attempt(key, || panic!("not checked")).unwrap().unwrap_err();
            assert!((1..=60).contains(&wait), "{wait}");
            assert_eq!(t.check("test|store|ada@example.com|203.0.113.8"), Ok(Ok(0)));
            // A success forgets the failures, for every instance.
            let other = "test|store|bob@example.com|203.0.113.7";
            assert_eq!(t.attempt(other, || false), Ok(Ok(false)));
            assert_eq!(t.check(other), Ok(Ok(1)));
            assert_eq!(t.attempt(other, || true), Ok(Ok(true)));
            assert_eq!(crate::kv::keys("").unwrap(), [store_key(key)]);
            // A counter that lost its end is given one: the key is not refused for good.
            crate::kv::expire(&store_key(key), None).unwrap();
            assert_eq!(t.check(key), Ok(Err(60)));
            assert!(matches!(crate::kv::ttl(&store_key(key)), Ok(Some(_))));
            // The window over, the key may try again.
            crate::kv::expire(&store_key(key), Some(1)).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(t.check(key), Ok(Ok(0)));
            assert_eq!(t.attempt(key, || false), Ok(Ok(false)));
            assert_eq!(t.check(key), Ok(Ok(1)));
        }));
        let _ = std::fs::remove_file(&file);
    }
}
