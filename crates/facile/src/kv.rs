//! The key-value store of an application: a cache, counters, locks, things
//! that expire. `kv.get`, `kv.set`... in Rythme ([`crate::host::kv`]), and
//! the functions of this module from Rust.
//!
//! Where the keys live depends on the database of the application:
//!
//! | Database | Store |
//! |---|---|
//! | a Nuage DB server | the application's store on the server (`/v1/kv`) |
//! | Redis | Redis itself, under `<prefix>:kv:` |
//! | `memory://`, `memory://file` | the memory of the server, shared by its workers |
//! | the others (SQLite, PostgreSQL, MySQL, MongoDB, Nuage DB in a folder) | a table, `facile_kv` |
//!
//! The same calls give the same answers on each of them. A value is a
//! text; an expiry is a number of milliseconds.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use facile_core::util::tr;

use crate::orm::model::{Field, Kind, Model};
use crate::orm::query::{Cond, Filter, Op, Query, Tok};
use crate::orm::{self, Cell};

/// The longest key, in bytes.
pub const MAX_KEY: usize = 512;

/// How `set` writes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Set {
    /// The key expires after this many milliseconds.
    pub ttl_ms: Option<u64>,
    /// Only when the key does not exist (a lock).
    pub if_absent: bool,
    /// Only when the key exists.
    pub if_present: bool,
    /// The key keeps the expiry it has.
    pub keep_ttl: bool,
}

impl Set {
    /// A key that expires after `ms` milliseconds.
    pub fn expiring(ms: u64) -> Set {
        Set { ttl_ms: Some(ms), ..Set::default() }
    }
}

/// A store a database has of its own.
pub trait Native {
    fn get(&mut self, key: &str) -> Result<Option<String>, String>;
    /// Whether the value was written (`if_absent` and `if_present` may refuse).
    fn set(&mut self, key: &str, value: &str, how: &Set) -> Result<bool, String>;
    /// Whether the key existed.
    fn delete(&mut self, key: &str) -> Result<bool, String>;
    /// Adds `by` to a counter and gives its new value; a counter it creates expires after `ttl_ms`.
    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String>;
    /// Changes the expiry of a key (`None`: it no longer expires); whether the key exists.
    fn expire(&mut self, key: &str, ttl_ms: Option<u64>) -> Result<bool, String>;
    /// The milliseconds a key still lives; `None` without the key, or without an expiry.
    fn ttl(&mut self, key: &str) -> Result<Option<u64>, String>;
    /// The keys that start with `prefix`, sorted.
    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String>;
    /// Deletes every key; how many there were.
    fn clear(&mut self) -> Result<i64, String>;
}

/// What a store that speaks Redis's commands answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Nil,
    Int(i64),
    Text(String),
    List(Vec<Reply>),
}

/// A store that speaks Redis's commands (Redis, a Nuage DB server): it is a
/// [`Native`] store through them.
pub trait Commands {
    /// One command; its second word is always the key.
    fn command(&mut self, args: &[&str]) -> Result<Reply, String>;
    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String>;
    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String>;
    fn clear(&mut self) -> Result<i64, String>;
}

impl<T: Commands> Native for T {
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(match self.command(&["GET", key])? {
            Reply::Text(t) => Some(t),
            Reply::Int(n) => Some(n.to_string()),
            _ => None,
        })
    }

    fn set(&mut self, key: &str, value: &str, how: &Set) -> Result<bool, String> {
        let ttl = how.ttl_ms.map(|t| t.max(1).to_string());
        let mut args = vec!["SET", key, value];
        if let Some(t) = &ttl {
            args.extend(["PX", t.as_str()]);
        } else if how.keep_ttl {
            args.push("KEEPTTL");
        }
        if how.if_absent {
            args.push("NX");
        } else if how.if_present {
            args.push("XX");
        }
        Ok(self.command(&args)? != Reply::Nil)
    }

    fn delete(&mut self, key: &str) -> Result<bool, String> {
        Ok(matches!(self.command(&["DEL", key])?, Reply::Int(n) if n > 0))
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        Commands::incr(self, key, by, ttl_ms)
    }

    fn expire(&mut self, key: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
        let reply = match ttl_ms {
            Some(t) => self.command(&["PEXPIRE", key, &t.max(1).to_string()])?,
            // `PERSIST` answers 0 for a key that had no expiry: whether it exists is asked apart.
            None => {
                self.command(&["PERSIST", key])?;
                self.command(&["EXISTS", key])?
            }
        };
        Ok(matches!(reply, Reply::Int(n) if n > 0))
    }

    fn ttl(&mut self, key: &str) -> Result<Option<u64>, String> {
        Ok(match self.command(&["PTTL", key])? {
            Reply::Int(n) if n >= 0 => Some(n as u64),
            _ => None,
        })
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let mut keys = Commands::keys(self, prefix)?;
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    fn clear(&mut self) -> Result<i64, String> {
        Commands::clear(self)
    }
}

/// What a store answers a counter whose value is not a whole number.
pub fn not_a_number(key: &str) -> String {
    tr(
        &format!("the value of `{key}` is not a whole number: `kv.incr` counts on a key it wrote itself, or one set to a number"),
        &format!("la valeur de `{key}` n'est pas un nombre entier : `kv.incr` compte sur une clé qu'il a écrite, ou mise à un nombre"),
    )
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// ----- in memory --------------------------------------------------------

/// The store of `memory://`: in the memory of the server, behind the lock
/// of its tables, so that each call is seen whole by the other workers.
#[derive(Default)]
pub struct Mem {
    /// The value of each key, and when it expires.
    keys: HashMap<String, (String, Option<u64>)>,
    /// Writes since the expired keys were last removed.
    writes: usize,
}

impl Mem {
    fn live(&self, key: &str, now: u64) -> Option<&(String, Option<u64>)> {
        self.keys.get(key).filter(|(_, e)| e.is_none_or(|e| e > now))
    }

    /// Now and then, the keys that expired and nobody asked for again go.
    fn wrote(&mut self, now: u64) {
        self.writes += 1;
        if self.writes >= 1024 {
            self.writes = 0;
            self.keys.retain(|_, (_, e)| e.is_none_or(|e| e > now));
        }
    }
}

impl Native for Mem {
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(self.live(key, now_ms()).map(|(v, _)| v.clone()))
    }

    fn set(&mut self, key: &str, value: &str, how: &Set) -> Result<bool, String> {
        let now = now_ms();
        let current = self.live(key, now).map(|(_, e)| *e);
        if (how.if_absent && current.is_some()) || (how.if_present && current.is_none()) {
            return Ok(false);
        }
        let expires = match (how.ttl_ms, how.keep_ttl) {
            (Some(t), _) => Some(now + t.max(1)),
            (None, true) => current.flatten(),
            (None, false) => None,
        };
        self.keys.insert(key.to_string(), (value.to_string(), expires));
        self.wrote(now);
        Ok(true)
    }

    fn delete(&mut self, key: &str) -> Result<bool, String> {
        let now = now_ms();
        let was = self.live(key, now).is_some();
        self.keys.remove(key);
        Ok(was)
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        let now = now_ms();
        let (value, expires) = match self.live(key, now) {
            Some((v, e)) => {
                let n: i64 = v.trim().parse().map_err(|_| not_a_number(key))?;
                (n.checked_add(by).ok_or_else(|| not_a_number(key))?, *e)
            }
            None => (by, ttl_ms.map(|t| now + t.max(1))),
        };
        self.keys.insert(key.to_string(), (value.to_string(), expires));
        self.wrote(now);
        Ok(value)
    }

    fn expire(&mut self, key: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
        let now = now_ms();
        if self.live(key, now).is_none() {
            return Ok(false);
        }
        if let Some(entry) = self.keys.get_mut(key) {
            entry.1 = ttl_ms.map(|t| now + t.max(1));
        }
        Ok(true)
    }

    fn ttl(&mut self, key: &str) -> Result<Option<u64>, String> {
        let now = now_ms();
        Ok(self.live(key, now).and_then(|(_, e)| e.map(|e| e - now)))
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let now = now_ms();
        let mut keys: Vec<String> =
            self.keys.iter().filter(|(k, (_, e))| k.starts_with(prefix) && e.is_none_or(|e| e > now)).map(|(k, _)| k.clone()).collect();
        keys.sort();
        Ok(keys)
    }

    fn clear(&mut self) -> Result<i64, String> {
        let now = now_ms();
        let n = self.keys.values().filter(|(_, e)| e.is_none_or(|e| e > now)).count();
        self.keys.clear();
        Ok(n as i64)
    }
}

// ----- in a table -------------------------------------------------------

/// The table of the databases that have no store of their own.
pub const TABLE: &str = "facile_kv";

fn model() -> Model {
    let field = |name: &str, kind: Kind, unique: bool| Field {
        name: name.to_string(),
        kind,
        required: false,
        unique,
        index: false,
        default: None,
        min: None,
        max: unique.then_some(MAX_KEY as f64),
        email: false,
        one_of: Vec::new(),
        refers: None,
        ..Default::default()
    };
    Model {
        table: TABLE.to_string(),
        fields: vec![field("name", Kind::Text, true), field("value", Kind::Text, false), field("expires_at", Kind::Int, false)],
        has_many: Vec::new(),
        timestamps: false,
        ..Default::default()
    }
}

thread_local! {
    static MODEL: Model = model();
    /// Writes of this thread since it last removed the keys that expired.
    static WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A row of the table: its id, its value, when it expires.
struct Entry {
    id: i64,
    value: String,
    expires: Option<u64>,
}

impl Entry {
    fn live(&self, now: u64) -> bool {
        self.expires.is_none_or(|e| e > now)
    }
}

/// How many times a write that lost against another worker's is tried
/// again: about a second in all, with the waits in between.
const TRIES: u32 = 64;

/// A write lost against another worker's (the row changed between its
/// reading and its writing): a short wait before it is tried again, longer
/// each time and not the same for two workers, so that they stop meeting.
fn wait(attempt: u32) {
    if attempt < 2 {
        return;
    }
    let most = 1u64 << attempt.min(5);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&std::thread::current().id(), &mut h);
    let turn = nanos ^ std::hash::Hasher::finish(&h);
    std::thread::sleep(std::time::Duration::from_micros(turn % (most * 1000 + 1)));
}

/// What is said after the last try. Inside a transaction, the database may
/// show it the rows as they were when it started: the transaction is one
/// that can run again (see [`orm::transaction`]).
fn lost(key: &str) -> String {
    if orm::in_transaction() {
        orm::note_conflict();
    }
    tr(
        &format!("the key `{key}` kept being written by others: try again"),
        &format!("la clé `{key}` n'a pas cessé d'être écrite par d'autres : réessayez"),
    )
}

/// The table, made the first time this thread's database is asked for a key.
fn ready(m: &Model) -> Result<(), String> {
    if orm::kv_table_ready() {
        return Ok(());
    }
    // MySQL ends the open transaction when a table is made: made on a connection of its own.
    if orm::in_transaction() && orm::kind() == "mysql" {
        if let Some(url) = orm::opened_url() {
            orm::connect(url)?.migrate(m)?;
        }
    } else {
        orm::with_backend(|db| db.migrate(m))?;
    }
    orm::set_kv_table_ready();
    Ok(())
}

fn by_key(key: &str) -> Query {
    Query::eq("name", Cell::Text(key.to_string()))
}

fn entry(m: &Model, key: &str) -> Result<Option<Entry>, String> {
    Ok(orm::select(m, &by_key(key))?.into_iter().next().map(|row| {
        let mut cells = row.into_iter();
        let id = match cells.next() {
            Some(Cell::Int(n)) => n,
            _ => 0,
        };
        let _name = cells.next();
        let value = cells.next().map(|c| c.as_text()).unwrap_or_default();
        let expires = match cells.next() {
            Some(Cell::Int(n)) => Some(n.max(0) as u64),
            Some(Cell::Float(f)) => Some(f.max(0.0) as u64),
            _ => None,
        };
        Entry { id, value, expires }
    }))
}

fn cell(expires: Option<u64>) -> Cell {
    expires.map_or(Cell::Null, |e| Cell::Int(e as i64))
}

/// The row as it was read: changing it only if nobody else did meanwhile.
fn unchanged(e: &Entry) -> Query {
    let mut q = Query::eq("id", Cell::Int(e.id));
    q.filters.push(Filter::One(Cond::new("value", Op::Eq, Cell::Text(e.value.clone()))));
    q.filters.push(Filter::One(match e.expires {
        Some(x) => Cond::new("expires_at", Op::Eq, Cell::Int(x as i64)),
        None => Cond::new("expires_at", Op::IsNull, Cell::Null),
    }));
    q
}

fn columns() -> [String; 2] {
    ["value".to_string(), "expires_at".to_string()]
}

/// Adds the row of a key. `false` when another worker added it first.
fn add(m: &Model, key: &str, value: &str, expires: Option<u64>) -> Result<bool, String> {
    let cols = ["name".to_string(), "value".to_string(), "expires_at".to_string()];
    let cells = || vec![Cell::Text(key.to_string()), Cell::Text(value.to_string()), cell(expires)];
    // Inside a transaction, behind a savepoint: a refused row must not undo the rest
    // (PostgreSQL gives up the whole transaction otherwise).
    let added = if orm::in_transaction() {
        orm::transaction(|| {
            let r = orm::insert(m, &cols, cells());
            let ok = r.is_ok();
            (r, ok)
        })?
    } else {
        orm::insert(m, &cols, cells())
    };
    match added {
        Ok(_) => Ok(true),
        // Refused because the key is there now (it is unique): lost against another worker.
        Err(e) => match entry(m, key)? {
            Some(_) => Ok(false),
            None => Err(e),
        },
    }
}

/// Now and then, the rows that expired go.
fn wrote(m: &Model, now: u64) {
    let n = WRITES.with(|w| {
        w.set(w.get() + 1);
        w.get()
    });
    if n >= 256 {
        WRITES.with(|w| w.set(0));
        let mut q = Query::default();
        q.filters.push(Filter::One(Cond::new("expires_at", Op::Le, Cell::Int(now as i64))));
        let _ = orm::delete(m, &q);
    }
}

fn table_set(m: &Model, key: &str, value: &str, how: &Set) -> Result<bool, String> {
    for attempt in 0..TRIES {
        wait(attempt);
        let now = now_ms();
        let found = entry(m, key)?;
        let live = found.as_ref().filter(|e| e.live(now));
        if (how.if_absent && live.is_some()) || (how.if_present && live.is_none()) {
            return Ok(false);
        }
        let expires = match (how.ttl_ms, how.keep_ttl) {
            (Some(t), _) => Some(now + t.max(1)),
            (None, true) => live.and_then(|e| e.expires),
            (None, false) => None,
        };
        let done = match &found {
            Some(e) => {
                // A plain write wins whatever the row holds; one that depends on what was read does not.
                let q = if how.if_absent || how.if_present || how.keep_ttl { unchanged(e) } else { Query::eq("id", Cell::Int(e.id)) };
                orm::update(m, &q, &columns(), vec![Cell::Text(value.to_string()), cell(expires)])? == 1
            }
            None => add(m, key, value, expires)?,
        };
        if done {
            wrote(m, now);
            return Ok(true);
        }
    }
    Err(lost(key))
}

fn table_incr(m: &Model, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
    for attempt in 0..TRIES {
        wait(attempt);
        let now = now_ms();
        let found = entry(m, key)?;
        let (value, expires) = match found.as_ref().filter(|e| e.live(now)) {
            Some(e) => {
                let n: i64 = e.value.trim().parse().map_err(|_| not_a_number(key))?;
                (n.checked_add(by).ok_or_else(|| not_a_number(key))?, e.expires)
            }
            None => (by, ttl_ms.map(|t| now + t.max(1))),
        };
        let done = match &found {
            Some(e) => orm::update(m, &unchanged(e), &columns(), vec![Cell::Text(value.to_string()), cell(expires)])? == 1,
            None => add(m, key, &value.to_string(), expires)?,
        };
        if done {
            wrote(m, now);
            return Ok(value);
        }
    }
    Err(lost(key))
}

/// The rows whose key starts with `prefix` and that have not expired.
fn table_keys(m: &Model, prefix: &str) -> Result<Vec<String>, String> {
    let now = now_ms();
    let mut q = Query::default();
    if !prefix.is_empty() {
        let mut pattern: Vec<Tok> = prefix.chars().map(Tok::Lit).collect();
        pattern.push(Tok::Many);
        let mut c = Cond::new("name", Op::Like, Cell::Null);
        c.pattern = pattern;
        q.filters.push(Filter::One(c));
    }
    q.filters.push(Filter::Any(vec![
        Filter::One(Cond::new("expires_at", Op::IsNull, Cell::Null)),
        Filter::One(Cond::new("expires_at", Op::Gt, Cell::Int(now as i64))),
    ]));
    q.order.push(("name".to_string(), false));
    let mut keys: Vec<String> = orm::select(m, &q)?.into_iter().filter_map(|r| r.into_iter().nth(1)).map(|c| c.as_text()).collect();
    // Sorted here: each database has its own order for texts.
    keys.sort();
    Ok(keys)
}

struct Table;

impl Native for Table {
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        MODEL.with(|m| Ok(entry(m, key)?.filter(|e| e.live(now_ms())).map(|e| e.value)))
    }

    fn set(&mut self, key: &str, value: &str, how: &Set) -> Result<bool, String> {
        MODEL.with(|m| table_set(m, key, value, how))
    }

    fn delete(&mut self, key: &str) -> Result<bool, String> {
        MODEL.with(|m| {
            let was = entry(m, key)?.is_some_and(|e| e.live(now_ms()));
            orm::delete(m, &by_key(key))?;
            Ok(was)
        })
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        MODEL.with(|m| table_incr(m, key, by, ttl_ms))
    }

    fn expire(&mut self, key: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
        MODEL.with(|m| {
            let now = now_ms();
            let Some(e) = entry(m, key)?.filter(|e| e.live(now)) else { return Ok(false) };
            let expires = ttl_ms.map(|t| now + t.max(1));
            orm::update(m, &Query::eq("id", Cell::Int(e.id)), &["expires_at".to_string()], vec![cell(expires)])?;
            Ok(true)
        })
    }

    fn ttl(&mut self, key: &str) -> Result<Option<u64>, String> {
        MODEL.with(|m| {
            let now = now_ms();
            Ok(entry(m, key)?.filter(|e| e.live(now)).and_then(|e| e.expires).map(|e| e - now))
        })
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        MODEL.with(|m| table_keys(m, prefix))
    }

    fn clear(&mut self) -> Result<i64, String> {
        MODEL.with(|m| {
            let n = table_keys(m, "")?.len();
            orm::delete(m, &Query::default())?;
            Ok(n as i64)
        })
    }
}

// ----- the store of this thread's database -------------------------------

fn check(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_KEY {
        return Err(tr(
            &format!("a key is a text of 1 to {MAX_KEY} bytes, not {} bytes", key.len()),
            &format!("une clé est un texte de 1 à {MAX_KEY} octets, pas de {} octets", key.len()),
        ));
    }
    Ok(())
}

/// Runs `f` on the store of this thread's database: its own, or the table.
fn with<R>(f: impl FnOnce(&mut dyn Native) -> Result<R, String>) -> Result<R, String> {
    let mut f = Some(f);
    let own = orm::with_backend(|db| match db.kv() {
        Some(store) => (f.take().expect("once"))(store).map(Some),
        None => Ok(None),
    })?;
    match (own, f) {
        (Some(r), _) => Ok(r),
        (None, Some(f)) => {
            MODEL.with(ready)?;
            f(&mut Table)
        }
        (None, None) => unreachable!("the store ran and answered nothing"),
    }
}

/// The value of a key, `None` when there is none (or it expired).
pub fn get(key: &str) -> Result<Option<String>, String> {
    check(key)?;
    with(|s| s.get(key))
}

/// Writes a value that does not expire.
pub fn set(key: &str, value: &str) -> Result<(), String> {
    set_with(key, value, &Set::default()).map(|_| ())
}

/// Writes a value as `how` says; whether it was written.
pub fn set_with(key: &str, value: &str, how: &Set) -> Result<bool, String> {
    check(key)?;
    with(|s| s.set(key, value, how))
}

/// Writes a value that expires after `ttl_ms` milliseconds.
pub fn set_for(key: &str, value: &str, ttl_ms: u64) -> Result<(), String> {
    set_with(key, value, &Set::expiring(ttl_ms)).map(|_| ())
}

/// Writes a value only when the key has none: `true` for the one caller that
/// wrote it (a lock, a token used once).
pub fn set_if_absent(key: &str, value: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
    set_with(key, value, &Set { ttl_ms, if_absent: true, ..Set::default() })
}

/// Deletes a key; whether it existed.
pub fn delete(key: &str) -> Result<bool, String> {
    check(key)?;
    with(|s| s.delete(key))
}

pub fn exists(key: &str) -> Result<bool, String> {
    get(key).map(|v| v.is_some())
}

/// Adds `by` to a counter (made at `by` when the key has no value) and gives
/// its new value. A counter this call creates expires after `ttl_ms`: a
/// rate limit in one step.
pub fn incr(key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
    check(key)?;
    with(|s| s.incr(key, by, ttl_ms))
}

/// Changes when a key expires (`None`: never); whether the key exists.
pub fn expire(key: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
    check(key)?;
    with(|s| s.expire(key, ttl_ms))
}

/// The milliseconds a key still lives; `None` without the key, or without an expiry.
pub fn ttl(key: &str) -> Result<Option<u64>, String> {
    check(key)?;
    with(|s| s.ttl(key))
}

/// The keys that start with `prefix`, sorted.
pub fn keys(prefix: &str) -> Result<Vec<String>, String> {
    with(|s| s.keys(prefix))
}

/// Deletes every key; how many there were.
pub fn clear() -> Result<i64, String> {
    with(|s| s.clear())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_in_memory() {
        let mut s = Mem::default();
        assert_eq!(s.get("a"), Ok(None));
        assert_eq!(s.set("a", "1", &Set::default()), Ok(true));
        assert_eq!(s.get("a"), Ok(Some("1".into())));
        // A lock: only the first caller writes.
        assert_eq!(s.set("lock", "me", &Set { if_absent: true, ttl_ms: Some(60_000), ..Set::default() }), Ok(true));
        assert_eq!(s.set("lock", "you", &Set { if_absent: true, ..Set::default() }), Ok(false));
        assert_eq!(s.get("lock"), Ok(Some("me".into())));
        assert!(matches!(s.ttl("lock"), Ok(Some(ms)) if ms > 59_000 && ms <= 60_000));
        // Only an existing key; its expiry kept.
        assert_eq!(s.set("nope", "x", &Set { if_present: true, ..Set::default() }), Ok(false));
        assert_eq!(s.set("lock", "them", &Set { keep_ttl: true, ..Set::default() }), Ok(true));
        assert!(matches!(s.ttl("lock"), Ok(Some(_))));
        assert_eq!(s.set("lock", "them", &Set::default()), Ok(true));
        assert_eq!(s.ttl("lock"), Ok(None));
        // Counters.
        assert_eq!(Native::incr(&mut s, "a", 4, None), Ok(5));
        assert_eq!(Native::incr(&mut s, "hits", 1, Some(60_000)), Ok(1));
        assert_eq!(Native::incr(&mut s, "hits", 1, Some(1)), Ok(2));
        assert!(matches!(s.ttl("hits"), Ok(Some(ms)) if ms > 59_000));
        assert!(Native::incr(&mut s, "lock", 1, None).unwrap_err().contains("whole number"));
        // Expiry.
        assert_eq!(s.expire("a", Some(1)), Ok(true));
        assert_eq!(s.expire("nope", Some(1)), Ok(false));
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(s.get("a"), Ok(None));
        assert_eq!(s.delete("a"), Ok(false));
        assert_eq!(s.expire("hits", None), Ok(true));
        assert_eq!(s.ttl("hits"), Ok(None));
        // Keys by prefix, sorted.
        s.set("user:2", "b", &Set::default()).unwrap();
        s.set("user:1", "a", &Set::default()).unwrap();
        assert_eq!(Native::keys(&mut s, "user:"), Ok(vec!["user:1".to_string(), "user:2".to_string()]));
        assert_eq!(Native::keys(&mut s, "").map(|k| k.len()), Ok(4));
        assert_eq!(s.delete("user:1"), Ok(true));
        assert_eq!(Native::clear(&mut s), Ok(3));
        assert_eq!(Native::keys(&mut s, ""), Ok(vec![]));
    }

    /// A store that answers Redis's commands from a script, and notes them.
    struct Told(Vec<Reply>, Vec<String>);

    impl Commands for Told {
        fn command(&mut self, args: &[&str]) -> Result<Reply, String> {
            self.1.push(args.join(" "));
            Ok(self.0.remove(0))
        }

        fn incr(&mut self, _: &str, by: i64, _: Option<u64>) -> Result<i64, String> {
            Ok(by)
        }

        fn keys(&mut self, _: &str) -> Result<Vec<String>, String> {
            Ok(vec!["b".into(), "a".into(), "a".into()])
        }

        fn clear(&mut self) -> Result<i64, String> {
            Ok(2)
        }
    }

    #[test]
    fn the_commands_of_a_store_that_speaks_them() {
        let ok = || Reply::Text("OK".into());
        let mut s = Told(
            vec![
                Reply::Text("v".into()),
                Reply::Nil,
                ok(),
                Reply::Nil,
                ok(),
                Reply::Int(1),
                Reply::Int(1),
                Reply::Int(0),
                Reply::Int(1),
                Reply::Int(-1),
                Reply::Int(900),
            ],
            vec![],
        );
        assert_eq!(s.get("k"), Ok(Some("v".into())));
        assert_eq!(s.get("k"), Ok(None));
        assert_eq!(s.set("k", "v", &Set { ttl_ms: Some(1500), if_absent: true, ..Set::default() }), Ok(true));
        assert_eq!(s.set("k", "v", &Set { if_present: true, keep_ttl: true, ..Set::default() }), Ok(false));
        assert_eq!(s.set("k", "v", &Set::default()), Ok(true));
        assert_eq!(s.delete("k"), Ok(true));
        assert_eq!(s.expire("k", Some(0)), Ok(true));
        assert_eq!(s.expire("k", None), Ok(true));
        assert_eq!(s.ttl("k"), Ok(None));
        assert_eq!(s.ttl("k"), Ok(Some(900)));
        assert_eq!(Native::keys(&mut s, ""), Ok(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(
            s.1,
            [
                "GET k",
                "GET k",
                "SET k v PX 1500 NX",
                "SET k v KEEPTTL XX",
                "SET k v",
                "DEL k",
                "PEXPIRE k 1",
                "PERSIST k",
                "EXISTS k",
                "PTTL k",
                "PTTL k"
            ]
        );
    }

    #[test]
    fn keys_are_checked() {
        assert!(get("").unwrap_err().contains("1 to 512 bytes"));
        assert!(set("x".repeat(513).as_str(), "v").unwrap_err().contains("513 bytes"));
    }
}
