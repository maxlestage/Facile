//! Operations: what a running application needs besides its pages. The
//! health check and the metrics are here; the API documentation is in
//! [`crate::openapi`], the installable application in [`crate::pwa`].
//!
//! `health(app)`, `metrics(app)`, `api_docs(app ...)` and `pwa(app ...)`
//! write what they were asked in the application value; [`prepare`] reads
//! it once, when the application is loaded, and gives the routes to serve.

use std::cell::RefCell;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use facile_core::util::field;
use rythme::builtins::Builtin;
use rythme::value::Value;

use crate::http::Request;

/// When this process started.
fn started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

pub fn uptime_seconds() -> u64 {
    started().elapsed().as_secs()
}

/// What the application asked for, read when it is loaded.
pub struct Operations {
    /// The `GET` routes to add, with their handlers.
    pub routes: Vec<(String, &'static Builtin)>,
    /// The path of the metrics, when requests are counted.
    pub metrics: Option<Box<str>>,
}

/// What the handlers of this thread's application serve.
#[derive(Default)]
pub struct Served {
    /// Who may read the metrics besides this machine.
    pub metrics_token: Option<String>,
    pub docs: Option<crate::openapi::Docs>,
    pub pwa: Option<crate::pwa::Pwa>,
}

thread_local! {
    static SERVED: RefCell<Rc<Served>> = RefCell::new(Rc::new(Served::default()));
}

pub fn served() -> Rc<Served> {
    SERVED.with(|s| s.borrow().clone())
}

/// Reads what the application asked for (its field `ops`, and the settings
/// of its pages), and makes it ready for this thread's handlers and pages.
pub fn prepare(app: &Value) -> Result<Operations, String> {
    use crate::host::ops as handlers;
    started();
    let asked = field(app, "ops").cloned().unwrap_or(Value::Unit);
    let text = |v: &Value, k: &str| field(v, k).map(|x| x.display()).filter(|x| !x.is_empty());
    let mut routes: Vec<(String, &'static Builtin)> = Vec::new();
    let mut served = Served::default();
    // The routes Facile adds, as the API documentation describes them.
    let mut described: Vec<crate::openapi::Extra> = Vec::new();
    if let Some(path) = text(&asked, "health") {
        described.push(crate::openapi::Extra {
            path: path.clone(),
            summary: "Health check",
            responses: &[(200, "The application and its database work"), (503, "The database does not answer")],
        });
        routes.push((path, &handlers::HEALTH));
    }
    let mut metrics = None;
    if let Some(m) = field(&asked, "metrics") {
        let path = text(m, "path").unwrap_or_else(|| "/metrics".into());
        served.metrics_token = text(m, "token").or_else(|| std::env::var("METRICS_TOKEN").ok().filter(|t| !t.is_empty()));
        described.push(crate::openapi::Extra {
            path: path.clone(),
            summary: "Prometheus metrics",
            responses: &[(200, "Requests, durations, uptime"), (403, "Neither a local request nor the token")],
        });
        metrics = Some(path.clone().into_boxed_str());
        routes.push((path, &handlers::METRICS));
    }
    if let Some(options) = field(&asked, "pwa") {
        let pwa = crate::pwa::Pwa::new(app, options);
        routes.push((crate::pwa::MANIFEST_URL.into(), &handlers::MANIFEST));
        if pwa.localized {
            routes.push((format!("/:lang{}", crate::pwa::MANIFEST_URL), &handlers::MANIFEST));
        }
        routes.push((crate::pwa::WORKER_URL.into(), &handlers::WORKER));
        served.pwa = Some(pwa);
    }
    if let Some(options) = field(&asked, "api_docs") {
        let docs = crate::openapi::Docs::new(app, options, &described)?;
        routes.push((docs.path.clone(), &handlers::OPENAPI));
        if let Some(ui) = &docs.ui_path {
            routes.push((ui.clone(), &handlers::DOCS));
        }
        served.docs = Some(docs);
    }
    crate::host::page::set_defaults(crate::host::page::Defaults::new(
        field(app, "settings").and_then(|s| field(s, "theme")),
        served.pwa.as_ref().map(|p| p.head.clone()),
    ));
    SERVED.with(|s| *s.borrow_mut() = Rc::new(served));
    Ok(Operations { routes, metrics })
}

/// What a route Facile adds does, for `facile routes`.
pub fn summary(handler: &'static Builtin) -> &'static str {
    use crate::host::ops as handlers;
    let is = |other: &'static Builtin| std::ptr::eq(handler, other);
    if is(&handlers::HEALTH) {
        "Health check"
    } else if is(&handlers::METRICS) {
        "Prometheus metrics"
    } else if is(&handlers::OPENAPI) {
        "The OpenAPI document"
    } else if is(&handlers::DOCS) {
        "The API documentation"
    } else if is(&handlers::MANIFEST) {
        "The web app manifest"
    } else if is(&handlers::WORKER) {
        "The service worker"
    } else {
        ""
    }
}

// ----- the health check ---------------------------------------------------

/// Whether this thread's database answers: each one is asked in its own
/// way (`SELECT 1`, `PING`...), and the one in memory always does.
pub fn database_ok() -> bool {
    crate::orm::ping().is_ok()
}

/// The status and the JSON of the health check.
pub fn health(kind: &str, database: bool, uptime: u64) -> (u16, String) {
    let body = serde_json::json!({
        "status": if database { "ok" } else { "error" },
        "database": { "kind": kind, "ok": database },
        "uptime_seconds": uptime,
        "facile": env!("CARGO_PKG_VERSION"),
    });
    (if database { 200 } else { 503 }, body.to_string())
}

// ----- the metrics --------------------------------------------------------

/// The requests one worker answered. Each worker counts in its own slot,
/// alone on its lines of cache: counting never waits for another core.
/// Reading the metrics adds the slots up.
#[repr(align(128))]
struct Slot {
    in_flight: AtomicU64,
    by_class: [AtomicU64; 5],
    micros: AtomicU64,
    /// The requests of each duration: up to 5 ms, 25 ms, 100 ms, 500 ms, 2.5 s.
    buckets: [AtomicU64; BUCKETS.len()],
}

const BUCKETS: [(&str, u64); 5] = [("0.005", 5_000), ("0.025", 25_000), ("0.1", 100_000), ("0.5", 500_000), ("2.5", 2_500_000)];

const SLOTS: usize = 64;

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicU64 = AtomicU64::new(0);

static COUNTERS: [Slot; SLOTS] =
    [const { Slot { in_flight: ZERO, by_class: [ZERO; 5], micros: ZERO, buckets: [ZERO; BUCKETS.len()] } }; SLOTS];

thread_local! {
    /// The slot of this thread (the workers beyond 64 share them).
    static SLOT: &'static Slot = {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        &COUNTERS[NEXT.fetch_add(1, Ordering::Relaxed) % SLOTS]
    };
}

/// A request being counted.
pub struct Counted {
    slot: &'static Slot,
    start: Instant,
}

impl Counted {
    pub fn start() -> Counted {
        let slot = SLOT.with(|s| *s);
        slot.in_flight.fetch_add(1, Ordering::Relaxed);
        Counted { slot, start: Instant::now() }
    }

    /// The request is answered, with this status.
    pub fn end(self, status: u16) {
        let micros = self.start.elapsed().as_micros() as u64;
        let slot = self.slot;
        slot.in_flight.fetch_sub(1, Ordering::Relaxed);
        slot.by_class[(status / 100).clamp(1, 5) as usize - 1].fetch_add(1, Ordering::Relaxed);
        slot.micros.fetch_add(micros, Ordering::Relaxed);
        if let Some(i) = BUCKETS.iter().position(|(_, limit)| micros <= *limit) {
            slot.buckets[i].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The status of a response the engine wrote (`HTTP/1.1 200 OK...`).
pub fn status_written(response: &[u8]) -> u16 {
    response.get(9..12).and_then(|s| std::str::from_utf8(s).ok()).and_then(|s| s.parse().ok()).unwrap_or(500)
}

/// The metrics, in Prometheus' text format.
pub fn prometheus() -> String {
    use std::fmt::Write as _;
    let sum = |f: &dyn Fn(&Slot) -> &AtomicU64| -> u64 { COUNTERS.iter().map(|s| f(s).load(Ordering::Relaxed)).sum() };
    let mut out = String::with_capacity(1024);
    out.push_str("# HELP facile_requests_total Requests answered, by status class.\n# TYPE facile_requests_total counter\n");
    let mut total = 0;
    for class in 0..5 {
        let count = sum(&|s| &s.by_class[class]);
        total += count;
        let _ = writeln!(out, "facile_requests_total{{status=\"{}xx\"}} {count}", class + 1);
    }
    out.push_str("# HELP facile_requests_in_flight Requests being answered.\n# TYPE facile_requests_in_flight gauge\n");
    let _ = writeln!(out, "facile_requests_in_flight {}", sum(&|s| &s.in_flight));
    out.push_str("# HELP facile_request_duration_seconds Time to answer a request.\n# TYPE facile_request_duration_seconds histogram\n");
    // Each bucket of the format holds the faster ones too.
    let mut faster = 0;
    for (i, (le, _)) in BUCKETS.iter().enumerate() {
        faster += sum(&|s| &s.buckets[i]);
        let _ = writeln!(out, "facile_request_duration_seconds_bucket{{le=\"{le}\"}} {faster}");
    }
    let _ = writeln!(out, "facile_request_duration_seconds_bucket{{le=\"+Inf\"}} {total}");
    let _ = writeln!(out, "facile_request_duration_seconds_sum {}", sum(&|s| &s.micros) as f64 / 1e6);
    let _ = writeln!(out, "facile_request_duration_seconds_count {total}");
    // What the middlewares of `mw` refused, and what they only watched (`mw.shield({monitor: ...})`).
    let refusals = crate::natives::refusals();
    if !refusals.is_empty() {
        out.push_str("# HELP facile_refusals_total Requests refused by a middleware of mw, or only reported in monitor mode.\n# TYPE facile_refusals_total counter\n");
        for (guard, refused, watched) in refusals {
            if refused > 0 {
                let _ = writeln!(out, "facile_refusals_total{{guard=\"{guard}\",mode=\"refused\"}} {refused}");
            }
            if watched > 0 {
                let _ = writeln!(out, "facile_refusals_total{{guard=\"{guard}\",mode=\"monitored\"}} {watched}");
            }
        }
    }
    out.push_str("# HELP facile_uptime_seconds Time since the server started.\n# TYPE facile_uptime_seconds gauge\n");
    let _ = writeln!(out, "facile_uptime_seconds {}", uptime_seconds());
    out
}

/// Who may read the metrics: with a token (`METRICS_TOKEN`), the requests
/// that carry it; without one, the requests of this machine only.
pub fn metrics_allowed(req: &Request, token: Option<&str>) -> bool {
    match token {
        Some(token) => {
            let given =
                req.header("authorization").and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer "))).unwrap_or("");
            crate::natives::constant_eq(given.trim().as_bytes(), token.as_bytes())
        }
        None => is_local(req),
    }
}

/// A request from this machine, not relayed by a proxy (a proxy on this
/// machine connects from this machine too, for anyone).
pub fn is_local(req: &Request) -> bool {
    let relayed = ["x-forwarded-for", "forwarded", "x-real-ip"].iter().any(|h| req.header(h).is_some());
    !relayed
        && req.peer.is_some_and(|ip| match ip {
            IpAddr::V4(ip) => ip.is_loopback(),
            IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::request;

    #[test]
    fn health_as_json() {
        let (status, body) = health("postgres", true, 42);
        assert_eq!(status, 200);
        assert_eq!(
            body,
            format!(
                r#"{{"status":"ok","database":{{"kind":"postgres","ok":true}},"uptime_seconds":42,"facile":"{}"}}"#,
                env!("CARGO_PKG_VERSION")
            )
        );
        let (status, body) = health("postgres", false, 1);
        assert_eq!(status, 503);
        assert!(body.starts_with(r#"{"status":"error","database":{"kind":"postgres","ok":false}"#), "{body}");
    }

    #[test]
    fn metrics_in_prometheus_format() {
        let text = prometheus();
        for part in [
            "# TYPE facile_requests_total counter",
            "facile_requests_total{status=\"2xx\"}",
            "facile_requests_total{status=\"5xx\"}",
            "# TYPE facile_requests_in_flight gauge",
            "# TYPE facile_request_duration_seconds histogram",
            "facile_request_duration_seconds_bucket{le=\"0.005\"}",
            "facile_request_duration_seconds_bucket{le=\"+Inf\"}",
            "facile_request_duration_seconds_sum",
            "facile_request_duration_seconds_count",
            "facile_uptime_seconds",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn refusals_are_counted_by_middleware() {
        crate::natives::count("waf", true);
        crate::natives::count("waf", true);
        crate::natives::count("csrf", false);
        let text = prometheus();
        assert!(text.contains("# TYPE facile_refusals_total counter\n"), "{text}");
        let count = |line: &str| text.lines().find_map(|l| l.strip_prefix(line)).and_then(|n| n.trim().parse::<u64>().ok());
        assert!(count("facile_refusals_total{guard=\"waf\",mode=\"refused\"}").is_some_and(|n| n >= 2), "{text}");
        assert!(count("facile_refusals_total{guard=\"csrf\",mode=\"monitored\"}").is_some_and(|n| n >= 1), "{text}");
        // A middleware that refused nothing has no line.
        assert!(!text.contains("guard=\"maintenance\""), "{text}");
    }

    #[test]
    fn the_status_of_a_written_response() {
        assert_eq!(status_written(b"HTTP/1.1 404 Not Found\r\n\r\n"), 404);
        assert_eq!(status_written(b"HTTP/1.1 200 OK\r\n"), 200);
        assert_eq!(status_written(b""), 500);
    }

    #[test]
    fn metrics_for_this_machine_or_the_token() {
        let local = |headers: &[(&str, &str)], peer: &str| {
            let mut r = request("GET", "/metrics", headers, "");
            r.peer = Some(peer.parse().unwrap());
            r
        };
        assert!(metrics_allowed(&local(&[], "127.0.0.1"), None));
        assert!(metrics_allowed(&local(&[], "::1"), None));
        assert!(metrics_allowed(&local(&[], "::ffff:127.0.0.1"), None));
        assert!(!metrics_allowed(&local(&[], "10.0.0.7"), None));
        // Relayed by a proxy on this machine: the client is someone else.
        assert!(!metrics_allowed(&local(&[("x-forwarded-for", "203.0.113.9")], "127.0.0.1"), None));
        assert!(!metrics_allowed(&local(&[("forwarded", "for=203.0.113.9")], "127.0.0.1"), None));
        assert!(!metrics_allowed(&request("GET", "/metrics", &[], ""), None));
        // With a token, only the token counts.
        let token = Some("un-jeton-assez-long");
        assert!(metrics_allowed(&local(&[("authorization", "Bearer un-jeton-assez-long")], "10.0.0.7"), token));
        assert!(!metrics_allowed(&local(&[("authorization", "Bearer un-jeton-assez-lonG")], "10.0.0.7"), token));
        assert!(!metrics_allowed(&local(&[("authorization", "Bearer un-jeton")], "10.0.0.7"), token));
        assert!(!metrics_allowed(&local(&[], "127.0.0.1"), token));
    }
}
