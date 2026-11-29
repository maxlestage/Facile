//! WebSocket in Rythme: `on_ws(app "/chat" handler)` and the actions of `ws`.
//!
//! The handler of a socket is a function of one event,
//! `{type id req rooms text binary data code reason json}`, where `type` is
//! `:open`, `:message` or `:close`. It changes nothing itself: it returns
//! what to do, a list of actions made with `ws` (`[ws.join("chat")
//! ws.send("hello")]`), done in order by the engine. `ws.publish` and
//! `ws.count` are for the other handlers (an ordinary route that tells a
//! room what just happened).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facile_core::host;
use facile_core::json::{parse_json, to_json_text};
use facile_core::util::{self, error, field, func_arg, name_of, text_arg, tr, variant_name};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Shape, Value};

use super::app::{app_arg, push, route_middlewares};
use super::respond;
use crate::http::Request;
use crate::server::ws::{sendable, Event, Hub, Out, MAX_ROOMS, MAX_ROOM_NAME};

/// The largest message when the route does not say: 1 MiB.
pub const DEFAULT_MAX_MESSAGE: usize = 1 << 20;
/// The largest `max_message` a route may ask for: 64 MiB.
pub const MAX_MESSAGE: i64 = 64 << 20;
const DEFAULT_IDLE: u64 = 90;
const DEFAULT_PING: u64 = 30;
const DEFAULT_MAX_CONNECTIONS: usize = 10_000;

/// The pages whose sockets a route accepts.
#[derive(Clone, Debug, PartialEq)]
enum Origin {
    /// The page comes from the address the handshake was sent to.
    Same,
    Any,
    /// `https://chat.example.com`.
    Exactly(String),
}

/// The options of `on_ws(app path handler options)`, read.
#[derive(Clone, Debug)]
pub struct Options {
    origins: Vec<Origin>,
    protocols: Vec<String>,
    pub max_message: usize,
    pub idle: Duration,
    pub ping: Duration,
    pub max_connections: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            origins: vec![Origin::Same],
            protocols: Vec::new(),
            max_message: DEFAULT_MAX_MESSAGE,
            idle: Duration::from_secs(DEFAULT_IDLE),
            ping: Duration::from_secs(DEFAULT_PING),
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }
}

const KNOWN: [&str; 7] = ["origins", "protocols", "max_message", "idle", "ping", "max_connections", "middlewares"];

fn origin_of(v: &Value) -> Option<Origin> {
    match v {
        Value::Symbol(s) if &*s.name() == "same" => Some(Origin::Same),
        Value::Symbol(s) if &*s.name() == "any" => Some(Origin::Any),
        Value::Text(t) if &**t == "*" => Some(Origin::Any),
        Value::Text(t) if t.contains("://") => Some(Origin::Exactly(t.trim_end_matches('/').to_ascii_lowercase())),
        _ => None,
    }
}

impl Options {
    /// Reads the options as the application wrote them; what is wrong is
    /// said with what to write instead.
    pub fn read(v: Option<&Value>) -> Result<Options, String> {
        let mut o = Options::default();
        let r = match v {
            None | Some(Value::Unit) => return Ok(o),
            Some(Value::Record(r)) => r,
            Some(other) => {
                return Err(tr(
                    &format!(
                        "the options are a record (`{{origins: [\"https://chat.example.com\"] max_message: 65536}}`), not {}",
                        util::short(other)
                    ),
                    &format!(
                        "les options sont un enregistrement (`{{origins: [\"https://chat.example.com\"] max_message: 65536}}`), pas {}",
                        util::short(other)
                    ),
                ))
            }
        };
        for (k, v) in r.iter() {
            let seconds = |name: &str| match v {
                Value::Int(n) if (0..=86_400).contains(n) => Ok(Duration::from_secs(*n as u64)),
                _ => Err(tr(
                    &format!("`{name}` is a number of seconds, 0 for never: `{{{name}: 60}}`"),
                    &format!("`{name}` est un nombre de secondes, 0 pour jamais : `{{{name}: 60}}`"),
                )),
            };
            match &**k {
                "origins" => {
                    let items: Vec<Value> = match v {
                        Value::List(l) => l.iter().cloned().collect(),
                        one => vec![one.clone()],
                    };
                    o.origins = items.iter().map(origin_of).collect::<Option<Vec<_>>>().filter(|l| !l.is_empty()).ok_or_else(|| {
                        tr(
                            "`origins` lists the sites whose pages may open a socket: `[\"https://chat.example.com\"]`, with `:same` for the application's own address, or `:any` for every site",
                            "`origins` liste les sites dont les pages peuvent ouvrir un socket : `[\"https://chat.example.com\"]`, avec `:same` pour l'adresse de l'application elle-même, ou `:any` pour tous les sites",
                        )
                    })?;
                }
                "protocols" => {
                    let names = match v {
                        Value::List(l) => l.iter().map(name_of).collect::<Option<Vec<String>>>(),
                        _ => None,
                    };
                    o.protocols = names.filter(|l| l.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_graphic() && b != b','))).ok_or_else(|| {
                        tr(
                            "`protocols` lists the subprotocols the route speaks: `[\"chat.v1\"]`",
                            "`protocols` liste les sous-protocoles que la route parle : `[\"chat.v1\"]`",
                        )
                    })?;
                }
                "max_message" => match v {
                    Value::Int(n) if (1..=MAX_MESSAGE).contains(n) => o.max_message = *n as usize,
                    _ => {
                        return Err(tr(
                            "`max_message` is the largest message, in bytes, from 1 to 67108864 (64 MiB): `{max_message: 65536}`",
                            "`max_message` est le plus grand message, en octets, de 1 à 67108864 (64 Mio) : `{max_message: 65536}`",
                        ))
                    }
                },
                "idle" => o.idle = seconds("idle")?,
                "ping" => o.ping = seconds("ping")?,
                "max_connections" => match v {
                    Value::Int(n) if *n > 0 => o.max_connections = usize::try_from(*n).unwrap_or(usize::MAX),
                    _ => {
                        return Err(tr(
                            "`max_connections` is the most sockets open at once on the route, above 0: `{max_connections: 1000}`",
                            "`max_connections` est le nombre maximal de sockets ouverts à la fois sur la route, au-dessus de 0 : `{max_connections: 1000}`",
                        ))
                    }
                },
                "middlewares" => {}
                other => {
                    return Err(tr(
                        &format!("`{other}` is not an option of `on_ws`: its options are {}", KNOWN.join(", ")),
                        &format!("`{other}` n'est pas une option de `on_ws` : ses options sont {}", KNOWN.join(", ")),
                    ))
                }
            }
        }
        Ok(o)
    }

    /// Whether the page that asks for the socket may have it. A client that
    /// is not a browser sends no `Origin`: it is not a page of another site.
    pub fn origin_allowed(&self, req: &Request) -> bool {
        let Some(origin) = req.header("origin") else { return true };
        let origin = origin.trim().trim_end_matches('/');
        self.origins.iter().any(|o| match o {
            Origin::Any => true,
            Origin::Exactly(site) => site.eq_ignore_ascii_case(origin),
            Origin::Same => match (origin.split_once("://"), req.header("host")) {
                (Some((_, authority)), Some(host)) => authority.eq_ignore_ascii_case(host.trim()),
                _ => false,
            },
        })
    }

    /// The first subprotocol the client offers that the route speaks.
    pub fn protocol<'a>(&self, req: &'a Request) -> Option<&'a str> {
        if self.protocols.is_empty() {
            return None;
        }
        req.header_pairs()
            .filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-protocol"))
            .flat_map(|(_, v)| v.split(','))
            .map(str::trim)
            .find(|offered| self.protocols.iter().any(|p| p == offered))
    }
}

/// A WebSocket route of a worker.
pub struct Route {
    pub handler: Value,
    pub options: Options,
    /// The sockets open on the route, on every worker.
    pub open: Arc<AtomicUsize>,
}

/// What a worker keeps for one socket.
pub struct SocketState {
    pub route: Rc<Route>,
    /// The request of the handshake, as the handler of each event sees it.
    pub req: Value,
    /// The rooms of the socket, as the events show them.
    rooms: Value,
}

impl SocketState {
    pub fn new(route: Rc<Route>, req: Value) -> SocketState {
        SocketState { route, req, rooms: EMPTY_LIST.with(|l| l.clone()) }
    }
}

thread_local! {
    /// The rooms of the application this thread runs.
    static HUB: RefCell<Option<Arc<Hub>>> = const { RefCell::new(None) };
    /// The text of the message whose handler runs: `event.json()` reads it.
    static MESSAGE: Cell<(*const u8, usize)> = const { Cell::new((std::ptr::null(), 0)) };
    /// The request the last middleware of a handshake gave to `next`.
    static WELCOMED: RefCell<Option<Value>> = const { RefCell::new(None) };
    static EVENT: Rc<Shape> = Rc::new(Shape::new(
        ["type", "id", "req", "rooms", "text", "binary", "data", "code", "reason", "json"].iter().map(|k| Rc::from(*k)).collect(),
    ));
    static EMPTY_LIST: Value = Value::list(Vec::new());
    static EMPTY_TEXT: Value = Value::text("");
    static TYPES: [Value; 3] = [util::sym("open"), util::sym("message"), util::sym("close")];
    static SEND: Rc<Shape> = shape(&["ws", "text"]);
    static BINARY: Rc<Shape> = shape(&["ws", "data"]);
    static ROOM: Rc<Shape> = shape(&["ws", "room"]);
    static BROADCAST: Rc<Shape> = shape(&["ws", "room", "text", "except"]);
    static BROADCAST_BINARY: Rc<Shape> = shape(&["ws", "room", "data", "except"]);
    static CLOSE: Rc<Shape> = shape(&["ws", "code", "text"]);
}

/// The hub of the last application loaded: for the threads of Rythme's
/// tasks (`async fn`), which load no application themselves.
static LAST_HUB: Mutex<Option<Arc<Hub>>> = Mutex::new(None);

fn shape(keys: &[&str]) -> Rc<Shape> {
    Rc::new(Shape::new(keys.iter().map(|k| Rc::from(*k)).collect()))
}

/// Tells this thread the rooms of the application it loaded.
pub fn set_hub(hub: Option<Arc<Hub>>) {
    if let Some(h) = &hub {
        *LAST_HUB.lock().unwrap_or_else(|e| e.into_inner()) = Some(h.clone());
    }
    HUB.with(|h| *h.borrow_mut() = hub);
}

fn hub(f: &str, span: Span) -> Fallible<Arc<Hub>> {
    let here = HUB.with(|h| h.borrow().clone());
    // A thread of Rythme's tasks loaded no application: the rooms are those of the process's.
    let found =
        here.or_else(|| if crate::runtime::loaded_here() { None } else { LAST_HUB.lock().unwrap_or_else(|e| e.into_inner()).clone() });
    found.ok_or_else(|| {
        error(
            f,
            tr(
                "the application has no WebSocket route, so no room: add one with `on_ws(app \"/live\" handler)`",
                "l'application n'a pas de route WebSocket, donc pas de salon : ajoutez-en une avec `on_ws(app \"/live\" handler)`",
            ),
            span,
        )
    })
}

// ----- the application ------------------------------------------------------

fn on_ws(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "on_ws", span)?;
    let path = text_arg(a, 1, "on_ws", span)?;
    crate::router::Pattern::parse(path).map_err(|e| error("on_ws", e, span))?;
    let handler = func_arg(a, 2, "on_ws", span)?;
    Options::read(a.get(3)).map_err(|e| error("on_ws", e, span))?;
    let options = a.get(3).filter(|o| matches!(o, Value::Record(_))).cloned().unwrap_or_else(|| util::record(vec![]));
    let given: Vec<Value> = field(&options, "middlewares").cloned().into_iter().collect();
    let (functions, natives) = route_middlewares(&given, 0, "on_ws", span)?;
    let r = util::record(vec![
        ("method", util::sym("get")),
        ("path", Value::text(path)),
        ("handler", util::record(vec![("socket", handler.clone()), ("options", options)])),
        ("middlewares", Value::list(functions)),
        ("natives", Value::list(natives)),
        ("at", crate::host::app::place(span)),
    ]);
    Ok(push(app, "routes", r))
}

pub static ON_WS: &[Builtin] = &[host!("on_ws", "on_ws(app path handler options)", 3, 4, on_ws,
    "The application with a WebSocket route: `on_ws(app \"/chat/:name\" chat)`. The handler gets each event of a socket, `{type id req rooms text binary data code reason json}` where `type` is `:open`, `:message` or `:close`, and returns the list of what to do, made with `ws` (`[ws.send(\"hello\")]`, or `[]`). Optional: `{origins: [\"https://chat.example.com\"]}` (the sites whose pages may connect: the application's own address when not given, `:any` for all), `{max_message: 65536}` (bytes, 1 MiB when not given), `{idle: 90}` (a socket silent for that many seconds is closed), `{ping: 30}` (a silent socket is pinged this often; 0 for never), `{max_connections: 10000}`, `{protocols: [\"chat.v1\"]}`, `{middlewares: [auth.login_required]}`.",
    "L'application avec une route WebSocket : `on_ws(app \"/chat/:nom\" chat)`. Le handler reçoit chaque événement d'un socket, `{type id req rooms text binary data code reason json}` où `type` vaut `:open`, `:message` ou `:close`, et renvoie la liste de ce qu'il faut faire, construite avec `ws` (`[ws.send(\"bonjour\")]`, ou `[]`). En option : `{origins: [\"https://chat.example.com\"]}` (les sites dont les pages peuvent se connecter : l'adresse de l'application elle-même par défaut, `:any` pour tous), `{max_message: 65536}` (en octets, 1 Mio par défaut), `{idle: 90}` (un socket silencieux pendant ce nombre de secondes est fermé), `{ping: 30}` (un socket silencieux reçoit un ping à cet intervalle ; 0 pour jamais), `{max_connections: 10000}`, `{protocols: [\"chat.v1\"]}`, `{middlewares: [auth.login_required]}`.")];

// ----- the handshake --------------------------------------------------------

fn welcome(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    WELCOMED.with(|w| *w.borrow_mut() = a.first().cloned());
    Ok(respond::response_value(101, Vec::new(), ""))
}

/// What the middlewares of a WebSocket route run last: it accepts the
/// handshake, and keeps the request it was given for the events.
pub static WELCOME: Builtin = host!(
    "welcome",
    "welcome(req)",
    1,
    1,
    welcome,
    "Accepts the handshake of a socket (what `next` reaches on a WebSocket route).",
    "Accepte la poignée de main d'un socket (ce que `next` atteint sur une route WebSocket)."
);

/// Forgets the request of a handshake before its middlewares run.
pub fn forget_welcomed() {
    WELCOMED.with(|w| *w.borrow_mut() = None);
}

/// The request the middlewares let through, when they did.
pub fn welcomed() -> Option<Value> {
    WELCOMED.with(|w| w.borrow_mut().take())
}

// ----- events ---------------------------------------------------------------

fn event_json(it: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    let (p, n) = MESSAGE.with(|m| m.get());
    if p.is_null() {
        return Ok(it.err(Value::text(&tr("this event has no message", "cet événement n'a pas de message"))));
    }
    // SAFETY: `with_message` set the pointer to a text that lives until it returns,
    // and resets it before; handlers only run inside it, on this thread.
    let bytes = unsafe { std::slice::from_raw_parts(p, n) };
    Ok(match parse_json(it, bytes) {
        Ok(v) => it.ok(v),
        Err(e) => it.err(Value::text(&tr(&format!("the message is not JSON: {e}"), &format!("le message n'est pas du JSON : {e}")))),
    })
}

pub static EVENT_JSON: Builtin = host!(
    "json",
    "event.json()",
    0,
    0,
    event_json,
    "The text of a message read as JSON: `Ok(value)` or `Err(message)`.",
    "Le texte d'un message lu comme du JSON : `Ok(valeur)` ou `Err(message)`."
);

/// Runs `f` (the handler of an event) with `text` as the message `event.json()` reads.
pub fn with_message<R>(text: Option<&str>, f: impl FnOnce() -> R) -> R {
    let now = text.map_or((std::ptr::null(), 0), |t| (t.as_ptr(), t.len()));
    let before = MESSAGE.with(|m| m.replace(now));
    let out = f();
    MESSAGE.with(|m| m.set(before));
    out
}

/// The record the handler of a socket gets for an event.
pub fn event_value(id: u64, state: &SocketState, event: &Event<'_>) -> Value {
    let empty = || EMPTY_TEXT.with(|t| t.clone());
    let none = || EMPTY_LIST.with(|l| l.clone());
    let (kind, text, binary, data, code, reason) = match event {
        Event::Open => (0, empty(), false, none(), 0, empty()),
        Event::Text(t) => (1, Value::text(t), false, none(), 0, empty()),
        Event::Binary(b) => (1, empty(), true, Value::list(b.iter().map(|x| Value::Int(*x as i64)).collect()), 0, empty()),
        Event::Close { code, reason } => (2, empty(), false, none(), *code as i64, Value::text(reason)),
    };
    let vals = vec![
        TYPES.with(|t| t[kind].clone()),
        Value::Int(id as i64),
        state.req.clone(),
        state.rooms.clone(),
        text,
        Value::Bool(binary),
        data,
        Value::Int(code),
        reason,
        Value::Builtin(&EVENT_JSON),
    ];
    Value::Record(Rc::new(Record::with_shape(EVENT.with(|s| s.clone()), vals)))
}

// ----- actions --------------------------------------------------------------

fn action(shape: &'static std::thread::LocalKey<Rc<Shape>>, kind: &str, rest: impl IntoIterator<Item = Value>) -> Value {
    let vals = std::iter::once(util::sym(kind)).chain(rest);
    Value::Record(Rc::new(util::shaped(shape.with(|s| s.clone()), vals)))
}

/// A message as a socket gets it: a text as it is, any other value as JSON.
fn message(v: &Value) -> Value {
    match v {
        Value::Text(_) => v.clone(),
        other => Value::Text(to_json_text(other).into()),
    }
}

/// The bytes of a list of whole numbers from 0 to 255.
fn bytes_of(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::List(l) => l
            .iter()
            .map(|x| match x {
                Value::Int(n) if (0..=255).contains(n) => Some(*n as u8),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn bytes_arg(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<Value> {
    match a.get(i) {
        Some(v) if bytes_of(v).is_some() => Ok(v.clone()),
        _ => Err(error(
            f,
            tr(
                "a binary message is a list of bytes, whole numbers from 0 to 255: `bytes(\"text\")`, `[137 80 78 71]`",
                "un message binaire est une liste d'octets, des nombres entiers de 0 à 255 : `bytes(\"texte\")`, `[137 80 78 71]`",
            ),
            span,
        )),
    }
}

fn room_arg<'a>(a: &'a [Value], i: usize, f: &str, span: Span) -> Fallible<&'a Value> {
    match a.get(i) {
        Some(v @ Value::Text(t)) if !t.is_empty() && t.len() <= MAX_ROOM_NAME => Ok(v),
        _ => Err(error(
            f,
            tr(
                &format!("a room is named by a text of 1 to {MAX_ROOM_NAME} bytes: `\"chat\"`, `\"order:42\"`"),
                &format!("un salon est nommé par un texte de 1 à {MAX_ROOM_NAME} octets : `\"chat\"`, `\"commande:42\"`"),
            ),
            span,
        )),
    }
}

/// `{except: event.id binary: true}`: the socket left out, and whether the message is bytes.
fn broadcast_options(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<(i64, bool)> {
    let wrong = || {
        error(
            f,
            tr(
                "the options are `{except: event.id}` (every socket of the room but this one) and `{binary: true}` (the message is a list of bytes)",
                "les options sont `{except: event.id}` (tous les sockets du salon sauf celui-ci) et `{binary: true}` (le message est une liste d'octets)",
            ),
            span,
        )
    };
    let Some(o) = a.get(i) else { return Ok((0, false)) };
    let Value::Record(r) = o else { return Err(wrong()) };
    let (mut except, mut binary) = (0, false);
    for (k, v) in r.iter() {
        match (&**k, v) {
            ("except", Value::Int(n)) if *n >= 0 => except = *n,
            ("binary", Value::Bool(b)) => binary = *b,
            _ => return Err(wrong()),
        }
    }
    Ok((except, binary))
}

fn send(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    Ok(action(&SEND, "send", [message(&a[0])]))
}

fn send_json(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    Ok(action(&SEND, "send", [Value::Text(to_json_text(&a[0]).into())]))
}

fn send_binary(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    Ok(action(&BINARY, "binary", [bytes_arg(a, 0, "ws.send_binary", span)?]))
}

fn join(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    Ok(action(&ROOM, "join", [room_arg(a, 0, "ws.join", span)?.clone()]))
}

fn leave(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    Ok(action(&ROOM, "leave", [room_arg(a, 0, "ws.leave", span)?.clone()]))
}

fn broadcast(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let room = room_arg(a, 0, "ws.broadcast", span)?.clone();
    let (except, binary) = broadcast_options(a, 2, "ws.broadcast", span)?;
    if binary {
        let data = bytes_arg(a, 1, "ws.broadcast", span)?;
        return Ok(action(&BROADCAST_BINARY, "broadcast_binary", [room, data, Value::Int(except)]));
    }
    Ok(action(&BROADCAST, "broadcast", [room, message(&a[1]), Value::Int(except)]))
}

fn close(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let code = match a.first() {
        None => 1000,
        Some(Value::Int(n)) if u16::try_from(*n).is_ok_and(sendable) => *n,
        Some(_) => {
            return Err(error(
                "ws.close",
                tr(
                    "the code of a close is 1000 (done), 1001 (going away), 1008 (refused), 1011 (an error), or a code of yours from 3000 to 4999: `ws.close(4001 \"kicked\")`",
                    "le code d'une fermeture est 1000 (terminé), 1001 (départ), 1008 (refusé), 1011 (une erreur), ou un code à vous de 3000 à 4999 : `ws.close(4001 \"exclu\")`",
                ),
                span,
            ))
        }
    };
    let reason = match a.get(1) {
        None => EMPTY_TEXT.with(|t| t.clone()),
        Some(v @ Value::Text(t)) if t.len() <= 123 => v.clone(),
        Some(_) => {
            return Err(error(
                "ws.close",
                tr("the reason of a close is a text of at most 123 bytes", "la raison d'une fermeture est un texte d'au plus 123 octets"),
                span,
            ))
        }
    };
    Ok(action(&CLOSE, "close", [Value::Int(code), reason]))
}

fn publish(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    // It changes what sockets get: never the same response twice.
    util::mark_impure();
    let Value::Text(room) = room_arg(a, 0, "ws.publish", span)? else { unreachable!() };
    let (except, binary) = broadcast_options(a, 2, "ws.publish", span)?;
    let hub = hub("ws.publish", span)?;
    let reached = if binary {
        let data = bytes_arg(a, 1, "ws.publish", span)?;
        hub.publish(room, true, &bytes_of(&data).unwrap_or_default(), except as u64)
    } else {
        match &a[1] {
            Value::Text(t) => hub.publish(room, false, t.as_bytes(), except as u64),
            other => hub.publish(room, false, to_json_text(other).as_bytes(), except as u64),
        }
    };
    Ok(Value::Int(reached as i64))
}

fn count(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    // Sockets come and go: what reads their number is not kept.
    util::mark_impure();
    let Value::Text(room) = room_arg(a, 0, "ws.count", span)? else { unreachable!() };
    Ok(Value::Int(hub("ws.count", span)?.count(room) as i64))
}

pub static WS: &[Builtin] = &[
    host!("send", "ws.send(message)", 1, 1, send,
        "An action for the handler of a socket: sends a message to the socket of the event. A text is sent as it is, any other value as JSON.",
        "Une action pour le handler d'un socket : envoie un message au socket de l'événement. Un texte part tel quel, toute autre valeur en JSON."),
    host!("send_json", "ws.send_json(value)", 1, 1, send_json,
        "An action: sends a value as JSON to the socket of the event (a text too: `\"hi\"` is sent with its quotes).",
        "Une action : envoie une valeur en JSON au socket de l'événement (un texte aussi : `\"salut\"` part avec ses guillemets)."),
    host!("send_binary", "ws.send_binary(bytes)", 1, 1, send_binary,
        "An action: sends a binary message, a list of bytes (`bytes(\"text\")`, `[137 80 78 71]`).",
        "Une action : envoie un message binaire, une liste d'octets (`bytes(\"texte\")`, `[137 80 78 71]`)."),
    host!("join", "ws.join(room)", 1, 1, join,
        "An action: puts the socket of the event in a room. It then gets what is broadcast or published there, on whichever worker. A socket leaves its rooms when it closes.",
        "Une action : met le socket de l'événement dans un salon. Il reçoit alors ce qui y est diffusé ou publié, sur n'importe quel worker. Un socket quitte ses salons quand il se ferme."),
    host!("leave", "ws.leave(room)", 1, 1, leave,
        "An action: takes the socket of the event out of a room.", "Une action : sort le socket de l'événement d'un salon."),
    host!("broadcast", "ws.broadcast(room message options)", 2, 3, broadcast,
        "An action: sends a message to every socket of a room, the sender too if it is in it. Optional: `{except: event.id}` (all but this socket), `{binary: true}` (the message is a list of bytes).",
        "Une action : envoie un message à tous les sockets d'un salon, l'émetteur aussi s'il y est. En option : `{except: event.id}` (tous sauf ce socket), `{binary: true}` (le message est une liste d'octets)."),
    host!("close", "ws.close(code reason)", 0, 2, close,
        "An action: closes the socket of the event, with a code (1000 when not given; yours go from 3000 to 4999) and a short reason. What follows it in the list is not sent.",
        "Une action : ferme le socket de l'événement, avec un code (1000 par défaut ; les vôtres vont de 3000 à 4999) et une courte raison. Ce qui la suit dans la liste n'est pas envoyé."),
    host!("publish", "ws.publish(room message options)", 2, 3, publish,
        "Sends a message to every socket of a room, at once, from any handler (an ordinary route after a `POST`, `on_start`, a task): `ws.publish(\"orders\" {id: 42 state: \"paid\"})`. Returns how many sockets are in the room. Same message and options as `ws.broadcast`.",
        "Envoie un message à tous les sockets d'un salon, tout de suite, depuis n'importe quel handler (une route ordinaire après un `POST`, `on_start`, une tâche) : `ws.publish(\"commandes\" {id: 42 etat: \"payee\"})`. Renvoie le nombre de sockets du salon. Même message et mêmes options que `ws.broadcast`."),
    host!("count", "ws.count(room)", 1, 1, count,
        "How many sockets are in a room, on every worker.", "Le nombre de sockets d'un salon, sur tous les workers."),
];

fn not_actions(v: &Value) -> String {
    tr(
        &format!("the handler of `on_ws` returns the list of what to do, made with `ws`: `[ws.send(\"hello\") ws.join(\"chat\")]`, or `[]` for nothing; it returned {}", util::short(v)),
        &format!("le handler de `on_ws` renvoie la liste de ce qu'il faut faire, construite avec `ws` : `[ws.send(\"bonjour\") ws.join(\"salon\")]`, ou `[]` pour rien ; il a renvoyé {}", util::short(v)),
    )
}

/// Does what the handler of an event returned, in order.
pub fn perform(v: &Value, out: &mut Out<'_>, state: &mut SocketState) -> Result<(), String> {
    let mut moved = false;
    let done = run(v, out, &mut moved);
    if moved {
        // The rooms changed: the next events show the new list.
        state.rooms = Value::list(out.rooms().iter().map(|r| Value::text(r)).collect());
    }
    done
}

fn run(v: &Value, out: &mut Out<'_>, moved: &mut bool) -> Result<(), String> {
    match v {
        Value::Unit => Ok(()),
        Value::List(l) => l.iter().try_for_each(|x| run(x, out, moved)),
        Value::Record(r) => match r.get("ws") {
            Some(Value::Symbol(kind)) => one(&kind.name(), r, v, out, moved),
            _ => Err(not_actions(v)),
        },
        Value::Variant(_) => match variant_name(v).as_deref() {
            Some("None") => Ok(()),
            Some("Some" | "Ok") => run(&util::payload(v), out, moved),
            _ => Err(not_actions(v)),
        },
        _ => Err(not_actions(v)),
    }
}

fn one(kind: &str, r: &Record, v: &Value, out: &mut Out<'_>, moved: &mut bool) -> Result<(), String> {
    let text = |k: &str| match r.get(k) {
        Some(Value::Text(t)) => Ok(t),
        _ => Err(not_actions(v)),
    };
    let bytes = || r.get("data").and_then(bytes_of).ok_or_else(|| not_actions(v));
    let except = match r.get("except") {
        Some(Value::Int(n)) if *n > 0 => *n as u64,
        _ => 0,
    };
    match kind {
        "send" => out.text(text("text")?),
        "binary" => out.binary(&bytes()?),
        "join" => {
            *moved = true;
            if !out.join(text("room")?) {
                return Err(tr(
                    &format!("a socket is in at most {MAX_ROOMS} rooms, named by 1 to {MAX_ROOM_NAME} bytes"),
                    &format!("un socket est dans au plus {MAX_ROOMS} salons, nommés par 1 à {MAX_ROOM_NAME} octets"),
                ));
            }
        }
        "leave" => {
            *moved = true;
            out.leave(text("room")?);
        }
        "broadcast" => out.broadcast(text("room")?, false, text("text")?.as_bytes(), except),
        "broadcast_binary" => out.broadcast(text("room")?, true, &bytes()?, except),
        "close" => {
            let code = match r.get("code") {
                Some(Value::Int(n)) => u16::try_from(*n).unwrap_or(1000),
                _ => 1000,
            };
            out.close(code, r.get("text").and_then(|t| if let Value::Text(t) = t { Some(&**t) } else { None }).unwrap_or(""));
        }
        _ => return Err(not_actions(v)),
    }
    Ok(())
}

pub fn install(it: &mut Interp) {
    util::define(it, ON_WS);
    util::namespace(it, "ws", WS);
}
