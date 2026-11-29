//! The middlewares of `mw`, run by the engine.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use facile_core::util::{field, name_of};
use rythme::value::Value;

use crate::guards::{self, Hosts, IpSet, Signature};
use crate::http::{IpSource, Request, Response};
use crate::idempotency;

#[derive(Clone)]
enum Kind {
    /// Lines of headers written on every response, made once
    /// (`mw.security_headers`, `mw.headers`, `mw.cache_control`).
    Headers(Vec<u8>),
    Cors {
        origins: Vec<String>,
        methods: String,
        headers: String,
        credentials: bool,
        max_age: i64,
    },
    RateLimit {
        limit: Limit,
        id: usize,
    },
    BasicAuth {
        expected: String,
        realm: String,
    },
    Bearer {
        token: String,
    },
    BodyLimit(usize),
    Https,
    /// `headers`: the firewall reads the headers too (the strict shield).
    Waf {
        headers: bool,
    },
    BlockBots,
    Csrf(Rc<CsrfRules>),
    /// Bodies must say they are JSON (or, without `json_only`, a form).
    ContentType {
        json_only: bool,
    },
    /// An address refused too often is refused for a while.
    AutoBan {
        id: usize,
    },
    Idempotency {
        id: usize,
        ttl: Duration,
        /// The answers are kept in the key-value store of the application
        /// (`{store: :kv}`), under this number: the same on every instance.
        shared: Option<u64>,
    },
    /// `mw.ip_filter`: the addresses let in, and those kept out.
    IpFilter {
        allow: Rc<IpSet>,
        deny: Rc<IpSet>,
    },
    /// `mw.host_filter`: the names a request may be addressed to.
    HostFilter(Rc<Hosts>),
    /// `mw.api_key`: the keys, and where a request carries its own.
    ApiKey {
        keys: Rc<Vec<Vec<u8>>>,
        header: Rc<str>,
        query: Option<Rc<str>>,
    },
    /// `mw.maintenance`: 503 for everyone, but these addresses and paths.
    Maintenance(Rc<Maintenance>),
    /// `mw.signature`: the body is signed by who sent it.
    Signature(Rc<Signature>),
    /// `mw.etag`: an `ETag` for the responses of the handlers.
    Etag,
    /// Cookies are `SameSite=Strict` unless they say otherwise.
    StrictCookies,
    Logger,
    Compress,
    /// `mw.decompress`: request bodies sent compressed are read
    /// decompressed, at most this many bytes (the body limit when not given).
    Decompress(Option<usize>),
    /// `mw.timeout`: the time a request may take.
    Timeout(Duration),
    /// `mw.concurrency`: at most this many requests in progress at once,
    /// counted by every worker of the application.
    Concurrency {
        limit: usize,
        open: Arc<AtomicUsize>,
    },
    RequestId,
    Timing,
}

impl Kind {
    /// The name `mw` and the logs give it.
    fn name(&self) -> &'static str {
        match self {
            Kind::Headers(_) => "headers",
            Kind::Cors { .. } => "cors",
            Kind::RateLimit { .. } => "rate_limit",
            Kind::BasicAuth { .. } => "basic_auth",
            Kind::Bearer { .. } => "bearer",
            Kind::BodyLimit(_) => "body_limit",
            Kind::Https => "https",
            Kind::Waf { .. } => "waf",
            Kind::BlockBots => "block_bots",
            Kind::Csrf(_) => "csrf",
            Kind::IpFilter { .. } => "ip_filter",
            Kind::HostFilter(_) => "host_filter",
            Kind::ApiKey { .. } => "api_key",
            Kind::Maintenance(_) => "maintenance",
            Kind::Signature(_) => "signature",
            Kind::Etag => "etag",
            Kind::ContentType { .. } => "content_type",
            Kind::AutoBan { .. } => "auto_ban",
            Kind::Idempotency { .. } => "idempotency",
            Kind::StrictCookies => "cookies",
            Kind::Logger => "logger",
            Kind::Compress => "compress",
            Kind::Decompress(_) => "decompress",
            Kind::Timeout(_) => "timeout",
            Kind::Concurrency { .. } => "concurrency",
            Kind::RequestId => "request_id",
            Kind::Timing => "timing",
        }
    }
}

/// How many requests an address may send.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    /// This many in each minute, counted from the first one.
    PerMinute(u32),
    /// One every `interval`, and `burst` at once after a pause.
    Bucket { interval: Duration, burst: u32 },
}

/// What `mw.csrf` lets through besides the requests of the site itself.
#[derive(Default)]
struct CsrfRules {
    /// The origins of other sites allowed to write (`https://app.example.com`), in lowercase.
    trusted: Vec<String>,
    /// The paths (and what is below them) that are not checked.
    exempt: Vec<String>,
}

/// What `mw.maintenance` says, and who it still lets in.
struct Maintenance {
    allow: IpSet,
    exempt: Vec<String>,
    retry_after: u64,
    message: Option<String>,
}

/// How a shield answers the requests it refuses (`{error_format: :problem}`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Format {
    /// `{"error": "..."}`, as the rest of Facile answers.
    #[default]
    Json,
    /// `application/problem+json` (RFC 9457), with `code` and `request_id`.
    Problem,
    /// A line of text.
    Text,
    /// The status alone.
    Empty,
}

/// What a shield does with what its protections find (`mw.shield({...})`).
#[derive(Default)]
struct Report {
    /// A line is printed for each refusal (`{log: true}`).
    log: bool,
    format: Format,
    /// The function called for each refusal (`{on_event: fn(event)}`).
    on_event: Option<Value>,
}

/// A refusal told to the application (`mw.shield({on_event: fn(event)})`).
pub struct Event {
    /// The protection, by the name `without` gives it.
    pub guard: &'static str,
    pub code: &'static str,
    pub status: u16,
    /// False when the protection only watches (`{monitor: ...}`): the request went on.
    pub enforced: bool,
    pub ip: String,
    pub request_id: Option<String>,
    /// The function to call with it.
    pub callback: Value,
}

#[derive(Clone)]
struct Native {
    kind: Kind,
    /// The prefix it guards (an application put there by `mount`).
    scope: String,
    /// The one route it was given to, by its number in the router.
    route: Option<usize>,
    /// The shield it is part of: how its refusals are answered and told.
    report: Option<Rc<Report>>,
    /// It only watches: what it would refuse is counted and told, and goes on.
    monitor: bool,
}

impl Native {
    /// Whether it applies to this path, or to the route found for the
    /// request. Most have no scope: that is known without comparing
    /// (comparing zero bytes at the address of an empty `String` calls
    /// `memcmp`, which costs about 90 ns on some processors).
    #[inline]
    fn applies(&self, path: &str, route: Option<usize>) -> bool {
        match self.route {
            None => self.scope.is_empty() || under(path, &self.scope),
            r => r == route,
        }
    }
}

/// The counter of requests in progress of the middleware numbered `id`
/// (made of the application's seed): the same one on every worker.
fn shared_counter(id: usize) -> Arc<AtomicUsize> {
    static ALL: OnceLock<Mutex<HashMap<usize, Arc<AtomicUsize>>>> = OnceLock::new();
    ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
}

/// The limits of a request: its time (`mw.timeout`, the shortest that
/// applies) and the counters of requests in progress it must find room in.
#[derive(Default)]
pub struct Limits {
    pub timeout: Option<Duration>,
    pub concurrency: Vec<(usize, Arc<AtomicUsize>)>,
}

/// Whether `path` is `prefix` or below it: `/admin` holds `/admin` and
/// `/admin/users`, not `/administrators`.
pub(crate) fn under(path: &str, prefix: &str) -> bool {
    path.starts_with(prefix) && matches!(path.as_bytes().get(prefix.len()), None | Some(b'/'))
}

/// The native middlewares of an application, ready to run.
#[derive(Default)]
pub struct Natives {
    list: Vec<Native>,
    /// The headers that every response gets, written once.
    static_headers: Vec<u8>,
    /// The same without the Content-Security-Policy, for the responses that
    /// carry their own (see [`Natives::write_head`]).
    plain_headers: Vec<u8>,
    /// The policies the middlewares write, read back from their lines.
    policies: Vec<Policy>,
    pub compress: bool,
    /// `mw.decompress`, and the most a body may hold once decompressed (the body limit when not given).
    pub decompress: Option<Option<usize>>,
    /// Whether `mw.timeout` or `mw.concurrency` was given: the runtime asks
    /// for the limits of each request (see [`Natives::limits`]).
    pub limits: bool,
    pub logger: bool,
    pub request_id: bool,
    pub timing: bool,
    /// Whether one of them looks at each request before the cache.
    pub checks: bool,
    /// Whether one of them was given to one route: the route of each
    /// request is then looked for before them.
    pub by_route: bool,
    /// Whether one of them looks at the responses of the handlers
    /// (`mw.idempotency`, the automatic bans of the strict shield).
    pub after: bool,
    /// Whether cookies are `SameSite=Strict` by default (the strict shield).
    pub strict_cookies: bool,
    /// Whether the responses of the handlers get an `ETag` (`mw.etag`).
    pub etag: bool,
    /// Where the client's address is read.
    pub ip: IpSource,
    /// The request `mw.idempotency` let through, until its response is known.
    pending: RefCell<Option<idempotency::Pending>>,
    /// The id given to the request being answered, when a refusal or an
    /// event told it before the response was written: the response carries
    /// the same one.
    issued: Cell<Option<[u8; 16]>>,
}

/// The Content-Security-Policy one of the middlewares writes
/// (`mw.security_headers`, `mw.shield`, `mw.headers`): a response can add
/// sources to it, for itself.
struct Policy {
    /// The number of the middleware in the list.
    native: usize,
    csp: String,
    /// The other lines of that middleware.
    rest: Vec<u8>,
}

/// The policy among lines of headers, and the lines without it.
fn split_policy(lines: &[u8]) -> Option<(String, Vec<u8>)> {
    let text = std::str::from_utf8(lines).ok()?;
    let mut csp = None;
    let mut rest = Vec::with_capacity(lines.len());
    for line in text.split_inclusive("\r\n") {
        match line.strip_prefix("content-security-policy: ") {
            Some(value) if csp.is_none() => csp = Some(value.trim_end().to_string()),
            _ => rest.extend_from_slice(line.as_bytes()),
        }
    }
    Some((csp?, rest))
}

const DEFAULT_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data: https:; connect-src 'self'; media-src 'self' blob: https:; worker-src 'self' blob:; object-src 'none'; frame-ancestors 'self'; base-uri 'self'; form-action 'self'";

/// The policy of the strict shield: the default one, in no frame at all.
const STRICT_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data: https:; connect-src 'self'; media-src 'self' blob: https:; worker-src 'self' blob:; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

/// The policy of an API: its responses load nothing and show in no frame.
const API_CSP: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// Which set of security headers.
#[derive(Clone, Copy, PartialEq)]
enum Level {
    Recommended,
    Strict,
    Api,
}

/// `name: value\r\n`, unless one of them would start another header.
fn header_line(out: &mut Vec<u8>, name: &str, value: &str) {
    if !name.is_empty() && !crate::http::bad_in_name(name) && !crate::http::breaks_line(value) {
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
}

/// The security headers, as lines.
fn security_headers(csp: &str, level: Level, production: bool) -> Vec<u8> {
    let strict = level != Level::Recommended;
    let mut out = Vec::with_capacity(768);
    header_line(&mut out, "content-security-policy", csp);
    header_line(&mut out, "x-content-type-options", "nosniff");
    header_line(&mut out, "x-frame-options", if strict { "DENY" } else { "SAMEORIGIN" });
    header_line(&mut out, "referrer-policy", if strict { "no-referrer" } else { "strict-origin-when-cross-origin" });
    header_line(&mut out, "permissions-policy", "camera=(), microphone=(), geolocation=()");
    header_line(&mut out, "cross-origin-opener-policy", "same-origin");
    match level {
        Level::Recommended => {}
        Level::Strict => header_line(&mut out, "cross-origin-embedder-policy", "require-corp"),
        Level::Api => header_line(&mut out, "cache-control", "no-store"),
    }
    if production {
        header_line(&mut out, "strict-transport-security", "max-age=31536000; includeSubDomains");
    }
    out
}

/// What makes the numbers of the limits, the same on every worker: the
/// workers load the same application, so they count in the same windows.
struct Ids {
    seed: u64,
    next: u64,
}

impl Ids {
    fn take(&mut self) -> usize {
        self.next += 1;
        self.seed.wrapping_add(self.next.wrapping_mul(0x9e37_79b9_7f4a_7c15)) as usize
    }
}

/// The addresses and paths of an option: a text, or a list of texts.
fn texts(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::List(l)) => l.iter().map(|x| name_of(x).unwrap_or_else(|| x.display())).collect(),
        Some(Value::Unit) | None => Vec::new(),
        Some(one) => vec![name_of(one).unwrap_or_else(|| one.display())],
    }
}

/// A path as a prefix: without its last `/`.
fn prefix_of(path: &str) -> String {
    match path.trim_end_matches('/') {
        "" => "/".to_string(),
        p => p.to_string(),
    }
}

/// Whether one of the prefixes holds the path.
fn exempted(path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| p == "/" || under(path, p))
}

/// `{trusted_origins: [...] exempt: [...]}` as the rules of the cross-site check.
fn csrf_rules(options: Option<&Value>) -> Rc<CsrfRules> {
    let Some(options) = options else { return Rc::new(CsrfRules::default()) };
    Rc::new(CsrfRules {
        trusted: texts(field(options, "trusted_origins")).iter().map(|o| o.trim_end_matches('/').to_ascii_lowercase()).collect(),
        exempt: texts(field(options, "exempt")).iter().map(|p| prefix_of(p)).collect(),
    })
}

/// `600` (a minute, counted from the first request) or `{per_second: 20 burst: 100}`.
fn limit_of(v: Option<&Value>) -> Option<Limit> {
    let positive = |x: Option<&Value>| match x {
        Some(Value::Int(n)) if *n > 0 => Some((*n).min(u32::MAX as i64) as u32),
        _ => None,
    };
    match v? {
        Value::Int(n) if *n > 0 => Some(Limit::PerMinute((*n).min(u32::MAX as i64) as u32)),
        r @ Value::Record(_) => {
            let (rate, period) = match (positive(field(r, "per_second")), positive(field(r, "per_minute"))) {
                (Some(n), _) => (n, Duration::from_secs(1)),
                (None, Some(n)) => (n, Duration::from_secs(60)),
                (None, None) => return None,
            };
            Some(Limit::Bucket { interval: period / rate, burst: positive(field(r, "burst")).unwrap_or(rate) })
        }
        _ => None,
    }
}

/// The protections of `mw.shield(options)`, in the order they run, each
/// with whether it only watches (`{monitor: true}`, `{monitor: [:waf]}`).
fn shield(options: &Value, production: bool, ids: &mut Ids) -> Vec<(Kind, bool)> {
    let opt = |k: &str| field(options, k);
    let preset = opt("preset").and_then(name_of).unwrap_or_default();
    let without: Vec<String> = match opt("without") {
        Some(Value::List(l)) => l.iter().filter_map(name_of).collect(),
        _ => Vec::new(),
    };
    let (watch_all, watched): (bool, Vec<String>) = match opt("monitor") {
        Some(Value::Bool(b)) => (*b, Vec::new()),
        Some(Value::List(l)) => (false, l.iter().filter_map(name_of).collect()),
        _ => (false, Vec::new()),
    };
    let int = |k: &str| match opt(k) {
        Some(Value::Int(n)) if *n > 0 => Some(*n),
        _ => None,
    };
    let (level, default_csp, per_minute, body) = match preset.as_str() {
        "strict" => (Level::Strict, STRICT_CSP, 150, Some(1 << 20)),
        "api" => (Level::Api, API_CSP, 300, Some(1 << 20)),
        _ => (Level::Recommended, DEFAULT_CSP, 300, None),
    };
    let csp = opt("csp").map(|c| c.display()).unwrap_or_else(|| default_csp.into());
    let limit = limit_of(opt("rate_limit")).unwrap_or(Limit::PerMinute(per_minute));
    let body = int("body_limit").map(|n| n as usize).or(body);
    let keep = |name: &str| !without.iter().any(|w| w == name);
    let mut kinds = Vec::new();
    if level == Level::Strict && keep("auto_ban") {
        kinds.push(Kind::AutoBan { id: ids.take() });
    }
    if level == Level::Strict && keep("https") {
        kinds.push(Kind::Https);
    }
    if keep("waf") {
        kinds.push(Kind::Waf { headers: true });
    }
    if keep("block_bots") {
        kinds.push(Kind::BlockBots);
    }
    if keep("security_headers") {
        kinds.push(Kind::Headers(security_headers(&csp, level, production)));
    }
    if level != Level::Api && keep("csrf") {
        kinds.push(Kind::Csrf(csrf_rules(opt("csrf"))));
    }
    if keep("rate_limit") {
        kinds.push(Kind::RateLimit { limit, id: ids.take() });
    }
    if let (Some(max), true) = (body, keep("body_limit")) {
        kinds.push(Kind::BodyLimit(max));
    }
    if level != Level::Recommended && keep("content_type") {
        kinds.push(Kind::ContentType { json_only: level == Level::Api });
    }
    if level == Level::Strict && keep("cookies") {
        kinds.push(Kind::StrictCookies);
    }
    if keep("compress") {
        kinds.push(Kind::Compress);
    }
    if keep("request_id") {
        kinds.push(Kind::RequestId);
    }
    kinds
        .into_iter()
        .map(|k| {
            // What only watches is what could refuse; a redirection to HTTPS is no refusal.
            let watches = (watch_all || watched.iter().any(|w| w == k.name())) && MONITORED.contains(&k.name());
            (k, watches)
        })
        .collect()
}

/// The protections of the shield that can only watch (`{monitor: [...]}`).
pub const MONITORED: [&str; 7] = ["waf", "block_bots", "csrf", "rate_limit", "body_limit", "content_type", "auto_ban"];

impl Natives {
    /// The middlewares of the application (`values`) and those given to
    /// one route (`routes`: the number of the route in the router, and its
    /// middlewares). `seed` tells this application from the others of the
    /// process: its workers share their limits, two applications do not.
    pub fn from_values(values: &[Value], routes: &[(usize, Vec<Value>)], production: bool, seed: u64) -> Natives {
        let mut list = Vec::new();
        let mut ids = Ids { seed, next: 0 };
        let all = values.iter().map(|v| (None, v)).chain(routes.iter().flat_map(|(i, vs)| vs.iter().map(move |v| (Some(*i), v))));
        for (route, v) in all {
            let scope = field(v, "scope").map(|s| s.display()).unwrap_or_default();
            let kind = field(v, "native").and_then(name_of).unwrap_or_default();
            let options = field(v, "options").cloned().unwrap_or(Value::Unit);
            let opt = |k: &str| field(&options, k).cloned();
            let mut push = |k: Kind| list.push(Native { kind: k, scope: scope.clone(), route, report: None, monitor: false });
            match kind.as_str() {
                "security_headers" => {
                    let csp = opt("csp").map(|c| c.display()).unwrap_or_else(|| DEFAULT_CSP.into());
                    push(Kind::Headers(security_headers(&csp, Level::Recommended, production)))
                }
                "cors" => {
                    let origins = match field(v, "origins") {
                        Some(Value::List(l)) => l.iter().map(|o| o.display()).collect(),
                        _ => vec!["*".into()],
                    };
                    push(Kind::Cors {
                        origins,
                        methods: opt("methods").map(|m| list_text(&m)).unwrap_or_else(|| "GET, POST, PUT, PATCH, DELETE, OPTIONS".into()),
                        headers: opt("headers").map(|m| list_text(&m)).unwrap_or_else(|| "Content-Type, Authorization".into()),
                        credentials: matches!(opt("credentials"), Some(Value::Bool(true))),
                        max_age: match opt("max_age") {
                            Some(Value::Int(n)) => n,
                            _ => 86400,
                        },
                    })
                }
                "rate_limit" => {
                    let limit = limit_of(field(v, "limit")).unwrap_or(Limit::PerMinute(60));
                    let id = ids.take();
                    push(Kind::RateLimit { limit, id })
                }
                "basic_auth" => {
                    let user = field(v, "user").map(|x| x.display()).unwrap_or_default();
                    let pass = field(v, "password").map(|x| x.display()).unwrap_or_default();
                    push(Kind::BasicAuth {
                        expected: format!("{user}:{pass}"),
                        realm: field(v, "realm").map(|x| x.display()).unwrap_or_default(),
                    })
                }
                "bearer" => push(Kind::Bearer { token: field(v, "token").map(|x| x.display()).unwrap_or_default() }),
                "body_limit" => push(Kind::BodyLimit(match field(v, "bytes") {
                    Some(Value::Int(n)) => *n as usize,
                    _ => 1 << 20,
                })),
                "headers" => {
                    let mut lines = Vec::new();
                    if let Some(Value::Record(r)) = field(v, "headers") {
                        for (k, x) in r.iter() {
                            header_line(&mut lines, &k.to_ascii_lowercase(), &x.display());
                        }
                    }
                    push(Kind::Headers(lines))
                }
                "https" => push(Kind::Https),
                "waf" => push(Kind::Waf { headers: !matches!(opt("headers"), Some(Value::Bool(false))) }),
                "block_bots" => push(Kind::BlockBots),
                "csrf" => push(Kind::Csrf(csrf_rules(Some(&options)))),
                "logger" => push(Kind::Logger),
                "compress" => push(Kind::Compress),
                "timeout" => push(Kind::Timeout(match field(v, "seconds") {
                    Some(Value::Int(n)) => Duration::from_secs((*n).max(1) as u64),
                    Some(Value::Float(x)) if x.is_finite() && *x > 0.0 => Duration::from_secs_f64(*x),
                    _ => Duration::from_secs(30),
                })),
                "concurrency" => {
                    let limit = match field(v, "limit") {
                        Some(Value::Int(n)) if *n >= 1 => *n as usize,
                        _ => 1,
                    };
                    // Counted by every worker: the same counter for the same middleware of the application.
                    push(Kind::Concurrency { limit, open: shared_counter(ids.take()) })
                }
                "decompress" => push(Kind::Decompress(match opt("max") {
                    Some(Value::Int(n)) if n > 0 => Some(n as usize),
                    _ => None,
                })),
                "request_id" => push(Kind::RequestId),
                "timing" => push(Kind::Timing),
                "etag" => push(Kind::Etag),
                "idempotency" => {
                    let ttl = match opt("ttl") {
                        Some(Value::Int(n)) if n > 0 => n as u64,
                        _ => idempotency::DEFAULT_TTL,
                    };
                    let id = ids.take();
                    // In the store, the middleware is known by its place in the
                    // application: the same on every instance, wherever it is installed.
                    let shared = (opt("store").as_ref().and_then(name_of).as_deref() == Some("kv")).then_some(ids.next);
                    push(Kind::Idempotency { id, ttl: Duration::from_secs(ttl), shared })
                }
                "ip_filter" => {
                    let set = |k: &str| Rc::new(IpSet::parse(&texts(field(&options, k))).unwrap_or_default());
                    push(Kind::IpFilter { allow: set("allow"), deny: set("deny") })
                }
                "host_filter" => {
                    let names = texts(field(v, "hosts"));
                    let localhost = names.iter().any(|n| n == "localhost");
                    push(Kind::HostFilter(Rc::new(Hosts::parse(&names, localhost).unwrap_or_default())))
                }
                "api_key" => {
                    let keys = texts(field(v, "keys")).into_iter().map(String::into_bytes).collect();
                    let header = opt("header").map_or_else(|| "x-api-key".to_string(), |h| h.display().to_ascii_lowercase());
                    push(Kind::ApiKey { keys: Rc::new(keys), header: header.into(), query: opt("query").map(|q| q.display().into()) })
                }
                // Decided when the application is loaded: off, it is not in the list at all.
                "maintenance" if matches!(field(v, "on"), Some(Value::Bool(true))) => push(Kind::Maintenance(Rc::new(Maintenance {
                    allow: IpSet::parse(&texts(field(&options, "allow"))).unwrap_or_default(),
                    exempt: texts(field(&options, "exempt")).iter().map(|p| prefix_of(p)).collect(),
                    retry_after: match opt("retry_after") {
                        Some(Value::Int(n)) if n > 0 => n as u64,
                        _ => 300,
                    },
                    message: opt("message").map(|m| m.display()),
                }))),
                "signature" => {
                    if let Some(s) = signature_of(v, &options) {
                        push(Kind::Signature(Rc::new(s)))
                    }
                }
                "shield" => {
                    let report = Rc::new(Report {
                        log: matches!(opt("log"), Some(Value::Bool(true))),
                        format: match opt("error_format").as_ref().and_then(name_of).as_deref() {
                            Some("problem") => Format::Problem,
                            Some("text") => Format::Text,
                            Some("empty") => Format::Empty,
                            _ => Format::Json,
                        },
                        on_event: opt("on_event").filter(|f| f.is_callable()),
                    });
                    for (kind, monitor) in shield(&options, production, &mut ids) {
                        list.push(Native { kind, scope: scope.clone(), route, report: Some(report.clone()), monitor });
                    }
                }
                _ => {}
            }
        }
        let mut n = Natives { list, ..Natives::default() };
        for (i, x) in n.list.iter().enumerate() {
            let global = x.scope.is_empty() && x.route.is_none();
            n.by_route |= x.route.is_some();
            match &x.kind {
                Kind::Compress => n.compress = true,
                Kind::Decompress(max) => n.decompress = Some(*max),
                Kind::Timeout(_) | Kind::Concurrency { .. } => n.limits = true,
                Kind::Logger => n.logger = true,
                Kind::RequestId => n.request_id = true,
                Kind::Timing => n.timing = true,
                Kind::Etag => n.etag = true,
                Kind::StrictCookies => n.strict_cookies = true,
                Kind::Headers(lines) => {
                    let policy = split_policy(lines);
                    if global {
                        n.static_headers.extend_from_slice(lines);
                        n.plain_headers.extend_from_slice(policy.as_ref().map_or(lines, |(_, rest)| rest));
                    }
                    if let Some((csp, rest)) = policy {
                        n.policies.push(Policy { native: i, csp, rest });
                    }
                }
                Kind::Cors { origins, .. } if global && origins.len() == 1 && origins[0] == "*" => {
                    n.static_headers.extend_from_slice(b"access-control-allow-origin: *\r\n");
                    n.plain_headers.extend_from_slice(b"access-control-allow-origin: *\r\n");
                    n.checks = true;
                }
                Kind::Idempotency { .. } | Kind::AutoBan { .. } => {
                    n.checks = true;
                    n.after = true;
                }
                _ => n.checks = true,
            }
        }
        n
    }

    /// Whether a middleware writes a Content-Security-Policy on the
    /// responses of this path: a file that names sources for its policy
    /// (a static HTML page with a script of its own) then gets them in it.
    pub fn has_policy(&self) -> bool {
        !self.policies.is_empty()
    }

    /// Headers for every response of every path.
    pub fn static_headers(&self) -> &[u8] {
        &self.static_headers
    }

    /// Looks at a request before anything else: an answer when it is refused
    /// (or when it is a CORS preflight). `route` is the route found for the
    /// request, when middlewares were given to routes; a line is written to
    /// `log` for a refusal the application asked to see, and an event is
    /// added to `events` for each one it asked to be told.
    pub fn before(
        &self,
        req: &Request,
        route: Option<usize>,
        production: bool,
        log: &mut Vec<u8>,
        events: &mut Vec<Event>,
    ) -> Option<Response> {
        let path = req.path();
        // The automatic bans that count the refusals below them, and whether they only watch.
        let mut ban: Option<(usize, bool)> = None;
        let mut idempotent = None;
        for n in &self.list {
            if !n.applies(path, route) {
                continue;
            }
            let format = n.report.as_ref().map_or(Format::Json, |r| r.format);
            let refused: Option<Refusal> = match &n.kind {
                Kind::AutoBan { id } => {
                    let wait = req.with_client_ip(self.ip, |ip| banned(*id, ip));
                    ban = ban.or(Some((*id, n.monitor)));
                    wait.map(|wait| BANNED.with("retry-after", wait.to_string()))
                }
                Kind::Waf { headers } => waf(req, *headers).then_some(Refusal::of(&WAF_BLOCKED)),
                Kind::BlockBots => is_bot(req).then_some(Refusal::of(&BOT_BLOCKED)),
                // A request that came over the server's own HTTPS is where it should be,
                // whatever its headers say.
                Kind::Https if production && !req.secure => {
                    if req.header("x-forwarded-proto") == Some("http") {
                        let host = req.header("host").unwrap_or("");
                        let mut r = Response::empty(308);
                        r.set_header("location", format!("https://{host}{}", req.target()));
                        return Some(r);
                    }
                    None
                }
                Kind::RateLimit { limit, id } => req
                    .with_client_ip(self.ip, |ip| match limit {
                        Limit::PerMinute(n) => limited(*id, *n, ip),
                        Limit::Bucket { interval, burst } => over_rate(*id, *interval, *burst, ip),
                    })
                    .map(|wait| RATE_LIMITED.with("retry-after", wait.to_string())),
                Kind::BodyLimit(max) => (req.body.len() > *max).then_some(Refusal::of(&BODY_TOO_LARGE)),
                Kind::ContentType { json_only } => {
                    let checked = matches!(req.method(), "POST" | "PUT" | "PATCH" | "DELETE") && !req.body.is_empty();
                    (checked && !body_type_allowed(req.header("content-type").unwrap_or(""), *json_only))
                        .then_some(Refusal::of(&UNSUPPORTED_TYPE))
                }
                Kind::BasicAuth { expected, realm } => {
                    let ok = req
                        .header("authorization")
                        .and_then(|h| h.strip_prefix("Basic ").or_else(|| h.strip_prefix("basic ")))
                        .and_then(|b| base64_decode(b.trim()))
                        .is_some_and(|got| constant_eq(&got, expected.as_bytes()));
                    (!ok).then(|| BASIC_REQUIRED.with("www-authenticate", format!("Basic realm=\"{realm}\", charset=\"UTF-8\"")))
                }
                Kind::Bearer { token } => {
                    let ok = req
                        .header("authorization")
                        .and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer ")))
                        .is_some_and(|t| constant_eq(t.trim().as_bytes(), token.as_bytes()));
                    (!ok).then(|| UNAUTHORIZED.with("www-authenticate", "Bearer".into()))
                }
                Kind::ApiKey { keys, header, query } => {
                    let ok = match (req.header(header), query) {
                        (Some(given), _) => guards::one_of(keys, given.trim().as_bytes()),
                        (None, Some(name)) => {
                            guards::query_value(req.query(), name).is_some_and(|given| guards::one_of(keys, given.as_bytes()))
                        }
                        (None, None) => false,
                    };
                    (!ok).then(|| API_KEY_REQUIRED.with("www-authenticate", format!("ApiKey header=\"{header}\"")))
                }
                Kind::Csrf(rules) => (!matches!(req.method(), "GET" | "HEAD" | "OPTIONS")
                    && cross_site(req)
                    && !exempted(path, &rules.exempt)
                    && !trusted_origin(req, &rules.trusted))
                .then_some(Refusal::of(&CSRF_REJECTED)),
                Kind::IpFilter { allow, deny } => {
                    // An address that is not known is no one's: only an empty list lets it in.
                    let ok = match req.client_addr(self.ip) {
                        Some(ip) => !deny.contains(ip) && (allow.is_empty() || allow.contains(ip)),
                        None => allow.is_empty(),
                    };
                    (!ok).then_some(Refusal::of(&IP_BLOCKED))
                }
                Kind::HostFilter(hosts) => match req.header("host") {
                    Some(host) if hosts.allows(host) => None,
                    Some(_) => Some(Refusal::of(&INVALID_HOST)),
                    None => Some(Refusal::of(&MISSING_HOST)),
                },
                Kind::Maintenance(m) => {
                    let open = exempted(path, &m.exempt) || req.client_addr(self.ip).is_some_and(|ip| m.allow.contains(ip));
                    if !open {
                        return Some(maintenance_response(req, m));
                    }
                    None
                }
                Kind::Signature(s) => (!s.verify(req, crate::secure::now())).then_some(Refusal::of(&INVALID_SIGNATURE)),
                Kind::Cors { origins, methods, headers, credentials: _, max_age }
                    if req.method() == "OPTIONS" && req.header("access-control-request-method").is_some() =>
                {
                    let mut r = Response::empty(204);
                    // The origin (with `vary` and the credentials) is written with the headers of
                    // every response: written here too, a browser would read two and refuse both.
                    if allowed_origin(req, origins).is_some() {
                        r.set_header("access-control-allow-methods", methods.clone());
                        r.set_header("access-control-allow-headers", headers.clone());
                        r.set_header("access-control-max-age", max_age.to_string());
                    }
                    return Some(r);
                }
                Kind::Idempotency { id, ttl, shared } => {
                    // After all the others: a request they refuse is not one that ran.
                    idempotent = idempotent.or(Some((*id, *ttl, *shared)));
                    None
                }
                _ => None,
            };
            let Some(refusal) = refused else { continue };
            let enforced = !n.monitor;
            let name = n.kind.name();
            count(name, enforced);
            // A refusal counts for the bans; what is only watched counts for a ban that only watches.
            if let (Some((id, watching)), false) = (ban, matches!(n.kind, Kind::AutoBan { .. })) {
                if enforced || watching {
                    req.with_client_ip(self.ip, |ip| strike(id, ip));
                }
            }
            if let Some(report) = &n.report {
                let status = refusal.kind.status;
                if report.log {
                    req.with_client_ip(self.ip, |ip| {
                        let verb = if enforced { "refused" } else { "would refuse" };
                        let _ = writeln!(log, "shield: {name} {verb} {} {} ({status}) from {ip}", req.method(), req.target());
                    });
                }
                if let Some(callback) = &report.on_event {
                    events.push(Event {
                        guard: name,
                        code: refusal.kind.code,
                        status,
                        enforced,
                        ip: req.client_ip(self.ip),
                        request_id: self.id_of(req),
                        callback: callback.clone(),
                    });
                }
            }
            if enforced {
                let id = if format == Format::Problem { self.id_of(req) } else { None };
                return Some(refusal.response(format, id.as_deref()));
            }
        }
        let (id, ttl, shared) = idempotent?;
        // A request let through before, whose response never came: forgotten.
        if let Some(stale) = self.pending.borrow_mut().take() {
            idempotency::settle(stale, None);
        }
        match idempotency::check(id, ttl, shared, req)? {
            idempotency::Check::Answer(r) => Some(r),
            idempotency::Check::Run(p) => {
                *self.pending.borrow_mut() = Some(p);
                None
            }
        }
    }

    /// The id of the request being answered, when responses carry one
    /// (`mw.request_id`): the one received, or a new one, which the response
    /// will carry too.
    fn id_of(&self, req: &Request) -> Option<String> {
        if !self.request_id {
            return None;
        }
        if let Some(given) = given_request_id(req) {
            return Some(given.to_string());
        }
        let id = self.issued.get().unwrap_or_else(|| {
            let id = crate::runtime::new_id();
            self.issued.set(Some(id));
            id
        });
        Some(String::from_utf8_lossy(&id).into_owned())
    }

    /// The id a refusal or an event gave to the request being answered,
    /// for the response to carry the same; taken once.
    #[inline]
    pub fn issued_id(&self) -> Option<[u8; 16]> {
        self.issued.take()
    }

    /// Looks at the response of a handler (called when `after` is set):
    /// `mw.idempotency` keeps it, the automatic bans count the refusals.
    /// The limits of time and of concurrency that apply to this request.
    pub fn limits(&self, path: &str, route: Option<usize>) -> Limits {
        let mut l = Limits::default();
        for n in self.list.iter().filter(|n| n.applies(path, route)) {
            match &n.kind {
                Kind::Timeout(t) => l.timeout = Some(l.timeout.map_or(*t, |before| before.min(*t))),
                Kind::Concurrency { limit, open } => l.concurrency.push((*limit, open.clone())),
                _ => {}
            }
        }
        l
    }

    pub fn after(&self, req: &Request, route: Option<usize>, resp: &Response) {
        if let Some(p) = self.pending.borrow_mut().take() {
            idempotency::settle(p, Some(resp));
        }
        if matches!(resp.status, 401 | 403 | 429) {
            let path = req.path();
            for n in &self.list {
                if let (Kind::AutoBan { id }, true) = (&n.kind, n.applies(path, route)) {
                    req.with_client_ip(self.ip, |ip| strike(*id, ip));
                }
            }
        }
    }

    /// Writes the status line and the headers of `resp`, then the headers
    /// every response gets. A response that carries its own
    /// Content-Security-Policy keeps it, in place of the middlewares'; a
    /// response that names sources for its policy (a page with inline code:
    /// [`crate::csp::ADD`]) gets the policy with these sources, for itself
    /// only. True then: the policy of this response is written, and
    /// [`Natives::dynamic_headers`] must not write another.
    #[inline]
    pub fn write_head(&self, path: &str, route: Option<usize>, resp: &Response, out: &mut Vec<u8>) -> bool {
        if resp.headers.iter().any(|(k, _)| k == crate::csp::ADD || k == crate::csp::POLICY) {
            return self.write_head_with_policy(path, route, resp, out);
        }
        resp.write_head(out);
        out.extend_from_slice(&self.static_headers);
        false
    }

    fn write_head_with_policy(&self, path: &str, route: Option<usize>, resp: &Response, out: &mut Vec<u8>) -> bool {
        use crate::csp::{merged, ADD, POLICY};
        let additions = resp.header(ADD);
        let mut bare = Response { status: resp.status, headers: Vec::with_capacity(resp.headers.len()), body: crate::http::Body::Empty };
        let mut own = false;
        for (k, v) in &resp.headers {
            if k == POLICY {
                own = true;
                bare.headers.push((k.clone(), merged(v, additions).into_owned().into()));
            } else if k != ADD {
                bare.headers.push((k.clone(), v.clone()));
            }
        }
        bare.write_head(out);
        if !own {
            for p in &self.policies {
                if self.list[p.native].applies(path, route) {
                    header_line(out, POLICY, &merged(&p.csp, additions));
                }
            }
        }
        out.extend_from_slice(&self.plain_headers);
        true
    }

    /// Headers that depend on the request or on the path (written on each
    /// response). `own_policy`: the response has its Content-Security-Policy already.
    pub fn dynamic_headers(&self, req: &Request, route: Option<usize>, own_policy: bool, out: &mut Vec<u8>) {
        let path = req.path();
        for (i, n) in self.list.iter().enumerate() {
            if !n.applies(path, route) {
                continue;
            }
            let global = n.scope.is_empty() && n.route.is_none();
            match &n.kind {
                Kind::Cors { origins, credentials, .. } if !(global && origins.len() == 1 && origins[0] == "*") => {
                    if let Some(o) = allowed_origin(req, origins) {
                        out.extend_from_slice(format!("access-control-allow-origin: {o}\r\nvary: origin\r\n").as_bytes());
                        if *credentials {
                            out.extend_from_slice(b"access-control-allow-credentials: true\r\n");
                        }
                    }
                }
                // Its policy is written already, with what the response adds to it.
                Kind::Headers(lines) if !global && own_policy => {
                    out.extend_from_slice(self.policies.iter().find(|p| p.native == i).map_or(lines, |p| &p.rest))
                }
                Kind::Headers(lines) if !global => out.extend_from_slice(lines),
                _ => {}
            }
        }
    }
}

/// The `X-Request-Id` a request came with, when it can be given back as it is.
pub fn given_request_id(req: &Request) -> Option<&str> {
    req.header("x-request-id")
        .filter(|i| !i.is_empty() && i.len() <= 64 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

// ----- refusals -------------------------------------------------------------

/// A kind of refusal: its status, and its words in each format.
struct RefusalKind {
    status: u16,
    /// What a program reads (`code` of the problem format, and of the events).
    code: &'static str,
    /// The `{"error": "..."}` of the default format.
    error: &'static str,
    /// The sentence of the problem and text formats: nothing that helps an attacker.
    detail: &'static str,
    /// In the default format, the body is a text, not JSON (the answers
    /// that were so before the formats).
    plain: Option<&'static str>,
}

const fn kind(status: u16, code: &'static str, error: &'static str, detail: &'static str) -> RefusalKind {
    RefusalKind { status, code, error, detail, plain: None }
}

static WAF_BLOCKED: RefusalKind =
    kind(403, "waf_blocked", "request refused by the firewall", "Request blocked by the web application firewall.");
/// A robot is answered like a page that does not exist, in every format.
static BOT_BLOCKED: RefusalKind =
    RefusalKind { status: 404, code: "bot_blocked", error: "not found", detail: "Not found.", plain: Some("Not Found") };
static CSRF_REJECTED: RefusalKind = kind(403, "csrf_rejected", "cross-site request refused", "Cross-site request rejected.");
static RATE_LIMITED: RefusalKind = kind(429, "rate_limited", "too many requests", "Too many requests, slow down.");
static BANNED: RefusalKind = kind(403, "banned", "too many refused requests: try again later", "Your address is temporarily banned.");
static BODY_TOO_LARGE: RefusalKind = kind(413, "body_too_large", "body too large", "Request body too large.");
static UNSUPPORTED_TYPE: RefusalKind = kind(415, "unsupported_media_type", "unsupported content type", "Unsupported Content-Type.");
static BASIC_REQUIRED: RefusalKind = RefusalKind {
    status: 401,
    code: "unauthorized",
    error: "unauthorized",
    detail: "Authentication required.",
    plain: Some("Unauthorized"),
};
static UNAUTHORIZED: RefusalKind = kind(401, "unauthorized", "unauthorized", "Authentication required.");
static API_KEY_REQUIRED: RefusalKind = kind(401, "unauthorized", "unauthorized", "Authentication required.");
static IP_BLOCKED: RefusalKind = kind(403, "ip_blocked", "access denied", "Access denied.");
static INVALID_HOST: RefusalKind = kind(421, "invalid_host", "unknown host", "Unknown host.");
static MISSING_HOST: RefusalKind = kind(400, "missing_host", "missing Host header", "Missing Host header.");
static INVALID_SIGNATURE: RefusalKind = kind(401, "invalid_signature", "invalid webhook signature", "Invalid webhook signature.");

/// A request refused: what kind, and the header that goes with it.
struct Refusal {
    kind: &'static RefusalKind,
    header: Option<(&'static str, String)>,
}

impl RefusalKind {
    fn with(&'static self, name: &'static str, value: String) -> Refusal {
        Refusal { kind: self, header: Some((name, value)) }
    }
}

impl Refusal {
    fn of(kind: &'static RefusalKind) -> Refusal {
        Refusal { kind, header: None }
    }

    /// The response, in the format of the shield (the default one elsewhere).
    fn response(self, format: Format, request_id: Option<&str>) -> Response {
        let k = self.kind;
        let mut r = match format {
            Format::Json => match k.plain {
                Some(text) => Response::text(k.status, text),
                None => Response::json(k.status, format!("{{\"error\":\"{}\"}}", k.error)),
            },
            Format::Problem => {
                // The words are written here, in the code: nothing in them needs escaping.
                let mut body = format!(
                    "{{\"type\":\"about:blank\",\"title\":\"{}\",\"status\":{},\"code\":\"{}\",\"detail\":\"{}\"",
                    crate::http::reason(k.status),
                    k.status,
                    if k.plain.is_some() && k.status == 404 { "not_found" } else { k.code },
                    k.detail
                );
                if let Some(id) = request_id {
                    body.push_str(",\"request_id\":\"");
                    body.push_str(id);
                    body.push('"');
                }
                body.push('}');
                let mut r = Response::new(k.status, "application/problem+json", body);
                r.set_header("cache-control", "no-store");
                r
            }
            Format::Text => {
                let mut r = Response::text(k.status, format!("{} {}: {}", k.status, crate::http::reason(k.status), k.detail));
                r.set_header("cache-control", "no-store");
                r
            }
            Format::Empty => {
                let mut r = Response::empty(k.status);
                r.set_header("cache-control", "no-store");
                r
            }
        };
        if let Some((name, value)) = self.header {
            r.set_header(name, value);
        }
        r
    }
}

/// What each middleware of `mw` refused, and what it would have refused
/// while it only watched, since the server started: `metrics(app)` shows them.
const COUNTED: [&str; 14] = [
    "waf",
    "block_bots",
    "csrf",
    "rate_limit",
    "auto_ban",
    "body_limit",
    "content_type",
    "basic_auth",
    "bearer",
    "api_key",
    "ip_filter",
    "host_filter",
    "signature",
    "maintenance",
];

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static COUNTS: [[AtomicU64; 2]; COUNTED.len()] = [ZERO; COUNTED.len()];

pub(crate) fn count(guard: &str, enforced: bool) {
    if let Some(i) = COUNTED.iter().position(|g| *g == guard) {
        COUNTS[i][usize::from(!enforced)].fetch_add(1, Ordering::Relaxed);
    }
}

/// `(middleware, refused, watched)` for each one that found something.
pub fn refusals() -> Vec<(&'static str, u64, u64)> {
    COUNTED
        .iter()
        .zip(&COUNTS)
        .map(|(g, c)| (*g, c[0].load(Ordering::Relaxed), c[1].load(Ordering::Relaxed)))
        .filter(|(_, refused, watched)| refused + watched > 0)
        .collect()
}

/// The answer of `mw.maintenance`: a page for a browser, JSON for a program.
fn maintenance_response(req: &Request, m: &Maintenance) -> Response {
    count("maintenance", true);
    let wants_html = req.header("accept").is_some_and(|a| a.contains("text/html"));
    let mut r = if wants_html {
        Response::html(503, crate::assets::page_503(m.message.as_deref()))
    } else {
        let message = m.message.clone().unwrap_or_else(|| {
            facile_core::util::tr("the site is down for maintenance: try again later", "le site est en maintenance : réessayez plus tard")
        });
        Response::json(503, facile_core::json::to_json_text(&facile_core::util::record(vec![("error", Value::text(&message))])))
    };
    r.set_header("retry-after", m.retry_after.to_string());
    r.set_header("cache-control", "no-store");
    r
}

/// `mw.signature(secret options)` as the check it asks for.
fn signature_of(v: &Value, options: &Value) -> Option<Signature> {
    let secret = field(v, "secret").map(|s| s.display())?;
    let text = |k: &str| field(options, k).map(|x| name_of(x).unwrap_or_else(|| x.display()));
    let mut s = match text("provider") {
        Some(provider) => Signature::of_provider(&provider, secret.as_bytes())?,
        None => Signature {
            secret: secret.into_bytes(),
            header: text("header")?.to_ascii_lowercase(),
            prefix: String::new(),
            encoding: guards::Encoding::Hex,
            signed: guards::Signed::Body,
            tolerance: 300,
        },
    };
    if let Some(prefix) = text("prefix") {
        s.prefix = prefix;
    }
    if text("encoding").as_deref() == Some("base64") {
        s.encoding = guards::Encoding::Base64;
    }
    if let Some(header) = text("timestamp") {
        s.signed = guards::Signed::Timed { header: header.to_ascii_lowercase() };
    }
    if let Some(Value::Int(n)) = field(options, "tolerance") {
        s.tolerance = (*n).max(0) as u64;
    }
    Some(s)
}

/// Whether a body of this content type is one the shield lets in: JSON,
/// and without `json_only` the forms browsers send.
fn body_type_allowed(content_type: &str, json_only: bool) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    let Some((kind, sub)) = essence.split_once('/') else { return false };
    let is = |a: &str, b: &str| kind.eq_ignore_ascii_case(a) && sub.eq_ignore_ascii_case(b);
    let json = is("application", "json") || (kind.eq_ignore_ascii_case("application") && ends_with_lower(sub.as_bytes(), "+json"));
    json || (!json_only && (is("application", "x-www-form-urlencoded") || is("multipart", "form-data")))
}

fn list_text(v: &Value) -> String {
    match v {
        Value::List(l) => l.iter().map(|x| x.display()).collect::<Vec<_>>().join(", "),
        other => other.display(),
    }
}

fn allowed_origin(req: &Request, origins: &[String]) -> Option<String> {
    if origins.iter().any(|o| o == "*") {
        return Some("*".into());
    }
    let origin = req.header("origin")?;
    origins.iter().any(|o| o == origin).then(|| origin.to_string())
}

/// A request sent by a page of another site.
pub(crate) fn cross_site(req: &Request) -> bool {
    if let Some(site) = req.header("sec-fetch-site") {
        return site.eq_ignore_ascii_case("cross-site");
    }
    match (req.header("origin"), req.header("host")) {
        (Some(origin), Some(host)) if origin != "null" => {
            let o = origin.split("://").nth(1).unwrap_or(origin);
            !o.eq_ignore_ascii_case(host)
        }
        (Some("null"), _) => true,
        _ => false,
    }
}

/// Whether the request says it comes from one of the origins allowed to
/// write (`mw.csrf({trusted_origins: [...]})`). A browser writes `Origin`
/// itself on every request that writes from another site: a page cannot
/// choose it.
fn trusted_origin(req: &Request, trusted: &[String]) -> bool {
    !trusted.is_empty() && req.header("origin").is_some_and(|o| trusted.iter().any(|t| t.eq_ignore_ascii_case(o.trim_end_matches('/'))))
}

const WAF_PATTERNS: &[&str] = &[
    "union select",
    "union all select",
    "' or '1'='1",
    "\" or \"1\"=\"1",
    "' or 1=1",
    " or 1=1--",
    "information_schema",
    "drop table",
    "xp_cmdshell",
    "sleep(",
    "benchmark(",
    "pg_sleep",
    "waitfor delay",
    "<script",
    "javascript:",
    "onerror=",
    "onload=",
    "<iframe",
    "<svg/onload",
    "document.cookie",
    "../",
    "..\\",
    "/etc/passwd",
    "/proc/self",
    "c:\\windows",
    "${jndi:",
    "${env:",
    ";cat ",
    "|cat ",
    "$(curl",
    "$(wget",
    ";wget ",
    "|bash",
    "; rm -rf",
    "\0",
];

/// Texts to look for, all in lowercase ASCII, with which of them start with
/// each byte and which have each byte second: one pass over the text finds
/// them all, without the cost of one search (and its calls to `memcmp`)
/// per pattern, and a pattern is only compared where its first two bytes are.
struct Needles {
    list: &'static [&'static str],
    first: [u64; 256],
    /// The patterns whose second byte is this one, and those of one byte.
    second: [u64; 256],
    /// `first` and `second` of the byte in lowercase, for the search without case.
    first_folded: [u64; 256],
    second_folded: [u64; 256],
    /// The patterns of one byte: the only ones that can start at the last byte.
    short: u64,
}

impl Needles {
    const fn new(list: &'static [&'static str]) -> Needles {
        assert!(list.len() <= 64);
        let mut first = [0u64; 256];
        let mut second = [0u64; 256];
        let mut short = 0u64;
        let mut i = 0;
        while i < list.len() {
            let p = list[i].as_bytes();
            let mut j = 0;
            while j < p.len() {
                assert!(p[j].is_ascii() && !p[j].is_ascii_uppercase());
                j += 1;
            }
            first[p[0] as usize] |= 1 << i;
            if p.len() == 1 {
                short |= 1 << i;
                let mut b = 0;
                while b < 256 {
                    second[b] |= 1 << i;
                    b += 1;
                }
            } else {
                second[p[1] as usize] |= 1 << i;
            }
            i += 1;
        }
        let mut first_folded = [0u64; 256];
        let mut second_folded = [0u64; 256];
        let mut b = 0;
        while b < 256 {
            let low = (b as u8).to_ascii_lowercase() as usize;
            first_folded[b] = first[low];
            second_folded[b] = second[low];
            b += 1;
        }
        Needles { list, first, second, first_folded, second_folded, short }
    }

    /// Whether one of them is in `text`: what `text.contains(p)` tells for
    /// each, or `text.to_ascii_lowercase().contains(p)` with `fold`.
    fn found_in(&self, text: &[u8], fold: bool) -> bool {
        let (first, second) = if fold { (&self.first_folded, &self.second_folded) } else { (&self.first, &self.second) };
        let Some(&last) = text.last() else {
            return false;
        };
        for (i, w) in text.windows(2).enumerate() {
            let m = first[w[0] as usize] & second[w[1] as usize];
            if m != 0 && self.starts_at(text, i, m, fold) {
                return true;
            }
        }
        let m = first[last as usize] & self.short;
        m != 0 && self.starts_at(text, text.len() - 1, m, fold)
    }

    /// Whether one of the patterns of the mask `m` starts at `i`.
    fn starts_at(&self, text: &[u8], i: usize, mut m: u64, fold: bool) -> bool {
        let low = |x: u8| if fold { x.to_ascii_lowercase() } else { x };
        while m != 0 {
            let p = self.list[m.trailing_zeros() as usize].as_bytes();
            m &= m - 1;
            if let Some(t) = text.get(i..i + p.len()) {
                if t.iter().zip(p).all(|(x, y)| low(*x) == *y) {
                    return true;
                }
            }
        }
        false
    }
}

static WAF: Needles = Needles::new(WAF_PATTERNS);

/// Whether the path and the query hold an attack.
fn waf_refuses(target: &str) -> bool {
    // Decoded twice: `%252e%252e` hides `..` from one decoding.
    let once = crate::http::decode(target);
    // A text with nothing to decode is given back as it is: no second search.
    let twice = match &once {
        std::borrow::Cow::Borrowed(t) => std::borrow::Cow::Borrowed(*t),
        std::borrow::Cow::Owned(o) => crate::http::decode(o),
    };
    if twice.is_ascii() {
        // Lowercase ASCII is all `to_lowercase` would change.
        WAF.found_in(twice.as_bytes(), true)
    } else {
        // Some other letters become ASCII ones in lowercase (the Kelvin sign is `k`).
        WAF.found_in(twice.to_lowercase().as_bytes(), false)
    }
}

/// The headers the firewall does not read: secrets, and those whose
/// values are lists of types and tags, not what a visitor types.
const WAF_SKIPPED_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "cookie",
    "accept",
    "accept-encoding",
    "accept-language",
    "content-length",
    "content-type",
    "if-none-match",
    "if-modified-since",
    "sec-ch-ua",
    "sec-ch-ua-platform",
    "sec-ch-ua-mobile",
];

/// A web application firewall on the path and the query, and on the
/// headers too with `headers` (Log4Shell came in a `User-Agent`).
fn waf(req: &Request, headers: bool) -> bool {
    waf_refuses(req.target())
        || (headers && req.header_pairs().any(|(k, v)| !WAF_SKIPPED_HEADERS.iter().any(|s| k.eq_ignore_ascii_case(s)) && waf_refuses(v)))
}

const BOT_PATHS: &[&str] = &[
    "/.env",
    "/.git",
    "/.svn",
    "/.aws",
    "/.ds_store",
    "/wp-admin",
    "/wp-login",
    "/wp-content",
    "/wp-includes",
    "/xmlrpc.php",
    "/phpmyadmin",
    "/pma",
    "/config.php",
    "/cgi-bin",
    "/vendor/phpunit",
    "/actuator",
    "/server-status",
    "/.htaccess",
    "/boaform",
    "/owa/",
    "/solr/",
    "/hnap1",
];
const BOT_AGENTS: &[&str] =
    &["sqlmap", "nikto", "nmap", "masscan", "zgrab", "nuclei", "acunetix", "wpscan", "dirbuster", "gobuster", "nessus", "fimap", "havij"];

static BOTS: Needles = Needles::new(BOT_AGENTS);

/// For each byte, the robots' paths whose second byte is that byte in
/// lowercase: a path is only compared with the prefixes that can start it.
static BOT_PATHS_BY_SECOND: [u32; 256] = by_second(BOT_PATHS);

const BOT_EXTENSIONS: &[&str] = &[".php", ".asp", ".aspx"];

const fn by_second(list: &[&str]) -> [u32; 256] {
    assert!(list.len() <= 32);
    let mut m = [0u32; 256];
    let mut c = 0;
    while c < 256 {
        let low = (c as u8).to_ascii_lowercase();
        let mut i = 0;
        while i < list.len() {
            let p = list[i].as_bytes();
            assert!(p.len() >= 2);
            if p[1] == low {
                m[c] |= 1 << i;
            }
            i += 1;
        }
        c += 1;
    }
    m
}

/// `path.to_ascii_lowercase().starts_with(prefix)`, without the copy.
fn starts_with_lower(path: &[u8], prefix: &str) -> bool {
    path.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// `path.to_ascii_lowercase().ends_with(suffix)`, without the copy.
fn ends_with_lower(path: &[u8], suffix: &str) -> bool {
    path.len() >= suffix.len() && path[path.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn is_bot(req: &Request) -> bool {
    let path = req.path().as_bytes();
    let mut m = path.get(1).map_or(0, |&b| BOT_PATHS_BY_SECOND[b as usize]);
    while m != 0 {
        let p = BOT_PATHS[m.trailing_zeros() as usize];
        m &= m - 1;
        if starts_with_lower(path, p) {
            return true;
        }
    }
    // The extensions all end with a `p` or an `x`.
    if matches!(path.last(), Some(b'p' | b'P' | b'x' | b'X')) && BOT_EXTENSIONS.iter().any(|e| ends_with_lower(path, e)) {
        return true;
    }
    BOTS.found_in(req.header("user-agent").unwrap_or("").as_bytes(), true)
}

// ----- the rate limit, shared by the workers ---------------------------

const SHARDS: usize = 32;

type Window = HashMap<(usize, String), (u32, Instant)>;

/// A key of the windows read without making its `String`: a request from
/// an address already counted allocates nothing. Hashed and compared like
/// `(usize, String)` (SipHash stays: the addresses come from the clients).
trait WindowKey {
    fn parts(&self) -> (usize, &str);
}

impl WindowKey for (usize, String) {
    fn parts(&self) -> (usize, &str) {
        (self.0, &self.1)
    }
}

impl WindowKey for (usize, &str) {
    fn parts(&self) -> (usize, &str) {
        (self.0, self.1)
    }
}

impl<'a> std::borrow::Borrow<dyn WindowKey + 'a> for (usize, String) {
    fn borrow(&self) -> &(dyn WindowKey + 'a) {
        self
    }
}

impl std::hash::Hash for dyn WindowKey + '_ {
    /// What `(usize, String)` hashes: its two parts, one after the other.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let (id, ip) = self.parts();
        id.hash(state);
        ip.hash(state);
    }
}

impl PartialEq for dyn WindowKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn WindowKey + '_ {}

fn windows() -> &'static [Mutex<Window>] {
    static W: OnceLock<Vec<Mutex<Window>>> = OnceLock::new();
    W.get_or_init(|| (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect())
}

#[cfg(test)]
fn next_limiter() -> usize {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// `Some(seconds to wait)` when this address made too many requests this minute.
fn limited(id: usize, per_minute: u32, ip: &str) -> Option<u64> {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in ip.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let shard = &windows()[(h as usize) % SHARDS];
    let mut map = shard.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if map.len() > 100_000 {
        map.retain(|_, (_, start)| now.duration_since(*start) < Duration::from_secs(60));
    }
    let (count, start) = match map.get_mut(&(id, ip) as &dyn WindowKey) {
        Some(entry) => {
            if now.duration_since(entry.1) >= Duration::from_secs(60) {
                *entry = (0, now);
            }
            entry.0 += 1;
            *entry
        }
        None => {
            map.insert((id, ip.to_string()), (1, now));
            (1, now)
        }
    };
    if count > per_minute {
        Some(60u64.saturating_sub(now.duration_since(start).as_secs()).max(1))
    } else {
        None
    }
}

/// `Some(seconds to wait)` when this address sends faster than one request
/// every `interval`, beyond the `burst` it may send at once (a token bucket,
/// counted as the time at which the bucket will be full again).
fn over_rate(id: usize, interval: Duration, burst: u32, ip: &str) -> Option<u64> {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in ip.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let shard = &windows()[(h as usize) % SHARDS];
    let mut map = shard.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if map.len() > 100_000 {
        // A bucket left alone for a minute is taken as full again.
        map.retain(|_, (_, start)| now.duration_since(*start) < Duration::from_secs(60));
    }
    let room = interval * burst;
    match map.get_mut(&(id, ip) as &dyn WindowKey) {
        Some((_, full_at)) => {
            // Each request moves the time the bucket is full by one interval.
            let next = (*full_at).max(now) + interval;
            let ahead = next.duration_since(now);
            if ahead > room {
                let wait = ahead - room;
                return Some((wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1));
            }
            *full_at = next;
            None
        }
        None => {
            map.insert((id, ip.to_string()), (0, now + interval));
            None
        }
    }
}

/// Forgets the requests counted by the rate limits and the addresses the
/// strict shield banned: each test of `facile test` starts from nothing.
pub fn forget() {
    for shard in windows() {
        shard.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    bans().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// ----- the automatic bans of the strict shield, shared by the workers ----

/// Refusals within a minute before an address is banned, and for how long.
const BAN_STRIKES: u32 = 20;
const BAN_WINDOW: Duration = Duration::from_secs(60);
const BAN_FOR: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy)]
struct Strikes {
    count: u32,
    since: Instant,
    banned_until: Option<Instant>,
}

type Bans = HashMap<(usize, String), Strikes>;

fn bans() -> &'static Mutex<Bans> {
    static B: OnceLock<Mutex<Bans>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `Some(seconds left)` while this address is banned.
fn banned(id: usize, ip: &str) -> Option<u64> {
    let map = bans().lock().unwrap_or_else(|e| e.into_inner());
    if map.is_empty() {
        return None;
    }
    let until = map.get(&(id, ip) as &dyn WindowKey)?.banned_until?;
    let now = Instant::now();
    (until > now).then(|| until.duration_since(now).as_secs().max(1))
}

/// One more refusal for this address; too many within a minute ban it.
fn strike(id: usize, ip: &str) {
    let mut map = bans().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if map.len() > 100_000 {
        map.retain(|_, s| s.banned_until.is_some_and(|u| u > now) || now.duration_since(s.since) < BAN_WINDOW);
    }
    let s = match map.get_mut(&(id, ip) as &dyn WindowKey) {
        Some(s) => s,
        None => map.entry((id, ip.to_string())).or_insert(Strikes { count: 0, since: now, banned_until: None }),
    };
    if now.duration_since(s.since) >= BAN_WINDOW {
        (s.count, s.since) = (0, now);
    }
    s.count += 1;
    if s.count >= BAN_STRIKES {
        (s.count, s.since, s.banned_until) = (0, now, Some(now + BAN_FOR));
    }
}

/// Compares secrets in a time that does not tell where they differ.
pub fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        })
    };
    let bytes: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(base64_decode("YWRhOnNlY3JldA==").unwrap(), b"ada:secret");
        assert_eq!(base64_decode("YQ").unwrap(), b"a");
        assert!(base64_decode("@@").is_none());
    }

    /// The firewall and the robot check as they were written before their
    /// one-pass search: both must refuse exactly the same requests.
    fn waf_before(target: &str) -> bool {
        let target = crate::http::percent_decode(target);
        let target = crate::http::percent_decode(&target).to_lowercase();
        WAF_PATTERNS.iter().any(|p| target.contains(p))
    }

    fn bot_before(path: &str, ua: &str) -> bool {
        let path = path.to_ascii_lowercase();
        if BOT_PATHS.iter().any(|p| path.starts_with(p)) || path.ends_with(".php") || path.ends_with(".asp") || path.ends_with(".aspx") {
            return true;
        }
        let ua = ua.to_ascii_lowercase();
        BOT_AGENTS.iter().any(|b| ua.contains(b))
    }

    fn request(target: &str, ua: Option<&str>) -> Request {
        let mut head = format!("GET {target} HTTP/1.1\r\n");
        let mut r = Request::default();
        r.method = (0, 3);
        r.target = (4, 4 + target.len() as u32);
        r.path_end = r.target.0 + target.find('?').unwrap_or(target.len()) as u32;
        if let Some(ua) = ua {
            let n = head.len() as u32;
            head.push_str("User-Agent: ");
            head.push_str(ua);
            r.headers.push(((n, n + 10), (n + 12, n + 12 + ua.len() as u32)));
            head.push_str("\r\n");
        }
        r.head = head.into_bytes();
        r
    }

    const TARGETS: &[&str] = &[
        "/",
        "/json",
        "/static/style.css",
        "/users/42?onglet=profil&page=2",
        "/?q=union+select+1",
        "/?q=UNION%20SELECT",
        "/?q=Union%2520All%2520Select",
        "/a/%252e%252e/etc",
        "/../etc/passwd",
        "/..%5Cwindows",
        "/?x=%3CScRiPt%3E",
        "/?x=%3Csvg/onload=1",
        "/?u=JavaScript:alert(1)",
        "/?x=${jndi:ldap://x}",
        "/?x=%24%7Benv:HOME%7D",
        "/?c=1;cat%20/etc/hosts",
        "/?c=a|bash",
        "/?c=%00",
        "/?q=benchmar\u{212A}(1)",
        "/?q=BENCHMARK(1)",
        "/?q=\u{130}nformation_schema",
        "/?q=\u{130}NFORMATION_SCHEMA",
        "/?q=information_schem",
        "/?q=' or '1'='1",
        "/?q=%27%20OR%201=1",
        "/?q=x or 1=1--",
        "/?q=pg_sleep(5)",
        "/?q=waitfor%20delay",
        "/?q=; rm -rf /",
        "/?q=$(curl x)",
        "/?q=%2",
        "/?q=%",
        "/caf\u{e9}/cr\u{e8}me",
        "/\u{1F600}?drop%20table",
        "/C:\\Windows",
        "/proc/self/environ",
        "/document.cookie",
        "/onerror=",
        "/ONLOAD=",
        "/<iframe",
        "/xp_cmdshell",
        "/sleep",
        "/sleep(",
        "/..",
        "/.",
    ];

    #[test]
    fn firewall_refuses_what_it_refused() {
        for t in TARGETS {
            assert_eq!(waf_refuses(t), waf_before(t), "{t}");
            assert_eq!(waf(&request(t, None), false), waf_before(t), "{t}");
            assert_eq!(waf(&request(t, None), true), waf_before(t), "{t}");
        }
        assert!(waf_refuses("/?q=UNION%20SELECT"));
        assert!(waf_refuses("/?q=benchmar\u{212A}(1)"));
        assert!(!waf_refuses("/static/style.css"));
    }

    fn with_headers(headers: &[(&str, &str)]) -> Request {
        crate::testing::request("GET", "/", headers, "")
    }

    #[test]
    fn the_firewall_reads_headers_and_leaves_browsers_alone() {
        // What browsers, robots of search engines and proxies really send.
        let usual = [
            ("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"),
            ("user-agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1"),
            ("user-agent", "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0"),
            ("user-agent", "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"),
            ("user-agent", "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)"),
            ("user-agent", "curl/8.5.0"),
            ("referer", "https://www.example.com/search?q=chaussures+de+course&page=2#resultats"),
            ("origin", "https://app.example.com"),
            ("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"),
            ("accept-language", "fr-FR,fr;q=0.9,en-US;q=0.8,en;q=0.7"),
            ("accept-encoding", "gzip, deflate, br, zstd"),
            ("sec-ch-ua", "\"Chromium\";v=\"126\", \"Not.A/Brand\";v=\"8\""),
            ("sec-fetch-dest", "document"),
            ("sec-fetch-mode", "navigate"),
            ("sec-fetch-site", "same-origin"),
            ("sec-purpose", "prefetch;prerender"),
            ("priority", "u=0, i"),
            ("cache-control", "max-age=0"),
            ("upgrade-insecure-requests", "1"),
            ("x-requested-with", "XMLHttpRequest"),
            ("x-forwarded-for", "203.0.113.7, 10.0.0.1"),
            ("forwarded", "for=192.0.2.60;proto=https;by=203.0.113.43"),
            ("via", "1.1 vegur"),
            ("range", "bytes=0-1023"),
            ("if-none-match", "\"813ace3f746840eecf91\""),
            ("content-type", "multipart/form-data; boundary=----WebKitFormBoundary7MA4YWxkTrZu0gW"),
            ("idempotency-key", "8e03978e-40d5-43e8-bc93-6894a57f9324"),
            ("x-hub-signature-256", "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"),
        ];
        assert!(!waf(&with_headers(&usual), true));
        for h in usual {
            assert!(!waf(&with_headers(&[h]), true), "{h:?}");
        }
        // An attack in any header that is read.
        for attack in [
            ("user-agent", "${jndi:ldap://x/a}"),
            ("User-Agent", "Mozilla/5.0 ${JNDI:ldap://x/a}"),
            ("referer", "https://x.example/?q=<script>alert(1)</script>"),
            ("x-forwarded-for", "1.2.3.4' OR '1'='1"),
            ("x-api-version", "1 UNION SELECT 2"),
            ("x-file", "..%2f..%2fetc/passwd"),
            ("x-cmd", "a;cat /etc/hosts"),
        ] {
            assert!(waf(&with_headers(&[attack]), true), "{attack:?}");
            assert!(!waf(&with_headers(&[attack]), false), "{attack:?}");
        }
        // Secrets are not read: what they hold is not for the firewall to see, nor to refuse.
        for secret in [
            ("authorization", "Bearer ../<script>"),
            ("Proxy-Authorization", "Basic ${jndi:x}"),
            ("cookie", "note=<script>; a=' or '1'='1"),
            ("X-Api-Key", "k_../<script>_0123456789"),
        ] {
            assert!(!waf(&with_headers(&[secret]), true), "{secret:?}");
        }
    }

    #[test]
    fn robots_are_the_same() {
        // `starts_with_lower` reads the paths as written: in lowercase.
        assert!(BOT_PATHS.iter().all(|p| !p.bytes().any(|b| b.is_ascii_uppercase())));
        let paths = [
            "/",
            "/.env",
            "/.ENV",
            "/.git/config",
            "/WP-Admin/",
            "/index.php",
            "/INDEX.PHP",
            "/a.asp",
            "/a.AspX",
            "/x.aspx/",
            "/hnap1",
            "/HNAP1",
            "/owa",
            "/owa/",
            "/solr/x",
            "/php",
            "/caf\u{e9}.php",
            "/\u{e9}",
            "/p",
            "/.as",
        ];
        let agents = [
            None,
            Some(""),
            Some("Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0"),
            Some("sqlmap/1.7"),
            Some("Mozilla/5.0 (compatible; Nmap Scripting Engine)"),
            Some("NUCLEI"),
            Some("gobuste"),
            Some("Mozilla/5.0 zgrab/0.x"),
            Some("caf\u{e9} havij"),
            Some("fimap"),
        ];
        // Paths made of the bytes of the prefixes and extensions, in both cases.
        let alphabet = b"/.envgitsvnawsdstorewp-admlocnhuxr.phpPHPASPXaspx1HN";
        let mut x: u64 = 88_172_645_463_325_252;
        for _ in 0..50_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let mut y = x;
            let p: String = (0..x % 14)
                .map(|_| {
                    y = y.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    alphabet[(y >> 33) as usize % alphabet.len()] as char
                })
                .collect();
            assert_eq!(is_bot(&request(&p, None)), bot_before(&p, ""), "{p}");
        }
        for p in BOT_PATHS {
            assert!(is_bot(&request(p, None)) && is_bot(&request(&p.to_ascii_uppercase(), None)), "{p}");
        }
        for p in paths {
            for ua in agents {
                assert_eq!(is_bot(&request(p, ua)), bot_before(p, ua.unwrap_or("")), "{p} {ua:?}");
            }
        }
    }

    /// The windows as they were counted before they were read without a
    /// `String`: the same answers, the same entries, the same hashes.
    /// The search by the first two bytes finds what `contains` finds, in
    /// texts full of the bytes of the patterns (cut, in capitals, at the ends).
    #[test]
    fn needles_find_what_contains_finds() {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let all: Vec<&str> = WAF_PATTERNS.iter().chain(BOT_AGENTS).copied().collect();
        let mut alphabet: Vec<u8> = all.iter().flat_map(|p| p.bytes()).collect();
        alphabet.extend(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ \xc3\xa9\xff\x00");
        alphabet.sort();
        alphabet.dedup();
        let mut found = 0;
        for n in 0..100_000 {
            let len = (rnd() % 24) as usize;
            let mut t: Vec<u8> = (0..len).map(|_| alphabet[(rnd() % alphabet.len() as u64) as usize]).collect();
            if n % 3 == 0 {
                let mut p = all[(rnd() % all.len() as u64) as usize].as_bytes().to_vec();
                if rnd() % 2 == 0 {
                    p.make_ascii_uppercase();
                }
                if rnd() % 3 == 0 {
                    p.pop();
                }
                let at = (rnd() % (t.len() as u64 + 1)) as usize;
                t.splice(at..at, p);
            }
            let lower = t.to_ascii_lowercase();
            for (needles, list) in [(&WAF, WAF_PATTERNS), (&BOTS, BOT_AGENTS)] {
                let contains = |text: &[u8]| list.iter().any(|p| text.windows(p.len()).any(|w| w == p.as_bytes()));
                assert_eq!(needles.found_in(&t, true), contains(&lower), "{t:?}");
                assert_eq!(needles.found_in(&t, false), contains(&t), "{t:?}");
                found += contains(&lower) as u32;
            }
        }
        assert!(found > 25_000, "{found}");
        assert!(!WAF.found_in(b"", true) && !WAF.found_in(b"", false));
        assert!(WAF.found_in(b"\0", true) && WAF.found_in(b"a\0", false) && WAF.found_in(b"\0a", true));
    }

    #[test]
    fn rate_limit_as_before() {
        use std::hash::BuildHasher;
        let keys = HashMap::<(usize, String), ()>::new();
        for (id, ip) in [(0, ""), (1, "1.2.3.4"), (usize::MAX, "::1"), (7, "\u{e9}t\u{e9}"), (3, "a\u{ff}b")] {
            let owned = (id, ip.to_string());
            let view: &dyn WindowKey = &(id, ip);
            assert_eq!(keys.hasher().hash_one(&owned), keys.hasher().hash_one(view));
            assert!(std::borrow::Borrow::<dyn WindowKey>::borrow(&owned) == view);
        }
        let id = next_limiter();
        let mut before: HashMap<(usize, String), (u32, Instant)> = HashMap::new();
        let mut old = |ip: &str, per_minute: u32| {
            let now = Instant::now();
            let entry = before.entry((id, ip.to_string())).or_insert((0, now));
            if now.duration_since(entry.1) >= Duration::from_secs(60) {
                *entry = (0, now);
            }
            entry.0 += 1;
            (entry.0 > per_minute).then_some(entry.0)
        };
        for i in 0..50 {
            for ip in ["10.0.0.1", "10.0.0.2", "::1", ""] {
                let per_minute = if ip == "::1" { 20 } else { 5 };
                assert_eq!(limited(id, per_minute, ip).is_some(), old(ip, per_minute).is_some(), "{i} {ip}");
            }
        }
        let shard_total: usize = windows().iter().map(|w| w.lock().unwrap().keys().filter(|k| k.0 == id).count()).sum();
        assert_eq!(shard_total, 4);
    }

    #[test]
    fn a_prefix_holds_its_path_and_what_is_below() {
        for (path, prefix, inside) in [
            ("/admin", "/admin", true),
            ("/admin/", "/admin", true),
            ("/admin/users/7", "/admin", true),
            ("/administrators", "/admin", false),
            ("/admin.json", "/admin", false),
            ("/adm", "/admin", false),
            ("/", "/admin", false),
            ("/api/v1/x", "/api/v1", true),
            ("/api/v10", "/api/v1", false),
        ] {
            assert_eq!(under(path, prefix), inside, "{path} under {prefix}");
        }
    }

    #[test]
    fn the_kinds_of_bodies_a_shield_lets_in() {
        for (content_type, strict, api) in [
            ("application/json", true, true),
            ("Application/JSON; charset=utf-8", true, true),
            ("application/problem+json", true, true),
            ("application/vnd.api+JSON", true, true),
            ("application/x-www-form-urlencoded", true, false),
            ("multipart/form-data; boundary=x", true, false),
            ("application/jsonx", false, false),
            ("application/xml", false, false),
            ("text/plain", false, false),
            ("text/json", false, false),
            ("json", false, false),
            ("", false, false),
        ] {
            assert_eq!(body_type_allowed(content_type, false), strict, "{content_type}");
            assert_eq!(body_type_allowed(content_type, true), api, "{content_type}");
        }
    }

    #[test]
    fn twenty_refusals_in_a_minute_ban_an_address() {
        let id = next_limiter() + (1 << 40);
        assert!(banned(id, "1.2.3.4").is_none());
        for _ in 0..BAN_STRIKES - 1 {
            strike(id, "1.2.3.4");
        }
        assert!(banned(id, "1.2.3.4").is_none());
        strike(id, "5.6.7.8");
        strike(id + 1, "1.2.3.4");
        assert!(banned(id, "1.2.3.4").is_none());
        strike(id, "1.2.3.4");
        let wait = banned(id, "1.2.3.4").expect("banned");
        assert!((BAN_FOR.as_secs() - 5..=BAN_FOR.as_secs()).contains(&wait), "{wait}");
        // The others, and the other shields, are not.
        assert!(banned(id, "5.6.7.8").is_none() && banned(id + 1, "1.2.3.4").is_none());
    }

    #[test]
    fn the_numbers_of_the_limits_are_the_same_on_every_worker() {
        let numbers = |seed| {
            let mut ids = Ids { seed, next: 0 };
            [ids.take(), ids.take(), ids.take()]
        };
        assert_eq!(numbers(7), numbers(7));
        assert_ne!(numbers(7), numbers(8));
        let n = numbers(7);
        assert!(n[0] != n[1] && n[1] != n[2] && n[0] != n[2]);
    }

    #[test]
    fn security_headers_are_whole_lines() {
        let lines = |csp, level, production| String::from_utf8(security_headers(csp, level, production)).unwrap();
        let recommended = lines(DEFAULT_CSP, Level::Recommended, false);
        assert!(recommended.starts_with("content-security-policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval';"));
        assert!(recommended.ends_with("cross-origin-opener-policy: same-origin\r\n") && !recommended.contains("strict-transport-security"));
        assert!(
            lines(DEFAULT_CSP, Level::Recommended, true).ends_with("strict-transport-security: max-age=31536000; includeSubDomains\r\n")
        );
        assert!(lines(STRICT_CSP, Level::Strict, false).contains("cross-origin-embedder-policy: require-corp\r\n"));
        assert!(lines(API_CSP, Level::Api, false).contains("cache-control: no-store\r\n"));
        // A policy that would start another header is left out, not written.
        assert!(!lines("x\r\nset-cookie: a=b", Level::Recommended, false).contains("set-cookie"));
    }

    #[test]
    fn a_rate_with_a_burst() {
        let id = next_limiter() + (1 << 41);
        let (hour, burst) = (Duration::from_secs(3600), 3);
        // Three at once; the fourth waits for the hour its turn takes, and costs nothing.
        for n in 0..burst {
            assert_eq!(over_rate(id, hour, burst, "1.2.3.4"), None, "{n}");
        }
        for _ in 0..3 {
            let wait = over_rate(id, hour, burst, "1.2.3.4").expect("over the rate");
            assert!((3590..=3600).contains(&wait), "{wait}");
        }
        // Each address, and each limit, has its own.
        assert_eq!(over_rate(id, hour, burst, "5.6.7.8"), None);
        assert_eq!(over_rate(id + 1, hour, burst, "1.2.3.4"), None);
        // A fast rate lets a request in again as soon as its interval has passed.
        let (short, id) = (Duration::from_millis(20), id + 2);
        assert_eq!((over_rate(id, short, 1, "1.2.3.4"), over_rate(id, short, 1, "1.2.3.4")), (None, Some(1)));
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(over_rate(id, short, 1, "1.2.3.4"), None);
        // What the options say.
        let record = |fields: Vec<(&str, i64)>| facile_core::util::record(fields.into_iter().map(|(k, n)| (k, Value::Int(n))).collect());
        assert_eq!(limit_of(Some(&Value::Int(600))), Some(Limit::PerMinute(600)));
        assert_eq!(
            limit_of(Some(&record(vec![("per_second", 20), ("burst", 100)]))),
            Some(Limit::Bucket { interval: Duration::from_millis(50), burst: 100 })
        );
        assert_eq!(
            limit_of(Some(&record(vec![("per_minute", 600)]))),
            Some(Limit::Bucket { interval: Duration::from_millis(100), burst: 600 })
        );
        assert_eq!(limit_of(Some(&record(vec![("burst", 5)]))), None);
        assert_eq!(limit_of(None), None);
    }

    #[test]
    fn refusals_in_each_format() {
        let body = |r: &Response| String::from_utf8_lossy(r.body.as_slice()).into_owned();
        let r = Refusal::of(&WAF_BLOCKED).response(Format::Json, None);
        assert_eq!(
            (r.status, r.header("content-type"), body(&r).as_str()),
            (403, Some("application/json"), "{\"error\":\"request refused by the firewall\"}")
        );
        let r = RATE_LIMITED.with("retry-after", "7".into()).response(Format::Problem, Some("abc-1"));
        assert_eq!((r.status, r.header("content-type"), r.header("retry-after")), (429, Some("application/problem+json"), Some("7")));
        assert_eq!(
            body(&r),
            "{\"type\":\"about:blank\",\"title\":\"Too Many Requests\",\"status\":429,\"code\":\"rate_limited\",\"detail\":\"Too many requests, slow down.\",\"request_id\":\"abc-1\"}"
        );
        assert_eq!(r.header("cache-control"), Some("no-store"));
        let r = Refusal::of(&CSRF_REJECTED).response(Format::Problem, None);
        assert!(!body(&r).contains("request_id") && body(&r).ends_with("\"detail\":\"Cross-site request rejected.\"}"), "{}", body(&r));
        let r = Refusal::of(&CSRF_REJECTED).response(Format::Text, None);
        assert_eq!(
            (r.header("content-type"), body(&r).as_str()),
            (Some("text/plain; charset=utf-8"), "403 Forbidden: Cross-site request rejected.")
        );
        let r = Refusal::of(&INVALID_HOST).response(Format::Empty, None);
        assert_eq!((r.status, r.header("content-type"), body(&r).as_str()), (421, None, ""));
        // A robot is told what a missing page tells, whatever the format.
        let r = Refusal::of(&BOT_BLOCKED).response(Format::Json, None);
        assert_eq!((r.status, r.header("content-type"), body(&r).as_str()), (404, Some("text/plain; charset=utf-8"), "Not Found"));
        let r = Refusal::of(&BOT_BLOCKED).response(Format::Problem, None);
        assert!(body(&r).contains("\"status\":404,\"code\":\"not_found\"") && !body(&r).contains("bot"), "{}", body(&r));
        // Every sentence goes into JSON as it is.
        for k in [
            &WAF_BLOCKED,
            &BOT_BLOCKED,
            &CSRF_REJECTED,
            &RATE_LIMITED,
            &BANNED,
            &BODY_TOO_LARGE,
            &UNSUPPORTED_TYPE,
            &BASIC_REQUIRED,
            &UNAUTHORIZED,
            &API_KEY_REQUIRED,
            &IP_BLOCKED,
            &INVALID_HOST,
            &MISSING_HOST,
            &INVALID_SIGNATURE,
        ] {
            for text in [k.error, k.detail, k.code] {
                assert!(!text.contains(['"', '\\']) && !text.chars().any(char::is_control), "{text}");
            }
            let parsed: serde_json::Value =
                serde_json::from_slice(Refusal::of(k).response(Format::Problem, Some("id")).body.as_slice()).unwrap();
            assert_eq!(parsed["status"].as_u64(), Some(u64::from(k.status)));
        }
    }

    #[test]
    fn rate_limit_counts_per_address() {
        let id = next_limiter();
        assert!(limited(id, 2, "1.2.3.4").is_none());
        assert!(limited(id, 2, "1.2.3.4").is_none());
        assert!(limited(id, 2, "1.2.3.4").is_some());
        assert!(limited(id, 2, "5.6.7.8").is_none());
    }
}
