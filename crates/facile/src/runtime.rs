//! A worker's application: its interpreter, its routes, its cache.
//!
//! Each worker thread loads the application itself (Rythme values belong to
//! the thread that made them), so a request never waits for another thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use facile_core::util::{self, field, name_of};
use rythme::driver::Driver;
use rythme::interp::Mode;
use rythme::source::Span;
use rythme::value::Value;

use crate::host::{chain, request, respond, stream, ws};
use crate::http::{self, IpSource, Request, Response};
use crate::http::{Coding, FileBody, Ranged};
use crate::natives::Natives;
use crate::router::{params_record, Pattern, Router};
use crate::server::feed::Feed;
use crate::server::ws::{Accepted, Event, Hub, Out};
use crate::server::{Service, Tail};
use crate::statics::{safe_join, Asset, Statics};

/// What the whole process knows, the same for every worker.
pub struct Global {
    pub root: PathBuf,
    pub entry: PathBuf,
    pub production: bool,
    pub lang: String,
}

static GLOBAL: OnceLock<Global> = OnceLock::new();

pub fn set_global(g: Global) {
    let _ = GLOBAL.set(g);
}

fn global() -> Option<&'static Global> {
    GLOBAL.get()
}

pub fn production() -> bool {
    global().is_some_and(|g| g.production)
}

static HTTPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says that this server speaks HTTPS itself (it was given a certificate):
/// set once, before the workers load the application.
pub fn set_https(on: bool) {
    HTTPS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether this server speaks HTTPS itself.
pub fn https() -> bool {
    HTTPS.load(std::sync::atomic::Ordering::Relaxed)
}

static ALT_SVC: OnceLock<Box<[u8]>> = OnceLock::new();

/// Says that this server also speaks HTTP/3, on the UDP port `port`: its
/// responses tell browsers so (`Alt-Svc`). Set once, before the workers
/// load the application.
pub fn set_http3(port: u16) {
    let _ = ALT_SVC.set(format!("alt-svc: h3=\":{port}\"; ma=86400\r\n").into_bytes().into());
}

/// Whether cookies are marked `Secure`: in production (HTTPS is in front
/// of the server, or in it), and whenever the server speaks HTTPS itself.
pub fn secure_cookies() -> bool {
    production() || https()
}

static APP_LANG: OnceLock<String> = OnceLock::new();

/// The language the application asked for (`settings(app {lang: "fr"})`):
/// its pages' default `lang`, and the language of Facile's messages.
pub fn set_app_lang(code: &str) {
    if let Some(l) = rythme::lang::parse(code) {
        rythme::lang::set(l);
    }
    let _ = APP_LANG.set(code.to_string());
}

pub fn default_lang() -> String {
    APP_LANG.get().cloned().or_else(|| global().map(|g| g.lang.clone())).unwrap_or_else(|| "en".into())
}

static LIVE: OnceLock<String> = OnceLock::new();

/// Where a page asks whether the server started again.
pub const LIVE_PATH: &str = "/_facile/live";

/// Makes this server one that `facile dev` started: its pages reload by
/// themselves when it is started again (they ask [`LIVE_PATH`] for the name
/// of the server, which changes then).
pub fn set_live_reload() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let _ = LIVE.set(format!("{}-{now}", std::process::id()));
}

/// The name of this server, when its pages reload by themselves.
pub fn live_reload() -> Option<&'static str> {
    LIVE.get().map(String::as_str)
}

thread_local! {
    /// The folder of the application this thread runs.
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

thread_local! {
    /// When the request being answered must end (`mw.timeout`).
    static DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Whether the request being answered took longer than its time limit
/// (`mw.timeout`): what it asks of the database, of the key-value store or
/// of the request is then refused, and its handler stops there.
pub fn over_time() -> bool {
    DEADLINE.with(|d| d.get()).is_some_and(|t| Instant::now() > t)
}

/// What a handler is told past its time limit.
pub fn over_time_message() -> String {
    util::tr(
        "the request took longer than its time limit (`mw.timeout`): it is answered 503",
        "la requête a pris plus que son temps (`mw.timeout`) : elle reçoit 503",
    )
}

/// The calls a handler may make within its time limit: more than the
/// interpreter can make in that time, so that only a computation that runs
/// away is stopped, within a few times the limit.
fn call_budget(limit: std::time::Duration) -> u64 {
    (limit.as_secs_f64() * CALLS_PER_SECOND).min(u64::MAX as f64 / 2.0) as u64
}

/// Above the calls per second of the interpreter, on a fast core (built
/// without optimizations, as the tests are, it is far slower).
const CALLS_PER_SECOND: f64 = if cfg!(debug_assertions) { 30_000_000.0 } else { 200_000_000.0 };

/// A path written in the application, from the application's folder.
pub fn resolve(path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    if let Some(root) = ROOT.with(|r| r.borrow().clone()) {
        return root.join(p);
    }
    match global() {
        Some(g) => g.root.join(p),
        None => p.to_path_buf(),
    }
}

/// Whether this thread loaded an application (a worker), and not a task
/// of Rythme (`async fn`), which only gets Facile's functions.
pub fn loaded_here() -> bool {
    ROOT.with(|r| r.borrow().is_some())
}

/// What the interpreter of each thread of Rythme's tasks (`async fn`) gets,
/// like the workers of the server: Facile's functions, and the database.
fn prepare_task_thread(it: &mut rythme::interp::Interp) {
    crate::host::install(it);
    if let Some(url) = crate::orm::opened_url() {
        let _ = crate::orm::open(url);
    }
}

/// Called on each worker thread before it loads its application.
pub fn prepare_thread() {
    rythme::interp::set_stack_budget(crate::STACK_SIZE - (32 << 20));
}

thread_local! {
    static COMPONENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A component shown by `island(...)`: its file is served to the browser.
pub fn note_component(name: &str) {
    COMPONENTS.with(|c| {
        let mut c = c.borrow_mut();
        if !c.iter().any(|n| n == name) {
            c.push(name.to_string());
        }
    });
}

enum Handler {
    Func(Value),
    /// A route of Server-Sent Events (`on_sse`).
    Events(Rc<stream::Route>),
    Resource {
        model: Value,
        action: String,
    },
    /// `on_ws(app path handler)`: the route answers a WebSocket handshake.
    Socket(Rc<ws::Route>),
}

struct Entry {
    handler: Handler,
    middlewares: Rc<[Value]>,
}

/// A response kept because it is the same each time.
struct Cached {
    /// The status line and the headers (without date, length, connection).
    head: Vec<u8>,
    body: Rc<[u8]>,
    gz: Option<Rc<[u8]>>,
    /// Its Brotli, made the first time a client accepts it.
    br: std::cell::OnceCell<Option<Rc<[u8]>>>,
    /// Its Content-Security-Policy is in `head` (a page with inline code).
    own_policy: bool,
    /// Its `ETag`, which is in `head` too (`mw.etag`).
    etag: Option<Box<str>>,
}

const CACHE_MAX_ENTRIES: usize = 8192;
/// How the head of a kept response starts: they are all `200`.
const KEPT_STATUS_LINE: &[u8] = b"HTTP/1.1 200 OK\r\n";
const CACHE_MAX_BODY: usize = 1 << 20;

pub struct Settings {
    pub cache: bool,
    pub workers: Option<usize>,
    pub body_limit: Option<usize>,
    pub database: Option<String>,
    pub lang: Option<String>,
    /// `settings(app {port: 8080})`: used when neither `--port` nor `PORT` says.
    pub port: Option<u16>,
    /// `settings(app {quiet: true})`: no startup line, no request log.
    pub quiet: bool,
    /// `settings(app {client_ip: :heroku})`: where the client's address is read.
    pub client_ip: IpSource,
    /// `settings(app {tls: {cert: "cert.pem" key: "key.pem"}})`: HTTPS in the server.
    pub tls: Option<TlsSettings>,
}

/// What `settings(app {tls: {...}})` says (`settings` checked it).
#[derive(Clone, Debug, PartialEq)]
pub struct TlsSettings {
    /// The PEM file of the certificate, with those that signed it.
    pub cert: String,
    /// The PEM file of its private key.
    pub key: String,
    /// Offer HTTP/2 (unless `{http2: false}`).
    pub http2: bool,
    /// `{http3: true}`: HTTP/3 too, on the UDP port of the same number.
    pub http3: bool,
    /// `{redirect: 80}`: a port that answers plain HTTP by sending to HTTPS.
    pub redirect: Option<u16>,
    /// `{challenges: "/var/www/acme"}`: the folder whose
    /// `.well-known/acme-challenge/` files that port serves.
    pub challenges: Option<String>,
}

impl TlsSettings {
    fn read(v: Option<&Value>) -> Option<TlsSettings> {
        let v = v?;
        let text = |k: &str| match field(v, k) {
            Some(Value::Text(t)) => Some(t.to_string()),
            _ => None,
        };
        Some(TlsSettings {
            cert: text("cert")?,
            key: text("key")?,
            http2: !matches!(field(v, "http2"), Some(Value::Bool(false))),
            http3: matches!(field(v, "http3"), Some(Value::Bool(true))),
            redirect: match field(v, "redirect") {
                Some(Value::Int(n)) => u16::try_from(*n).ok().filter(|p| *p > 0),
                _ => None,
            },
            challenges: text("challenges"),
        })
    }
}

/// The certificate the server shows: `TLS_CERT` and `TLS_KEY` (two files),
/// then what the application says. `None`: the server speaks plain HTTP.
pub fn choose_tls(cert: Option<&str>, key: Option<&str>, setting: Option<&TlsSettings>) -> Result<Option<TlsSettings>, String> {
    let given = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    match (given(cert), given(key)) {
        (Some(cert), Some(key)) => Ok(Some(match setting {
            Some(s) => TlsSettings { cert, key, ..s.clone() },
            None => TlsSettings { cert, key, http2: true, http3: false, redirect: None, challenges: None },
        })),
        (None, None) => Ok(setting.cloned()),
        (Some(_), None) => Err(util::tr(
            "`TLS_CERT` is set without `TLS_KEY`: give both, the certificate and its private key (two PEM files)",
            "`TLS_CERT` est défini sans `TLS_KEY` : donnez les deux, le certificat et sa clé privée (deux fichiers PEM)",
        )),
        (None, Some(_)) => Err(util::tr(
            "`TLS_KEY` is set without `TLS_CERT`: give both, the certificate and its private key (two PEM files)",
            "`TLS_KEY` est défini sans `TLS_CERT` : donnez les deux, le certificat et sa clé privée (deux fichiers PEM)",
        )),
    }
}

/// The port to listen on: `--port`, then `PORT`, then the application's
/// `settings(app {port: N})`, then 3000.
pub fn choose_port(option: Option<u16>, env: Option<&str>, setting: Option<u16>) -> u16 {
    option.or_else(|| env.and_then(|p| p.trim().parse().ok())).or(setting).unwrap_or(3000)
}

/// Where the client's address is read when the application does not say:
/// from the connection, and behind Heroku's router (which sets `DYNO`)
/// from the address the router adds to `X-Forwarded-For`.
pub fn default_ip_source() -> IpSource {
    static HEROKU: OnceLock<bool> = OnceLock::new();
    if *HEROKU.get_or_init(|| std::env::var_os("DYNO").is_some_and(|d| !d.is_empty())) {
        IpSource::Forwarded
    } else {
        IpSource::Direct
    }
}

/// `client_ip` as the application wrote it (`settings` checked it).
fn ip_source(v: Option<&Value>) -> IpSource {
    match v {
        Some(Value::Symbol(s)) => match &*s.name() {
            "forwarded" | "heroku" => IpSource::Forwarded,
            "cloudflare" => IpSource::Header("cf-connecting-ip"),
            "fly" => IpSource::Header("fly-client-ip"),
            _ => IpSource::Direct,
        },
        // Kept for the life of the process: applications are loaded a few times, not per request.
        Some(Value::Text(name)) => IpSource::Header(Box::leak(name.to_ascii_lowercase().into_boxed_str())),
        _ => default_ip_source(),
    }
}

/// Reads the `.env` file of the application's folder into the environment:
/// `KEY=value` lines, `#` comments, an optional `export`, quotes. A variable
/// the environment already has keeps its value: what the host sets wins.
/// Called once, before any thread starts. Returns the names it set.
pub fn load_env_file(folder: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(folder.join(".env")) else { return Vec::new() };
    let mut set = Vec::new();
    for (name, value) in parse_env(&text) {
        if std::env::var_os(&name).is_none() {
            std::env::set_var(&name, value);
            set.push(name);
        }
    }
    set
}

/// The variables of a `.env` text, in order.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else { continue };
        let name = name.trim();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || name.as_bytes()[0].is_ascii_digit() {
            continue;
        }
        let value = value.trim();
        let value = if let Some(rest) = value.strip_prefix('"') {
            // Between double quotes: `\n`, `\"` and `\\` are read; what follows the closing quote is not.
            let mut text = String::new();
            let mut chars = rest.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some('t') => text.push('\t'),
                        Some(other) => text.push(other),
                        None => {}
                    },
                    c => text.push(c),
                }
            }
            text
        } else if let Some(rest) = value.strip_prefix('\'') {
            // Between single quotes: as written.
            rest.split('\'').next().unwrap_or("").to_string()
        } else {
            // Without quotes: up to a comment (` #`).
            value.split(" #").next().unwrap_or("").trim_end().to_string()
        };
        out.push((name.to_string(), value));
    }
    out
}

pub struct Runtime {
    driver: Driver,
    router: Router<Entry>,
    natives: Natives,
    statics: Statics,
    app_middlewares: Rc<[Value]>,
    /// The middlewares of the groups (`mount`), each with the prefix it
    /// guards: around what is below it and is not a route.
    scoped: Vec<(String, Value)>,
    /// What the shield found in the request being answered, for the
    /// function the application gave to be told (`on_event`).
    events: Vec<crate::natives::Event>,
    not_found: Option<Value>,
    on_error: Option<Value>,
    /// `on_error(app fn(req status message))`: it sees every error response,
    /// marked by [`respond::ERROR_MARK`]. Decided when the application loads.
    on_error_every: bool,
    cache: rustc_hash::FxHashMap<Box<[u8]>, Cached>,
    cache_enabled: bool,
    log: Vec<u8>,
    production: bool,
    /// Where the client's address is read.
    ip: IpSource,
    /// The route of the request being answered, when middlewares of `mw`
    /// were given to routes.
    route: Option<usize>,
    /// Whether a route answers `HEAD` itself: a `HEAD` request then never
    /// takes, nor leaves, a kept response of the `GET` route.
    head_routes: bool,
    pub name: String,
    pub settings: Settings,
    pub routes: Vec<(String, String)>,
    /// What each route of `routes` does, when something says it: the
    /// `summary` given by `describe`, the action of a `resource`, the pages
    /// of the accounts and of the admin panel, the routes Facile adds.
    pub route_docs: Vec<String>,
    /// The folders of static files the application serves: prefix, folder.
    pub assets: Vec<(String, PathBuf)>,
    /// The database of `facile test`, whatever the environment and the
    /// application say (see [`Runtime::force_database`]).
    forced_database: Option<String>,
    on_start: Vec<Value>,
    models: Vec<Value>,
    /// `migrations(app ...)`, in the order of their versions.
    migrations: Vec<crate::migrations::Migration>,
    /// `seed(app ...)`: run by `facile db:seed`.
    seeds: Vec<Value>,
    /// With `metrics(app)`: every request is counted, but those of this path.
    metrics: Option<Box<str>>,
    /// The response being written has its Content-Security-Policy already
    /// (see [`Natives::write_head`]): told to `finish`, which forgets it.
    own_policy: bool,
    /// The rooms of the application's sockets, when it has WebSocket routes.
    hub: Option<Arc<Hub>>,
    /// The socket whose handshake was just accepted: the engine takes it.
    accepted: Option<Accepted>,
    /// The `Alt-Svc` line of each response, when the server also speaks HTTP/3.
    alt_svc: Option<&'static [u8]>,
    /// The rest of the body of the response just written, read by the
    /// engine as the client takes it (a large file).
    tail: Option<Tail>,
    /// The bodies made over time by functions of the application
    /// (`stream`, `sse.stream`), stepped by this worker as their clients read.
    producers: Vec<Producing>,
}

/// A body made by a function of the application, while its client reads it.
struct Producing {
    feed: Arc<Feed>,
    producer: stream::Producer,
    /// When it may be stepped again.
    next: Instant,
}

/// A body made over time is stepped while less than this waits for its client.
const PRODUCED_LOW: usize = 64 * 1024;
/// In tests (`Runtime::respond`), the steps a body made over time is given at most.
const RESPOND_MAX_STEPS: usize = 10_000;

/// A runtime whose requests are counted (`metrics(app)`).
struct Counted(Runtime);

impl Service for Counted {
    fn handle(&mut self, req: &Request, out: &mut Vec<u8>) {
        self.0.handle_counted(req, out)
    }

    fn refused(&mut self, req: &Request, status: u16, out: &mut Vec<u8>) -> bool {
        self.0.refused(req, status, out)
    }

    fn after_turn(&mut self) {
        self.0.after_turn()
    }

    fn hub(&self) -> Option<Arc<Hub>> {
        self.0.hub.clone()
    }

    fn accepted(&mut self) -> Option<Accepted> {
        self.0.accepted.take()
    }

    fn tail(&mut self) -> Option<Tail> {
        self.0.tail.take()
    }

    fn wait(&self, most: std::time::Duration) -> std::time::Duration {
        self.0.wait(most)
    }

    fn socket(&mut self, socket: &mut Out<'_>, req: &Request, state: &mut dyn std::any::Any, event: Event<'_>) {
        self.0.socket_event(socket, req, state, event)
    }
}

/// Why an application could not be loaded (its messages were already shown).
#[derive(Debug)]
pub struct LoadError(pub String);

impl Runtime {
    /// Loads, checks and runs the application file. `quiet` keeps the
    /// messages of the checker for itself (the other workers: the first
    /// one already showed them).
    pub fn load(entry: &Path, quiet: bool) -> Result<Runtime, LoadError> {
        if quiet {
            rythme::io::capture();
        }
        let out = Self::load_inner(entry);
        if quiet {
            let _ = rythme::io::take_captured();
        }
        out
    }

    fn load_inner(entry: &Path) -> Result<Runtime, LoadError> {
        let folder = entry.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).map(Path::to_path_buf);
        ROOT.with(|r| *r.borrow_mut() = folder.map(|f| f.canonicalize().unwrap_or(f)));
        let mut driver = Driver::new();
        crate::host::install(&mut driver.interp);
        rythme::tasks::on_worker_start(prepare_task_thread);
        let Some(module) = driver.load_file(entry) else {
            return Err(LoadError(util::tr("the application has errors", "l'application a des erreurs")));
        };
        // What Rythme cannot know about Facile's functions (see `crate::review`).
        if crate::review::application(&mut driver, &module) > 0 {
            return Err(LoadError(util::tr("the application has errors", "l'application a des erreurs")));
        }
        let value = match driver.execute(&module, Mode::Run) {
            Ok(Some(v)) => v,
            Ok(None) => return Err(LoadError(ends_with_app())),
            Err(_) => {
                return Err(LoadError(util::tr("the application stopped with an error", "l'application s'est arrêtée sur une erreur")))
            }
        };
        if field(&value, "facile").and_then(name_of).as_deref() != Some("app") {
            return Err(LoadError(ends_with_app()));
        }
        // The migrations: those written in the application, and those of the folders it names.
        let migrations = migration_values(&mut driver, &value, entry)?;
        Self::assemble(driver, &value, entry, migrations)
    }

    /// The application `value` (made in the interpreter of the caller) as a
    /// runtime, for the tests written in Rythme (see [`crate::testing`]):
    /// its own interpreter is empty, and each use of the runtime goes through
    /// [`Runtime::with_interp`] with the interpreter that made the value.
    /// `migrations` are those of the application, the files of its folders read.
    pub fn of_value(value: &Value, entry: &Path, migrations: Vec<Value>) -> Result<Runtime, LoadError> {
        if field(value, "facile").and_then(name_of).as_deref() != Some("app") {
            return Err(LoadError(util::tr(
                "this is not an application: give the value made by `app(\"name\")` and the functions that follow it",
                "ce n'est pas une application : donnez la valeur faite par `app(\"nom\")` et les fonctions qui la suivent",
            )));
        }
        Self::assemble(Driver::new(), value, entry, migrations)
    }

    /// Runs `f` with `it` as the interpreter of this runtime: the one whose
    /// functions the application holds. They change places for the time of
    /// the call, so that nothing is shared.
    pub fn with_interp<T>(&mut self, it: &mut rythme::interp::Interp, f: impl FnOnce(&mut Runtime) -> T) -> T {
        std::mem::swap(it, &mut self.driver.interp);
        let out = f(self);
        std::mem::swap(it, &mut self.driver.interp);
        out
    }

    /// What `value` (an application) becomes for a worker: its routes, its
    /// middlewares, its settings. `driver` holds the interpreter its functions run in.
    fn assemble(driver: Driver, value: &Value, entry: &Path, migrations: Vec<Value>) -> Result<Runtime, LoadError> {
        let production = production();
        let list = |k: &str| -> Vec<Value> {
            match field(value, k) {
                Some(Value::List(l)) => l.iter().cloned().collect(),
                _ => Vec::new(),
            }
        };
        let app_middlewares: Rc<[Value]> = list("middlewares").into();
        let scoped: Vec<(String, Value)> =
            list("scoped").iter().filter_map(|g| Some((field(g, "scope")?.display(), field(g, "middleware")?.clone()))).collect();
        // The same on every worker of this application, and only on them.
        let seed = entry.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
        let mut router = Router::default();
        let mut routes = Vec::new();
        let mut route_docs = Vec::new();
        let mut route_natives: Vec<(usize, Vec<Value>)> = Vec::new();
        let mut head_routes = false;
        let mut hub: Option<Arc<Hub>> = None;
        // Each method and path once: where each one was written, to tell both places.
        let mut written: HashMap<(String, String), String> = HashMap::new();
        for r in list("routes") {
            let mut method = field(&r, "method").and_then(name_of).unwrap_or_else(|| "get".into()).to_ascii_uppercase();
            let path = field(&r, "path").map(|p| p.display()).unwrap_or_default();
            let pattern = Pattern::parse(&path).map_err(LoadError)?;
            let at = field(&r, "at").map(|a| a.display()).unwrap_or_else(|| "?".into());
            if let Some(first) = written.insert((method.clone(), pattern.shape()), at.clone()) {
                return Err(LoadError(twice(&method, &path, &first, &at)));
            }
            let handler = match field(&r, "handler") {
                Some(Value::Record(h)) if h.get("resource").is_some() => Handler::Resource {
                    model: h.get("resource").cloned().unwrap_or(Value::Unit),
                    action: h.get("action").and_then(name_of).unwrap_or_default(),
                },
                Some(Value::Record(h)) if h.get("events").is_some() => Handler::Events(Rc::new(stream::Route {
                    handler: h.get("events").cloned().unwrap_or(Value::Unit),
                    options: stream::Options::read(h.get("options")).map_err(LoadError)?,
                    open: stream::route_counter(seed, router.routes().len()),
                })),
                Some(Value::Record(h)) if h.get("socket").is_some() => {
                    // The rooms and the counters are those of the application: its workers share them.
                    let hub = hub.get_or_insert_with(|| Hub::of(seed));
                    Handler::Socket(Rc::new(ws::Route {
                        handler: h.get("socket").cloned().unwrap_or(Value::Unit),
                        options: ws::Options::read(h.get("options")).map_err(LoadError)?,
                        open: hub.route(router.routes().len()),
                    }))
                }
                Some(f) => Handler::Func(f.clone()),
                None => continue,
            };
            let mut mws: Vec<Value> = app_middlewares.to_vec();
            if let Some(Value::List(l)) = field(&r, "middlewares") {
                mws.extend(l.iter().cloned());
            }
            if let Some(Value::List(l)) = field(&r, "natives") {
                if !l.is_empty() {
                    route_natives.push((router.routes().len(), l.iter().cloned().collect()));
                }
            }
            head_routes |= method == "HEAD" || method == "ANY";
            route_docs.push(route_doc(&r));
            router.add(&method, pattern, Entry { handler, middlewares: mws.into() });
            if matches!(router.routes().last().map(|r| &r.target.handler), Some(Handler::Socket(_))) {
                // A handshake is a `GET`; the list of routes says what it opens.
                method = "WS".to_string();
            }
            if matches!(router.routes().last().map(|r| &r.target.handler), Some(Handler::Events(_))) {
                method = "SSE".to_string();
            }
            routes.push((method, path));
        }
        ws::set_hub(hub.clone());
        stream::set_events(stream::Events::of(seed));
        // What `health`, `metrics`, `api_docs` and `pwa` serve, and what pages read.
        let operations = crate::ops::prepare(value).map_err(LoadError)?;
        for (path, handler) in &operations.routes {
            let pattern = Pattern::parse(path).map_err(LoadError)?;
            // A route of the application at the same path answers first.
            if !routes.iter().any(|(m, p)| m == "GET" && p == path) {
                routes.push(("GET".to_string(), path.clone()));
                route_docs.push(crate::ops::summary(handler).to_string());
            }
            router.add("GET", pattern, Entry { handler: Handler::Func(Value::Builtin(handler)), middlewares: app_middlewares.clone() });
        }
        let mut natives = Natives::from_values(&list("natives"), &route_natives, production, seed);
        let mut statics = Statics::new(!production);
        let mut assets = Vec::new();
        for a in list("assets") {
            let prefix = field(&a, "prefix").map(|p| p.display()).unwrap_or_default();
            let folder = field(&a, "folder").map(|p| p.display()).unwrap_or_default();
            statics.mount(&prefix, resolve(&folder));
            assets.push((prefix, resolve(&folder)));
        }
        let s = field(value, "settings").cloned().unwrap_or(Value::Unit);
        let int = |k: &str| match field(&s, k) {
            Some(Value::Int(n)) if *n > 0 => Some(*n as usize),
            _ => None,
        };
        let settings = Settings {
            cache: !matches!(field(&s, "cache"), Some(Value::Bool(false))),
            workers: int("workers"),
            body_limit: int("body_limit"),
            database: field(&s, "database").map(|d| d.display()),
            lang: field(&s, "lang").map(|d| d.display()),
            port: match field(&s, "port") {
                Some(Value::Int(n)) => u16::try_from(*n).ok().filter(|p| *p > 0),
                _ => None,
            },
            quiet: matches!(field(&s, "quiet"), Some(Value::Bool(true))),
            client_ip: ip_source(field(&s, "client_ip")),
            tls: TlsSettings::read(field(&s, "tls")),
        };
        natives.ip = settings.client_ip;
        // Sessions and accounts: what the application asked, read now; the
        // keys are looked for when a session is first used, or at the start.
        crate::session::configure(&s);
        crate::auth::prepare(value, seed, production).map_err(LoadError)?;
        // The admin panel: its models and who gets in.
        crate::admin::prepare(value).map_err(LoadError)?;
        // The templates of `templates/`, compiled now: a mistake stops the loading.
        let root = entry.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new("."));
        crate::templates::prepare(root).map_err(LoadError)?;
        if settings.quiet {
            natives.logger = false;
        }
        let callable = |k: &str| field(value, k).filter(|f| f.is_callable()).cloned();
        let migrations = crate::migrations::read(&migrations).map_err(LoadError)?;
        let on_error_every = callable("on_error").as_ref().and_then(crate::host::app::arity) == Some(3);
        // The worker that loads the application answers its requests: its errors are marked, or not.
        respond::mark_errors(on_error_every);
        Ok(Runtime {
            name: field(value, "name").map(|n| n.display()).unwrap_or_default(),
            not_found: callable("not_found"),
            on_error: callable("on_error"),
            on_error_every,
            on_start: list("on_start"),
            models: list("models"),
            migrations,
            seeds: list("seeds"),
            metrics: operations.metrics.clone(),
            own_policy: false,
            hub,
            accepted: None,
            alt_svc: ALT_SVC.get().map(|line| &**line),
            tail: None,
            producers: Vec::new(),
            cache_enabled: settings.cache,
            ip: settings.client_ip,
            route: None,
            head_routes,
            settings,
            driver,
            router,
            natives,
            statics,
            app_middlewares,
            scoped,
            events: Vec::new(),
            cache: Default::default(),
            log: Vec::new(),
            production,
            routes,
            route_docs,
            assets,
            forced_database: None,
        })
    }

    /// The address of the database: `NUAGE_URL` (a Nuage DB server, or a
    /// folder), then `DATABASE_URL`, then what the application says
    /// (`database(app ...)`, `nuage(app ...)`), then the memory.
    pub fn database_url(&self) -> String {
        if let Some(url) = &self.forced_database {
            return url.clone();
        }
        let var = |k: &str| std::env::var(k).ok().map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        var("NUAGE_URL")
            .map(|u| crate::orm::nuage::address_of(&u))
            .or_else(|| var("DATABASE_URL"))
            .or_else(|| self.settings.database.clone())
            .unwrap_or_else(|| "memory://".to_string())
    }

    /// Makes `url` the database of this runtime, whatever `NUAGE_URL`,
    /// `DATABASE_URL` and the application say: `facile test` runs every
    /// application in memory, never on the data of the project.
    pub fn force_database(&mut self, url: &str) {
        self.forced_database = Some(url.to_string());
    }

    /// Forgets the responses kept by the cache of pure responses, and the
    /// lines waiting to be printed: a test starts from nothing.
    pub fn forget(&mut self) {
        self.cache.clear();
        self.log.clear();
    }

    /// Forgets the lines waiting to be printed (the request log): the tests print their own.
    pub fn forget_log(&mut self) {
        self.log.clear();
    }

    /// The versions of the migrations of the application, in order.
    pub fn migration_versions(&self) -> Vec<i64> {
        self.migrations.iter().map(|m| m.version).collect()
    }

    /// The database as the startup line shows it: its kind, and for Nuage DB
    /// where it is. Never an address with a password or a token.
    pub fn database_name(&self) -> String {
        let url = self.database_url();
        match url.split_once(':').map(|(s, _)| s).unwrap_or("memory") {
            "nuage" | "http" | "https" => crate::orm::nuage::describe(&url),
            "" => "memory".to_string(),
            "postgresql" => "postgres".to_string(),
            "mariadb" => "mysql".to_string(),
            "rediss" => "redis".to_string(),
            "mongodb+srv" => "mongodb".to_string(),
            scheme => scheme.to_string(),
        }
    }

    /// Opens the database; with `first` (once for the whole server, before
    /// the workers), runs the migrations that have not run yet, creates or
    /// completes the tables of the models, then runs `on_start`.
    pub fn start(&mut self, first: bool) -> Result<(), String> {
        crate::orm::open(&self.database_url())?;
        self.start_opened(first)
    }

    /// What `start` does once the database of this thread is open: the
    /// tests of `facile test` open one per test, and start on it every
    /// application the test asks.
    pub fn start_opened(&mut self, first: bool) -> Result<(), String> {
        // The models of this application: the references between them are kept true.
        let tables = self.models.iter().filter_map(|m| field(m, "table").map(|t| t.display())).collect();
        crate::orm::model::set_live(tables);
        if first {
            self.migrate()?;
        }
        // The accounts: their keys on every worker, their table once.
        crate::auth::start(first)?;
        crate::admin::start(first, self.production);
        if first {
            for f in self.on_start.clone() {
                let returned = self.driver.interp.call(f, vec![], Span::default()).map_err(|d| d.render(false))?;
                // `Err(...)` stops the start, as an error does: the server does not serve.
                if util::variant_name(&returned).as_deref() == Some("Err") {
                    let why = match util::payload(&returned) {
                        Value::Text(t) => t.to_string(),
                        other => other.repr(),
                    };
                    return Err(util::tr(
                        &format!("`on_start` returned `Err`: {why}. The server does not start: fix the cause, or return `Ok(...)`"),
                        &format!(
                            "`on_start` a renvoyé `Err` : {why}. Le serveur ne démarre pas : corrigez la cause, ou renvoyez `Ok(...)`"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Runs the migrations that have not run yet, in order, then creates
    /// or completes the tables of the models and of the accounts (a
    /// migration that needs a table or a new column makes it itself, with
    /// the model as a step). Gives the migrations it ran. The database must
    /// be open (`start(false)`).
    pub fn migrate(&mut self) -> Result<Vec<crate::migrations::Status>, String> {
        let list = self.migrations.clone();
        let ran = crate::migrations::run(&mut self.driver.interp, &list)?;
        crate::orm::migrate(&self.models)?;
        crate::auth::migrate()?;
        Ok(ran)
    }

    /// Each migration, and whether it ran on the open database.
    pub fn migration_status(&mut self) -> Result<Vec<crate::migrations::Status>, String> {
        crate::migrations::status(&self.migrations)
    }

    /// Runs the functions given to `seed(app ...)`; how many.
    pub fn seed(&mut self) -> Result<usize, String> {
        let seeds = self.seeds.clone();
        crate::migrations::seed(&mut self.driver.interp, &seeds)
    }

    /// The lines waiting to be printed (the request log, the refusals a
    /// shield was asked to show), taken instead of printed: for tests.
    pub fn take_log(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.log)).into_owned()
    }

    /// Answers one request with an already parsed body (tests and tools).
    pub fn respond(&mut self, req: &Request) -> Vec<u8> {
        // Several applications may answer on this thread (the tests).
        respond::mark_errors(self.on_error_every);
        let mut out = Vec::new();
        if self.metrics.is_some() {
            self.handle_counted(req, &mut out);
        } else {
            self.handle(req, &mut out);
        }
        // The rest of a body the engine would read as the client takes it:
        // here, all of it; a body made by a function, step after step (its
        // `every` aside); the events a route of `on_sse` gave when it opened.
        if let Some(mut tail) = self.tail.take() {
            let mut steps = 0;
            loop {
                match tail.fill(&mut out, crate::server::TAIL_CHUNK) {
                    crate::server::Fill::More => {}
                    crate::server::Fill::Wait => {
                        let mine = tail.as_feed().and_then(|f| self.producers.iter().position(|p| Arc::ptr_eq(&p.feed, f)));
                        match mine {
                            Some(i) if steps < RESPOND_MAX_STEPS => {
                                steps += 1;
                                self.step(i);
                            }
                            _ => break,
                        }
                    }
                    crate::server::Fill::End | crate::server::Fill::Broken => break,
                }
            }
            if let Some(feed) = tail.as_feed() {
                self.producers.retain(|p| !Arc::ptr_eq(&p.feed, feed));
            }
        }
        out
    }

    /// What the engine runs for this application: the runtime itself, or,
    /// when the application asked for metrics, the runtime behind the
    /// counters. Decided here, once: an application without `metrics`
    /// answers its requests exactly as before.
    pub fn into_service(self) -> Box<dyn Service> {
        if self.metrics.is_some() {
            Box::new(Counted(self))
        } else {
            Box::new(self)
        }
    }

    /// Answers `req` and counts it (but the requests that read the metrics).
    fn handle_counted(&mut self, req: &Request, out: &mut Vec<u8>) {
        if self.metrics.as_deref() == Some(req.path()) {
            return self.handle(req, out);
        }
        let (request, at) = (crate::ops::Counted::start(), out.len());
        self.handle(req, out);
        request.end(crate::ops::status_written(&out[at..]));
    }

    fn write(&mut self, req: &Request, resp: &Response, started: Option<Instant>, out: &mut Vec<u8>) {
        if let http::Body::File(file) = &resp.body {
            let file = file.clone();
            return self.write_file(req, resp, &file, started, out);
        }
        if let http::Body::Stream(spec) = &resp.body {
            let spec = spec.clone();
            return self.first_step(req, resp, &spec, started, out);
        }
        if self.natives.etag && resp.status == 200 && matches!(req.method(), "GET" | "HEAD") {
            if let Some(tag) = etag_of(resp) {
                if not_modified(req, &tag) {
                    let unchanged = Response { status: 304, headers: resp.headers.clone(), body: http::Body::Empty };
                    self.own_policy = self.natives.write_head(req.path(), self.route, &unchanged, out);
                    write_etag(resp, &tag, out);
                    return self.finish(req, 304, &[], None, started, out);
                }
                self.own_policy = self.natives.write_head(req.path(), self.route, resp, out);
                write_etag(resp, &tag, out);
                return self.write_body(req, resp, started, out);
            }
        }
        self.own_policy = self.natives.write_head(req.path(), self.route, resp, out);
        self.write_body(req, resp, started, out)
    }

    /// The rest of a response whose head is written: compressed when the
    /// application and the client both want it.
    fn write_body(&mut self, req: &Request, resp: &Response, started: Option<Instant>, out: &mut Vec<u8>) {
        let ct = resp.header("content-type").unwrap_or("");
        let coding =
            if self.natives.compress && resp.body.len() > 1024 && http::compressible(ct) && resp.header("content-encoding").is_none() {
                req.coding(true, true)
            } else {
                Coding::Identity
            };
        let encoded = match coding {
            Coding::Br => Some(http::brotli(resp.body.as_slice(), 4)),
            Coding::Gzip => Some(http::gzip(resp.body.as_slice())),
            Coding::Identity => None,
        };
        self.finish(req, resp.status, resp.body.as_slice(), encoded.as_deref().map(|e| (coding, e)), started, out);
    }

    /// Ends a response whose head is written: the headers that depend on the
    /// request, then the body.
    fn finish(
        &mut self,
        req: &Request,
        status: u16,
        body: &[u8],
        encoded: Option<(Coding, &[u8])>,
        started: Option<Instant>,
        out: &mut Vec<u8>,
    ) {
        let (coding, sent) = encoded.unwrap_or((Coding::Identity, body));
        self.end_head(req, status, coding, Some(sent.len() as u64), started, out);
        if req.method() != "HEAD" && status != 204 && status != 304 {
            out.extend_from_slice(sent);
        }
    }

    /// Ends the head of a response: the headers that depend on the request,
    /// the length of its body (`len` bytes, in its coding; `None`: made over
    /// time, the engine says how it ends), the empty line.
    fn end_head(&mut self, req: &Request, status: u16, coding: Coding, len: Option<u64>, started: Option<Instant>, out: &mut Vec<u8>) {
        let own_policy = std::mem::take(&mut self.own_policy);
        self.natives.dynamic_headers(req, self.route, own_policy, out);
        match coding {
            Coding::Gzip => out.extend_from_slice(b"content-encoding: gzip\r\nvary: accept-encoding\r\n"),
            Coding::Br => out.extend_from_slice(b"content-encoding: br\r\nvary: accept-encoding\r\n"),
            Coding::Identity => {}
        }
        if self.natives.request_id {
            let id = req
                .header("x-request-id")
                .filter(|i| i.len() <= 64 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
            out.extend_from_slice(b"x-request-id: ");
            match id {
                Some(i) => out.extend_from_slice(i.as_bytes()),
                // The id a refusal already told, or a new one.
                None => out.extend_from_slice(&self.natives.issued_id().unwrap_or_else(new_id)),
            }
            out.extend_from_slice(b"\r\n");
        }
        if let (true, Some(t)) = (self.natives.timing, started) {
            out.extend_from_slice(format!("server-timing: app;dur={:.3}\r\n", t.elapsed().as_secs_f64() * 1000.0).as_bytes());
        }
        if let Some(line) = self.alt_svc {
            out.extend_from_slice(line);
        }
        http::write_date(out);
        if !req.keep_alive || (req.http10 && len.is_none()) {
            out.extend_from_slice(b"connection: close\r\n");
        } else if req.http10 {
            out.extend_from_slice(b"connection: keep-alive\r\n");
        }
        if let (true, Some(len)) = (status != 204 && status != 304 && !(100..200).contains(&status), len) {
            http::write_length(len as usize, out);
        }
        out.extend_from_slice(b"\r\n");
        if let (true, Some(t)) = (self.natives.logger, started) {
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(self.log, "{} {} {} {:.2}ms", req.method(), req.target(), status, ms);
        }
    }

    fn serve_asset(&mut self, req: &Request, asset: &Asset, started: Option<Instant>, out: &mut Vec<u8>) {
        if req.header("if-none-match").is_some_and(|t| t.split(',').any(|x| x.trim() == asset.etag))
            || http::unmodified_since(req, asset.modified)
        {
            let mut r = Response::empty(304);
            r.set_header("etag", asset.etag.clone());
            r.set_header("cache-control", asset.cache_control);
            r.write_head(out);
            self.finish(req, 304, &[], None, started, out);
            return;
        }
        // An HTML file whose policy names its scripts is sent whole (its head is written once).
        let with_policy = asset.policy.is_some() && self.natives.has_policy();
        let part = if with_policy { Ranged::Whole } else { wanted_part(req, asset.len(), &asset.etag, asset.modified) };
        let (status, first, len) = match part {
            Ranged::Whole => (200, 0, asset.len()),
            Ranged::Part(a, b) => (206, a, b - a + 1),
            Ranged::Unsatisfiable => {
                for part in ["HTTP/1.1 416 Range Not Satisfiable\r\ncontent-range: bytes */", &asset.len().to_string(), "\r\n"] {
                    out.extend_from_slice(part.as_bytes());
                }
                out.extend_from_slice(self.natives.static_headers());
                return self.finish(req, 416, &[], None, started, out);
            }
        };
        // A large file, or its compressed version beside it, is opened before
        // its head is written: one that is gone is not found.
        let sidecar = if status == 200 { asset.sidecar(req) } else { None };
        let (disk, coding) = match (&sidecar, &asset.file) {
            (Some((coding, side)), _) => (Some(side.clone()), *coding),
            (None, Some(f)) => (Some(f.clone()), Coding::Identity),
            (None, None) => (None, Coding::Identity),
        };
        let opened = match &disk {
            Some(f) if req.method() != "HEAD" => match open_at(f, first) {
                Some(file) => Some(file),
                None => return self.answer(req, &respond::error_response(404, "file not found", "fichier introuvable"), started, out),
            },
            _ => None,
        };
        if with_policy {
            // An HTML file with a script of its own: the policy allows it, by its hash.
            self.asset_head_with_policy(req, asset, out);
        } else {
            // What `write_head` writes for these headers, without making the response.
            let status_line =
                if status == 206 { "HTTP/1.1 206 Partial Content\r\ncontent-type: " } else { "HTTP/1.1 200 OK\r\ncontent-type: " };
            for part in [
                status_line,
                asset.content_type,
                "\r\netag: ",
                &asset.etag,
                "\r\ncache-control: ",
                asset.cache_control,
                "\r\naccept-ranges: bytes\r\n",
            ] {
                out.extend_from_slice(part.as_bytes());
            }
            if let Some(date) = &asset.last_modified {
                out.extend_from_slice(b"last-modified: ");
                out.extend_from_slice(date.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            if status == 206 {
                out.extend_from_slice(format!("content-range: bytes {first}-{}/{}\r\n", first + len - 1, asset.len()).as_bytes());
            }
            out.extend_from_slice(self.natives.static_headers());
        }
        if let Some(disk) = &disk {
            let len = if coding == Coding::Identity { len } else { disk.len };
            return self.end_with_file(req, status, coding, opened, len, started, out);
        }
        let body = asset.body.clone();
        if status == 206 {
            return self.finish(req, 206, &body[first as usize..(first + len) as usize], None, started, out);
        }
        let encoded = asset.encoded(req);
        self.finish(req, 200, &body, encoded.as_ref().map(|(c, b)| (*c, &b[..])), started, out);
    }

    /// Ends the head of a response whose body is `len` bytes of an opened
    /// file: the engine reads them as the client takes them.
    #[allow(clippy::too_many_arguments)]
    fn end_with_file(
        &mut self,
        req: &Request,
        status: u16,
        coding: Coding,
        file: Option<std::fs::File>,
        len: u64,
        started: Option<Instant>,
        out: &mut Vec<u8>,
    ) {
        self.end_head(req, status, coding, Some(len), started, out);
        if let (Some(file), true) = (file, req.method() != "HEAD") {
            self.tail = Some(Tail::file(file, len));
        }
    }

    /// Writes a response whose body a function of the application makes
    /// over time (`stream`, `sse.stream`), once its first step went well:
    /// the engine sends each piece as it comes, the worker steps the
    /// function as the client takes them.
    fn first_step(&mut self, req: &Request, resp: &Response, spec: &Value, started: Option<Instant>, out: &mut Vec<u8>) {
        let Some(producer) = stream::Producer::of(spec) else {
            let r = self.failure(req, "a response of `stream` lost what makes it");
            return self.write(req, &r, started, out);
        };
        if req.method() == "HEAD" {
            let head = Response { status: resp.status, headers: resp.headers.clone(), body: http::Body::Empty };
            self.own_policy = self.natives.write_head(req.path(), self.route, &head, out);
            return self.end_head(req, head.status, Coding::Identity, None, started, out);
        }
        let feed = Feed::new(producer.keep_alive, None);
        self.producers.push(Producing { feed: feed.clone(), producer, next: Instant::now() });
        let i = self.producers.len() - 1;
        if let Err(message) = self.try_step(i) {
            self.producers.pop();
            let r = self.failure(req, &message);
            return self.write(req, &r, started, out);
        }
        let head = Response { status: resp.status, headers: resp.headers.clone(), body: http::Body::Empty };
        self.own_policy = self.natives.write_head(req.path(), self.route, &head, out);
        self.end_head(req, head.status, Coding::Identity, None, started, out);
        self.tail = Some(Tail::feed(feed));
    }

    /// Steps the bodies made over time whose clients took what came before,
    /// when their time has come; forgets those whose clients left.
    fn produce(&mut self) {
        let now = Instant::now();
        let mut i = 0;
        while i < self.producers.len() {
            let p = &self.producers[i];
            // Only this worker holds it: its client left.
            if Arc::strong_count(&p.feed) == 1 || p.feed.is_over() {
                self.producers.swap_remove(i);
                continue;
            }
            if p.feed.waiting() < PRODUCED_LOW && p.next <= now && !self.step(i) {
                self.producers.swap_remove(i);
                continue;
            }
            i += 1;
        }
    }

    /// One step of the body made over time numbered `i`: false when it
    /// ended (a step that fails ends it, and says why).
    fn step(&mut self, i: usize) -> bool {
        self.try_step(i).unwrap_or_else(|message| {
            eprintln!("facile: {}", tr_stream_failed(&message));
            self.producers[i].feed.close();
            false
        })
    }

    /// One step: `Ok(false)` when the body ended, `Err` when the step failed.
    fn try_step(&mut self, i: usize) -> Result<bool, String> {
        let (step, state) = (self.producers[i].producer.step.clone(), self.producers[i].producer.state.clone());
        let returned = self.driver.interp.call(step, vec![state], Span::default());
        let p = &mut self.producers[i];
        let read = match returned {
            Ok(v) => p.producer.read(&v)?,
            Err(d) => return Err(d.render(false)),
        };
        Ok(match read {
            Some((piece, next)) => {
                p.producer.state = next;
                p.next = Instant::now() + p.producer.every;
                p.feed.push(&piece)
            }
            None => {
                p.feed.close();
                false
            }
        })
    }

    /// Opens a route of Server-Sent Events: its middlewares and its handler
    /// say what the client gets first, and which rooms it is in; the
    /// connection then stays open for what the rooms publish.
    #[allow(clippy::too_many_arguments)]
    fn open_events(
        &mut self,
        req: &Request,
        route: &Rc<stream::Route>,
        mws: &Rc<[Value]>,
        rv: Value,
        started: Option<Instant>,
        out: &mut Vec<u8>,
    ) {
        // The middlewares written in Rythme: one that answers without `next` refuses the client.
        let rv = if mws.is_empty() {
            rv
        } else {
            ws::forget_welcomed();
            let (it, ip) = (&mut self.driver.interp, self.ip);
            let welcome = Value::Builtin(&ws::WELCOME);
            let answered = request::with_request(req, ip, || chain::run(it, mws, &welcome, 0, rv, Span::default()));
            let refusal = match answered {
                Ok(v) => respond::from_value(&v),
                Err(d) => self.failure(req, &d.render(false)),
            };
            match ws::welcomed() {
                Some(rv) if refusal.status == 101 => rv,
                _ => return self.answer(req, &refusal, started, out),
            }
        };
        let (it, ip) = (&mut self.driver.interp, self.ip);
        let handler = route.handler.clone();
        let returned = request::with_request(req, ip, || it.call(handler, vec![rv], Span::default()));
        let actions = match returned {
            Ok(Value::List(actions)) => actions,
            // A response: what refuses the client (or anything else the handler answers instead).
            Ok(v) => {
                let r = respond::from_value(&v);
                return self.answer(req, &r, started, out);
            }
            Err(d) => {
                let r = self.failure(req, &d.render(false));
                return self.answer(req, &r, started, out);
            }
        };
        let Some(feed) = route.feed() else {
            let mut r = respond::error_response(
                503,
                "too many clients are connected: try again later",
                "trop de clients sont connectés : réessayez plus tard",
            );
            r.set_header("retry-after", "5");
            return self.answer(req, &r, started, out);
        };
        if let Err(message) = stream::perform(actions.as_slice(), &feed) {
            let r = self.failure(req, &message);
            return self.answer(req, &r, started, out);
        }
        let mut head = Response::empty(200);
        head.headers.push(("content-type".into(), "text/event-stream".into()));
        head.headers.push(("cache-control".into(), "no-cache".into()));
        // Proxies that hold bodies back (Nginx) let these go at once.
        head.headers.push(("x-accel-buffering".into(), "no".into()));
        self.natives.after(req, self.route, &head);
        self.own_policy = self.natives.write_head(req.path(), self.route, &head, out);
        self.end_head(req, 200, Coding::Identity, None, started, out);
        if req.method() != "HEAD" {
            self.tail = Some(Tail::feed(feed));
        }
    }

    /// Writes a response whose body is a file of the disk (`send_file`): a
    /// small one is read and sent as any body; a large one, or a part of a
    /// file (`Range`), is read by the engine as the client takes it.
    fn write_file(&mut self, req: &Request, resp: &Response, file: &FileBody, started: Option<Instant>, out: &mut Vec<u8>) {
        let mut resp = Response { status: resp.status, headers: resp.headers.clone(), body: http::Body::Empty };
        let (mut first, mut len) = (0, file.len);
        if resp.status == 200 && matches!(req.method(), "GET" | "HEAD") {
            let etag = resp.header("etag").map_or_else(|| file.etag(), str::to_string);
            if not_modified(req, &etag) || http::unmodified_since(req, file.modified) {
                let unchanged = Response { status: 304, headers: resp.headers, body: http::Body::Empty };
                self.own_policy = self.natives.write_head(req.path(), self.route, &unchanged, out);
                return self.finish(req, 304, &[], None, started, out);
            }
            match wanted_part(req, file.len, &etag, file.modified) {
                Ranged::Whole => {}
                Ranged::Part(a, b) => {
                    resp.status = 206;
                    resp.set_header("content-range", format!("bytes {a}-{b}/{}", file.len));
                    (first, len) = (a, b - a + 1);
                }
                Ranged::Unsatisfiable => {
                    let mut refused = Response::empty(416);
                    refused.set_header("content-range", format!("bytes */{}", file.len));
                    self.own_policy = self.natives.write_head(req.path(), self.route, &refused, out);
                    return self.finish(req, 416, &[], None, started, out);
                }
            }
        }
        if resp.status != 206 && crate::statics::in_memory(file.len, resp.header("content-type").unwrap_or("")) {
            // As any body: compressed, tagged by the middlewares that do it.
            return match std::fs::read(&file.path) {
                Ok(bytes) => {
                    resp.body = http::Body::Bytes(bytes);
                    self.write(req, &resp, started, out)
                }
                Err(_) => self.write(req, &respond::error_response(404, "file not found", "fichier introuvable"), started, out),
            };
        }
        let opened = if req.method() == "HEAD" { None } else { open_at(file, first) };
        if opened.is_none() && req.method() != "HEAD" {
            return self.write(req, &respond::error_response(404, "file not found", "fichier introuvable"), started, out);
        }
        self.own_policy = self.natives.write_head(req.path(), self.route, &resp, out);
        self.end_with_file(req, resp.status, Coding::Identity, opened, len, started, out);
    }

    /// The head of a static HTML file whose policy names its own scripts:
    /// written once for the file, as long as the policy depends on the path alone.
    fn asset_head_with_policy(&mut self, req: &Request, asset: &Asset, out: &mut Vec<u8>) {
        let head = |natives: &Natives, route: Option<usize>| {
            let mut r = Response::empty(200);
            r.headers.push(("content-type".into(), asset.content_type.into()));
            r.headers.push(("etag".into(), asset.etag.clone().into()));
            r.headers.push(("cache-control".into(), asset.cache_control.into()));
            r.headers.push((crate::csp::ADD.into(), asset.policy.as_deref().unwrap_or("").to_string().into()));
            let mut head = Vec::with_capacity(1024);
            natives.write_head(req.path(), route, &r, &mut head);
            head
        };
        if self.natives.by_route {
            out.extend_from_slice(&head(&self.natives, self.route));
        } else {
            out.extend_from_slice(asset.head.get_or_init(|| head(&self.natives, None).into_boxed_slice()));
        }
        self.own_policy = true;
    }

    /// The middlewares written in Rythme that see what is not a route at
    /// this path (a static file, a path without a route): those of the
    /// application, then those of the groups whose prefix holds the path.
    fn outside_chain(&self, path: &str) -> Rc<[Value]> {
        if self.scoped.is_empty() {
            return self.app_middlewares.clone();
        }
        let below = self.scoped.iter().filter(|(scope, _)| crate::natives::under(path, scope)).map(|(_, m)| m.clone());
        self.app_middlewares.iter().cloned().chain(below).collect()
    }

    /// Serves a static file through the middlewares of the application:
    /// the file as it is (with the headers they add) when they let it
    /// through, their answer otherwise.
    fn serve_asset_through(
        &mut self,
        req: &Request,
        path: &str,
        asset: &Rc<Asset>,
        mws: &Rc<[Value]>,
        started: Option<Instant>,
        out: &mut Vec<u8>,
    ) {
        let rv = request::request_value(req, path, util::record(vec![]));
        respond::serving(Some(asset.clone()));
        let (it, ip) = (&mut self.driver.interp, self.ip);
        let end = Value::Builtin(&respond::SERVE_ASSET);
        let returned = request::with_request(req, ip, || chain::run(it, mws, &end, 0, rv, Span::default()));
        // Read while the file is the one being served: its content is not copied.
        let answered = returned.map(|v| (respond::is_served_file(&v), respond::from_value(&v)));
        respond::serving(None);
        let (resp, file) = match answered {
            Ok((file, resp)) => {
                // Left as it was to be sent: the file itself, with the headers they added.
                let file = file && resp.status == 200;
                (resp, file)
            }
            Err(d) => (self.failure(req, &d.render(false)), false),
        };
        if !file {
            return self.answer(req, &resp, started, out);
        }
        if req.header("if-none-match").is_some_and(|t| t.split(',').any(|x| x.trim() == asset.etag))
            || http::unmodified_since(req, asset.modified)
        {
            let unchanged = Response { status: 304, headers: resp.headers.clone(), body: http::Body::Empty };
            self.own_policy = self.natives.write_head(path, self.route, &unchanged, out);
            return self.finish(req, 304, &[], None, started, out);
        }
        let mut resp = Response { status: resp.status, headers: resp.headers, body: http::Body::Empty };
        let (first, len) = match wanted_part(req, asset.len(), &asset.etag, asset.modified) {
            Ranged::Whole => (0, asset.len()),
            Ranged::Part(a, b) => {
                resp.status = 206;
                resp.set_header("content-range", format!("bytes {a}-{b}/{}", asset.len()));
                (a, b - a + 1)
            }
            Ranged::Unsatisfiable => {
                let mut refused = Response::empty(416);
                refused.set_header("content-range", format!("bytes */{}", asset.len()));
                self.own_policy = self.natives.write_head(path, self.route, &refused, out);
                return self.finish(req, 416, &[], None, started, out);
            }
        };
        let own_coding = resp.header("content-encoding").is_some();
        let sidecar = if resp.status == 200 && !own_coding { asset.sidecar(req) } else { None };
        let (disk, coding) = match (&sidecar, &asset.file) {
            (Some((coding, side)), _) => (Some(side.clone()), *coding),
            (None, Some(f)) => (Some(f.clone()), Coding::Identity),
            (None, None) => (None, Coding::Identity),
        };
        let opened = match &disk {
            Some(f) if req.method() != "HEAD" => match open_at(f, first) {
                Some(file) => Some(file),
                None => return self.answer(req, &respond::error_response(404, "file not found", "fichier introuvable"), started, out),
            },
            _ => None,
        };
        self.own_policy = self.natives.write_head(path, self.route, &resp, out);
        if let Some(disk) = &disk {
            let len = if coding == Coding::Identity { len } else { disk.len };
            return self.end_with_file(req, resp.status, coding, opened, len, started, out);
        }
        let body = asset.body.clone();
        if resp.status == 206 {
            return self.finish(req, 206, &body[first as usize..(first + len) as usize], None, started, out);
        }
        let encoded = if own_coding { None } else { asset.encoded(req) };
        self.finish(req, 200, &body, encoded.as_ref().map(|(c, b)| (*c, &b[..])), started, out);
    }

    /// Gives an answer of Facile itself (404, 405) through the middlewares
    /// that see this path: what they return, or the answer when there is none.
    fn through(&mut self, req: &Request, path: &str, mws: &Rc<[Value]>, answer: Response) -> Response {
        if mws.is_empty() {
            return answer;
        }
        let rv = request::request_value(req, path, util::record(vec![]));
        respond::giving(Some(respond::to_value(&answer)));
        let (it, ip) = (&mut self.driver.interp, self.ip);
        let end = Value::Builtin(&respond::GIVE);
        let returned = request::with_request(req, ip, || chain::run(it, mws, &end, 0, rv, Span::default()));
        respond::giving(None);
        match returned {
            Ok(v) => respond::from_value(&v),
            Err(d) => self.failure(req, &d.render(false)),
        }
    }

    /// Facile's own files: the browser's runtime and the components' sources.
    fn internal(&self, path: &str) -> Option<Rc<Asset>> {
        let rest = path.strip_prefix("/_facile/")?;
        thread_local! {
            static BUILTIN: RefCell<HashMap<&'static str, Rc<Asset>>> = RefCell::new(HashMap::new());
        }
        if let Some(name) = rest.strip_prefix("client/") {
            if !name.ends_with(".ry") {
                return None;
            }
            let file = safe_join(&resolve("client"), name)?;
            let bytes = std::fs::read(file).ok()?;
            let mut asset = Asset::new(name, bytes, if self.production { "public, max-age=300" } else { "no-cache" });
            // Read at each request: no Brotli made for it each time.
            asset.brotli = false;
            return Some(Rc::new(asset));
        }
        if rest == "live" {
            // Never kept: the answer changes when the server does.
            return Some(Rc::new(Asset::new("live.txt", live_reload()?.as_bytes().to_vec(), "no-store")));
        }
        let (name, bytes, cache): (&'static str, &'static [u8], &'static str) = crate::assets::find(rest)?;
        BUILTIN.with(|b| Some(b.borrow_mut().entry(name).or_insert_with(|| Rc::new(Asset::new(name, bytes.to_vec(), cache))).clone()))
    }

    fn not_found_response(&mut self, req: &Request, path: &str) -> Response {
        let allowed = self.router.methods_for(path);
        // The middlewares of the application see these answers too.
        let mws = self.outside_chain(path);
        if !allowed.is_empty() {
            // `OPTIONS` asks which methods the path takes: the same list, without an error.
            let mut r = if req.method() == "OPTIONS" {
                Response::empty(204)
            } else {
                respond::error_response(405, "method not allowed", "méthode non permise")
            };
            r.set_header("allow", allowed.join(", "));
            return self.through(req, path, &mws, r);
        }
        if let Some(h) = self.not_found.clone() {
            let rv = request::request_value(req, path, util::record(vec![]));
            let (it, ip) = (&mut self.driver.interp, self.ip);
            match request::with_request(req, ip, || chain::run(it, &mws, &h, 0, rv, Span::default())) {
                Ok(v) => {
                    let mut r = respond::from_value(&v);
                    if r.status == 200 {
                        r.status = 404;
                    }
                    return r;
                }
                Err(d) => return self.failure(req, &d.render(false)),
            }
        }
        let wants_html = req.header("accept").is_some_and(|a| a.contains("text/html"));
        let r = if wants_html {
            respond::mark(Response::html(404, crate::assets::page_404(path)), &util::tr("not found", "introuvable"))
        } else {
            respond::error_response(404, "not found", "introuvable")
        };
        self.through(req, path, &mws, r)
    }

    /// Tells the application what its shield found in this request
    /// (`mw.shield({on_event: fn(event)})`). What the function returns is
    /// not read; an error in it is printed, and changes nothing.
    fn tell_events(&mut self, req: &Request) {
        for e in std::mem::take(&mut self.events) {
            let (it, ip) = (&mut self.driver.interp, self.ip);
            let request_id = match &e.request_id {
                Some(id) => it.some(Value::text(id)),
                None => it.none(),
            };
            let event = util::record(vec![
                ("guard", util::sym(e.guard)),
                ("code", Value::text(e.code)),
                ("status", Value::Int(e.status as i64)),
                ("enforced", Value::Bool(e.enforced)),
                ("ip", Value::text(&e.ip)),
                ("method", util::sym(&req.method().to_ascii_lowercase())),
                ("path", Value::text(req.path())),
                ("request_id", request_id),
            ]);
            if let Err(d) = request::with_request(req, ip, || it.call(e.callback, vec![event], Span::default())) {
                eprintln!("facile: on_event:\n{}", d.render(false));
            }
        }
    }

    /// The response to a handler that failed: the message in development, a
    /// short page in production, `on_error` when the application has one.
    fn failure(&mut self, req: &Request, message: &str) -> Response {
        eprintln!("facile: {} {}:\n{message}", req.method(), req.target());
        if let Some(h) = self.on_error.clone() {
            let rv = request::request_value(req, req.path(), util::record(vec![]));
            let mut args = vec![rv, Value::text(message)];
            if self.on_error_every {
                args.insert(1, Value::Int(500));
            }
            let (it, ip) = (&mut self.driver.interp, self.ip);
            match request::with_request(req, ip, || it.call(h, args, Span::default())) {
                Ok(v) => {
                    let mut r = respond::from_value(&v);
                    // What it returns is the answer: not an error to give it again.
                    respond::take_mark(&mut r);
                    if r.status == 200 {
                        r.status = 500;
                    }
                    return r;
                }
                Err(d) => eprintln!("facile: on_error:\n{}", d.render(false)),
            }
        }
        let wants_html = req.header("accept").is_some_and(|a| a.contains("text/html"));
        match (self.production, wants_html) {
            (true, true) => Response::html(500, crate::assets::page_500(None)),
            (true, false) => respond::error_response(500, "internal error", "erreur interne"),
            (false, true) => Response::html(500, crate::assets::page_500(Some(message))),
            (false, false) => Response::json(500, facile_core::json::to_json_text(&util::record(vec![("error", Value::text(message))]))),
        }
    }
}

/// The migrations of an application, in the order it gave them: those it
/// wrote, and those of the files of the folders it names (read with `driver`).
fn migration_values(driver: &mut Driver, app: &Value, entry: &Path) -> Result<Vec<Value>, LoadError> {
    let Some(Value::List(given)) = field(app, "migrations") else { return Ok(Vec::new()) };
    let mut migrations = Vec::new();
    let mut folders = false;
    for m in given.iter() {
        if field(m, "facile").and_then(name_of).as_deref() == Some("migrations_folder") {
            let folder = field(m, "folder").map(|f| f.display()).unwrap_or_default();
            migrations.extend(migration_files(driver, &resolve(&folder))?);
            folders = true;
        } else {
            migrations.push(m.clone());
        }
    }
    if folders {
        // The files of the folders were the last ones read: the application is the program again.
        if let Some(m) = driver.load_file(entry) {
            let _ = driver.prepare(&m, Mode::Run);
        }
    }
    Ok(migrations)
}

/// A file name as a text of Rythme: `None` when it holds what such a text
/// cannot say as it is (a quote, a brace that would start a value).
fn rythme_text(name: &str) -> Option<String> {
    let plain = !name.contains(|c: char| matches!(c, '"' | '\\' | '{' | '}') || c.is_control());
    plain.then(|| format!("\"{name}\""))
}

/// The migrations of a folder: each `.ry` file, in the order of the names,
/// ends with its `migration(...)`.
///
/// Each file is a module of its own, as a file brought in by `use ... as`
/// is: its top-level names are its own (two files may both define `up`).
/// It still sees the top-level names of `app.ry`, which ran before it, as
/// it always did; so it cannot define one of those again.
fn migration_files(driver: &mut Driver, folder: &Path) -> Result<Vec<Value>, LoadError> {
    let said = |en: String, fr: String| LoadError(util::tr(&en, &fr));
    let entries = std::fs::read_dir(folder).map_err(|e| {
        said(
            format!("the folder of migrations `{}` cannot be read: {e}", folder.display()),
            format!("le dossier de migrations `{}` est illisible : {e}", folder.display()),
        )
    })?;
    let mut files: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ry") && p.is_file()).collect();
    files.sort();
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let shown = file.display();
        let ends = || {
            said(
                format!("`{shown}` must end with its migration: `migration(1 \"create_posts\" ...)`"),
                format!("`{shown}` doit se terminer par sa migration : `migration(1 \"create_posts\" ...)`"),
            )
        };
        let errors = || said(format!("the migration `{shown}` has errors"), format!("la migration `{shown}` a des erreurs"));
        // Brought in by a program of one line, with a name: Rythme then gives
        // the file a namespace of its own. The file itself is run here, for
        // the value it ends with.
        let Some(name) = file.file_name().and_then(|n| n.to_str()).and_then(rythme_text) else {
            return Err(said(
                format!("the migration `{shown}` cannot be read under that name: name the file with letters, digits, `_` and `-`"),
                format!("la migration `{shown}` ne peut pas être lue sous ce nom : nommez le fichier avec des lettres, des chiffres, `_` et `-`"),
            ));
        };
        let canon = file.canonicalize().unwrap_or_else(|_| file.clone());
        if driver.load_source(&shown.to_string(), &format!("use {name} as facile_migration\n"), None, folder).is_none() {
            return Err(errors());
        }
        let Some(module) = driver.modules().into_iter().find(|m| m.ns != 0 && m.path.as_deref() == Some(canon.as_path())) else {
            return Err(errors());
        };
        match driver.execute(&module, Mode::Run) {
            Ok(Some(v)) if field(&v, "facile").and_then(name_of).as_deref() == Some("migration") => out.push(v),
            Ok(_) => return Err(ends()),
            Err(_) => {
                return Err(said(
                    format!("the migration `{shown}` stopped with an error"),
                    format!("la migration `{shown}` s'est arrêtée sur une erreur"),
                ))
            }
        }
    }
    Ok(out)
}

/// What a route does, when something says it: the `summary` of its
/// description (`describe`, the pages of the accounts and of the admin
/// panel), or the action of a `resource`.
fn route_doc(route: &Value) -> String {
    if let Some(summary) = field(route, "doc").and_then(|d| field(d, "summary")).map(|s| s.display()).filter(|s| !s.is_empty()) {
        return summary;
    }
    match field(route, "handler") {
        Some(Value::Record(h)) if h.get("resource").is_some() => {
            let table = h.get("resource").and_then(|m| field(m, "table")).map(|t| t.display()).unwrap_or_default();
            crate::openapi::resource_summary(&table, &h.get("action").and_then(name_of).unwrap_or_default())
        }
        _ => String::new(),
    }
}

/// What a second route for a method and a path says.
fn twice(method: &str, path: &str, first: &str, second: &str) -> String {
    util::tr(
        &format!("two routes answer {method} {path}: one is written at {first}, the other at {second}. Remove one, or give it another path or another method"),
        &format!("deux routes répondent à {method} {path} : l'une est écrite en {first}, l'autre en {second}. Retirez-en une, ou donnez-lui un autre chemin ou une autre méthode"),
    )
}

fn ends_with_app() -> String {
    util::tr(
        "the application file must end with the application: its last line is the value made by `app(...)`",
        "le fichier de l'application doit se terminer par l'application : sa dernière ligne est la valeur faite par `app(...)`",
    )
}

/// 16 hexadecimal digits, different at each call (not a secret).
pub(crate) fn new_id() -> [u8; 16] {
    thread_local! {
        static STATE: std::cell::Cell<u64> = std::cell::Cell::new(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
                ^ (&STATE as *const _ as u64)
        );
    }
    STATE.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        hex16(x)
    })
}

/// The largest response `mw.etag` reads to name it.
const ETAG_MAX_BODY: usize = 4 << 20;

/// The `ETag` of a response of a handler, when it has none and is not too
/// large: its length and a hash of its content (FNV-1a), as text.
fn etag_of(resp: &Response) -> Option<String> {
    if let Some(own) = resp.header("etag") {
        return Some(own.to_string());
    }
    let body = resp.body.as_slice();
    if body.len() > ETAG_MAX_BODY {
        return None;
    }
    let hash = body.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    Some(format!("\"{:x}-{hash:016x}\"", body.len()))
}

/// Writes the `ETag` line, unless the response carries its own.
fn write_etag(resp: &Response, tag: &str, out: &mut Vec<u8>) {
    if resp.header("etag").is_none() {
        out.extend_from_slice(b"etag: ");
        out.extend_from_slice(tag.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
}

/// Whether the client already holds this version (`If-None-Match`); a
/// weak tag (`W/"..."`) names the same content.
fn not_modified(req: &Request, tag: &str) -> bool {
    let tag = tag.trim_start_matches("W/");
    req.header("if-none-match").is_some_and(|given| given.split(',').map(str::trim).any(|t| t == "*" || t.trim_start_matches("W/") == tag))
}

/// What is shown when a function that makes a body over time fails.
fn tr_stream_failed(message: &str) -> String {
    util::tr(
        &format!("a body made over time (`stream`, `sse.stream`) ends here, its step failed: {message}"),
        &format!("un corps fait au fil du temps (`stream`, `sse.stream`) s'arrête ici, son pas a échoué : {message}"),
    )
}

/// The coding a kept response is sent in, and its bytes: its Brotli is
/// made the first time a client accepts it, then kept with it.
fn cached_coding(c: &Cached, req: &Request, compress: bool) -> Option<(Coding, Rc<[u8]>)> {
    let gz = c.gz.as_ref()?.clone();
    if !compress {
        return None;
    }
    match req.coding(true, true) {
        Coding::Br => {
            let br = c.br.get_or_init(|| Some(Rc::from(http::brotli(&c.body, 9))).filter(|b: &Rc<[u8]>| b.len() < c.body.len()));
            Some(br.as_ref().map_or((Coding::Gzip, gz), |b| (Coding::Br, b.clone())))
        }
        Coding::Gzip => Some((Coding::Gzip, gz)),
        Coding::Identity => None,
    }
}

/// The part of a file of `len` bytes a `GET` asks for (`Range`, `If-Range`).
fn wanted_part(req: &Request, len: u64, etag: &str, modified: Option<u64>) -> Ranged {
    if req.method() != "GET" {
        return Ranged::Whole;
    }
    match req.header("range") {
        None => Ranged::Whole,
        Some(asked) if http::if_range(req, etag, modified) => http::range(Some(asked), len),
        Some(_) => Ranged::Whole,
    }
}

/// A file opened at `first`, the byte its response starts with.
fn open_at(file: &FileBody, first: u64) -> Option<std::fs::File> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(&file.path).ok()?;
    f.seek(SeekFrom::Start(first)).ok()?;
    Some(f)
}

/// What `format!("{x:016x}")` writes, without making a `String`.
fn hex16(x: u64) -> [u8; 16] {
    let mut hex = [0u8; 16];
    for (i, d) in hex.iter_mut().enumerate() {
        *d = b"0123456789abcdef"[(x >> (60 - 4 * i)) as usize & 15];
    }
    hex
}

impl Runtime {
    /// When the request started, for the middlewares that tell durations.
    fn clock(&self) -> Option<Instant> {
        (self.natives.logger || self.natives.timing).then(Instant::now)
    }
}

impl Runtime {
    /// Writes the response of a handler (or of the application: 404, 405,
    /// an error), after the middlewares that look at responses saw it.
    fn answer(&mut self, req: &Request, resp: &Response, started: Option<Instant>, out: &mut Vec<u8>) {
        let formatted;
        let resp = if self.on_error_every && resp.headers.iter().any(|(k, _)| k == respond::ERROR_MARK) {
            formatted = self.formatted(req, resp);
            &formatted
        } else {
            resp
        };
        if self.natives.after {
            self.natives.after(req, self.route, resp);
        }
        self.write(req, resp, started, out)
    }
}

impl Runtime {
    /// An error response as `on_error(app fn(req status message))` writes
    /// it: what it returns (with the status of the error when it says
    /// none), with the headers of the error it does not write itself
    /// (`Allow`, `Retry-After`, those of the middlewares). When it fails,
    /// the error as Facile writes it.
    fn formatted(&mut self, req: &Request, resp: &Response) -> Response {
        let mut original = Response { status: resp.status, headers: resp.headers.clone(), body: resp.body.clone() };
        let message = respond::take_mark(&mut original).unwrap_or_default();
        let Some(h) = self.on_error.clone() else { return original };
        let rv = request::request_value(req, req.path(), util::record(vec![]));
        let args = vec![rv, Value::Int(i64::from(original.status)), Value::text(&message)];
        let (it, ip) = (&mut self.driver.interp, self.ip);
        let mut r = match request::with_request(req, ip, || it.call(h, args, Span::default())) {
            Ok(v) => respond::from_value(&v),
            Err(d) => {
                eprintln!("facile: on_error:\n{}", d.render(false));
                return original;
            }
        };
        respond::take_mark(&mut r);
        if r.status == 200 {
            r.status = original.status;
        }
        for (k, v) in original.headers {
            if !matches!(&*k, "content-type" | "content-disposition" | "content-encoding") && r.header(&k).is_none() {
                r.headers.push((k, v));
            }
        }
        r
    }

    /// A request whose body came compressed, with `mw.decompress`: answered
    /// decompressed, or refused (413, 400, 415).
    fn decompressed(&mut self, req: &Request, codings: &str, max: Option<usize>, out: &mut Vec<u8>) {
        let limit = max.or(self.settings.body_limit).unwrap_or(crate::server::Config::default().max_body);
        match http::decode_body(codings, &req.body, limit) {
            Ok(body) => self.handle(&req.decoded(body), out),
            Err(why) => {
                let mut r = match why {
                    http::Undecoded::TooLarge => respond::error_response(
                        413,
                        &format!("the body is larger than {limit} bytes once decompressed"),
                        &format!("le corps dépasse {limit} octets une fois décompressé"),
                    ),
                    http::Undecoded::Malformed => respond::error_response(
                        400,
                        &format!("the body is not what its Content-Encoding says ({codings})"),
                        &format!("le corps n'est pas ce que dit son Content-Encoding ({codings})"),
                    ),
                    http::Undecoded::Unknown(c) => respond::error_response(
                        415,
                        &format!("`{c}` is not a coding read here: gzip, deflate and br are"),
                        &format!("`{c}` n'est pas un codage lu ici : gzip, deflate et br le sont"),
                    ),
                };
                r.set_header("accept-encoding", "gzip, deflate, br");
                let started = self.clock();
                self.answer(req, &r, started, out)
            }
        }
    }
}

impl Service for Runtime {
    fn refused(&mut self, req: &Request, status: u16, out: &mut Vec<u8>) -> bool {
        if !self.on_error_every {
            return false;
        }
        let r = match status {
            413 => respond::error_response(413, "the body of the request is too large", "le corps de la requête est trop gros"),
            _ => return false,
        };
        let started = self.clock();
        self.answer(req, &r, started, out);
        true
    }

    fn tail(&mut self) -> Option<Tail> {
        self.tail.take()
    }

    fn wait(&self, most: std::time::Duration) -> std::time::Duration {
        if self.producers.is_empty() {
            return most;
        }
        let now = Instant::now();
        let soonest = self.producers.iter().filter(|p| p.feed.waiting() < PRODUCED_LOW).map(|p| p.next).min();
        soonest.map_or(most, |at| at.saturating_duration_since(now).min(most))
    }

    fn handle(&mut self, req: &Request, out: &mut Vec<u8>) {
        if let Some(max) = self.natives.decompress {
            if let Some(codings) = req.header("content-encoding").filter(|c| !c.trim().eq_ignore_ascii_case("identity")) {
                let codings = codings.to_string();
                return self.decompressed(req, &codings, max, out);
            }
        }
        let started = self.clock();
        let method = req.method();
        if self.natives.by_route {
            // Middlewares of `mw` given to one route: which route this is.
            // A CORS preflight asks about the route of the method it names.
            let path = req.path();
            let asked = || req.header("access-control-request-method").filter(|_| method == "OPTIONS");
            self.route = self.router.find(method, path).or_else(|| self.router.find(asked()?, path)).map(|f| f.index);
        }
        if self.natives.checks {
            let refusal = self.natives.before(req, self.route, self.production, &mut self.log, &mut self.events);
            if !self.events.is_empty() {
                self.tell_events(req);
            }
            if let Some(r) = refusal {
                return self.write(req, &r, started, out);
            }
        }
        let get = method == "GET" || method == "HEAD";
        let kept = get && self.cache_enabled && (method == "GET" || !self.head_routes);
        // A response given before, for the same path and query.
        if kept {
            if let Some(c) = self.cache.get(req.target_bytes()) {
                if c.etag.as_deref().is_some_and(|tag| not_modified(req, tag)) {
                    // The same head, for a response without its body.
                    out.extend_from_slice(b"HTTP/1.1 304 Not Modified\r\n");
                    out.extend_from_slice(&c.head[KEPT_STATUS_LINE.len()..]);
                    self.own_policy = c.own_policy;
                    return self.finish(req, 304, &[], None, started, out);
                }
                out.extend_from_slice(&c.head);
                let body = c.body.clone();
                let encoded = cached_coding(c, req, self.natives.compress);
                self.own_policy = c.own_policy;
                return self.finish(req, 200, &body, encoded.as_ref().map(|(k, b)| (*k, &b[..])), started, out);
            }
        }
        let path = req.path();
        if get {
            // Facile's own files are everyone's: the middlewares of the application do not see them.
            if let Some(asset) = self.internal(path) {
                // What the pages of `facile dev` ask every second is not a line of the log.
                let started = started.filter(|_| path != LIVE_PATH);
                return self.serve_asset(req, &asset, started, out);
            }
            if let Some(asset) = if self.statics.is_empty() { None } else { self.statics.find(path) } {
                // Decided when the application was loaded: without a middleware
                // written in Rythme, a file is served straight away.
                if self.app_middlewares.is_empty() && self.scoped.is_empty() {
                    return self.serve_asset(req, &asset, started, out);
                }
                let mws = self.outside_chain(path);
                if mws.is_empty() {
                    return self.serve_asset(req, &asset, started, out);
                }
                return self.serve_asset_through(req, path, &asset, &mws, started, out);
            }
        }
        let Some(found) = self.router.find(method, path) else {
            let r = self.not_found_response(req, path);
            return self.answer(req, &r, started, out);
        };
        let params = params_record(&found);
        let entry = &self.router.routes()[found.index].target;
        let rv = request::request_value(req, path, params);
        if let Handler::Socket(route) = &entry.handler {
            let (route, mws) = (route.clone(), entry.middlewares.clone());
            return self.handshake(req, &route, &mws, rv, started, out);
        }
        if let Handler::Events(route) = &entry.handler {
            let (route, mws) = (route.clone(), entry.middlewares.clone());
            return self.open_events(req, &route, &mws, rv, started, out);
        }
        // The limits of time and of concurrency of this route, when the application has some.
        let limits = if self.natives.limits { self.natives.limits(path, self.route) } else { crate::natives::Limits::default() };
        let mut held: Vec<Arc<std::sync::atomic::AtomicUsize>> = Vec::new();
        for (limit, open) in &limits.concurrency {
            if open.fetch_add(1, std::sync::atomic::Ordering::AcqRel) >= *limit {
                open.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                for o in &held {
                    o.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                }
                let mut r = respond::error_response(
                    503,
                    "too many requests are in progress: try again in a moment",
                    "trop de requêtes sont en cours : réessayez dans un instant",
                );
                r.set_header("retry-after", "1");
                return self.answer(req, &r, started, out);
            }
            held.push(open.clone());
        }
        let deadline = limits.timeout.map(|t| Instant::now() + t);
        if let Some(t) = limits.timeout {
            DEADLINE.with(|d| d.set(deadline));
            self.driver.interp.set_step_limit(call_budget(t));
        }
        util::reset_impure();
        let (it, ip) = (&mut self.driver.interp, self.ip);
        if self.natives.strict_cookies {
            respond::strict_cookies(true);
        }
        let result = match &entry.handler {
            Handler::Func(h) => {
                let (mws, h) = (entry.middlewares.clone(), h.clone());
                request::with_request(req, ip, || chain::run(it, &mws, &h, 0, rv, Span::default()))
            }
            Handler::Resource { model, action } => {
                let (mws, model, action) = (entry.middlewares.clone(), model.clone(), action.clone());
                request::with_request(req, ip, || crate::orm::resource::run(it, &mws, &model, &action, rv, Span::default()))
            }
            // Answered above.
            Handler::Socket(_) | Handler::Events(_) => Ok(Value::Unit),
        };
        if self.natives.strict_cookies {
            respond::strict_cookies(false);
        }
        for o in held {
            o.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        }
        if let Some(at) = deadline {
            let out_of_calls = self.driver.interp.out_of_steps();
            DEADLINE.with(|d| d.set(None));
            self.driver.interp.set_step_limit(u64::MAX);
            // Late, or stopped on the way: the time limit answers, whatever the handler did.
            if out_of_calls || Instant::now() > at {
                let secs = limits.timeout.map_or(0.0, |t| t.as_secs_f64());
                let r = respond::error_response(
                    503,
                    &format!("the request took longer than {secs} s"),
                    &format!("la requête a pris plus de {secs} s"),
                );
                return self.answer(req, &r, started, out);
            }
        }
        let resp = match result {
            Ok(v) => respond::from_value(&v),
            Err(d) => {
                let msg = d.render(false);
                let r = self.failure(req, &msg);
                return self.answer(req, &r, started, out);
            }
        };
        let keep = kept
            && !util::was_impure()
            && resp.status == 200
            && resp.body.len() <= CACHE_MAX_BODY
            && !resp.body.is_elsewhere()
            && !resp.headers.iter().any(|(k, _)| k == "set-cookie");
        if keep {
            let mut head = Vec::with_capacity(256);
            let own_policy = self.natives.write_head(path, self.route, &resp, &mut head);
            // Named once, for every time it is given again.
            let etag = if self.natives.etag { etag_of(&resp) } else { None };
            if let Some(tag) = &etag {
                write_etag(&resp, tag, &mut head);
            }
            let unchanged = etag.as_deref().is_some_and(|tag| not_modified(req, tag));
            let ct = resp.header("content-type").unwrap_or("");
            let body: Rc<[u8]> = Rc::from(resp.body.as_slice());
            let gz = (self.natives.compress && body.len() > 1024 && http::compressible(ct)).then(|| Rc::from(http::gzip(&body)));
            if self.cache.len() >= CACHE_MAX_ENTRIES {
                self.cache.clear();
            }

            if unchanged {
                out.extend_from_slice(b"HTTP/1.1 304 Not Modified\r\n");
                out.extend_from_slice(&head[KEPT_STATUS_LINE.len()..]);
            } else {
                out.extend_from_slice(&head);
            }
            let kept = Cached { head, body: body.clone(), gz, br: std::cell::OnceCell::new(), own_policy, etag: etag.map(Into::into) };
            let encoded = cached_coding(&kept, req, self.natives.compress);
            self.cache.insert(req.target_bytes().into(), kept);
            self.own_policy = own_policy;
            if unchanged {
                return self.finish(req, 304, &[], None, started, out);
            }
            return self.finish(req, 200, &body, encoded.as_ref().map(|(k, b)| (*k, &b[..])), started, out);
        }
        self.answer(req, &resp, started, out)
    }

    fn after_turn(&mut self) {
        if !self.producers.is_empty() {
            self.produce();
        }
        if !self.log.is_empty() {
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(&self.log);
            let _ = stdout.flush();
            self.log.clear();
        }
    }

    fn hub(&self) -> Option<Arc<Hub>> {
        self.hub.clone()
    }

    fn accepted(&mut self) -> Option<Accepted> {
        self.accepted.take()
    }

    fn socket(&mut self, socket: &mut Out<'_>, req: &Request, state: &mut dyn std::any::Any, event: Event<'_>) {
        self.socket_event(socket, req, state, event)
    }
}

impl Runtime {
    /// Answers the handshake of a WebSocket route: `101` and a socket for
    /// the engine to take, or the response that refuses it. The shield and
    /// the other middlewares of `mw` saw the request before, like any other.
    #[allow(clippy::too_many_arguments)]
    fn handshake(
        &mut self,
        req: &Request,
        route: &Rc<ws::Route>,
        mws: &Rc<[Value]>,
        rv: Value,
        started: Option<Instant>,
        out: &mut Vec<u8>,
    ) {
        let has = |name: &str, token: &str| req.header(name).is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)));
        // A browser that opens the address, a `GET` of another program: not a handshake.
        if req.method() != "GET" || req.http10 || !has("upgrade", "websocket") || !has("connection", "upgrade") {
            let mut r = respond::error_response(
                426,
                "this address opens a WebSocket: connect with ws:// or wss://",
                "cette adresse ouvre un WebSocket : connectez-vous avec ws:// ou wss://",
            );
            r.set_header("upgrade", "websocket");
            return self.answer(req, &r, started, out);
        }
        if req.header("sec-websocket-version").map(str::trim) != Some("13") {
            let mut r = respond::error_response(
                426,
                "WebSocket version 13 is the one spoken here",
                "la version 13 de WebSocket est celle parlée ici",
            );
            r.set_header("upgrade", "websocket");
            r.set_header("sec-websocket-version", "13");
            return self.answer(req, &r, started, out);
        }
        let key = req.header("sec-websocket-key").map(str::trim).unwrap_or("");
        if crate::natives::base64_decode(key).is_none_or(|k| k.len() != 16) {
            let r = respond::error_response(
                400,
                "the handshake has no valid Sec-WebSocket-Key",
                "la poignée de main n'a pas de Sec-WebSocket-Key valide",
            );
            return self.answer(req, &r, started, out);
        }
        // Browsers send cookies with a handshake from any page: only the pages of the allowed sites may connect.
        if !route.options.origin_allowed(req) {
            let r =
                respond::error_response(403, "this origin may not open a socket here", "cette origine ne peut pas ouvrir de socket ici");
            return self.answer(req, &r, started, out);
        }
        if route.open.load(std::sync::atomic::Ordering::Relaxed) >= route.options.max_connections {
            let mut r = respond::error_response(
                503,
                "too many sockets are open: try again later",
                "trop de sockets sont ouverts : réessayez plus tard",
            );
            r.set_header("retry-after", "5");
            return self.answer(req, &r, started, out);
        }
        // The middlewares written in Rythme: one that answers without `next` refuses the socket.
        let rv = if mws.is_empty() {
            rv
        } else {
            ws::forget_welcomed();
            let (it, ip) = (&mut self.driver.interp, self.ip);
            let welcome = Value::Builtin(&ws::WELCOME);
            let answered = request::with_request(req, ip, || chain::run(it, mws, &welcome, 0, rv, Span::default()));
            let refusal = match answered {
                Ok(v) => respond::from_value(&v),
                Err(d) => self.failure(req, &d.render(false)),
            };
            match ws::welcomed() {
                Some(rv) if refusal.status == 101 => rv,
                _ if refusal.status == 101 => {
                    let r = self.failure(req, "a middleware answered 101 without calling `next`");
                    return self.answer(req, &r, started, out);
                }
                _ => return self.answer(req, &refusal, started, out),
            }
        };
        out.extend_from_slice(b"HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: ");
        out.extend_from_slice(crate::server::ws::accept_key(key).as_bytes());
        if let Some(protocol) = route.options.protocol(req) {
            out.extend_from_slice(b"\r\nsec-websocket-protocol: ");
            out.extend_from_slice(protocol.as_bytes());
        }
        out.extend_from_slice(b"\r\n\r\n");
        // This answer carries no request id: one told to the application for it is not kept for the next request.
        let _ = self.natives.issued_id();
        if let (true, Some(t)) = (self.natives.logger, started) {
            let _ = writeln!(self.log, "GET {} 101 {:.2}ms", req.target(), t.elapsed().as_secs_f64() * 1000.0);
        }
        self.accepted = Some(Accepted {
            max_message: route.options.max_message,
            idle: route.options.idle,
            ping: route.options.ping,
            open: route.open.clone(),
            state: Box::new(ws::SocketState::new(route.clone(), rv)),
        });
    }

    /// Gives an event of a socket to its handler, and does what it returns.
    fn socket_event(&mut self, socket: &mut Out<'_>, req: &Request, state: &mut dyn std::any::Any, event: Event<'_>) {
        let Some(state) = state.downcast_mut::<ws::SocketState>() else { return };
        let value = ws::event_value(socket.id(), state, &event);
        let handler = state.route.handler.clone();
        let text = match event {
            Event::Text(t) => Some(t),
            _ => None,
        };
        let (it, ip) = (&mut self.driver.interp, self.ip);
        let returned = request::with_request(req, ip, || ws::with_message(text, || it.call(handler, vec![value], Span::default())));
        let failed = match returned {
            Ok(v) => ws::perform(&v, socket, state).err(),
            Err(d) => Some(d.render(false)),
        };
        if let Some(message) = failed {
            // The handler stopped on an error: its socket is told, and closed.
            eprintln!("facile: WS {}:\n{message}", req.target());
            socket.close(1011, "");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_port_is_the_option_then_the_environment_then_the_setting() {
        use super::choose_port;
        assert_eq!(choose_port(None, None, None), 3000);
        assert_eq!(choose_port(None, None, Some(8080)), 8080);
        assert_eq!(choose_port(None, Some("5000"), Some(8080)), 5000);
        assert_eq!(choose_port(Some(4000), Some("5000"), Some(8080)), 4000);
        // A `PORT` that is not a port says nothing.
        assert_eq!(choose_port(None, Some("beaucoup"), Some(8080)), 8080);
        assert_eq!(choose_port(None, Some(""), None), 3000);
        assert_eq!(choose_port(None, Some(" 5000 "), None), 5000);
    }

    #[test]
    fn the_certificate_is_the_environments_then_the_settings() {
        use super::{choose_tls, TlsSettings};
        let setting =
            TlsSettings { cert: "a.pem".into(), key: "a-key.pem".into(), http2: false, http3: false, redirect: Some(80), challenges: None };
        assert_eq!(choose_tls(None, None, None), Ok(None));
        assert_eq!(choose_tls(Some(""), Some("  "), None), Ok(None));
        assert_eq!(choose_tls(None, None, Some(&setting)), Ok(Some(setting.clone())));
        // The two variables name the files; what the application says of the rest is kept.
        let chosen = choose_tls(Some(" /etc/tls/cert.pem "), Some("/etc/tls/key.pem"), None).unwrap().unwrap();
        assert_eq!(
            (chosen.cert.as_str(), chosen.key.as_str(), chosen.http2, chosen.redirect),
            ("/etc/tls/cert.pem", "/etc/tls/key.pem", true, None)
        );
        let chosen = choose_tls(Some("b.pem"), Some("b-key.pem"), Some(&setting)).unwrap().unwrap();
        assert_eq!((chosen.cert.as_str(), chosen.key.as_str(), chosen.http2, chosen.redirect), ("b.pem", "b-key.pem", false, Some(80)));
        // One without the other is a mistake, said before the server listens.
        assert!(choose_tls(Some("b.pem"), None, Some(&setting)).unwrap_err().contains("`TLS_CERT` is set without `TLS_KEY`"));
        assert!(choose_tls(None, Some("b-key.pem"), None).unwrap_err().contains("`TLS_KEY` is set without `TLS_CERT`"));
    }

    #[test]
    fn env_files() {
        let text = "# The settings of this machine.\n\
            PORT=8080\n\
            \n\
            export SITE_NAME=\"Ma boutique\" # shown in the title\n\
            \texport   TOKEN='abc # not a comment'\n\
            VIDE=\n\
            URL=postgres://ada:secret@localhost/app?sslmode=require#frag\n\
            PHRASE = deux mots   # a comment\n\
            LIGNES=\"un\\ndeux \\\"cité\\\" \\\\\"\n\
            sans signe egal\n\
            =sans nom\n\
            1CHIFFRE=x\n\
            NOM-AVEC-TIRET=x\n\
            PORT=9090\n";
        let pairs: Vec<(String, String)> = super::parse_env(text);
        let expected = [
            ("PORT", "8080"),
            ("SITE_NAME", "Ma boutique"),
            ("TOKEN", "abc # not a comment"),
            ("VIDE", ""),
            ("URL", "postgres://ada:secret@localhost/app?sslmode=require#frag"),
            ("PHRASE", "deux mots"),
            ("LIGNES", "un\ndeux \"cité\" \\"),
            ("PORT", "9090"),
        ];
        assert_eq!(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>(), expected);
        assert!(super::parse_env("").is_empty());
        assert!(super::load_env_file(std::path::Path::new("/nulle/part")).is_empty());
    }

    #[test]
    fn request_ids_in_hexadecimal() {
        for x in [0, 1, 0xab, 0x0123_4567_89ab_cdef, u64::MAX, 1 << 63, 0xf00d] {
            assert_eq!(super::hex16(x), format!("{x:016x}").as_bytes());
        }
    }
}
