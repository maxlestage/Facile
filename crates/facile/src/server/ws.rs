//! WebSocket (RFC 6455) in the engine: the frames of a connection that left
//! HTTP, and the rooms the workers share.
//!
//! A socket lives on the worker that accepted it. What the application
//! decides (accepting a handshake, what to do with a message) is asked to
//! the [`Service`]; what it asks back (send, join a room, broadcast, close)
//! goes through [`Out`]. A broadcast reaches the sockets of every worker:
//! the [`Hub`] knows which workers have sockets in a room, gives each of them
//! the frame in its inbox and wakes it. Inboxes are filled under one lock,
//! so every socket of a room gets the messages of the room in the same order.
//!
//! Nothing here runs for an application without a WebSocket route: its
//! service has no hub, and the engine never looks for an upgrade.

use std::any::Any;
use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use mio::{Poll, Waker};
use rustc_hash::FxHashMap;
use slab::Slab;

use super::{flush, interest, recv, remove, Conn, Service};
use crate::http::Request;

pub const TEXT: u8 = 1;
pub const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// The largest header of a frame sent by a client: two bytes, eight of
/// length, four of mask.
const MAX_HEAD: usize = 14;

/// Frames are not read while this much waits to be written to the client.
const PAUSE: usize = 1 << 20;

/// A socket that lets this much of the rooms' messages wait is closed: its
/// client does not read.
pub const MAX_WAITING: usize = 4 << 20;

/// How long a socket waits for the client's answer to a close.
const LINGER: Duration = Duration::from_secs(3);

/// The most rooms one socket is in, and the longest name of a room.
pub const MAX_ROOMS: usize = 256;
pub const MAX_ROOM_NAME: usize = 200;

/// `Sec-WebSocket-Accept` for a `Sec-WebSocket-Key`.
pub fn accept_key(key: &str) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(key.trim().as_bytes());
    h.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let digest = h.finalize();
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(28);
    for chunk in digest.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= chunk.len() { ALPHABET[(n >> shift) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Writes one whole frame, as a server sends it (not masked).
pub fn write_frame(op: u8, payload: &[u8], out: &mut Vec<u8>) {
    out.reserve(payload.len() + 10);
    out.push(0x80 | op);
    match payload.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= 0xffff => {
            out.push(126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
}

/// A close frame: the code, then a reason of at most 123 bytes.
fn write_close(code: u16, reason: &str, out: &mut Vec<u8>) {
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let mut payload = [0u8; 125];
    payload[..2].copy_from_slice(&code.to_be_bytes());
    payload[2..2 + end].copy_from_slice(&reason.as_bytes()[..end]);
    write_frame(CLOSE, &payload[..2 + end], out);
}

/// Whether a close code may travel in a frame (RFC 6455, 7.4).
pub fn sendable(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

struct Head {
    fin: bool,
    op: u8,
    /// The length of the payload.
    len: usize,
    mask: [u8; 4],
    /// The length of the header itself.
    size: usize,
}

enum Parsed {
    /// The header has not all arrived.
    Partial,
    Frame(Head),
    /// Not what a client may send: the close code that says why.
    Bad(u16),
}

fn parse_head(buf: &[u8]) -> Parsed {
    if buf.len() < 2 {
        return Parsed::Partial;
    }
    let (b0, b1) = (buf[0], buf[1]);
    let op = b0 & 0x0f;
    let fin = b0 & 0x80 != 0;
    // No extension was negotiated: its bits stay empty. Clients mask what they send.
    if b0 & 0x70 != 0 || b1 & 0x80 == 0 || !matches!(op, 0 | TEXT | BINARY | CLOSE | PING | PONG) {
        return Parsed::Bad(1002);
    }
    let short = (b1 & 0x7f) as usize;
    // Control frames are short and whole.
    if op >= 8 && (short > 125 || !fin) {
        return Parsed::Bad(1002);
    }
    let (len, at) = match short {
        126 => {
            if buf.len() < 4 {
                return Parsed::Partial;
            }
            (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4)
        }
        127 => {
            if buf.len() < 10 {
                return Parsed::Partial;
            }
            let n = u64::from_be_bytes(buf[2..10].try_into().unwrap_or([0xff; 8]));
            if n > (usize::MAX >> 1) as u64 {
                return Parsed::Bad(1009);
            }
            (n as usize, 10)
        }
        n => (n, 2),
    };
    if buf.len() < at + 4 {
        return Parsed::Partial;
    }
    Parsed::Frame(Head { fin, op, len, mask: [buf[at], buf[at + 1], buf[at + 2], buf[at + 3]], size: at + 4 })
}

/// Takes the client's mask off a payload, eight bytes at a time.
fn unmask(payload: &mut [u8], mask: [u8; 4]) {
    let wide = u64::from_ne_bytes([mask[0], mask[1], mask[2], mask[3], mask[0], mask[1], mask[2], mask[3]]);
    let (eights, rest) = payload.as_chunks_mut::<8>();
    for eight in eights {
        *eight = (u64::from_ne_bytes(*eight) ^ wide).to_ne_bytes();
    }
    // Whole groups of eight bytes were unmasked: the mask starts again at its first byte.
    for (i, b) in rest.iter_mut().enumerate() {
        *b ^= mask[i & 3];
    }
}

/// What a service says of a handshake it accepted (it wrote the `101` response).
pub struct Accepted {
    /// The largest message, in bytes.
    pub max_message: usize,
    /// A socket from which nothing arrived for this long is closed (zero: never).
    pub idle: Duration,
    /// A silent socket is sent a ping this often (zero: never).
    pub ping: Duration,
    /// The sockets open on this route, on every worker: counted by the engine.
    pub open: Arc<AtomicUsize>,
    /// What the service keeps for this socket, given back with each event.
    pub state: Box<dyn Any>,
}

/// What happens to a socket.
pub enum Event<'a> {
    Open,
    Text(&'a str),
    Binary(&'a [u8]),
    /// The socket is over: the code the client gave (1005 without one), the
    /// one sent to it, or 1006 when the connection was lost.
    Close {
        code: u16,
        reason: &'a str,
    },
}

/// What the service keeps of a socket, taken out while its handler runs.
struct Session {
    req: Request,
    state: Box<dyn Any>,
}

/// A connection that speaks WebSocket.
pub(super) struct Socket {
    /// Its number, the same for no other socket of the process.
    id: u64,
    session: Option<Box<Session>>,
    max_message: usize,
    idle: Duration,
    ping: Duration,
    open: Arc<AtomicUsize>,
    /// When a frame last arrived, and when a ping was last sent.
    seen: Instant,
    pinged: Instant,
    /// The message arriving in several frames.
    partial: Vec<u8>,
    in_message: bool,
    partial_binary: bool,
    /// Bytes of a refused frame still to arrive, and to drop.
    skip: usize,
    /// The frames can no longer be told apart: what arrives is dropped.
    lost_track: bool,
    rooms: Vec<Arc<str>>,
    /// A close frame was sent, at this time; no other frame follows it.
    closing: Option<Instant>,
    /// The code and the reason the `Close` event tells.
    code: u16,
    reason: String,
    /// The `Close` event was given.
    closed: bool,
    /// Its client does not read: to be removed.
    lost: bool,
    /// In the list of the sockets to flush after the events.
    dirty: bool,
    /// Frames were left unread because too much waited to be written.
    paused: bool,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Socket {
    pub(super) fn new(a: Accepted, req: &Request) -> Box<Socket> {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let now = Instant::now();
        a.open.fetch_add(1, Ordering::Relaxed);
        Box::new(Socket {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            session: Some(Box::new(Session { req: req.clone(), state: a.state })),
            max_message: a.max_message,
            idle: a.idle,
            ping: a.ping,
            open: a.open,
            seen: now,
            pinged: now,
            partial: Vec::new(),
            in_message: false,
            partial_binary: false,
            skip: 0,
            lost_track: false,
            rooms: Vec::new(),
            closing: None,
            code: 1006,
            reason: String::new(),
            closed: false,
            lost: false,
            dirty: false,
            paused: false,
        })
    }

    /// Sends a close frame, once: nothing is sent after it.
    fn close(&mut self, code: u16, reason: &str, wbuf: &mut Vec<u8>) {
        if self.closing.is_none() {
            write_close(code, reason, wbuf);
            self.closing = Some(Instant::now());
            self.code = code;
            self.reason = reason.to_string();
        }
    }
}

// ----- rooms, shared by the workers ----------------------------------------

/// What a worker finds in its inbox.
enum Msg {
    /// A frame for every socket of a room, but the one numbered `except`.
    Room {
        room: Arc<str>,
        frame: Arc<[u8]>,
        except: u64,
    },
    Join {
        key: usize,
        id: u64,
        room: Arc<str>,
    },
    Leave {
        key: usize,
        id: u64,
        room: Arc<str>,
    },
}

struct Seat {
    inbox: Sender<Msg>,
    waker: Arc<Waker>,
    /// Set by who woke the worker, cleared by the worker before it reads its inbox.
    notified: Arc<AtomicBool>,
}

#[derive(Default)]
struct Inner {
    seats: Vec<Option<Seat>>,
    /// How many sockets each worker has in each room.
    rooms: HashMap<Arc<str>, Vec<u32>>,
    /// The sockets open on each WebSocket route.
    routes: HashMap<usize, Arc<AtomicUsize>>,
}

/// The rooms of an application, the same for all its workers.
#[derive(Default)]
pub struct Hub {
    inner: Mutex<Inner>,
}

thread_local! {
    /// The seat of this thread's worker in its hub.
    static SEAT: Cell<usize> = const { Cell::new(usize::MAX) };
}

impl Hub {
    /// The hub of the application numbered `seed`: its workers get the same one.
    pub fn of(seed: u64) -> Arc<Hub> {
        static HUBS: OnceLock<Mutex<HashMap<u64, Arc<Hub>>>> = OnceLock::new();
        let mut hubs = HUBS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        hubs.entry(seed).or_default().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The counter of the sockets open on a route (by its number in the router).
    pub fn route(&self, route: usize) -> Arc<AtomicUsize> {
        self.lock().routes.entry(route).or_default().clone()
    }

    /// How many sockets are in a room, on every worker.
    pub fn count(&self, room: &str) -> usize {
        self.lock().rooms.get(room).map_or(0, |per| per.iter().map(|n| *n as usize).sum())
    }

    /// Sends a message to every socket of a room, on every worker, but the
    /// socket numbered `except` (0: none). Returns how many sockets the room has.
    pub fn publish(&self, room: &str, binary: bool, payload: &[u8], except: u64) -> usize {
        let me = SEAT.with(|s| s.get());
        let inner = self.lock();
        let Some((name, per)) = inner.rooms.get_key_value(room) else { return 0 };
        let mut frame = Vec::with_capacity(payload.len() + 10);
        write_frame(if binary { BINARY } else { TEXT }, payload, &mut frame);
        let frame: Arc<[u8]> = frame.into();
        let mut total = 0;
        for (w, n) in per.iter().enumerate() {
            if *n == 0 {
                continue;
            }
            total += *n as usize;
            let Some(seat) = inner.seats.get(w).and_then(|s| s.as_ref()) else { continue };
            if seat.inbox.send(Msg::Room { room: name.clone(), frame: frame.clone(), except }).is_ok() && w != me {
                // The worker that publishes reads its own inbox before it sleeps.
                if !seat.notified.swap(true, Ordering::AcqRel) {
                    let _ = seat.waker.wake();
                }
            }
        }
        total
    }

    fn attach(&self, waker: Arc<Waker>) -> (usize, Receiver<Msg>, Arc<AtomicBool>) {
        let (inbox, receiver) = channel();
        let notified = Arc::new(AtomicBool::new(false));
        let seat = Seat { inbox, waker, notified: notified.clone() };
        let mut inner = self.lock();
        let slot = match inner.seats.iter().position(|s| s.is_none()) {
            Some(i) => {
                inner.seats[i] = Some(seat);
                i
            }
            None => {
                inner.seats.push(Some(seat));
                inner.seats.len() - 1
            }
        };
        (slot, receiver, notified)
    }

    /// A worker stopped: its seat is free, and its sockets are in no room.
    fn detach(&self, slot: usize) {
        let mut inner = self.lock();
        if let Some(s) = inner.seats.get_mut(slot) {
            *s = None;
        }
        for per in inner.rooms.values_mut() {
            if let Some(n) = per.get_mut(slot) {
                *n = 0;
            }
        }
        inner.rooms.retain(|_, per| per.iter().any(|n| *n > 0));
    }

    /// Counts a socket of the worker `slot` in a room, and tells the worker
    /// through its inbox: the socket is in the room after the messages
    /// published before, and before those published after.
    fn join(&self, slot: usize, key: usize, id: u64, room: &str) {
        let mut inner = self.lock();
        let name: Arc<str> = match inner.rooms.get_key_value(room) {
            Some((name, _)) => name.clone(),
            None => Arc::from(room),
        };
        let per = inner.rooms.entry(name.clone()).or_default();
        if per.len() <= slot {
            per.resize(slot + 1, 0);
        }
        per[slot] += 1;
        if let Some(Some(seat)) = inner.seats.get(slot) {
            let _ = seat.inbox.send(Msg::Join { key, id, room: name });
        }
    }

    fn leave(&self, slot: usize, key: usize, id: u64, room: &Arc<str>) {
        let mut inner = self.lock();
        Self::uncount(&mut inner, slot, room);
        if let Some(Some(seat)) = inner.seats.get(slot) {
            let _ = seat.inbox.send(Msg::Leave { key, id, room: room.clone() });
        }
    }

    /// A socket of the worker `slot` is over: it is in none of its rooms.
    fn gone(&self, slot: usize, rooms: &[Arc<str>]) {
        if rooms.is_empty() {
            return;
        }
        let mut inner = self.lock();
        for room in rooms {
            Self::uncount(&mut inner, slot, room);
        }
    }

    fn uncount(inner: &mut Inner, slot: usize, room: &str) {
        let Some(per) = inner.rooms.get_mut(room) else { return };
        if let Some(n) = per.get_mut(slot) {
            *n = n.saturating_sub(1);
        }
        if per.iter().all(|n| *n == 0) {
            inner.rooms.remove(room);
        }
    }
}

/// The sockets of one worker: its seat in the hub, and which of its
/// connections are in each room.
pub(super) struct Local {
    hub: Arc<Hub>,
    slot: usize,
    inbox: Receiver<Msg>,
    notified: Arc<AtomicBool>,
    rooms: FxHashMap<Arc<str>, Vec<(usize, u64)>>,
    /// The connections given something to write outside their own event.
    dirty: Vec<usize>,
    /// How many of the worker's connections are sockets.
    pub(super) open: usize,
}

impl Local {
    pub(super) fn new(hub: Arc<Hub>, waker: Arc<Waker>) -> Local {
        let (slot, inbox, notified) = hub.attach(waker);
        SEAT.with(|s| s.set(slot));
        Local { hub, slot, inbox, notified, rooms: FxHashMap::default(), dirty: Vec::new(), open: 0 }
    }

    /// Does what the inbox says: frames for the rooms, sockets joining and leaving.
    fn drain(&mut self, conns: &mut Slab<Conn>) {
        self.notified.store(false, Ordering::Release);
        while let Ok(msg) = self.inbox.try_recv() {
            match msg {
                Msg::Room { room, frame, except } => {
                    let Some(members) = self.rooms.get(&room) else { continue };
                    for &(key, id) in members {
                        if id == except {
                            continue;
                        }
                        let Some(conn) = conns.get_mut(key) else { continue };
                        let Some(ws) = conn.ws.as_mut().filter(|w| w.id == id) else { continue };
                        if ws.closing.is_some() || ws.lost {
                            continue;
                        }
                        if conn.wbuf.len() - conn.wpos > MAX_WAITING {
                            ws.lost = true;
                        } else {
                            conn.wbuf.extend_from_slice(&frame);
                        }
                        if !ws.dirty {
                            ws.dirty = true;
                            self.dirty.push(key);
                        }
                    }
                }
                Msg::Join { key, id, room } => {
                    match conns.get_mut(key).and_then(|c| c.ws.as_mut()).filter(|w| w.id == id) {
                        Some(ws) if !ws.rooms.contains(&room) => {
                            ws.rooms.push(room.clone());
                            self.rooms.entry(room).or_default().push((key, id));
                        }
                        // Counted twice, or for a socket that is over.
                        _ => self.hub.gone(self.slot, &[room]),
                    }
                }
                Msg::Leave { key, id, room } => {
                    if let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()).filter(|w| w.id == id) {
                        ws.rooms.retain(|r| *r != room);
                    }
                    self.forget(key, id, &room);
                }
            }
        }
    }

    /// A socket is over: it is in none of its rooms any more.
    fn left(&mut self, key: usize, id: u64, rooms: &[Arc<str>]) {
        for room in rooms {
            self.forget(key, id, room);
        }
        self.hub.gone(self.slot, rooms);
    }

    /// Takes a socket out of the worker's list of a room.
    fn forget(&mut self, key: usize, id: u64, room: &Arc<str>) {
        if let Some(members) = self.rooms.get_mut(room) {
            members.retain(|m| *m != (key, id));
            if members.is_empty() {
                self.rooms.remove(room);
            }
        }
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        self.hub.detach(self.slot);
        SEAT.with(|s| s.set(usize::MAX));
    }
}

// ----- what a service does with a socket -----------------------------------

/// The socket an event is about, and the rooms: what the service asks is
/// done at once, in the order it asks.
pub struct Out<'a> {
    conns: &'a mut Slab<Conn>,
    local: &'a mut Local,
    key: usize,
    id: u64,
}

impl Out<'_> {
    /// The number of the socket.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The socket, while frames may still be sent to it.
    fn open(&mut self) -> Option<&mut Conn> {
        let id = self.id;
        self.conns.get_mut(self.key).filter(|c| c.ws.as_ref().is_some_and(|w| w.id == id && w.closing.is_none() && !w.lost))
    }

    fn send(&mut self, op: u8, payload: &[u8]) {
        if let Some(conn) = self.open() {
            write_frame(op, payload, &mut conn.wbuf);
        }
    }

    pub fn text(&mut self, text: &str) {
        self.send(TEXT, text.as_bytes());
    }

    pub fn binary(&mut self, bytes: &[u8]) {
        self.send(BINARY, bytes);
    }

    /// Closes the socket: the close frame is the last one it gets.
    pub fn close(&mut self, code: u16, reason: &str) {
        let code = if sendable(code) { code } else { 1000 };
        if let Some(conn) = self.open() {
            if let Some(ws) = conn.ws.as_mut() {
                ws.close(code, reason, &mut conn.wbuf);
            }
        }
    }

    /// The rooms the socket is in.
    pub fn rooms(&self) -> &[Arc<str>] {
        match self.conns.get(self.key).and_then(|c| c.ws.as_ref()).filter(|w| w.id == self.id) {
            Some(ws) => &ws.rooms,
            None => &[],
        }
    }

    /// Puts the socket in a room. False when it is in too many rooms, or
    /// the name is too long.
    pub fn join(&mut self, room: &str) -> bool {
        let Some(conn) = self.open() else { return true };
        let rooms = &conn.ws.as_ref().map(|w| w.rooms.as_slice()).unwrap_or(&[]);
        if rooms.iter().any(|r| &**r == room) {
            return true;
        }
        if rooms.len() >= MAX_ROOMS || room.is_empty() || room.len() > MAX_ROOM_NAME {
            return false;
        }
        self.local.hub.join(self.local.slot, self.key, self.id, room);
        self.local.drain(self.conns);
        true
    }

    pub fn leave(&mut self, room: &str) {
        let Some(name) = self.rooms().iter().find(|r| &***r == room).cloned() else { return };
        self.local.hub.leave(self.local.slot, self.key, self.id, &name);
        self.local.drain(self.conns);
    }

    /// Sends a message to every socket of a room, on every worker, but the
    /// socket numbered `except` (0: none).
    pub fn broadcast(&mut self, room: &str, binary: bool, payload: &[u8], except: u64) {
        self.local.hub.publish(room, binary, payload, except);
        self.local.drain(self.conns);
    }
}

/// Gives an event of the socket at `key` to the service.
fn dispatch(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service, event: Event<'_>) {
    let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()) else { return };
    let Some(mut session) = ws.session.take() else { return };
    let id = ws.id;
    service.socket(&mut Out { conns, local, key, id }, &session.req, session.state.as_mut(), event);
    if let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()).filter(|w| w.id == id) {
        ws.session = Some(session);
    }
}

/// A connection just became a socket: its `Open` event, then the frames
/// that came with the handshake.
pub(super) fn opened(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service) -> bool {
    local.open += 1;
    dispatch(conns, key, local, service, Event::Open);
    // What its handler sent leaves, then its first frames are read.
    turn(conns, key, local, service)
}

enum Got {
    /// Nothing more to read for now.
    Empty,
    /// The buffer is full: there may be more.
    Full,
    Closed,
}

fn read(conn: &mut Conn) -> Got {
    let limit = conn.ws.as_ref().map_or(0, |w| w.max_message) + MAX_HEAD + 4096;
    loop {
        if conn.rlen >= limit {
            return Got::Full;
        }
        if conn.rbuf.len() - conn.rlen < 2048 {
            let grown = (conn.rbuf.len() * 2).clamp(4096, limit + 4096);
            conn.rbuf.resize(grown, 0);
        }
        match recv(conn) {
            Ok(0) => return Got::Closed,
            Ok(n) => {
                let room = conn.rbuf.len() - conn.rlen;
                conn.rlen += n;
                // (Over TLS, a short read only ends a record.)
                if n < room && conn.tls.is_none() {
                    return Got::Empty;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Got::Empty,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Got::Closed,
        }
    }
}

/// Something happened on a socket: reads what arrived and answers it.
/// False when the connection is over. When it stops because too much waits
/// to be written to the client, the socket is `paused`: [`drive`] comes
/// back here once that has left.
pub(super) fn turn(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service) -> bool {
    loop {
        let Some(conn) = conns.get_mut(key) else { return false };
        // The client does not read what it is sent: it is not read either.
        if conn.wbuf.len() - conn.wpos > PAUSE {
            if !flush(conn) {
                return false;
            }
            if conn.wbuf.len() - conn.wpos > PAUSE {
                if let Some(ws) = conn.ws.as_mut() {
                    ws.paused = true;
                }
                return true;
            }
        }
        let got = read(conn);
        let before = conn.rlen;
        match (frames(conns, key, local, service), got) {
            (Frames::Over, _) | (_, Got::Closed) => return false,
            // Frames are left in the buffer: they are answered once there is room to write.
            (Frames::Paused, _) => {}
            (Frames::Read, Got::Empty) => {
                if let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()) {
                    ws.paused = false;
                }
                return true;
            }
            (Frames::Read, Got::Full) => {
                // A full buffer in which no frame ends: nothing more could ever be read.
                if conns.get(key).is_none_or(|c| c.rlen == before) {
                    return false;
                }
            }
        }
    }
}

/// Writes what waits on a socket's connection; when that makes room for a
/// paused socket, reads its frames again, until writing or reading must
/// wait for the client. False when the connection is over.
pub(super) fn drive(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service) -> bool {
    loop {
        let Some(conn) = conns.get_mut(key) else { return false };
        if !flush(conn) {
            return false;
        }
        let paused = conn.ws.as_ref().is_some_and(|w| w.paused);
        // Still too much to write: a write event brings the turn back.
        if !paused || conn.wbuf.len() - conn.wpos > PAUSE {
            return true;
        }
        if !turn(conns, key, local, service) {
            return false;
        }
    }
}

/// How the frames of a buffer were answered.
enum Frames {
    /// All the whole ones.
    Read,
    /// Not all: too much waits to be written to the client.
    Paused,
    /// The connection is gone.
    Over,
}

/// Answers the whole frames in the buffer.
fn frames(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service) -> Frames {
    let Some(conn) = conns.get_mut(key) else { return Frames::Over };
    // The buffer is taken out while the handlers run: they may write to any connection.
    let mut buf = std::mem::take(&mut conn.rbuf);
    let len = conn.rlen;
    let mut start = 0;
    let mut seen = false;
    let mut paused = false;
    while let Some(conn) = conns.get_mut(key) {
        let Some(ws) = conn.ws.as_mut() else { break };
        if ws.lost_track {
            start = len;
            break;
        }
        if ws.skip > 0 {
            let n = ws.skip.min(len - start);
            ws.skip -= n;
            start += n;
        }
        if start >= len {
            break;
        }
        if conn.wbuf.len() - conn.wpos > PAUSE {
            paused = true;
            break;
        }
        let head = match parse_head(&buf[start..len]) {
            Parsed::Partial => break,
            Parsed::Bad(code) => {
                ws.close(code, "", &mut conn.wbuf);
                ws.lost_track = true;
                continue;
            }
            Parsed::Frame(h) => h,
        };
        seen = true;
        if head.op < 8 && ws.partial.len() + head.len > ws.max_message {
            // Too big: said at once, and the frame is dropped as it arrives.
            ws.close(1009, "", &mut conn.wbuf);
            ws.skip = head.size + head.len;
            ws.partial = Vec::new();
            ws.in_message = false;
            continue;
        }
        if len - start < head.size + head.len {
            break;
        }
        let (from, to) = (start + head.size, start + head.size + head.len);
        start = to;
        unmask(&mut buf[from..to], head.mask);
        let payload = &buf[from..to];
        match head.op {
            PING => {
                if ws.closing.is_none() {
                    write_frame(PONG, payload, &mut conn.wbuf);
                }
            }
            PONG => {}
            CLOSE => {
                // The code the client gives, when it gives one.
                let (given, reason) = match payload.len() {
                    0 => (None, Ok("")),
                    1 => (Some(0), Ok("")),
                    _ => (Some(u16::from_be_bytes([payload[0], payload[1]])), std::str::from_utf8(&payload[2..])),
                };
                let answer = match (given, reason) {
                    (None, _) => 1000,
                    (_, Err(_)) => 1007,
                    (Some(c), _) if sendable(c) => c,
                    _ => 1002,
                };
                // What the event tells: 1005 says the close came without a code.
                let code = match given {
                    None => 1005,
                    Some(c) if sendable(c) => c,
                    Some(_) => 1002,
                };
                if ws.closing.is_none() {
                    // The client closes: the close is answered, and the event tells its code.
                    ws.close(answer, "", &mut conn.wbuf);
                    ws.code = code;
                    ws.reason = reason.unwrap_or("").to_string();
                }
                // Both sides said it: the connection ends once this is written.
                conn.close_after_write = true;
                start = len;
                finish(conns, key, local, service);
                break;
            }
            _ if ws.closing.is_some() => {}
            op => {
                let message: Option<(bool, Option<Vec<u8>>)> = match (op, ws.in_message) {
                    (0, false) | (TEXT | BINARY, true) => {
                        ws.close(1002, "", &mut conn.wbuf);
                        ws.lost_track = true;
                        continue;
                    }
                    (0, true) => {
                        ws.partial.extend_from_slice(payload);
                        head.fin.then(|| {
                            ws.in_message = false;
                            (ws.partial_binary, Some(std::mem::take(&mut ws.partial)))
                        })
                    }
                    (_, _) if head.fin => Some((op == BINARY, None)),
                    (_, _) => {
                        ws.in_message = true;
                        ws.partial_binary = op == BINARY;
                        ws.partial.extend_from_slice(payload);
                        None
                    }
                };
                let Some((binary, whole)) = message else { continue };
                let bytes = whole.as_deref().unwrap_or(payload);
                if binary {
                    dispatch(conns, key, local, service, Event::Binary(bytes));
                } else {
                    match std::str::from_utf8(bytes) {
                        Ok(text) => dispatch(conns, key, local, service, Event::Text(text)),
                        Err(_) => ws.close(1007, "", &mut conn.wbuf),
                    }
                }
            }
        }
    }
    let Some(conn) = conns.get_mut(key) else { return Frames::Over };
    buf.copy_within(start..len, 0);
    conn.rlen = len - start;
    if conn.rlen == 0 && buf.len() > 64 * 1024 {
        buf = vec![0; 4096];
    }
    conn.rbuf = buf;
    if let Some(ws) = conn.ws.as_mut() {
        if seen {
            ws.seen = Instant::now();
        }
        // A protocol error cannot be answered by the client in a way that
        // would be understood: the connection ends once the close is written.
        if ws.lost_track {
            conn.close_after_write = true;
        }
        // Closed from here (its handler, a frame it may not send): the
        // socket is over for the application now, whatever the client answers.
        if ws.closing.is_some() && !ws.closed {
            finish(conns, key, local, service);
        }
    }
    if paused {
        Frames::Paused
    } else {
        Frames::Read
    }
}

/// The socket at `key` is over, though its connection may last until the
/// close is written and answered: its `Close` event, once, then its rooms.
fn finish(conns: &mut Slab<Conn>, key: usize, local: &mut Local, service: &mut dyn Service) {
    let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()) else { return };
    if ws.closed {
        return;
    }
    ws.closed = true;
    let (id, code, reason) = (ws.id, ws.code, std::mem::take(&mut ws.reason));
    dispatch(conns, key, local, service, Event::Close { code, reason: &reason });
    let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()).filter(|w| w.id == id) else { return };
    let rooms = std::mem::take(&mut ws.rooms);
    local.left(key, id, &rooms);
}

/// A socket's connection was removed: its `Close` event if it was not
/// given yet, and its rooms.
pub(super) fn closed(conns: &mut Slab<Conn>, key: usize, socket: &mut Socket, local: &mut Local, service: &mut dyn Service) {
    local.open = local.open.saturating_sub(1);
    if !socket.closed {
        socket.closed = true;
        if let Some(mut session) = socket.session.take() {
            let event = Event::Close { code: socket.code, reason: &socket.reason };
            service.socket(&mut Out { conns, local, key, id: socket.id }, &session.req, session.state.as_mut(), event);
        }
    }
    let rooms = std::mem::take(&mut socket.rooms);
    local.left(key, socket.id, &rooms);
}

/// Writes what waits on a connection, and removes it when it is over.
fn settle(poll: &Poll, conns: &mut Slab<Conn>, key: usize, sockets: &mut Option<Local>, service: &mut dyn Service) {
    let Some(conn) = conns.get_mut(key) else { return };
    let lost = conn.ws.as_ref().is_some_and(|w| w.lost);
    let mut alive = !lost
        && match (conn.ws.is_some(), sockets.as_mut()) {
            (true, Some(local)) => drive(conns, key, local, service),
            _ => flush(conn),
        };
    let Some(conn) = conns.get_mut(key) else { return };
    if alive {
        // What was written is given back when it is most of the buffer.
        if conn.wpos > 64 * 1024 && conn.wpos * 2 > conn.wbuf.len() {
            conn.wbuf.drain(..conn.wpos);
            conn.wpos = 0;
        }
        alive = interest(poll, key, conn);
    }
    if !alive || (conn.close_after_write && !conn.pending()) {
        remove(poll, conns, key, sockets, service);
    }
}

/// After the events of a turn: the inbox, then the connections that were
/// given something to write.
pub(super) fn after_events(poll: &Poll, conns: &mut Slab<Conn>, sockets: &mut Option<Local>, service: &mut dyn Service) {
    loop {
        let Some(local) = sockets.as_mut() else { return };
        local.drain(conns);
        let Some(key) = local.dirty.pop() else { return };
        if let Some(ws) = conns.get_mut(key).and_then(|c| c.ws.as_mut()) {
            ws.dirty = false;
        }
        settle(poll, conns, key, sockets, service);
    }
}

/// Once a second: pings for the silent sockets, the end of those that
/// stayed silent too long or did not answer a close.
pub(super) fn sweep(poll: &Poll, conns: &mut Slab<Conn>, sockets: &mut Option<Local>, service: &mut dyn Service, now: Instant) {
    if sockets.as_ref().is_none_or(|l| l.open == 0) {
        return;
    }
    let mut touched = Vec::new();
    let mut silent = Vec::new();
    let mut over = Vec::new();
    for (key, conn) in conns.iter_mut() {
        let Some(ws) = conn.ws.as_mut() else { continue };
        if let Some(since) = ws.closing {
            if now.duration_since(since) > LINGER {
                over.push(key);
            }
        } else if !ws.idle.is_zero() && now.duration_since(ws.seen) > ws.idle {
            ws.close(1001, "idle", &mut conn.wbuf);
            silent.push(key);
        } else if !ws.ping.is_zero() && now.duration_since(ws.seen.max(ws.pinged)) >= ws.ping {
            write_frame(PING, b"", &mut conn.wbuf);
            ws.pinged = now;
            touched.push(key);
        }
    }
    for key in over {
        remove(poll, conns, key, sockets, service);
    }
    for key in silent {
        if let Some(local) = sockets.as_mut() {
            finish(conns, key, local, service);
        }
        touched.push(key);
    }
    for key in touched {
        settle(poll, conns, key, sockets, service);
    }
}

/// The server stops: every socket is told (1001), and its `Close` event given.
pub(super) fn shutdown(poll: &Poll, conns: &mut Slab<Conn>, sockets: &mut Option<Local>, service: &mut dyn Service) {
    let keys: Vec<usize> = conns.iter().filter(|(_, c)| c.ws.is_some()).map(|(k, _)| k).collect();
    for key in keys {
        let Some(conn) = conns.get_mut(key) else { continue };
        if let Some(ws) = conn.ws.as_mut() {
            ws.close(1001, "", &mut conn.wbuf);
        }
        conn.close_after_write = true;
        if let Some(local) = sockets.as_mut() {
            finish(conns, key, local, service);
        }
        settle(poll, conns, key, sockets, service);
    }
}

/// Whether a socket that waits to be written when the server stops is
/// still given time.
pub(super) fn lingers(conn: &Conn, now: Instant) -> bool {
    conn.ws.as_ref().is_none_or(|w| w.closing.is_none_or(|since| now.duration_since(since) <= LINGER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_of_the_rfc() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn frames_of_every_length() {
        for n in [0usize, 1, 125, 126, 127, 65535, 65536, 70000] {
            let payload = vec![7u8; n];
            let mut out = Vec::new();
            write_frame(TEXT, &payload, &mut out);
            let head = if n < 126 {
                2
            } else if n <= 0xffff {
                4
            } else {
                10
            };
            assert_eq!(out.len(), head + n);
            assert_eq!(out[0], 0x81);
        }
    }

    fn client_frame(first: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
        let mut out = vec![first];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n if n <= 0xffff => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                out.push(0x80 | 127);
                out.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        out
    }

    #[test]
    fn heads_and_masks() {
        for n in [0usize, 5, 125, 126, 300, 65536] {
            let payload: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let mut frame = client_frame(0x82, &payload, [1, 2, 3, 250]);
            // A head is known once all of it arrived, and not before.
            let size = match n {
                0..=125 => 6,
                126..=0xffff => 8,
                _ => 14,
            };
            for cut in 0..frame.len().min(MAX_HEAD + 1) {
                match parse_head(&frame[..cut]) {
                    Parsed::Frame(h) => assert!(cut >= size && h.size == size, "{n} {cut}"),
                    Parsed::Partial => assert!(cut < size, "{n} {cut}"),
                    Parsed::Bad(code) => panic!("{n} {cut}: {code}"),
                }
            }
            let Parsed::Frame(h) = parse_head(&frame) else { panic!("{n}") };
            assert!(h.fin);
            assert_eq!((h.op, h.len), (BINARY, n));
            let size = h.size;
            unmask(&mut frame[size..], h.mask);
            assert_eq!(&frame[size..], &payload[..]);
        }
        // Not masked, reserved bits, unknown opcodes, long or split control frames.
        assert!(matches!(parse_head(&[0x81, 0x05, 0, 0, 0, 0]), Parsed::Bad(1002)));
        assert!(matches!(parse_head(&[0xc1, 0x80, 0, 0, 0, 0]), Parsed::Bad(1002)));
        assert!(matches!(parse_head(&[0x83, 0x80, 0, 0, 0, 0]), Parsed::Bad(1002)));
        assert!(matches!(parse_head(&[0x89, 0xfe, 0, 126, 0, 0, 0, 0]), Parsed::Bad(1002)));
        assert!(matches!(parse_head(&[0x09, 0x80, 0, 0, 0, 0]), Parsed::Bad(1002)));
        assert!(matches!(parse_head(&[0x81]), Parsed::Partial));
    }

    #[test]
    fn close_frames() {
        let mut out = Vec::new();
        write_close(1000, "bye", &mut out);
        assert_eq!(out, [0x88, 5, 0x03, 0xe8, b'b', b'y', b'e']);
        // A long reason is cut at a character.
        let mut out = Vec::new();
        write_close(1000, &"é".repeat(100), &mut out);
        assert_eq!(out[1] as usize, 2 + 122);
        assert!(std::str::from_utf8(&out[4..]).is_ok());
        assert!(sendable(1000) && sendable(4000) && !sendable(1005) && !sendable(1006) && !sendable(999) && !sendable(5000));
    }
}
