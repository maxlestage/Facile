//! `mw.idempotency()`: a request sent again gets the first answer again.
//!
//! A phone loses its network right after "Pay": did the payment go through?
//! The application sends the same `POST` again, with the same
//! `Idempotency-Key` header. The second request does not run: it gets the
//! answer kept for the first one, marked `Idempotent-Replayed: true`.
//!
//! - `POST` and `PATCH` requests that carry the header; the others pass.
//! - The same key with another request (method, path, query or body): `422`.
//! - The same key while the first request still runs: `409`, `Retry-After: 1`.
//! - Server errors (`5xx`), `408`, `409` and `429` are not kept: the retry runs.
//! - Keys belong to the client's credentials (`Authorization`, `X-Api-Key`):
//!   one client cannot read another's answers by guessing its key.
//!
//! The answers are kept in the memory of the process, shared by the workers,
//! within bounds: a number of answers and a number of bytes, the oldest
//! leaving first. With `{store: :kv}` they are kept in the key-value store
//! of the application instead ([`crate::kv`]): every server that shares its
//! database then knows them, and they outlive a restart.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::http::{Body, HeaderText, Request, Response};

/// How long an answer is kept unless `{ttl: seconds}` says otherwise: a day.
pub const DEFAULT_TTL: u64 = 24 * 3600;
/// The longest key (the IETF draft recommends UUIDs).
const MAX_KEY: usize = 255;
/// The largest request body, and the largest answer kept.
const MAX_BODY: usize = 1 << 20;
/// The most answers kept, and the most bytes they hold together.
const MAX_ANSWERS: usize = 10_000;
const MAX_BYTES: usize = 64 << 20;
/// A request that started this long ago and never answered is forgotten.
const STALE: Duration = Duration::from_secs(300);

/// A key in the store: the middleware, the client's credentials, the key sent.
type Slot = (usize, u64, Box<str>);

enum Entry {
    Running(Instant),
    Done { number: u64, fingerprint: u64, until: Instant, status: u16, headers: Vec<(String, String)>, body: Vec<u8> },
}

#[derive(Default)]
struct Store {
    entries: HashMap<Slot, Entry>,
    /// The answers in the order they were kept, by their number.
    order: VecDeque<(Slot, u64)>,
    bytes: usize,
    next: u64,
}

impl Store {
    fn forget(&mut self, slot: &Slot) {
        if let Some(Entry::Done { headers, body, .. }) = self.entries.remove(slot) {
            self.bytes -= size(slot, &headers, &body);
        }
    }

    /// Makes room: the oldest answers leave first.
    fn trim(&mut self) {
        while self.order.len() > MAX_ANSWERS || self.bytes > MAX_BYTES {
            let Some((slot, number)) = self.order.pop_front() else { break };
            // Its key may hold a newer answer by now: that one stays.
            if matches!(self.entries.get(&slot), Some(Entry::Done { number: n, .. }) if *n == number) {
                self.forget(&slot);
            }
        }
    }
}

fn size(slot: &Slot, headers: &[(String, String)], body: &[u8]) -> usize {
    128 + slot.2.len() + body.len() + headers.iter().map(|(k, v)| k.len() + v.len() + 48).sum::<usize>()
}

fn store() -> std::sync::MutexGuard<'static, Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Forgets every answer kept: each test of `facile test` starts from nothing.
pub fn forget() {
    *store() = Store::default();
}

/// FNV-1a over the parts, each ended so that `["ab" "c"]` is not `["a" "bc"]`.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in part.iter().chain(&[0xff]) {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// A request the middleware let through: its response is to be kept.
pub struct Pending {
    slot: Slot,
    fingerprint: u64,
    ttl: Duration,
    /// The key of the answer in the key-value store, when it is kept there.
    shared: Option<String>,
}

pub enum Check {
    /// The request runs; give its response to [`settle`].
    Run(Pending),
    /// The answer, without running anything.
    Answer(Response),
}

fn refusal(status: u16, en: &str, fr: &str) -> Response {
    let mut r = crate::host::respond::error_response(status, en, fr);
    r.set_header("cache-control", "no-store");
    r
}

/// What to do with a request: `None` when it is not concerned (another
/// method, no key).
pub fn check(id: usize, ttl: Duration, shared: Option<u64>, req: &Request) -> Option<Check> {
    if !matches!(req.method(), "POST" | "PATCH") {
        return None;
    }
    let key = req.header("idempotency-key")?.trim();
    if key.is_empty() || key.len() > MAX_KEY || !key.bytes().all(|b| (0x21..0x7f).contains(&b)) {
        return Some(Check::Answer(refusal(
            400,
            "`Idempotency-Key` must be 1 to 255 visible ASCII characters",
            "`Idempotency-Key` doit faire 1 à 255 caractères ASCII visibles",
        )));
    }
    if req.body.len() > MAX_BODY {
        return Some(Check::Answer(refusal(413, "body too large", "corps trop grand")));
    }
    let credentials = fnv(&[req.header("authorization").unwrap_or("").as_bytes(), req.header("x-api-key").unwrap_or("").as_bytes()]);
    let slot: Slot = (id, credentials, key.into());
    let fingerprint = fnv(&[req.method().as_bytes(), req.target_bytes(), &req.body]);
    if let Some(number) = shared {
        return Some(check_shared(number, slot, fingerprint, ttl));
    }
    let now = Instant::now();
    let mut store = store();
    match store.entries.get(&slot) {
        Some(Entry::Running(since)) if now.duration_since(*since) < STALE => return Some(Check::Answer(in_progress())),
        Some(Entry::Done { fingerprint: first, until, status, headers, body, .. }) if now < *until => {
            if *first != fingerprint {
                return Some(Check::Answer(refusal(
                    422,
                    "this idempotency key was already used for a different request",
                    "cette clé d'idempotence a déjà servi pour une autre requête",
                )));
            }
            let mut r = Response {
                status: *status,
                headers: headers.iter().map(|(k, v)| (HeaderText::Owned(k.clone()), HeaderText::Owned(v.clone()))).collect(),
                body: Body::Bytes(body.clone()),
            };
            r.set_header("idempotent-replayed", "true");
            return Some(Check::Answer(r));
        }
        _ => {}
    }
    // Taken under the lock that looked: two requests with the same key never both run.
    store.forget(&slot);
    store.entries.insert(slot.clone(), Entry::Running(now));
    Some(Check::Run(Pending { slot, fingerprint, ttl, shared: None }))
}

fn in_progress() -> Response {
    let mut r = refusal(
        409,
        "a request with this idempotency key is still being processed: retry shortly",
        "une requête avec cette clé d'idempotence est encore en cours : réessayez dans un instant",
    );
    r.set_header("retry-after", "1");
    r
}

// ----- the answers in the key-value store ------------------------------------

/// What the key of a request holds in the store while the request runs.
const RUNNING: &str = "running";

/// An answer as the store keeps it: JSON, its body in base64 (it may be
/// anything).
fn stored(fingerprint: u64, resp: &Response) -> String {
    let headers: Vec<[&str; 2]> = resp.headers.iter().map(|(k, v)| [&**k, &**v]).collect();
    serde_json::json!({
        "f": format!("{fingerprint:016x}"),
        "s": resp.status,
        "h": headers,
        "b": crate::secure::b64url(resp.body.as_slice()),
    })
    .to_string()
}

/// The answer read back from the store, with the fingerprint of its request.
fn read_stored(text: &str) -> Option<(u64, Response)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let fingerprint = u64::from_str_radix(v.get("f")?.as_str()?, 16).ok()?;
    let status = u16::try_from(v.get("s")?.as_u64()?).ok().filter(|s| (100..600).contains(s))?;
    let mut headers = Vec::new();
    for h in v.get("h")?.as_array()? {
        let (k, value) = (h.get(0)?.as_str()?, h.get(1)?.as_str()?);
        // Written by this code, read back with the same care as any header.
        if k.is_empty() || crate::http::bad_in_name(k) || crate::http::breaks_line(value) {
            return None;
        }
        headers.push((HeaderText::Owned(k.to_string()), HeaderText::Owned(value.to_string())));
    }
    let body = crate::secure::b64url_decode(v.get("b")?.as_str()?)?;
    Some((fingerprint, Response { status, headers, body: Body::Bytes(body) }))
}

/// The same decisions as in memory, taken in the store: the key is claimed
/// in one step (`set` only when absent), so that of two servers that get
/// the same request at once, one runs it.
fn check_shared(number: u64, slot: Slot, fingerprint: u64, ttl: Duration) -> Check {
    let key = format!("facile:idempotency:{number}:{:016x}:{}", slot.1, slot.2);
    let unavailable = |e: String| {
        eprintln!("facile: mw.idempotency: {e}");
        let mut r = refusal(
            503,
            "the idempotency store does not answer: retry shortly",
            "le stockage des clés d'idempotence ne répond pas : réessayez dans un instant",
        );
        r.set_header("retry-after", "1");
        Check::Answer(r)
    };
    // An answer may expire between the two questions: asked once more then.
    for _ in 0..2 {
        match crate::kv::set_if_absent(&key, RUNNING, Some(STALE.as_millis() as u64)) {
            Ok(true) => return Check::Run(Pending { slot, fingerprint, ttl, shared: Some(key) }),
            Ok(false) => {}
            Err(e) => return unavailable(e),
        }
        match crate::kv::get(&key) {
            Ok(Some(value)) if value == RUNNING => return Check::Answer(in_progress()),
            Ok(Some(value)) => {
                return match read_stored(&value) {
                    Some((first, _)) if first != fingerprint => Check::Answer(refusal(
                        422,
                        "this idempotency key was already used for a different request",
                        "cette clé d'idempotence a déjà servi pour une autre requête",
                    )),
                    Some((_, mut r)) => {
                        r.set_header("idempotent-replayed", "true");
                        Check::Answer(r)
                    }
                    // Not an answer this code wrote: the request runs, and its answer takes the place.
                    None => Check::Run(Pending { slot, fingerprint, ttl, shared: Some(key) }),
                };
            }
            Ok(None) => {}
            Err(e) => return unavailable(e),
        }
    }
    Check::Answer(in_progress())
}

fn settle_shared(key: &str, fingerprint: u64, ttl: Duration, resp: Option<&Response>) {
    let done = match resp.filter(|r| storable(r.status) && r.body.len() <= MAX_BODY) {
        Some(resp) => crate::kv::set_for(key, &stored(fingerprint, resp), (ttl.as_millis() as u64).max(1)),
        // Not an answer to keep: the key is free again.
        None => crate::kv::delete(key).map(|_| ()),
    };
    if let Err(e) = done {
        eprintln!("facile: mw.idempotency: {e}");
    }
}

/// Whether a response of this status is an answer to keep: not one the
/// client is meant to retry.
fn storable(status: u16) -> bool {
    !(500..600).contains(&status) && !(100..200).contains(&status) && !matches!(status, 408 | 409 | 429)
}

/// The response to a request let through (`None`: it never came): kept
/// for the next requests with its key, or the key is free again.
pub fn settle(p: Pending, resp: Option<&Response>) {
    // A file of the disk (`send_file`) is kept as its bytes, when it is small enough to keep.
    let read;
    let resp = match resp {
        Some(Response { status, headers, body: Body::File(f) }) => {
            match (f.len <= MAX_BODY as u64).then(|| std::fs::read(&f.path).ok()).flatten() {
                Some(bytes) => {
                    read = Response { status: *status, headers: headers.clone(), body: Body::Bytes(bytes) };
                    Some(&read)
                }
                None => None,
            }
        }
        // A body made over time is never an answer to give again.
        Some(Response { body: Body::Stream(_), .. }) => None,
        other => other,
    };
    if let Some(key) = &p.shared {
        return settle_shared(key, p.fingerprint, p.ttl, resp);
    }
    let mut store = store();
    store.entries.remove(&p.slot);
    let Some(resp) = resp.filter(|r| storable(r.status) && r.body.len() <= MAX_BODY) else { return };
    let headers: Vec<(String, String)> = resp.headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let body = resp.body.as_slice().to_vec();
    store.next += 1;
    let number = store.next;
    store.bytes += size(&p.slot, &headers, &body);
    store.order.push_back((p.slot.clone(), number));
    store.entries.insert(
        p.slot,
        Entry::Done { number, fingerprint: p.fingerprint, until: Instant::now() + p.ttl, status: resp.status, headers, body },
    );
    store.trim();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::request;

    fn run(id: usize, ttl: u64, req: &Request) -> Result<Pending, Response> {
        match check(id, Duration::from_secs(ttl), None, req).expect("a request with a key") {
            Check::Run(p) => Ok(p),
            Check::Answer(r) => Err(r),
        }
    }

    fn post(key: &str, body: &str) -> Request {
        request("POST", "/pay", &[("idempotency-key", key)], body)
    }

    #[test]
    fn only_requests_that_write_and_carry_a_key() {
        assert!(check(7001, Duration::from_secs(60), None, &request("POST", "/pay", &[], "{}")).is_none());
        assert!(check(7001, Duration::from_secs(60), None, &request("GET", "/pay", &[("idempotency-key", "k")], "")).is_none());
        assert!(check(7001, Duration::from_secs(60), None, &request("PUT", "/pay", &[("idempotency-key", "k")], "")).is_none());
        assert!(check(7001, Duration::from_secs(60), None, &request("PATCH", "/pay", &[("idempotency-key", "k")], "")).is_some());
        let bad = "x".repeat(256);
        for key in ["", "deux mots", "cl\u{e9}", bad.as_str()] {
            assert_eq!(run(7001, 60, &post(key, "")).err().map(|r| r.status), Some(400), "{key:?}");
        }
        let big = "x".repeat(MAX_BODY + 1);
        assert_eq!(run(7001, 60, &post("big", &big)).err().map(|r| r.status), Some(413));
    }

    #[test]
    fn the_first_answer_again_then_conflicts() {
        let first = run(7002, 60, &post("a", "{\"n\":1}")).ok().expect("it runs");
        // Still running: the second one waits.
        let r = run(7002, 60, &post("a", "{\"n\":1}")).err().expect("in progress");
        assert_eq!((r.status, r.header("retry-after")), (409, Some("1")));
        let mut answer = Response::json(201, "{\"paid\":true}");
        answer.add_header("set-cookie", "a=b");
        settle(first, Some(&answer));
        let r = run(7002, 60, &post("a", "{\"n\":1}")).err().expect("replayed");
        assert_eq!((r.status, r.body.as_slice()), (201, &b"{\"paid\":true}"[..]));
        assert_eq!((r.header("idempotent-replayed"), r.header("set-cookie")), (Some("true"), Some("a=b")));
        // The same key for another body, another path, another method: a client bug.
        assert_eq!(run(7002, 60, &post("a", "{\"n\":2}")).err().map(|r| r.status), Some(422));
        assert_eq!(
            run(7002, 60, &request("POST", "/pay?x=1", &[("idempotency-key", "a")], "{\"n\":1}")).err().map(|r| r.status),
            Some(422)
        );
        assert_eq!(run(7002, 60, &request("PATCH", "/pay", &[("idempotency-key", "a")], "{\"n\":1}")).err().map(|r| r.status), Some(422));
        // Another client (other credentials) has its own keys; so has another middleware.
        let other = request("POST", "/pay", &[("idempotency-key", "a"), ("authorization", "Bearer autre")], "{\"n\":1}");
        settle(run(7002, 60, &other).ok().expect("its own key"), None);
        settle(run(7003, 60, &post("a", "{\"n\":1}")).ok().expect("its own keys"), None);
    }

    #[test]
    fn errors_to_retry_are_not_kept_and_answers_expire() {
        for status in [500, 503, 408, 409, 429] {
            let p = run(7004, 60, &post("e", "")).ok().expect("it runs");
            settle(p, Some(&Response::json(status, "{}")));
        }
        let p = run(7004, 60, &post("e", "")).ok().expect("it runs again");
        settle(p, Some(&Response::json(404, "{}")));
        assert_eq!(run(7004, 60, &post("e", "")).err().map(|r| r.status), Some(404));
        // An answer too large is sent, not kept.
        let p = run(7004, 60, &post("large", "")).ok().unwrap();
        settle(p, Some(&Response::text(200, "x".repeat(MAX_BODY + 1))));
        settle(run(7004, 60, &post("large", "")).ok().expect("not kept"), None);
        // A response that never came frees the key.
        settle(run(7004, 60, &post("lost", "")).ok().unwrap(), None);
        settle(run(7004, 60, &post("lost", "")).ok().expect("free again"), None);
        // Kept for its time only.
        let p = check(7004, Duration::ZERO, None, &post("short", "")).and_then(|c| match c {
            Check::Run(p) => Some(p),
            Check::Answer(_) => None,
        });
        settle(p.expect("it runs"), Some(&Response::json(200, "{}")));
        settle(run(7004, 60, &post("short", "")).ok().expect("expired"), None);
    }

    #[test]
    fn the_store_is_bounded() {
        let mut s = Store::default();
        let slot = |n: usize| -> Slot { (7005, 0, n.to_string().into()) };
        for n in 0..MAX_ANSWERS + 50 {
            s.next += 1;
            let number = s.next;
            s.bytes += size(&slot(n), &[], b"ok");
            s.order.push_back((slot(n), number));
            s.entries.insert(
                slot(n),
                Entry::Done { number, fingerprint: 0, until: Instant::now(), status: 200, headers: Vec::new(), body: b"ok".to_vec() },
            );
            s.trim();
        }
        assert_eq!((s.entries.len(), s.order.len()), (MAX_ANSWERS, MAX_ANSWERS));
        assert!(!s.entries.contains_key(&slot(0)) && s.entries.contains_key(&slot(MAX_ANSWERS + 49)));
        let held = |s: &Store| -> usize {
            s.entries.iter().map(|(k, e)| if let Entry::Done { headers, body, .. } = e { size(k, headers, body) } else { 0 }).sum()
        };
        assert_eq!(s.bytes, held(&s));
        // Bytes bound too: large answers push the oldest out.
        let large = vec![0u8; MAX_BODY];
        for n in 0..80 {
            let k = slot(1_000_000 + n);
            s.next += 1;
            let number = s.next;
            s.bytes += size(&k, &[], &large);
            s.order.push_back((k.clone(), number));
            s.entries.insert(
                k,
                Entry::Done { number, fingerprint: 0, until: Instant::now(), status: 200, headers: Vec::new(), body: large.clone() },
            );
            s.trim();
        }
        assert!(s.bytes <= MAX_BYTES && s.bytes == held(&s), "{}", s.bytes);
        assert!(s.entries.len() < 200, "{}", s.entries.len());
    }
}
