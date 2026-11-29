//! Responses whose body is produced over time: Server-Sent Events
//! (`on_sse`, `sse.publish`, `sse.stream`) and `stream`.
//!
//! - `on_sse(app "/events" handler)`: the handler gets the request, and
//!   returns what to do when the browser connects (`[sse.join("orders")
//!   sse.send("hello")]`), or a response that refuses (`Err(:forbidden)`).
//!   The connection then stays open: `sse.publish("orders" event)`, from any
//!   handler of any worker, reaches every client of the room.
//! - `sse.stream(state step options)` and `stream(state step options)`: a
//!   function of the application makes the events (or the pieces of the
//!   body) one after the other: `step(state)` gives `Some([event next])`,
//!   or `None` at the end. The worker calls it when the client has taken
//!   what came before (`{every: 1000}`: not more often than that).
//!
//! Rooms are shared by the workers of an application: [`Events`] holds,
//! for each room, the feeds of its clients ([`crate::server::feed::Feed`]);
//! a client that leaves takes its feed with it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use facile_core::host;
use facile_core::json::to_json_text;
use facile_core::util::{self, error, field, func_arg, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Shape, Value};

use super::app::{app_arg, push, route_middlewares};
use crate::server::feed::Feed;
use crate::server::ws::{MAX_ROOMS, MAX_ROOM_NAME};

const DEFAULT_KEEP_ALIVE: u64 = 15;
const DEFAULT_MAX_CONNECTIONS: usize = 10_000;
/// What keeps a quiet connection of Server-Sent Events open: a comment.
pub const COMMENT: &[u8] = b":\n\n";

// ----- the rooms, shared by the workers -------------------------------------------

/// The rooms of Server-Sent Events of an application.
#[derive(Default)]
pub struct Events {
    rooms: Mutex<HashMap<Arc<str>, Vec<Weak<Feed>>>>,
}

impl Events {
    /// The rooms of the application numbered `seed`: its workers get the same ones.
    pub fn of(seed: u64) -> Arc<Events> {
        static ALL: OnceLock<Mutex<HashMap<u64, Arc<Events>>>> = OnceLock::new();
        let mut all = ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        all.entry(seed).or_default().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Arc<str>, Vec<Weak<Feed>>>> {
        self.rooms.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Puts a client in a room.
    pub fn join(&self, room: &str, feed: &Arc<Feed>) {
        let mut rooms = self.lock();
        let members = rooms.entry(Arc::from(room)).or_default();
        // The clients that left are forgotten on the way.
        members.retain(|m| m.strong_count() > 0);
        members.push(Arc::downgrade(feed));
    }

    /// Gives an event to every client of a room: how many got it.
    pub fn publish(&self, room: &str, event: &[u8]) -> usize {
        // Copied out of the lock: a feed tells its worker under its own.
        let members: Vec<Arc<Feed>> = {
            let mut rooms = self.lock();
            let Some(members) = rooms.get_mut(room) else { return 0 };
            members.retain(|m| m.strong_count() > 0);
            if members.is_empty() {
                rooms.remove(room);
                return 0;
            }
            members.iter().filter_map(Weak::upgrade).collect()
        };
        members.iter().filter(|f| f.push(event)).count()
    }

    /// How many clients a room has, on every worker.
    pub fn count(&self, room: &str) -> usize {
        self.lock().get(room).map_or(0, |m| m.iter().filter(|f| f.upgrade().is_some_and(|f| !f.is_over())).count())
    }
}

thread_local! {
    static EVENTS: RefCell<Option<Arc<Events>>> = const { RefCell::new(None) };
}
static LAST: Mutex<Option<Arc<Events>>> = Mutex::new(None);

/// Tells this thread the rooms of the application it loaded.
pub fn set_events(events: Arc<Events>) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(events.clone());
    EVENTS.with(|h| *h.borrow_mut() = Some(events));
}

fn events() -> Option<Arc<Events>> {
    // A thread of Rythme's tasks loaded no application: the rooms are those of the process's.
    EVENTS.with(|h| h.borrow().clone()).or_else(|| LAST.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

// ----- events as they travel ------------------------------------------------------

/// The fields of an event written as a record.
const EVENT_FIELDS: [&str; 5] = ["event", "data", "id", "retry", "comment"];

fn lines(prefix: &str, text: &str, out: &mut Vec<u8>) {
    for line in text.split("\r\n").flat_map(|l| l.split(['\n', '\r'])) {
        out.extend_from_slice(prefix.as_bytes());
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
}

/// An event as Server-Sent Events write it. A text is its data; a record
/// of `event`, `data`, `id`, `retry` and `comment` says each; any other
/// value is its data, as JSON.
pub fn encode_event(v: &Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let data = |v: &Value, out: &mut Vec<u8>| match v {
        Value::Text(t) => lines("data: ", t, out),
        other => lines("data: ", &to_json_text(other), out),
    };
    match v {
        Value::Record(r) if !r.is_empty() && r.keys().iter().all(|k| EVENT_FIELDS.contains(&&**k)) => {
            if let Some(c) = r.get("comment") {
                lines(": ", &c.display(), &mut out);
            }
            if let Some(e) = r.get("event") {
                let e = e.display();
                if e.is_empty() || e.contains(['\n', '\r']) {
                    return Err(tr(
                        "the name of an event is a text on one line: `{event: \"paid\" data: order}`",
                        "le nom d'un événement est un texte sur une ligne : `{event: \"paid\" data: commande}`",
                    ));
                }
                lines("event: ", &e, &mut out);
            }
            if let Some(id) = r.get("id") {
                let id = id.display();
                if id.contains(['\n', '\r', '\0']) {
                    return Err(tr(
                        "the `id` of an event is on one line (the browser sends it back as `Last-Event-ID`)",
                        "l'`id` d'un événement tient sur une ligne (le navigateur le renvoie en `Last-Event-ID`)",
                    ));
                }
                out.extend_from_slice(format!("id: {id}\n").as_bytes());
            }
            match r.get("retry") {
                None => {}
                Some(Value::Int(ms)) if *ms >= 0 => out.extend_from_slice(format!("retry: {ms}\n").as_bytes()),
                Some(_) => {
                    return Err(tr(
                        "`retry` is the time the browser waits before it connects again, in milliseconds: `{retry: 5000}`",
                        "`retry` est le temps qu'attend le navigateur avant de se reconnecter, en millisecondes : `{retry: 5000}`",
                    ))
                }
            }
            if let Some(d) = r.get("data") {
                data(d, &mut out);
            }
        }
        other => data(other, &mut out),
    }
    out.push(b'\n');
    Ok(out)
}

/// A piece of the body of `stream`: a text, or bytes (a list of whole numbers from 0 to 255).
pub fn encode_chunk(v: &Value) -> Result<Vec<u8>, String> {
    match v {
        Value::Text(t) => Ok(t.as_bytes().to_vec()),
        v @ Value::List(_) => super::request::bytes_of(v).ok_or_else(|| {
            tr(
                "a piece of a stream is a text or bytes (whole numbers from 0 to 255)",
                "un morceau d'un flux est un texte ou des octets (des nombres entiers de 0 à 255)",
            )
        }),
        other => Ok(to_json_text(other).into_bytes()),
    }
}

// ----- the options ------------------------------------------------------------------

/// The options of `on_sse(app path handler options)`, read.
#[derive(Clone, Debug)]
pub struct Options {
    pub keep_alive: Duration,
    pub retry: Option<i64>,
    pub max_connections: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { keep_alive: Duration::from_secs(DEFAULT_KEEP_ALIVE), retry: None, max_connections: DEFAULT_MAX_CONNECTIONS }
    }
}

fn seconds(v: &Value, name: &str) -> Result<Duration, String> {
    match v {
        Value::Int(n) if *n >= 0 => Ok(Duration::from_secs(*n as u64)),
        Value::Float(f) if *f >= 0.0 && f.is_finite() => Ok(Duration::from_secs_f64(*f)),
        _ => Err(tr(
            &format!("`{name}` is a number of seconds, 0 or more: `{{{name}: 15}}`"),
            &format!("`{name}` est un nombre de secondes, 0 ou plus : `{{{name}: 15}}`"),
        )),
    }
}

impl Options {
    pub fn read(v: Option<&Value>) -> Result<Options, String> {
        let mut o = Options::default();
        let Some(v) = v.filter(|v| !matches!(v, Value::Unit)) else { return Ok(o) };
        let Value::Record(r) = v else {
            return Err(tr(
                "the options are a record: `on_sse(app \"/events\" handler {keep_alive: 15})`",
                "les options sont un enregistrement : `on_sse(app \"/events\" handler {keep_alive: 15})`",
            ));
        };
        for (k, v) in r.iter() {
            match (&**k, v) {
                ("keep_alive", v) => o.keep_alive = seconds(v, "keep_alive")?,
                ("retry", Value::Int(ms)) if *ms >= 0 => o.retry = Some(*ms),
                ("retry", _) => {
                    return Err(tr(
                        "`retry` is in milliseconds: `{retry: 5000}`, what the browser waits before it connects again",
                        "`retry` est en millisecondes : `{retry: 5000}`, ce qu'attend le navigateur avant de se reconnecter",
                    ))
                }
                ("max_connections", Value::Int(n)) if *n >= 1 => o.max_connections = *n as usize,
                ("max_connections", _) => {
                    return Err(tr(
                        "`max_connections` is a whole number, 1 or more: `{max_connections: 1000}`",
                        "`max_connections` est un nombre entier, 1 ou plus : `{max_connections: 1000}`",
                    ))
                }
                ("middlewares", _) => {}
                (other, _) => {
                    return Err(tr(
                        &format!("`{other}` is not an option of `on_sse`: its options are `keep_alive` (seconds), `retry` (milliseconds), `max_connections` and `middlewares`"),
                        &format!("`{other}` n'est pas une option de `on_sse` : ses options sont `keep_alive` (secondes), `retry` (millisecondes), `max_connections` et `middlewares`"),
                    ))
                }
            }
        }
        Ok(o)
    }

    /// The keep-alive of a feed of this route.
    pub fn keep_alive(&self) -> Option<(Duration, &'static [u8])> {
        (!self.keep_alive.is_zero()).then_some((self.keep_alive, COMMENT))
    }
}

/// A route of Server-Sent Events, as the runtime keeps it.
pub struct Route {
    pub handler: Value,
    pub options: Options,
    /// How many clients it has, on every worker.
    pub open: Arc<AtomicUsize>,
}

impl Route {
    /// A new client, when the route has room for it: the feed counts it while it lives.
    pub fn feed(&self) -> Option<Arc<Feed>> {
        if self.open.fetch_add(1, Ordering::AcqRel) >= self.options.max_connections {
            self.open.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let feed = Feed::new(self.options.keep_alive(), Some(self.open.clone()));
        if let Some(ms) = self.options.retry {
            feed.push(format!("retry: {ms}\n\n").as_bytes());
        }
        Some(feed)
    }
}

/// The counter of a route of Server-Sent Events, shared by the workers.
pub fn route_counter(seed: u64, route: usize) -> Arc<AtomicUsize> {
    type Counters = Mutex<HashMap<(u64, usize), Arc<AtomicUsize>>>;
    static ALL: OnceLock<Counters> = OnceLock::new();
    ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry((seed, route)).or_default().clone()
}

// ----- what the handler of a route returns -------------------------------------------

thread_local! {
    static SEND: Rc<Shape> = shape(&["sse", "event"]);
    static JOIN: Rc<Shape> = shape(&["sse", "room"]);
}

fn shape(keys: &[&str]) -> Rc<Shape> {
    Rc::new(Shape::new(keys.iter().map(|k| Rc::from(*k)).collect()))
}

fn room_arg<'a>(a: &'a [Value], i: usize, f: &str, span: Span) -> Fallible<&'a str> {
    let room = text_arg(a, i, f, span)?;
    if room.is_empty() || room.len() > MAX_ROOM_NAME {
        return Err(error(
            f,
            tr(
                &format!("a room is named by a text of 1 to {MAX_ROOM_NAME} bytes: `\"orders\"`"),
                &format!("un salon se nomme par un texte de 1 à {MAX_ROOM_NAME} octets : `\"commandes\"`"),
            ),
            span,
        ));
    }
    Ok(room)
}

fn send(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    encode_event(&a[0]).map_err(|e| error("sse.send", e, span))?;
    Ok(Value::Record(Rc::new(util::shaped(SEND.with(|s| s.clone()), [Value::text("send"), a[0].clone()]))))
}

fn join(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let room = room_arg(a, 0, "sse.join", span)?;
    Ok(Value::Record(Rc::new(util::shaped(JOIN.with(|s| s.clone()), [Value::text("join"), Value::text(room)]))))
}

/// Does what the handler of a route asked for a new client: `Err` says
/// what is not an action.
pub fn perform(actions: &[Value], feed: &Arc<Feed>) -> Result<(), String> {
    let events = events();
    let mut rooms = 0;
    for a in actions {
        match (field(a, "sse").map(|k| k.display()).as_deref(), a) {
            (Some("send"), _) => {
                let event = field(a, "event").cloned().unwrap_or(Value::Unit);
                feed.push(&encode_event(&event)?);
            }
            (Some("join"), _) => {
                rooms += 1;
                if rooms > MAX_ROOMS {
                    return Err(tr(&format!("a client is in {MAX_ROOMS} rooms at most"), &format!("un client est dans {MAX_ROOMS} salons au plus")));
                }
                if let (Some(room), Some(events)) = (field(a, "room").map(|r| r.display()), &events) {
                    events.join(&room, feed);
                }
            }
            (_, other) => {
                return Err(tr(
                    &format!("the handler of `on_sse` returns a list of actions (`[sse.join(\"orders\") sse.send(\"hello\")]`), or a response that refuses: {} is neither", util::short(other)),
                    &format!("le handler de `on_sse` renvoie une liste d'actions (`[sse.join(\"orders\") sse.send(\"bonjour\")]`), ou une réponse qui refuse : {} n'est ni l'un ni l'autre", util::short(other)),
                ))
            }
        }
    }
    Ok(())
}

fn publish(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    // It changes what clients get: never the same response twice.
    util::mark_impure();
    let room = room_arg(a, 0, "sse.publish", span)?;
    let event = encode_event(&a[1]).map_err(|e| error("sse.publish", e, span))?;
    Ok(Value::Int(events().map_or(0, |e| e.publish(room, &event)) as i64))
}

fn count(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let room = room_arg(a, 0, "sse.count", span)?;
    Ok(Value::Int(events().map_or(0, |e| e.count(room)) as i64))
}

// ----- bodies made by a function -------------------------------------------------------

/// Reads the options of `stream` and `sse.stream`: `every` (milliseconds),
/// `keep_alive` (seconds, events only), `content_type` (`stream` only).
fn produced(f: &str, a: &[Value], events: bool, span: Span) -> Fallible<Value> {
    // A body made over time is never kept: each client gets its own.
    util::mark_impure();
    let step = func_arg(a, 1, f, span)?.clone();
    let mut every = 0i64;
    let mut keep_alive = if events { DEFAULT_KEEP_ALIVE as i64 } else { 0 };
    let mut kind = if events { "text/event-stream".to_string() } else { "text/plain; charset=utf-8".to_string() };
    let wrong = |en: String, fr: String| error(f, tr(&en, &fr), span);
    match a.get(2) {
        None | Some(Value::Unit) => {}
        Some(Value::Record(o)) => {
            for (k, v) in o.iter() {
                match (&**k, v) {
                    ("every", Value::Int(ms)) if *ms >= 0 => every = *ms,
                    ("keep_alive", Value::Int(s)) if *s >= 0 && events => keep_alive = *s,
                    ("content_type", Value::Text(t)) if !events && !t.is_empty() && !crate::http::breaks_line(t) => kind = t.to_string(),
                    ("every", _) => {
                        return Err(wrong(
                            "`every` is the least time between two steps, in milliseconds: `{every: 1000}`".into(),
                            "`every` est le temps le plus court entre deux pas, en millisecondes : `{every: 1000}`".into(),
                        ))
                    }
                    (other, _) => {
                        let known = if events {
                            "`every` (milliseconds) and `keep_alive` (seconds)"
                        } else {
                            "`every` (milliseconds) and `content_type`"
                        };
                        let connus = if events {
                            "`every` (millisecondes) et `keep_alive` (secondes)"
                        } else {
                            "`every` (millisecondes) et `content_type`"
                        };
                        return Err(wrong(
                            format!("`{other}` is not an option of `{f}` (or not that value): its options are {known}"),
                            format!("`{other}` n'est pas une option de `{f}` (ou pas cette valeur) : ses options sont {connus}"),
                        ));
                    }
                }
            }
        }
        Some(other) => {
            return Err(wrong(
                format!("the options are a record (`{{every: 1000}}`), not {}", util::short(other)),
                format!("les options sont un enregistrement (`{{every: 1000}}`), pas {}", util::short(other)),
            ))
        }
    }
    let spec = util::record(vec![
        ("state", a[0].clone()),
        ("step", step),
        ("every", Value::Int(every)),
        ("events", Value::Bool(events)),
        ("keep_alive", Value::Int(keep_alive)),
    ]);
    let headers = Value::list(vec![
        Value::list(vec![Value::text("content-type"), Value::text(&kind)]),
        Value::list(vec![Value::text("cache-control"), Value::text("no-cache")]),
        // Proxies that hold bodies back (Nginx) let these go at once.
        Value::list(vec![Value::text("x-accel-buffering"), Value::text("no")]),
    ]);
    let r = super::respond::response_record(200, headers, Value::text(""));
    Ok(match &r {
        Value::Record(rec) => util::with_field(rec, "stream", spec),
        _ => r,
    })
}

fn sse_stream(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    produced("sse.stream", a, true, span)
}

fn stream(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    produced("stream", a, false, span)
}

/// What `stream` and `sse.stream` asked for, read from their response.
pub struct Producer {
    pub state: Value,
    pub step: Value,
    pub every: Duration,
    pub events: bool,
    pub keep_alive: Option<(Duration, &'static [u8])>,
}

impl Producer {
    pub fn of(spec: &Value) -> Option<Producer> {
        let int = |k: &str| match field(spec, k) {
            Some(Value::Int(n)) => *n as u64,
            _ => 0,
        };
        let events = matches!(field(spec, "events"), Some(Value::Bool(true)));
        Some(Producer {
            state: field(spec, "state")?.clone(),
            step: field(spec, "step")?.clone(),
            every: Duration::from_millis(int("every")),
            events,
            keep_alive: (events && int("keep_alive") > 0).then(|| (Duration::from_secs(int("keep_alive")), COMMENT)),
        })
    }

    /// What one step gave: a piece to send and the next state, the end, or what was wrong.
    pub fn read(&self, returned: &Value) -> Result<Option<(Vec<u8>, Value)>, String> {
        let wrong = || {
            tr(
                "a step gives `Some([piece next_state])`, or `None` at the end: `fn step(n) = if n < 10 then Some([\"{n}\" n + 1]) else None`",
                "un pas donne `Some([morceau état_suivant])`, ou `None` à la fin : `fn pas(n) = if n < 10 then Some([\"{n}\" n + 1]) else None`",
            )
        };
        match (util::variant_name(returned).as_deref(), returned) {
            (Some("None"), _) => Ok(None),
            (Some("Some"), Value::Variant(v)) => match v.fields.first() {
                Some(Value::List(l)) if l.len() == 2 => {
                    let (Some(first), Some(next)) = (l.get(0), l.get(1)) else { return Err(wrong()) };
                    let piece = if self.events { encode_event(first)? } else { encode_chunk(first)? };
                    Ok(Some((piece, next.clone())))
                }
                _ => Err(wrong()),
            },
            _ => Err(wrong()),
        }
    }
}

// ----- the application ------------------------------------------------------------------

fn on_sse(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "on_sse", span)?;
    let path = text_arg(a, 1, "on_sse", span)?;
    crate::router::Pattern::parse(path).map_err(|e| error("on_sse", e, span))?;
    let handler = func_arg(a, 2, "on_sse", span)?;
    Options::read(a.get(3)).map_err(|e| error("on_sse", e, span))?;
    let options = a.get(3).filter(|o| matches!(o, Value::Record(_))).cloned().unwrap_or_else(|| util::record(vec![]));
    let given: Vec<Value> = field(&options, "middlewares").cloned().into_iter().collect();
    let (functions, natives) = route_middlewares(&given, 0, "on_sse", span)?;
    let r = util::record(vec![
        ("method", util::sym("get")),
        ("path", Value::text(path)),
        ("handler", util::record(vec![("events", handler.clone()), ("options", options)])),
        ("middlewares", Value::list(functions)),
        ("natives", Value::list(natives)),
    ]);
    Ok(push(app, "routes", r))
}

pub static ON_SSE: &[Builtin] = &[
    host!("on_sse", "on_sse(app path handler options)", 3, 4, on_sse,
        "The application with a route of Server-Sent Events (`EventSource` in the browser): `on_sse(app \"/events\" live)`. The handler gets the request and returns what to do when a client connects, made with `sse` (`[sse.join(\"orders\") sse.send(\"hello\")]`), or a response that refuses (`Err(:forbidden)`). The connection then stays open: `sse.publish(room event)` reaches its client. Options: `{keep_alive: 15}` (seconds between the comments that keep a quiet connection open; 0 for none), `{retry: 5000}` (what the browser waits before it connects again, in milliseconds), `{max_connections: 10000}` (on every worker; past it, 503), `{middlewares: [auth.login_required]}`.",
        "L'application avec une route de Server-Sent Events (`EventSource` dans le navigateur) : `on_sse(app \"/events\" direct)`. Le handler reçoit la requête et renvoie ce qu'il faut faire quand un client se connecte, construit avec `sse` (`[sse.join(\"commandes\") sse.send(\"bonjour\")]`), ou une réponse qui refuse (`Err(:forbidden)`). La connexion reste alors ouverte : `sse.publish(salon événement)` atteint son client. Options : `{keep_alive: 15}` (secondes entre les commentaires qui gardent ouverte une connexion silencieuse ; 0 pour aucun), `{retry: 5000}` (ce qu'attend le navigateur avant de se reconnecter, en millisecondes), `{max_connections: 10000}` (sur tous les workers ; au-delà, 503), `{middlewares: [auth.login_required]}`."),
    host!("stream", "stream(state step options)", 2, 3, stream,
        "A response whose body is made over time by a function: `step(state)` gives `Some([piece next_state])`, or `None` at the end; a piece is a text or bytes. The worker calls it when the client has taken what came before; `{every: 1000}`: not more often than every second. `{content_type: \"application/x-ndjson\"}` (text when not given). The request is over when it runs: put in the state what it needs.",
        "Une réponse dont le corps est fait au fil du temps par une fonction : `step(état)` donne `Some([morceau état_suivant])`, ou `None` à la fin ; un morceau est un texte ou des octets. Le worker l'appelle quand le client a pris ce qui précédait ; `{every: 1000}` : pas plus souvent que chaque seconde. `{content_type: \"application/x-ndjson\"}` (du texte quand il n'est pas donné). La requête est terminée quand elle tourne : mettez dans l'état ce dont elle a besoin."),
];

pub static SSE: &[Builtin] = &[
    host!("send", "sse.send(event)", 1, 1, send,
        "An action for the handler of `on_sse`: sends an event to the client that connects. A text is its data; a record says `{event data id retry comment}` (`data` that is not a text is sent as JSON); any other value is its data, as JSON.",
        "Une action pour le handler de `on_sse` : envoie un événement au client qui se connecte. Un texte est sa donnée ; un enregistrement dit `{event data id retry comment}` (une `data` qui n'est pas un texte part en JSON) ; toute autre valeur est sa donnée, en JSON."),
    host!("join", "sse.join(room)", 1, 1, join,
        "An action for the handler of `on_sse`: puts the client in a room. It then gets what is published there, from any worker. It leaves its rooms when it goes.",
        "Une action pour le handler de `on_sse` : met le client dans un salon. Il reçoit alors ce qui y est publié, depuis n'importe quel worker. Il quitte ses salons quand il s'en va."),
    host!("publish", "sse.publish(room event)", 2, 2, publish,
        "Sends an event to every client of a room, at once, from any handler (a route after a `POST`, `on_start`, a task): `sse.publish(\"orders\" {event: \"paid\" data: {id: 42} id: \"42\"})`. Returns how many clients got it.",
        "Envoie un événement à chaque client d'un salon, tout de suite, depuis n'importe quel handler (une route après un `POST`, `on_start`, une tâche) : `sse.publish(\"commandes\" {event: \"paid\" data: {id: 42} id: \"42\"})`. Renvoie combien de clients l'ont reçu."),
    host!("count", "sse.count(room)", 1, 1, count,
        "How many clients a room has, on every worker.",
        "Combien de clients a un salon, sur tous les workers."),
    host!("stream", "sse.stream(state step options)", 2, 3, sse_stream,
        "A response of Server-Sent Events made by a function: `step(state)` gives `Some([event next_state])`, or `None` at the end. The worker calls it when the client has taken the event before; `{every: 1000}`: not more often than every second; `{keep_alive: 15}` as for `on_sse`. The request is over when it runs: put in the state what it needs.",
        "Une réponse de Server-Sent Events faite par une fonction : `step(état)` donne `Some([événement état_suivant])`, ou `None` à la fin. Le worker l'appelle quand le client a pris l'événement d'avant ; `{every: 1000}` : pas plus souvent que chaque seconde ; `{keep_alive: 15}` comme pour `on_sse`. La requête est terminée quand elle tourne : mettez dans l'état ce dont elle a besoin."),
];

pub fn install(it: &mut Interp) {
    util::define(it, ON_SSE);
    util::namespace(it, "sse", SSE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_as_browsers_read_them() {
        let text = |s: &str| String::from_utf8(encode_event(&Value::text(s)).unwrap()).unwrap();
        assert_eq!(text("hello"), "data: hello\n\n");
        assert_eq!(text("two\nlines\r\nthree"), "data: two\ndata: lines\ndata: three\n\n");
        let r = util::record(vec![
            ("event", Value::text("paid")),
            ("id", Value::text("42")),
            ("retry", Value::Int(5000)),
            ("data", util::record(vec![("id", Value::Int(42))])),
        ]);
        assert_eq!(String::from_utf8(encode_event(&r).unwrap()).unwrap(), "event: paid\nid: 42\nretry: 5000\ndata: {\"id\":42}\n\n");
        // A record with other fields is data, as JSON.
        let data = util::record(vec![("id", Value::Int(7)), ("name", Value::text("Ada"))]);
        assert_eq!(String::from_utf8(encode_event(&data).unwrap()).unwrap(), "data: {\"id\":7,\"name\":\"Ada\"}\n\n");
        assert_eq!(String::from_utf8(encode_event(&util::record(vec![("comment", Value::text("hi"))])).unwrap()).unwrap(), ": hi\n\n");
        // What would break the stream is refused.
        assert!(encode_event(&util::record(vec![("event", Value::text("a\nb")), ("data", Value::text("x"))])).is_err());
        assert!(encode_event(&util::record(vec![("id", Value::text("1\n2")), ("data", Value::text("x"))])).is_err());
        assert!(encode_event(&util::record(vec![("retry", Value::text("soon"))])).is_err());
    }

    #[test]
    fn a_room_forgets_who_left() {
        let events = Events::default();
        let (a, b) = (Feed::new(None, None), Feed::new(None, None));
        events.join("r", &a);
        events.join("r", &b);
        assert_eq!((events.count("r"), events.publish("r", b"data: 1\n\n")), (2, 2));
        drop(b);
        assert_eq!((events.count("r"), events.publish("r", b"data: 2\n\n")), (1, 1));
        assert_eq!(a.waiting(), 18);
        drop(a);
        assert_eq!(events.publish("r", b"x"), 0);
        assert_eq!(events.count("nobody"), 0);
    }
}
