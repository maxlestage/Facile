//! HTTP/2 (RFC 9113) in the engine: the frames of a connection whose client
//! chose `h2` during the TLS handshake.
//!
//! Nothing here touches the network: [`Connection::receive`] is given the
//! bytes that arrived and writes what must leave at the end of a buffer, so
//! the engine's loop drives it like HTTP/1.1, and the tests give it frames
//! written by hand. Each request becomes the same [`Request`] as in
//! HTTP/1.1, and the service answers it the same way: its response is
//! written again as a header block and `DATA` frames.
//!
//! A handler runs to its end as soon as its request arrived whole, so what
//! a connection may hold is small: the requests still arriving (their
//! bodies within one budget for the connection), and the responses a
//! client's windows keep waiting. The limits a server needs are here: the
//! number of streams, the size of header blocks, and a count of the frames
//! that only cost the server something (resets, pings, settings, empty
//! frames).

use std::time::{Duration, Instant};

use super::hpack;
use super::{Fill, Tail, TAIL_CHUNK};
use crate::http::Request;

/// What answers a request: writes its response as HTTP/1.1 does, and gives
/// the rest of its body when it did not write all of it.
pub type Handle<'a> = dyn FnMut(&Request, &mut Vec<u8>) -> Option<Tail> + 'a;

/// What a client sends first.
pub const PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const PRIORITY: u8 = 2;
const RST_STREAM: u8 = 3;
const SETTINGS: u8 = 4;
const PUSH_PROMISE: u8 = 5;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
const WINDOW_UPDATE: u8 = 8;
const CONTINUATION: u8 = 9;

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITIZED: u8 = 0x20;

pub const NO_ERROR: u32 = 0;
pub const PROTOCOL_ERROR: u32 = 1;
pub const INTERNAL_ERROR: u32 = 2;
pub const FLOW_CONTROL_ERROR: u32 = 3;
pub const STREAM_CLOSED: u32 = 5;
pub const FRAME_SIZE_ERROR: u32 = 6;
pub const REFUSED_STREAM: u32 = 7;
pub const CANCEL: u32 = 8;
pub const COMPRESSION_ERROR: u32 = 9;
pub const ENHANCE_YOUR_CALM: u32 = 11;

/// The streams a client may have open at once.
pub const MAX_STREAMS: usize = 100;
/// The largest frame we accept (the protocol's default: we do not ask for more).
pub const MAX_FRAME: usize = 16384;
/// The window a connection and its streams start with.
const DEFAULT_WINDOW: i64 = 65535;
const MAX_WINDOW: i64 = 0x7fff_ffff;
/// Requests wait while this much of the responses waits to leave.
const HIGH: usize = 4 << 20;
/// Frames are not read while this much waits to be written to the client.
const PAUSE: usize = 8 << 20;
/// A header block may come in this many frames.
const MAX_BLOCK_FRAMES: u32 = 16;
/// The frames that only cost the server something are counted over this
/// long; past this many points, the client is told to calm down, and the
/// connection ends. A reset or a refused stream counts for five: two
/// hundred of them in ten seconds.
const ABUSE_WINDOW: Duration = Duration::from_secs(10);
const ABUSE_LIMIT: u32 = 1000;
/// A request may hold this many header fields (cookies apart).
const MAX_FIELDS: usize = 100;

/// What a connection keeps of the engine's settings.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Largest list of header fields, in bytes.
    pub max_head: usize,
    /// Largest request body, in bytes.
    pub max_body: usize,
    /// A request must arrive whole within this time.
    pub read_timeout: Duration,
}

#[derive(PartialEq)]
enum State {
    /// Its body is arriving.
    Receiving,
    /// Arrived whole: handled once fewer responses wait.
    Ready,
    /// Answered: the rest of the body leaves as the client's windows open.
    Sending,
}

struct Stream {
    id: u32,
    state: State,
    /// The request, until it is handled.
    req: Option<Box<Request>>,
    /// Its `content-length`.
    expected: Option<usize>,
    started: Instant,
    /// What the client may still send on it, and what it sent that it was not given back.
    recv: i64,
    unacked: usize,
    /// What we may still send on it.
    send: i64,
    /// The body of its response, and how much of it left.
    out: Vec<u8>,
    sent: usize,
    /// The rest of that body, read as the windows open (a large file).
    tail: Option<Box<Tail>>,
}

/// A header block arriving in several frames.
struct Block {
    stream: u32,
    end_stream: bool,
    buf: Vec<u8>,
    frames: u32,
}

/// What the fields of a block make.
#[derive(PartialEq, Clone, Copy)]
pub(super) enum Fate {
    Fine,
    /// Not a request (RFC 9113, 8.1.1): its stream is reset.
    Malformed,
    /// More fields than a request may have: answered 431.
    TooLarge,
}

/// The fields of a request, written in a [`Request`] as they are decoded.
pub(super) struct Reading<'a> {
    req: &'a mut Request,
    max: usize,
    size: usize,
    fate: Fate,
    method: bool,
    path: bool,
    scheme: bool,
    authority: bool,
    /// A field that is not a pseudo-header was read: no pseudo-header may follow.
    regular: bool,
    fields: usize,
    length: Option<usize>,
    /// The places of the `cookie` fields in `req.headers`.
    cookies: Vec<usize>,
    expects: bool,
}

fn token(b: u8) -> bool {
    b.is_ascii_lowercase()
        || b.is_ascii_digit()
        || matches!(b, b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~')
}

impl<'a> Reading<'a> {
    /// Starts the request in `req`, whose fields may take `max` bytes.
    pub(super) fn new(req: &'a mut Request, max: usize) -> Reading<'a> {
        Reading {
            req,
            max,
            size: 0,
            fate: Fate::Fine,
            method: false,
            path: false,
            scheme: false,
            authority: false,
            regular: false,
            fields: 0,
            length: None,
            cookies: Vec::new(),
            expects: false,
        }
    }

    /// Copies `bytes` at the end of the request's head: where they are.
    fn keep(&mut self, bytes: &[u8]) -> (u32, u32) {
        let a = self.req.head.len() as u32;
        self.req.head.extend_from_slice(bytes);
        (a, a + bytes.len() as u32)
    }

    pub(super) fn field(&mut self, name: &[u8], value: &[u8]) {
        self.size += name.len() + value.len() + 32;
        if self.fate != Fate::Fine {
            return;
        }
        if self.size > self.max {
            self.fate = Fate::TooLarge;
            return;
        }
        if !self.accept(name, value) {
            self.fate = Fate::Malformed;
        }
    }

    /// False for what a request may not hold.
    fn accept(&mut self, name: &[u8], value: &[u8]) -> bool {
        // What is shown in logs and compared by routes is visible ASCII.
        let visible = |v: &[u8]| !v.is_empty() && v.iter().all(|b| (0x21..=0x7e).contains(b));
        if name.first() == Some(&b':') {
            if self.regular {
                return false;
            }
            let seen = match name {
                b":method" => {
                    if !value.iter().all(|b| token(b.to_ascii_lowercase())) || value.is_empty() {
                        return false;
                    }
                    self.req.method = self.keep(value);
                    &mut self.method
                }
                b":path" => {
                    if !visible(value) || !(value[0] == b'/' || value == b"*") {
                        return false;
                    }
                    self.req.target = self.keep(value);
                    let query = value.iter().position(|b| *b == b'?').unwrap_or(value.len());
                    self.req.path_end = self.req.target.0 + query as u32;
                    &mut self.path
                }
                b":scheme" => &mut self.scheme,
                b":authority" => {
                    if !visible(value) {
                        return false;
                    }
                    let host = self.keep(b"host");
                    let value = self.keep(value);
                    self.req.headers.push((host, value));
                    &mut self.authority
                }
                _ => return false,
            };
            return !std::mem::replace(seen, true);
        }
        self.regular = true;
        if name.is_empty() || !name.iter().all(|b| token(*b)) {
            return false;
        }
        let blank = |b: Option<&u8>| matches!(b, Some(b' ' | b'\t'));
        if value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) || blank(value.first()) || blank(value.last()) {
            return false;
        }
        match name {
            // What belongs to an HTTP/1.1 connection has no meaning here.
            b"connection" | b"keep-alive" | b"proxy-connection" | b"transfer-encoding" | b"upgrade" => return false,
            b"te" if value != b"trailers" => return false,
            // `:authority` said it.
            b"host" if self.authority => return true,
            b"content-length" => {
                let n = std::str::from_utf8(value).ok().filter(|v| v.bytes().all(|b| b.is_ascii_digit())).and_then(|v| v.parse().ok());
                match (n, self.length) {
                    (Some(n), None) => self.length = Some(n),
                    (Some(n), Some(l)) if n == l => {}
                    _ => return false,
                }
            }
            b"cookie" => self.cookies.push(self.req.headers.len()),
            b"expect" => self.expects = value.eq_ignore_ascii_case(b"100-continue"),
            _ => {}
        }
        if name != b"cookie" {
            self.fields += 1;
            if self.fields > MAX_FIELDS {
                self.fate = Fate::TooLarge;
                return true;
            }
        }
        let name = self.keep(name);
        let value = self.keep(value);
        self.req.headers.push((name, value));
        true
    }

    /// After the last field: what the block made.
    pub(super) fn end(mut self) -> (Fate, Option<usize>, bool) {
        if self.fate == Fate::Fine && !(self.method && self.path && self.scheme) {
            self.fate = Fate::Malformed;
        }
        // A browser sends each cookie in a field of its own: they are one `cookie` header.
        if self.fate == Fate::Fine && self.cookies.len() > 1 {
            let start = self.req.head.len();
            for (i, at) in self.cookies.iter().enumerate() {
                let (a, b) = self.req.headers[*at].1;
                if i > 0 {
                    self.req.head.extend_from_slice(b"; ");
                }
                self.req.head.extend_from_within(a as usize..b as usize);
            }
            let first = self.cookies[0];
            self.req.headers[first].1 = (start as u32, self.req.head.len() as u32);
            let mut at = 0;
            let others = &self.cookies[1..];
            self.req.headers.retain(|_| {
                at += 1;
                !others.contains(&(at - 1))
            });
        }
        (self.fate, self.length, self.expects)
    }
}

/// What is given each header field of a response: the status, a name, a value.
pub(super) type FieldOfResponse<'a> = dyn FnMut(u16, &[u8], &[u8]) + 'a;

/// Reads a response as HTTP/1.1 wrote it. `field` gets the status with
/// each header field, its name in lower case, but those that say how an
/// HTTP/1.1 connection goes on (and once with an empty name when the
/// response has no field at all). Returns the body; `None` when this is not
/// a response.
pub(super) fn response_fields<'a>(response: &'a [u8], field: &mut FieldOfResponse<'_>) -> Option<&'a [u8]> {
    let end = response.windows(4).position(|w| w == b"\r\n\r\n")?;
    let status = response.get(9..12).and_then(|s| std::str::from_utf8(s).ok()).and_then(|s| s.parse().ok()).unwrap_or(500);
    let mut lower = Vec::new();
    let mut any = false;
    for line in response[..end].split(|b| *b == b'\n').skip(1) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(colon) = line.iter().position(|b| *b == b':') else { continue };
        let (mut name, mut value) = (&line[..colon], &line[colon + 1..]);
        while let [b' ', rest @ ..] = value {
            value = rest;
        }
        // Names travel in lower case after HTTP/1.1.
        if name.iter().any(u8::is_ascii_uppercase) {
            lower.clear();
            lower.extend(name.iter().map(u8::to_ascii_lowercase));
            name = &lower[..];
        }
        if name.is_empty() || matches!(name, b"connection" | b"keep-alive" | b"transfer-encoding" | b"upgrade" | b"proxy-connection") {
            continue;
        }
        any = true;
        field(status, name, value);
    }
    if !any {
        field(status, b"", b"");
    }
    Some(&response[end + 4..])
}

fn frame_head(len: usize, kind: u8, flags: u8, stream: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8, kind, flags]);
    out.extend_from_slice(&stream.to_be_bytes());
}

fn rst_stream(stream: u32, code: u32, out: &mut Vec<u8>) {
    frame_head(4, RST_STREAM, 0, stream, out);
    out.extend_from_slice(&code.to_be_bytes());
}

fn window_update(stream: u32, more: usize, out: &mut Vec<u8>) {
    frame_head(4, WINDOW_UPDATE, 0, stream, out);
    out.extend_from_slice(&(more as u32).to_be_bytes());
}

/// Writes a header block as a `HEADERS` frame, and `CONTINUATION` frames
/// when it is longer than a frame.
fn write_block(stream: u32, block: &[u8], end_stream: bool, frame: usize, out: &mut Vec<u8>) {
    let mut chunks = block.chunks(frame.max(1));
    let first = chunks.next().unwrap_or(&[]);
    let whole = first.len() == block.len();
    let flags = if end_stream { END_STREAM } else { 0 } | if whole { END_HEADERS } else { 0 };
    frame_head(first.len(), HEADERS, flags, stream, out);
    out.extend_from_slice(first);
    let mut left = block.len() - first.len();
    for chunk in chunks {
        left -= chunk.len();
        frame_head(chunk.len(), CONTINUATION, if left == 0 { END_HEADERS } else { 0 }, stream, out);
        out.extend_from_slice(chunk);
    }
}

/// Sends as much of `body[*sent..]` as the windows allow, the last frame
/// ending the stream when the body ends there (`fin`; a tail may follow
/// it). True when all of it left.
#[allow(clippy::too_many_arguments)]
fn write_data(
    stream: u32,
    body: &[u8],
    fin: bool,
    sent: &mut usize,
    window: &mut i64,
    connection: &mut i64,
    frame: usize,
    out: &mut Vec<u8>,
) -> bool {
    while *sent < body.len() {
        let n = (body.len() - *sent).min(frame).min((*window).max(0) as usize).min((*connection).max(0) as usize);
        if n == 0 {
            return false;
        }
        let last = fin && *sent + n == body.len();
        frame_head(n, DATA, if last { END_STREAM } else { 0 }, stream, out);
        out.extend_from_slice(&body[*sent..*sent + n]);
        *sent += n;
        *window -= n as i64;
        *connection -= n as i64;
    }
    true
}

/// An HTTP/2 connection, as the server sees it.
pub struct Connection {
    limits: Limits,
    decoder: hpack::Decoder,
    encoder: hpack::Encoder,
    /// The client's preface was read, and its first `SETTINGS`.
    preface: bool,
    settled: bool,
    /// The streams still open, in the order they were opened.
    streams: Vec<Stream>,
    /// The highest stream the client opened, and the highest whose request was handled.
    last: u32,
    handled: u32,
    block: Option<Block>,
    /// What we may send on the connection, and on a stream when it opens.
    send: i64,
    peer_window: i64,
    peer_frame: usize,
    /// What the client may send on the connection, and what it sent, was
    /// done with, and was not given back yet.
    recv: i64,
    unacked: usize,
    /// The window a stream starts with for the client.
    stream_window: i64,
    /// The bytes of the responses that wait for a window, and how many requests wait for room.
    queued: usize,
    ready: usize,
    /// How many streams have a tail still to read.
    tails: usize,
    abuse: u32,
    abuse_since: Instant,
    /// Nothing more is read: the connection ends once what waits is written.
    over: bool,
    /// The client was told no new stream is taken (the server stops).
    leaving: bool,
    /// The client said it opens no new stream.
    peer_left: bool,
    /// A request was handled since this was last asked.
    worked: bool,
    /// The response of the request being answered, as HTTP/1.1 wrote it, and its header block.
    scratch: Vec<u8>,
    block_out: Vec<u8>,
}

impl Connection {
    /// A connection that starts: our settings leave first.
    pub fn new(limits: Limits, out: &mut Vec<u8>) -> Connection {
        // A whole body is kept until its request is handled: the bodies
        // arriving on a connection share one budget, a little more than the largest body.
        let budget = (limits.max_body as i64).saturating_add(1 << 20).min(MAX_WINDOW);
        let stream_window = (limits.max_body as i64).clamp(DEFAULT_WINDOW, 1 << 20);
        frame_head(18, SETTINGS, 0, 0, out);
        for (id, value) in [(3u16, MAX_STREAMS as u32), (4, stream_window as u32), (6, limits.max_head.min(u32::MAX as usize) as u32)] {
            out.extend_from_slice(&id.to_be_bytes());
            out.extend_from_slice(&value.to_be_bytes());
        }
        if budget > DEFAULT_WINDOW {
            window_update(0, (budget - DEFAULT_WINDOW) as usize, out);
        }
        Connection {
            limits,
            decoder: hpack::Decoder::default(),
            encoder: hpack::Encoder::default(),
            preface: false,
            settled: false,
            streams: Vec::new(),
            last: 0,
            handled: 0,
            block: None,
            send: DEFAULT_WINDOW,
            peer_window: DEFAULT_WINDOW,
            peer_frame: MAX_FRAME,
            recv: budget.max(DEFAULT_WINDOW),
            unacked: 0,
            stream_window,
            queued: 0,
            ready: 0,
            tails: 0,
            abuse: 0,
            abuse_since: Instant::now(),
            over: false,
            leaving: false,
            peer_left: false,
            worked: false,
            scratch: Vec::new(),
            block_out: Vec::new(),
        }
    }

    /// Whether the connection ends once what waits is written.
    pub fn over(&self) -> bool {
        self.over
    }

    /// Whether a request was handled since the last call.
    pub fn worked(&mut self) -> bool {
        std::mem::take(&mut self.worked)
    }

    /// How many streams are open.
    pub fn open(&self) -> usize {
        self.streams.len()
    }

    /// A connection error: the client is told why, and nothing more is read.
    fn fail(&mut self, code: u32, out: &mut Vec<u8>) {
        if !self.over {
            self.goaway(code, out);
            self.over = true;
            self.streams.clear();
            self.block = None;
        }
    }

    fn goaway(&mut self, code: u32, out: &mut Vec<u8>) {
        frame_head(8, GOAWAY, 0, 0, out);
        out.extend_from_slice(&self.handled.to_be_bytes());
        out.extend_from_slice(&code.to_be_bytes());
    }

    /// The server stops: the client is told which requests were handled
    /// (it may send the others again elsewhere), the requests not yet
    /// handled are refused, and the responses being sent are finished.
    pub fn shutdown(&mut self, out: &mut Vec<u8>) {
        if self.leaving || self.over {
            return;
        }
        self.leaving = true;
        // Bodies produced over time end now.
        for s in &self.streams {
            if let Some(feed) = s.tail.as_ref().and_then(|t| t.as_feed()) {
                feed.close();
            }
        }
        self.goaway(NO_ERROR, out);
        let handled = self.handled;
        let mut released = 0;
        self.streams.retain(|s| {
            if s.state == State::Sending {
                return true;
            }
            // Above the last handled stream, the `GOAWAY` said it.
            if s.id < handled {
                rst_stream(s.id, REFUSED_STREAM, out);
            }
            released += s.req.as_ref().map_or(0, |r| r.body.len());
            false
        });
        self.unacked += released;
        self.ready = 0;
        if self.streams.is_empty() {
            self.over = true;
        }
    }

    /// Once a second: the feeds of its streams that stayed silent get their keep-alive comment.
    pub fn tick(&mut self, now: Instant) {
        if self.tails == 0 {
            return;
        }
        for s in &self.streams {
            if let Some(feed) = s.tail.as_ref().and_then(|t| t.as_feed()) {
                feed.tick(now);
            }
        }
    }

    /// The requests that did not arrive whole in time are given up.
    pub fn expire(&mut self, now: Instant, out: &mut Vec<u8>) {
        let timeout = self.limits.read_timeout;
        let mut released = 0;
        self.streams.retain(|s| {
            if s.state != State::Receiving || now.duration_since(s.started) <= timeout {
                return true;
            }
            rst_stream(s.id, CANCEL, out);
            released += s.req.as_ref().map_or(0, |r| r.body.len());
            false
        });
        self.unacked += released;
        self.credit(out);
    }

    /// Counts a frame that only costs the server something.
    fn strike(&mut self, points: u32, out: &mut Vec<u8>) {
        let now = Instant::now();
        if now.duration_since(self.abuse_since) > ABUSE_WINDOW {
            self.abuse_since = now;
            self.abuse = 0;
        }
        self.abuse += points;
        if self.abuse > ABUSE_LIMIT {
            self.fail(ENHANCE_YOUR_CALM, out);
        }
    }

    /// Gives back to the client what it sent and we are done with.
    fn credit(&mut self, out: &mut Vec<u8>) {
        if self.unacked >= 32768 || (self.unacked > 0 && self.recv < 65536) {
            window_update(0, self.unacked, out);
            self.recv += self.unacked as i64;
            self.unacked = 0;
        }
        // The bodies arriving fill the budget of the connection, and none
        // can end: the oldest goes on, the others may be sent again.
        if self.recv <= 0 && self.unacked == 0 {
            let mut kept = false;
            let mut released = 0;
            self.streams.retain(|s| {
                if s.state != State::Receiving || !std::mem::replace(&mut kept, true) {
                    return true;
                }
                rst_stream(s.id, REFUSED_STREAM, out);
                released += s.req.as_ref().map_or(0, |r| r.body.len());
                false
            });
            if released > 0 {
                window_update(0, released, out);
                self.recv += released as i64;
            }
        }
    }

    /// Reads the frames in `input` and answers them at the end of `out`,
    /// of which `written` bytes already left. Whole requests are given to
    /// `handle`, which writes their HTTP/1.1 response; `req` is the
    /// engine's request, filled for each. Returns how many bytes of
    /// `input` were read: a frame that did not arrive whole stays.
    pub fn receive(&mut self, input: &[u8], out: &mut Vec<u8>, written: usize, req: &mut Request, handle: &mut Handle<'_>) -> usize {
        let mut at = 0;
        if !self.preface {
            let n = input.len().min(PREFACE.len());
            if input[..n] != PREFACE[..n] {
                self.fail(PROTOCOL_ERROR, out);
                return input.len();
            }
            if n < PREFACE.len() {
                return 0;
            }
            self.preface = true;
            at = n;
        }
        loop {
            if self.over {
                at = input.len();
                break;
            }
            // The client does not read what it is sent: it is not read either.
            if out.len() - written > PAUSE || input.len() - at < 9 {
                break;
            }
            let head = &input[at..at + 9];
            let len = (head[0] as usize) << 16 | (head[1] as usize) << 8 | head[2] as usize;
            let (kind, flags) = (head[3], head[4]);
            let stream = u32::from_be_bytes([head[5], head[6], head[7], head[8]]) & 0x7fff_ffff;
            if len > MAX_FRAME {
                self.fail(FRAME_SIZE_ERROR, out);
                continue;
            }
            if input.len() - at < 9 + len {
                break;
            }
            let payload = &input[at + 9..at + 9 + len];
            at += 9 + len;
            if !self.settled && (kind != SETTINGS || flags & ACK != 0) {
                self.fail(PROTOCOL_ERROR, out);
                continue;
            }
            // Nothing may come between the frames of a header block.
            if self.block.as_ref().is_some_and(|b| kind != CONTINUATION || b.stream != stream) {
                self.fail(PROTOCOL_ERROR, out);
                continue;
            }
            match kind {
                DATA => self.data(stream, flags, payload, out, written, handle),
                HEADERS => self.headers(stream, flags, payload, out, written, req, handle),
                CONTINUATION => self.continuation(stream, flags, payload, out, written, req, handle),
                SETTINGS => self.settings(stream, flags, payload, out),
                WINDOW_UPDATE => self.window(stream, payload, out),
                RST_STREAM => self.reset(stream, payload, out),
                PING => {
                    if stream != 0 {
                        self.fail(PROTOCOL_ERROR, out);
                    } else if len != 8 {
                        self.fail(FRAME_SIZE_ERROR, out);
                    } else if flags & ACK == 0 {
                        frame_head(8, PING, ACK, 0, out);
                        out.extend_from_slice(payload);
                        self.strike(1, out);
                    }
                }
                PRIORITY => {
                    // Priorities are no longer part of the protocol: read, and left aside.
                    if stream == 0 {
                        self.fail(PROTOCOL_ERROR, out);
                    } else if len != 5 {
                        self.fail(FRAME_SIZE_ERROR, out);
                    } else {
                        self.strike(1, out);
                    }
                }
                GOAWAY => {
                    if stream != 0 {
                        self.fail(PROTOCOL_ERROR, out);
                    } else {
                        self.peer_left = true;
                    }
                }
                // A server never gets one.
                PUSH_PROMISE => self.fail(PROTOCOL_ERROR, out),
                // The frames of an extension we do not know are left aside.
                _ => self.strike(1, out),
            }
        }
        self.pump(out, written, handle);
        at
    }

    /// Sends what the windows now allow, handles the requests that waited
    /// for room, and gives back to the client what it sent.
    fn pump(&mut self, out: &mut Vec<u8>, written: usize, handle: &mut Handle<'_>) {
        if self.over {
            return;
        }
        if self.queued > 0 || self.tails > 0 {
            let mut i = 0;
            while i < self.streams.len() && out.len() - written <= HIGH {
                if self.streams[i].state == State::Sending && self.send_more(i, out, written) {
                    self.streams.remove(i);
                    continue;
                }
                i += 1;
            }
        }
        while self.ready > 0 && self.queued + (out.len() - written) < HIGH {
            let Some(i) = self.streams.iter().position(|s| s.state == State::Ready) else {
                self.ready = 0;
                break;
            };
            self.ready -= 1;
            let Some(req) = self.streams[i].req.take() else { continue };
            let (id, window) = (self.streams[i].id, self.streams[i].send);
            self.unacked += req.body.len();
            match self.serve(id, window, &req, out, handle) {
                Some((rest, window, tail)) => {
                    let s = &mut self.streams[i];
                    s.state = State::Sending;
                    s.send = window;
                    s.out = rest;
                    s.sent = 0;
                    s.tail = tail;
                }
                None => {
                    self.streams.remove(i);
                }
            }
        }
        self.credit(out);
        if (self.leaving || self.peer_left) && self.streams.is_empty() {
            self.over = true;
        }
    }

    /// Sends what the windows allow of a stream's response, reading more of
    /// its tail as what was read leaves. True when the stream is over.
    fn send_more(&mut self, i: usize, out: &mut Vec<u8>, written: usize) -> bool {
        loop {
            let s = &mut self.streams[i];
            let before = s.sent;
            let done = write_data(s.id, &s.out, s.tail.is_none(), &mut s.sent, &mut s.send, &mut self.send, self.peer_frame, out);
            self.queued -= s.sent - before;
            if !done {
                return false;
            }
            let Some(tail) = s.tail.as_mut() else { return true };
            // All that was read left: more, as much as the windows take.
            let room = s.send.min(self.send).max(0) as usize;
            if room == 0 || out.len() - written > HIGH {
                return false;
            }
            s.out.clear();
            s.sent = 0;
            match tail.fill(&mut s.out, room.min(TAIL_CHUNK)) {
                Fill::More => self.queued += s.out.len(),
                // More later: its feed wakes the worker, which comes back here.
                Fill::Wait => return false,
                Fill::End => {
                    s.tail = None;
                    self.tails -= 1;
                    // The body ended with what already left: an empty frame ends the stream.
                    frame_head(0, DATA, END_STREAM, s.id, out);
                    return true;
                }
                Fill::Broken => {
                    s.tail = None;
                    self.tails -= 1;
                    rst_stream(s.id, INTERNAL_ERROR, out);
                    return true;
                }
            }
        }
    }

    /// Gives a whole request to the service, and writes its response on
    /// its stream. What the windows did not let leave is returned, with
    /// what is left of the stream's window.
    fn serve(
        &mut self,
        stream: u32,
        window: i64,
        req: &Request,
        out: &mut Vec<u8>,
        handle: &mut Handle<'_>,
    ) -> Option<(Vec<u8>, i64, Option<Box<Tail>>)> {
        let mut response = std::mem::take(&mut self.scratch);
        response.clear();
        let tail = handle(req, &mut response).map(Box::new);
        self.worked = true;
        self.handled = self.handled.max(stream);
        let rest = self.respond(stream, window, &response, tail, out);
        if response.capacity() > 1 << 20 {
            response = Vec::new();
        }
        self.scratch = response;
        rest
    }

    /// Writes an HTTP/1.1 response as a header block and `DATA` frames.
    fn respond(
        &mut self,
        stream: u32,
        mut window: i64,
        response: &[u8],
        tail: Option<Box<Tail>>,
        out: &mut Vec<u8>,
    ) -> Option<(Vec<u8>, i64, Option<Box<Tail>>)> {
        let mut block = std::mem::take(&mut self.block_out);
        block.clear();
        let encoder = &mut self.encoder;
        let mut first = true;
        let parsed = response_fields(response, &mut |status, name, value| {
            if std::mem::take(&mut first) {
                encoder.status(status, &mut block);
            }
            if !name.is_empty() {
                encoder.field(name, value, &mut block);
            }
        });
        let Some(body) = parsed else {
            self.block_out = block;
            rst_stream(stream, 2, out);
            return None;
        };
        write_block(stream, &block, body.is_empty() && tail.is_none(), self.peer_frame, out);
        self.block_out = block;
        let mut sent = 0;
        if write_data(stream, body, tail.is_none(), &mut sent, &mut window, &mut self.send, self.peer_frame, out) && tail.is_none() {
            return None;
        }
        self.queued += body.len() - sent;
        if tail.is_some() {
            self.tails += 1;
        }
        Some((body[sent..].to_vec(), window, tail))
    }

    /// A response of the engine itself, without a body; the client is told
    /// to send no more of a request that is still arriving.
    fn refuse(&mut self, stream: u32, status: u16, arriving: bool, out: &mut Vec<u8>) {
        let mut block = std::mem::take(&mut self.block_out);
        block.clear();
        self.encoder.status(status, &mut block);
        self.encoder.field(b"content-length", b"0", &mut block);
        write_block(stream, &block, true, self.peer_frame, out);
        self.block_out = block;
        if arriving {
            rst_stream(stream, NO_ERROR, out);
        }
    }

    /// `413`: the body of the request is larger than the limit. The service
    /// may answer it (`on_error`, asked through `req.refused`), when its
    /// answer fits in the windows; otherwise the engine's own answer. The
    /// rest of the body is not read.
    #[allow(clippy::too_many_arguments)]
    fn too_large(&mut self, stream: u32, req: &mut Request, window: i64, arriving: bool, out: &mut Vec<u8>, handle: &mut Handle<'_>) {
        req.body.clear();
        req.refused = 413;
        let mut response = std::mem::take(&mut self.scratch);
        response.clear();
        let _ = handle(req, &mut response);
        req.refused = 0;
        let fits = response_fields(&response, &mut |_, _, _| {}).is_some_and(|body| body.len() as i64 <= window.min(self.send));
        if fits {
            self.worked = true;
            self.handled = self.handled.max(stream);
            let rest = self.respond(stream, window, &response, None, out);
            debug_assert!(rest.is_none(), "the answer fits in the windows");
            if arriving {
                rst_stream(stream, NO_ERROR, out);
            }
        } else {
            self.refuse(stream, 413, arriving, out);
        }
        self.scratch = response;
    }

    /// A request arrived whole: handled now, or once fewer responses wait.
    fn complete(&mut self, i: usize, out: &mut Vec<u8>, written: usize, handle: &mut Handle<'_>) {
        if self.ready > 0 || self.queued + (out.len() - written) >= HIGH {
            self.streams[i].state = State::Ready;
            self.ready += 1;
            return;
        }
        let Some(req) = self.streams[i].req.take() else { return };
        let (id, window) = (self.streams[i].id, self.streams[i].send);
        self.unacked += req.body.len();
        match self.serve(id, window, &req, out, handle) {
            Some((rest, window, tail)) => {
                let s = &mut self.streams[i];
                s.state = State::Sending;
                s.send = window;
                s.out = rest;
                s.sent = 0;
                s.tail = tail;
            }
            None => {
                self.streams.remove(i);
            }
        }
    }

    fn find(&self, stream: u32) -> Option<usize> {
        self.streams.iter().position(|s| s.id == stream)
    }

    /// Takes the padding (and the priority) off a payload. `None` when the
    /// padding is longer than the frame.
    fn unpad(flags: u8, payload: &[u8], prioritized: bool) -> Option<&[u8]> {
        let mut rest = payload;
        if flags & PADDED != 0 {
            let (pad, after) = rest.split_first()?;
            rest = after.get(..after.len().checked_sub(*pad as usize)?)?;
        }
        if prioritized && flags & PRIORITIZED != 0 {
            rest = rest.get(5..)?;
        }
        Some(rest)
    }

    #[allow(clippy::too_many_arguments)]
    fn headers(
        &mut self,
        stream: u32,
        flags: u8,
        payload: &[u8],
        out: &mut Vec<u8>,
        written: usize,
        req: &mut Request,
        handle: &mut Handle<'_>,
    ) {
        // Clients open the odd streams.
        if stream == 0 || stream & 1 == 0 {
            return self.fail(PROTOCOL_ERROR, out);
        }
        let Some(fragment) = Self::unpad(flags, payload, true) else { return self.fail(PROTOCOL_ERROR, out) };
        let end_stream = flags & END_STREAM != 0;
        if flags & END_HEADERS != 0 {
            return self.header_block(stream, end_stream, fragment, out, written, req, handle);
        }
        self.block = Some(Block { stream, end_stream, buf: fragment.to_vec(), frames: 1 });
    }

    #[allow(clippy::too_many_arguments)]
    fn continuation(
        &mut self,
        stream: u32,
        flags: u8,
        payload: &[u8],
        out: &mut Vec<u8>,
        written: usize,
        req: &mut Request,
        handle: &mut Handle<'_>,
    ) {
        let Some(mut block) = self.block.take() else { return self.fail(PROTOCOL_ERROR, out) };
        block.frames += 1;
        block.buf.extend_from_slice(payload);
        // A block far larger than any list of fields we take, or cut in
        // many small frames: nobody honest sends that.
        if block.buf.len() > self.limits.max_head + MAX_FRAME || block.frames > MAX_BLOCK_FRAMES {
            return self.fail(ENHANCE_YOUR_CALM, out);
        }
        if flags & END_HEADERS == 0 {
            self.block = Some(block);
            return;
        }
        self.header_block(stream, block.end_stream, &block.buf, out, written, req, handle);
    }

    /// A whole header block: a new request, or the trailers of one.
    #[allow(clippy::too_many_arguments)]
    fn header_block(
        &mut self,
        stream: u32,
        end_stream: bool,
        block: &[u8],
        out: &mut Vec<u8>,
        written: usize,
        req: &mut Request,
        handle: &mut Handle<'_>,
    ) {
        if stream <= self.last {
            // The fields are read whatever becomes of them: the table of the connection follows.
            if self.decoder.decode(block, &mut |_, _| {}).is_err() {
                return self.fail(COMPRESSION_ERROR, out);
            }
            match self.find(stream).filter(|i| self.streams[*i].state == State::Receiving) {
                // Trailers: they end the request.
                Some(i) if end_stream => self.finish(i, out, written, handle),
                Some(i) => {
                    self.drop_stream(i);
                    rst_stream(stream, PROTOCOL_ERROR, out);
                    self.strike(5, out);
                }
                // A stream that is over.
                None => {
                    rst_stream(stream, STREAM_CLOSED, out);
                    self.strike(5, out);
                }
            }
            return;
        }
        self.last = stream;
        req.head.clear();
        req.headers.clear();
        req.body.clear();
        // HTTP/2 is only spoken over TLS here, on connections that stay open.
        req.http10 = false;
        req.keep_alive = true;
        req.secure = true;
        let mut reading = Reading::new(req, self.limits.max_head);
        if self.decoder.decode(block, &mut |name, value| reading.field(name, value)).is_err() {
            return self.fail(COMPRESSION_ERROR, out);
        }
        let (fate, length, expects) = reading.end();
        if self.leaving {
            // Told by the `GOAWAY`: not taken.
            return;
        }
        if self.streams.len() >= MAX_STREAMS {
            rst_stream(stream, REFUSED_STREAM, out);
            return self.strike(5, out);
        }
        match fate {
            Fate::Fine => {}
            Fate::Malformed => {
                rst_stream(stream, PROTOCOL_ERROR, out);
                return self.strike(5, out);
            }
            Fate::TooLarge => {
                self.refuse(stream, 431, !end_stream, out);
                return self.strike(5, out);
            }
        }
        if length.is_some_and(|n| n > self.limits.max_body) {
            return self.too_large(stream, req, self.peer_window, !end_stream, out, handle);
        }
        if end_stream {
            if length.is_some_and(|n| n > 0) {
                rst_stream(stream, PROTOCOL_ERROR, out);
                return self.strike(5, out);
            }
            // The request of most streams: whole in one frame, answered at once.
            if self.ready == 0 && self.queued + (out.len() - written) < HIGH {
                if let Some((rest, window, tail)) = self.serve(stream, self.peer_window, &*req, out, handle) {
                    self.streams.push(Stream {
                        id: stream,
                        state: State::Sending,
                        req: None,
                        expected: None,
                        started: Instant::now(),
                        recv: 0,
                        unacked: 0,
                        send: window,
                        out: rest,
                        sent: 0,
                        tail,
                    });
                }
                return;
            }
            self.ready += 1;
        } else if expects {
            // `Expect: 100-continue`: the body may come.
            let mut block = std::mem::take(&mut self.block_out);
            block.clear();
            self.encoder.status(100, &mut block);
            write_block(stream, &block, false, self.peer_frame, out);
            self.block_out = block;
        }
        self.streams.push(Stream {
            id: stream,
            state: if end_stream { State::Ready } else { State::Receiving },
            req: Some(Box::new(req.clone())),
            expected: length,
            started: Instant::now(),
            recv: self.stream_window,
            unacked: 0,
            send: self.peer_window,
            out: Vec::new(),
            sent: 0,
            tail: None,
        });
    }

    /// Forgets a stream whose request was not handled.
    fn drop_stream(&mut self, i: usize) {
        let s = self.streams.remove(i);
        if s.tail.is_some() {
            self.tails -= 1;
        }
        match s.state {
            State::Sending => self.queued -= s.out.len() - s.sent,
            State::Ready => {
                self.ready = self.ready.saturating_sub(1);
                self.unacked += s.req.as_ref().map_or(0, |r| r.body.len());
            }
            State::Receiving => self.unacked += s.req.as_ref().map_or(0, |r| r.body.len()),
        }
    }

    /// The client ended a request whose body was arriving.
    fn finish(&mut self, i: usize, out: &mut Vec<u8>, written: usize, handle: &mut Handle<'_>) {
        let s = &self.streams[i];
        let got = s.req.as_ref().map_or(0, |r| r.body.len());
        // A body that is not as long as it said is how requests are smuggled.
        if s.expected.is_some_and(|n| n != got) {
            let id = s.id;
            self.drop_stream(i);
            rst_stream(id, PROTOCOL_ERROR, out);
            return self.strike(5, out);
        }
        self.complete(i, out, written, handle);
    }

    fn data(&mut self, stream: u32, flags: u8, payload: &[u8], out: &mut Vec<u8>, written: usize, handle: &mut Handle<'_>) {
        if stream == 0 || stream > self.last {
            return self.fail(PROTOCOL_ERROR, out);
        }
        // The whole frame counts in the windows, padding included.
        self.recv -= payload.len() as i64;
        if self.recv < 0 {
            return self.fail(FLOW_CONTROL_ERROR, out);
        }
        let Some(data) = Self::unpad(flags, payload, false) else { return self.fail(PROTOCOL_ERROR, out) };
        let Some(i) = self.find(stream).filter(|i| self.streams[*i].state == State::Receiving) else {
            // A stream that is over (reset, refused, answered early): what was on its way is dropped.
            self.unacked += payload.len();
            return;
        };
        let end_stream = flags & END_STREAM != 0;
        let (max_body, window) = (self.limits.max_body, self.stream_window);
        let s = &mut self.streams[i];
        s.recv -= payload.len() as i64;
        let (over, body) = (s.recv < 0, s.req.as_ref().map_or(0, |r| r.body.len()));
        if over {
            self.unacked += payload.len();
            self.drop_stream(i);
            rst_stream(stream, FLOW_CONTROL_ERROR, out);
            return self.strike(5, out);
        }
        if body + data.len() > max_body {
            self.unacked += payload.len();
            let (req, send) = (self.streams[i].req.take(), self.streams[i].send);
            // What arrived of the body is given back to the window of the connection.
            self.unacked += req.as_ref().map_or(0, |r| r.body.len());
            self.drop_stream(i);
            return match req {
                Some(mut req) => self.too_large(stream, &mut req, send, !end_stream, out, handle),
                None => self.refuse(stream, 413, !end_stream, out),
            };
        }
        if let Some(req) = self.streams[i].req.as_mut() {
            req.body.extend_from_slice(data);
        }
        // The padding is done with at once; the body, when its request is handled.
        self.unacked += payload.len() - data.len();
        if end_stream {
            return self.finish(i, out, written, handle);
        }
        if data.is_empty() {
            // Frames that carry nothing.
            return self.strike(1, out);
        }
        let s = &mut self.streams[i];
        s.unacked += payload.len();
        if s.unacked as i64 >= window / 2 {
            window_update(stream, s.unacked, out);
            s.recv += s.unacked as i64;
            s.unacked = 0;
        }
    }

    fn settings(&mut self, stream: u32, flags: u8, payload: &[u8], out: &mut Vec<u8>) {
        if stream != 0 {
            return self.fail(PROTOCOL_ERROR, out);
        }
        if flags & ACK != 0 {
            if !payload.is_empty() {
                self.fail(FRAME_SIZE_ERROR, out);
            }
            return;
        }
        if !payload.len().is_multiple_of(6) {
            return self.fail(FRAME_SIZE_ERROR, out);
        }
        for setting in payload.as_chunks::<6>().0 {
            let id = u16::from_be_bytes([setting[0], setting[1]]);
            let value = u32::from_be_bytes([setting[2], setting[3], setting[4], setting[5]]);
            match id {
                // The table the client keeps for our header blocks.
                1 => self.encoder.limit(value as usize),
                2 if value > 1 => return self.fail(PROTOCOL_ERROR, out),
                // The window of each stream: those open follow.
                4 => {
                    if value as i64 > MAX_WINDOW {
                        return self.fail(FLOW_CONTROL_ERROR, out);
                    }
                    let delta = value as i64 - self.peer_window;
                    self.peer_window = value as i64;
                    let mut over = false;
                    for s in &mut self.streams {
                        s.send += delta;
                        over |= s.send > MAX_WINDOW;
                    }
                    if over {
                        return self.fail(FLOW_CONTROL_ERROR, out);
                    }
                }
                5 => {
                    if !(16384..=16_777_215).contains(&value) {
                        return self.fail(PROTOCOL_ERROR, out);
                    }
                    // Our frames stay small: larger ones would only delay the other streams.
                    self.peer_frame = (value as usize).min(MAX_FRAME);
                }
                _ => {}
            }
        }
        frame_head(0, SETTINGS, ACK, 0, out);
        // The first ones are how a connection starts.
        if std::mem::replace(&mut self.settled, true) {
            self.strike(1, out);
        }
    }

    fn window(&mut self, stream: u32, payload: &[u8], out: &mut Vec<u8>) {
        if payload.len() != 4 {
            return self.fail(FRAME_SIZE_ERROR, out);
        }
        let more = (u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) & 0x7fff_ffff) as i64;
        if stream == 0 {
            if more == 0 {
                return self.fail(PROTOCOL_ERROR, out);
            }
            self.send += more;
            if self.send > MAX_WINDOW {
                self.fail(FLOW_CONTROL_ERROR, out);
            }
            return;
        }
        if stream > self.last {
            return self.fail(PROTOCOL_ERROR, out);
        }
        let Some(i) = self.find(stream) else { return };
        let s = &mut self.streams[i];
        s.send += more;
        if more == 0 || s.send > MAX_WINDOW {
            self.drop_stream(i);
            rst_stream(stream, if more == 0 { PROTOCOL_ERROR } else { FLOW_CONTROL_ERROR }, out);
            self.strike(5, out);
        }
    }

    fn reset(&mut self, stream: u32, payload: &[u8], out: &mut Vec<u8>) {
        if payload.len() != 4 {
            return self.fail(FRAME_SIZE_ERROR, out);
        }
        if stream == 0 || stream > self.last {
            return self.fail(PROTOCOL_ERROR, out);
        }
        if let Some(i) = self.find(stream) {
            self.drop_stream(i);
        }
        // A request opened and given up at once was answered all the same:
        // a client that does it all the time is not a browser.
        self.strike(5, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request as the handler saw it.
    #[derive(Debug, Clone, PartialEq)]
    struct Seen {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    /// A client that writes its frames by hand, and the server's side of its connection.
    struct Peer {
        c: Connection,
        out: Vec<u8>,
        /// How much of `out` the tests have looked at, and how much "left" for the client.
        looked: usize,
        written: usize,
        /// Whether what the server writes leaves at once.
        reads: bool,
        req: Request,
        seen: Vec<Seen>,
        decoder: hpack::Decoder,
    }

    type Frame = (u8, u8, u32, Vec<u8>);

    fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        frame_head(payload.len(), kind, flags, stream, &mut out);
        out.extend_from_slice(payload);
        out
    }

    /// A header block written without any table: each field in full.
    fn block(fields: &[(&str, &str)]) -> Vec<u8> {
        fn text(t: &[u8], out: &mut Vec<u8>) {
            let mut n = t.len();
            if n < 127 {
                out.push(n as u8);
            } else {
                out.push(127);
                n -= 127;
                while n >= 128 {
                    out.push(n as u8 | 128);
                    n >>= 7;
                }
                out.push(n as u8);
            }
            out.extend_from_slice(t);
        }
        let mut out = Vec::new();
        for (name, value) in fields {
            out.push(0);
            text(name.as_bytes(), &mut out);
            text(value.as_bytes(), &mut out);
        }
        out
    }

    fn get(path: &str) -> Vec<u8> {
        block(&[(":method", "GET"), (":scheme", "https"), (":path", path), (":authority", "localhost")])
    }

    fn limits() -> Limits {
        Limits { max_head: 4096, max_body: 100_000, read_timeout: Duration::from_secs(30) }
    }

    impl Peer {
        /// A connection whose client sent its preface and its settings.
        fn new() -> Peer {
            let mut p = Peer::silent();
            p.send(PREFACE);
            p.send(&frame(SETTINGS, 0, 0, &[]));
            let first = p.frames();
            // Our settings come first, then the answer to the client's.
            assert_eq!((first[0].0, first[0].1, first[0].2), (SETTINGS, 0, 0));
            assert_eq!(first[0].3, [0, 3, 0, 0, 0, 100, 0, 4, 0, 1, 0x86, 0xa0, 0, 6, 0, 0, 0x10, 0]);
            assert_eq!((first[1].0, first[1].2), (WINDOW_UPDATE, 0));
            assert_eq!(first[1].3, ((100_000 + (1 << 20) - 65535) as u32).to_be_bytes());
            assert_eq!((first[2].0, first[2].1), (SETTINGS, ACK));
            assert_eq!(first.len(), 3);
            p
        }

        fn silent() -> Peer {
            let mut out = Vec::new();
            let c = Connection::new(limits(), &mut out);
            Peer {
                c,
                out,
                looked: 0,
                written: 0,
                reads: true,
                req: Request::default(),
                seen: Vec::new(),
                decoder: hpack::Decoder::default(),
            }
        }

        /// Gives bytes to the server: how many it read.
        fn send(&mut self, bytes: &[u8]) -> usize {
            if self.reads {
                self.written = self.out.len();
            }
            let seen = &mut self.seen;
            self.c.receive(bytes, &mut self.out, self.written, &mut self.req, &mut |req, out| {
                // A refusal: `/answers-refusals` answers it, the others leave it to the engine.
                if req.refused != 0 {
                    if req.path() == "/answers-refusals" {
                        out.extend_from_slice(b"HTTP/1.1 413 Payload Too Large\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: 7\r\n\r\ntoo big");
                    }
                    return None;
                }
                seen.push(Seen {
                    method: req.method().to_string(),
                    target: req.target().to_string(),
                    headers: req.header_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                    body: req.body.clone(),
                });
                assert!(req.secure && req.keep_alive && !req.http10);
                let body = match req.path() {
                    "/big" => vec![b'x'; 200_000],
                    "/huge" => vec![b'y'; 1 << 20],
                    "/echo" => req.body.clone(),
                    "/none" => {
                        out.extend_from_slice(b"HTTP/1.1 204 No Content\r\nConnection: keep-alive\r\nX-Mixed: Case\r\n\r\n");
                        return None;
                    }
                    // A body read from a file as the windows open: its head only, here.
                    "/file" | "/short" => {
                        let path = std::env::temp_dir().join(format!("facile-h2-tail-{}", std::process::id()));
                        std::fs::write(&path, (0..300_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>()).unwrap();
                        let file = std::fs::File::open(&path).unwrap();
                        let _ = std::fs::remove_file(&path);
                        // `/short` promises more than the file holds.
                        let left = if req.path() == "/short" { 400_000 } else { 300_000 };
                        out.extend_from_slice(format!("HTTP/1.1 200 OK\r\ncontent-length: {left}\r\n\r\n").as_bytes());
                        return Some(Tail::file(file, left));
                    }
                    _ => b"hello".to_vec(),
                };
                out.extend_from_slice(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\nset-cookie: a=1\r\nset-cookie: b=2\r\ncontent-length: ",
                );
                out.extend_from_slice(body.len().to_string().as_bytes());
                out.extend_from_slice(b"\r\n\r\n");
                out.extend_from_slice(&body);
                None
            })
        }

        fn request(&mut self, stream: u32, fields: &[u8]) {
            assert_eq!(self.send(&frame(HEADERS, END_HEADERS | END_STREAM, stream, fields)), 9 + fields.len());
        }

        /// The frames the server wrote since the last look.
        fn frames(&mut self) -> Vec<Frame> {
            let mut frames = Vec::new();
            while self.looked < self.out.len() {
                let h = &self.out[self.looked..self.looked + 9];
                let len = (h[0] as usize) << 16 | (h[1] as usize) << 8 | h[2] as usize;
                let stream = u32::from_be_bytes([h[5], h[6], h[7], h[8]]);
                frames.push((h[3], h[4], stream, self.out[self.looked + 9..self.looked + 9 + len].to_vec()));
                self.looked += 9 + len;
            }
            frames
        }

        fn fields(&mut self, block: &[u8]) -> Vec<(String, String)> {
            let mut out = Vec::new();
            self.decoder
                .decode(block, &mut |n, v| out.push((String::from_utf8_lossy(n).into_owned(), String::from_utf8_lossy(v).into_owned())))
                .expect("a header block");
            out
        }

        /// The only frame written since the last look: a reset of this stream, with this code.
        fn reset_of(&mut self, stream: u32, code: u32) {
            assert_eq!(self.frames(), [(RST_STREAM, 0, stream, code.to_be_bytes().to_vec())]);
        }

        /// The connection ended with this error: the last frame says so.
        fn failed_with(&mut self, code: u32) {
            let frames = self.frames();
            let last = frames.last().expect("a frame");
            assert_eq!((last.0, last.2), (GOAWAY, 0), "{frames:?}");
            assert_eq!(last.3[4..8], code.to_be_bytes(), "{frames:?}");
            assert!(self.c.over());
            // Nothing more is read, nothing more is said.
            let fields = get("/");
            self.send(&frame(HEADERS, END_HEADERS | END_STREAM, 99, &fields));
            assert!(self.frames().is_empty());
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn a_request_and_its_response() {
        let mut p = Peer::new();
        let fields = block(&[
            (":method", "GET"),
            (":scheme", "https"),
            (":path", "/hello?name=ada"),
            (":authority", "example.com"),
            ("accept", "text/html"),
            ("cookie", "a=1"),
            ("host", "ignored.example"),
            ("cookie", "b=2"),
            ("cookie", "c=3"),
            ("x-last", "z"),
        ]);
        p.request(1, &fields);
        assert_eq!(
            p.seen,
            [Seen {
                method: "GET".into(),
                target: "/hello?name=ada".into(),
                headers: pairs(&[("host", "example.com"), ("accept", "text/html"), ("cookie", "a=1; b=2; c=3"), ("x-last", "z")]),
                body: vec![],
            }]
        );
        assert_eq!(p.req.path(), "/hello");
        assert_eq!(p.req.query(), "name=ada");
        assert_eq!(p.req.cookie("b").as_deref(), Some("2"));
        let frames = p.frames();
        assert_eq!((frames[0].0, frames[0].1, frames[0].2), (HEADERS, END_HEADERS, 1));
        let head = frames[0].3.clone();
        assert_eq!(
            p.fields(&head),
            pairs(&[
                (":status", "200"),
                ("content-type", "text/plain"),
                ("set-cookie", "a=1"),
                ("set-cookie", "b=2"),
                ("content-length", "5")
            ])
        );
        assert_eq!(frames[1], (DATA, END_STREAM, 1, b"hello".to_vec()));
        assert_eq!(frames.len(), 2);
        assert_eq!(p.c.open(), 0);
        // No body: the header block ends the stream. What belongs to HTTP/1.1 stays there; names are in lower case.
        p.request(3, &get("/none"));
        let frames = p.frames();
        assert_eq!((frames[0].0, frames[0].1, frames.len()), (HEADERS, END_HEADERS | END_STREAM, 1));
        let head = frames[0].3.clone();
        assert_eq!(p.fields(&head), pairs(&[(":status", "204"), ("x-mixed", "Case")]));
    }

    #[test]
    fn frames_that_arrive_byte_by_byte() {
        let mut p = Peer::silent();
        let mut all = PREFACE.to_vec();
        all.extend(frame(SETTINGS, 0, 0, &[]));
        all.extend(frame(HEADERS, END_HEADERS | END_STREAM, 1, &get("/")));
        all.extend(frame(PING, 0, 0, b"12345678"));
        let mut buf = Vec::new();
        for b in all {
            buf.push(b);
            let n = p.send(&buf);
            buf.drain(..n);
        }
        assert!(buf.is_empty());
        assert_eq!(p.seen.len(), 1);
        let frames = p.frames();
        assert_eq!(frames.last().unwrap(), &(PING, ACK, 0, b"12345678".to_vec()));
        // An answer to a ping is not answered.
        p.send(&frame(PING, ACK, 0, b"12345678"));
        assert!(p.frames().is_empty());
    }

    #[test]
    fn a_body_in_frames_with_padding_and_trailers() {
        let mut p = Peer::new();
        let post =
            block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo"), (":authority", "localhost"), ("content-length", "11")]);
        p.send(&frame(HEADERS, END_HEADERS, 1, &post));
        p.send(&frame(DATA, 0, 1, b"hello"));
        // Four bytes of padding after the data.
        p.send(&frame(DATA, PADDED, 1, b"\x04 world----"));
        assert!(p.seen.is_empty() && p.frames().is_empty());
        // Trailers end the request.
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 1, &block(&[("x-checksum", "abc")])));
        assert_eq!(p.seen[0].body, b"hello world");
        let frames = p.frames();
        assert_eq!(frames[1], (DATA, END_STREAM, 1, b"hello world".to_vec()));
        // `Expect: 100-continue` is answered before the body.
        let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo"), ("expect", "100-continue")]);
        p.send(&frame(HEADERS, END_HEADERS, 3, &post));
        let frames = p.frames();
        assert_eq!((frames[0].0, frames[0].1, frames[0].3.clone()), (HEADERS, END_HEADERS, vec![8, 3, b'1', b'0', b'0']));
        p.send(&frame(DATA, END_STREAM, 3, b"ok"));
        assert_eq!(p.seen[1].body, b"ok");
    }

    #[test]
    fn bodies_that_are_not_what_they_said() {
        let mut p = Peer::new();
        let post = |length: &str| block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo"), ("content-length", length)]);
        // Shorter than announced, longer than announced, announced and absent.
        p.send(&frame(HEADERS, END_HEADERS, 1, &post("5")));
        p.send(&frame(DATA, END_STREAM, 1, b"hi"));
        p.reset_of(1, PROTOCOL_ERROR);
        p.send(&frame(HEADERS, END_HEADERS, 3, &post("1")));
        p.send(&frame(DATA, END_STREAM, 3, b"hi"));
        p.reset_of(3, PROTOCOL_ERROR);
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 5, &post("5")));
        p.reset_of(5, PROTOCOL_ERROR);
        p.send(&frame(HEADERS, END_HEADERS, 7, &post("1, 2")));
        p.reset_of(7, PROTOCOL_ERROR);
        // Too long for the server: said before the body with its length, or when it has arrived.
        p.send(&frame(HEADERS, END_HEADERS, 9, &post("100001")));
        let frames = p.frames();
        assert_eq!(p.fields(&frames[0].3), pairs(&[(":status", "413"), ("content-length", "0")]));
        assert_eq!(frames[1], (RST_STREAM, 0, 9, NO_ERROR.to_be_bytes().to_vec()));
        p.send(&frame(HEADERS, END_HEADERS, 11, &block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")])));
        for _ in 0..7 {
            p.send(&frame(DATA, 0, 11, &[b'a'; 16384]));
        }
        let frames = p.frames();
        let refusal = frames.iter().find(|f| f.0 == HEADERS).expect("a response").3.clone();
        assert_eq!(p.fields(&refusal)[0], (":status".to_string(), "413".to_string()));
        assert!(frames.contains(&(RST_STREAM, 0, 11, NO_ERROR.to_be_bytes().to_vec())));
        // What was on its way for a stream that is over is dropped.
        p.send(&frame(DATA, END_STREAM, 11, b"more"));
        assert!(p.seen.is_empty());
        assert_eq!(p.c.open(), 0);
    }

    #[test]
    fn a_body_too_large_is_answered_by_the_service_when_it_wants() {
        let mut p = Peer::new();
        let post = |path: &'static str, length: Option<&'static str>| {
            let mut fields = vec![(":method", "POST"), (":scheme", "https"), (":path", path)];
            fields.extend(length.map(|l| ("content-length", l)));
            block(&fields)
        };
        // Said by its length: the answer of the service, then the stream is reset.
        p.send(&frame(HEADERS, END_HEADERS, 1, &post("/answers-refusals", Some("100001"))));
        let frames = p.frames();
        assert_eq!(p.fields(&frames[0].3), pairs(&[(":status", "413"), ("content-type", "text/plain"), ("content-length", "7")]));
        assert_eq!(frames[1], (DATA, END_STREAM, 1, b"too big".to_vec()));
        assert_eq!(frames[2], (RST_STREAM, 0, 1, NO_ERROR.to_be_bytes().to_vec()));
        // When the body has arrived past the limit.
        p.send(&frame(HEADERS, END_HEADERS, 3, &post("/answers-refusals", None)));
        for _ in 0..7 {
            p.send(&frame(DATA, 0, 3, &[b'a'; 16384]));
        }
        let frames = p.frames();
        assert!(frames.contains(&(DATA, END_STREAM, 3, b"too big".to_vec())), "{frames:?}");
        assert!(frames.contains(&(RST_STREAM, 0, 3, NO_ERROR.to_be_bytes().to_vec())));
        // The request itself never reaches the service, and the connection goes on.
        assert!(p.seen.is_empty());
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 5, &block(&[(":method", "GET"), (":scheme", "https"), (":path", "/")])));
        assert_eq!(p.seen.len(), 1);
    }

    #[test]
    fn what_is_not_a_request() {
        let mut p = Peer::new();
        let base = [(":method", "GET"), (":scheme", "https"), (":path", "/")];
        let with = |more: &[(&'static str, &'static str)]| block(&[&base[..], more].concat());
        let cases = [
            block(&[(":method", "GET"), (":scheme", "https")]),
            block(&[(":method", "GET"), (":path", "/")]),
            block(&[(":scheme", "https"), (":path", "/")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "no-slash")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "/a b")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "/caf\u{e9}")]),
            block(&[(":method", "G ET"), (":scheme", "https"), (":path", "/")]),
            block(&[(":method", "GET"), (":method", "GET"), (":scheme", "https"), (":path", "/")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "/"), (":status", "200")]),
            block(&[(":method", "GET"), (":scheme", "https"), (":path", "/"), (":unknown", "x")]),
            block(&[(":method", "GET"), (":scheme", "https"), ("accept", "*/*"), (":path", "/")]),
            block(&[(":method", "CONNECT"), (":authority", "example.com:443")]),
            with(&[("Accept", "*/*")]),
            with(&[("", "x")]),
            with(&[("a b", "x")]),
            with(&[("connection", "keep-alive")]),
            with(&[("upgrade", "websocket")]),
            with(&[("transfer-encoding", "chunked")]),
            with(&[("keep-alive", "timeout=5")]),
            with(&[("proxy-connection", "keep-alive")]),
            with(&[("te", "gzip")]),
            with(&[("x-a", "line\r\nbreak: x")]),
            with(&[("x-a", "nul\0")]),
            with(&[("x-a", " padded")]),
            with(&[("x-a", "padded\t")]),
            with(&[("content-length", "abc")]),
            with(&[("content-length", "1"), ("content-length", "2")]),
        ];
        let mut stream = 1;
        for (i, fields) in cases.iter().enumerate() {
            p.send(&frame(HEADERS, END_HEADERS | END_STREAM, stream, fields));
            p.reset_of(stream, PROTOCOL_ERROR);
            assert!(p.seen.is_empty(), "case {i}");
            stream += 2;
        }
        // What is allowed: `te: trailers`, `OPTIONS *`, a `host` without `:authority`.
        p.request(stream, &with(&[("te", "trailers"), ("host", "h.example")]));
        p.request(stream + 2, &block(&[(":method", "OPTIONS"), (":scheme", "https"), (":path", "*")]));
        assert_eq!(p.seen.len(), 2);
        assert_eq!(p.seen[0].headers, pairs(&[("te", "trailers"), ("host", "h.example")]));
        assert_eq!(p.seen[1].target, "*");
    }

    #[test]
    fn header_lists_too_large_and_blocks_that_cannot_be_read() {
        let mut p = Peer::new();
        // More bytes of fields than the server takes: 431, and the connection goes on.
        let long = "v".repeat(5000);
        p.send(&frame(
            HEADERS,
            END_HEADERS | END_STREAM,
            1,
            &block(&[(":method", "GET"), (":scheme", "https"), (":path", "/"), ("x-long", &long)]),
        ));
        let frames = p.frames();
        assert_eq!(p.fields(&frames[0].3), pairs(&[(":status", "431"), ("content-length", "0")]));
        assert_eq!(frames[0].1, END_HEADERS | END_STREAM);
        // Too many fields.
        let many: Vec<(String, String)> = (0..120).map(|i| (format!("x-{i}"), "v".to_string())).collect();
        let mut list = vec![(":method", "GET"), (":scheme", "https"), (":path", "/")];
        list.extend(many.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 3, &block(&list)));
        let frames = p.frames();
        assert_eq!(p.fields(&frames[0].3)[0].1, "431");
        // A field kept in the table, then named two thousand times in a few bytes: counted, not copied.
        let mut bomb = vec![0x40, 1, b'x'];
        bomb.extend([127, 0x80 | (1000 - 127) as u8 & 127, ((1000 - 127) >> 7) as u8]);
        bomb.extend(vec![b'v'; 1000]);
        bomb.extend(get("/"));
        bomb.extend(vec![0xbe; 2000]);
        // (The pseudo-headers come after a field: the stream is refused either way.)
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 5, &bomb));
        let frames = p.frames();
        assert_eq!(frames.len(), 1);
        assert!(p.seen.is_empty());
        p.request(7, &get("/"));
        assert_eq!(p.seen.len(), 1);
        p.frames();
        // A block that names a field no table has: the tables no longer agree.
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 9, &[0xff, 0x40]));
        p.failed_with(COMPRESSION_ERROR);
    }

    #[test]
    fn header_blocks_in_several_frames() {
        let mut p = Peer::new();
        let fields = get("/hello");
        let (a, rest) = fields.split_at(5);
        let (b, c) = rest.split_at(7);
        p.send(&frame(HEADERS, END_STREAM, 1, a));
        p.send(&frame(CONTINUATION, 0, 1, b));
        assert!(p.seen.is_empty());
        p.send(&frame(CONTINUATION, END_HEADERS, 1, c));
        assert_eq!(p.seen[0].target, "/hello");
        p.frames();
        // Nothing may come between the frames of a block.
        p.send(&frame(HEADERS, END_STREAM, 3, a));
        p.send(&frame(PING, 0, 0, b"12345678"));
        p.failed_with(PROTOCOL_ERROR);

        let mut p = Peer::new();
        p.send(&frame(HEADERS, END_STREAM, 1, a));
        p.send(&frame(CONTINUATION, 0, 3, b));
        p.failed_with(PROTOCOL_ERROR);

        // A continuation of nothing.
        let mut p = Peer::new();
        p.send(&frame(CONTINUATION, END_HEADERS, 1, a));
        p.failed_with(PROTOCOL_ERROR);

        // A block that never ends, in frames that carry nothing.
        let mut p = Peer::new();
        p.send(&frame(HEADERS, END_STREAM, 1, a));
        for _ in 0..MAX_BLOCK_FRAMES {
            p.send(&frame(CONTINUATION, 0, 1, &[]));
        }
        p.failed_with(ENHANCE_YOUR_CALM);

        // A block far larger than any list of fields the server takes.
        let mut p = Peer::new();
        p.send(&frame(HEADERS, END_STREAM, 1, a));
        p.send(&frame(CONTINUATION, 0, 1, &[0; 16384]));
        p.send(&frame(CONTINUATION, 0, 1, &[0; 16384]));
        p.failed_with(ENHANCE_YOUR_CALM);
        assert!(p.seen.is_empty());
    }

    #[test]
    fn a_body_read_from_a_file_as_the_windows_open() {
        let mut p = Peer::new();
        p.request(1, &get("/file"));
        let data = |frames: &[Frame], stream: u32| {
            frames.iter().filter(|f| f.0 == DATA && f.2 == stream).flat_map(|f| f.3.clone()).collect::<Vec<u8>>()
        };
        // What the windows take, and no more: the rest of the file stays on the disk.
        let mut body = data(&p.frames(), 1);
        assert_eq!(body.len(), 65535);
        assert!(p.c.queued <= 65535, "{}", p.c.queued);
        p.send(&frame(WINDOW_UPDATE, 0, 0, &1_000_000u32.to_be_bytes()));
        p.send(&frame(WINDOW_UPDATE, 0, 1, &1_000_000u32.to_be_bytes()));
        let frames = p.frames();
        body.extend(data(&frames, 1));
        assert_eq!(body, (0..300_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>());
        let last = frames.iter().rev().find(|f| f.2 == 1).unwrap();
        assert_eq!((last.0, last.1 & END_STREAM), (DATA, END_STREAM));
        assert_eq!((p.c.open(), p.c.tails, p.c.queued), (0, 0, 0));
        // A file shorter than its head said: the stream is reset, the connection goes on.
        p.request(3, &get("/short"));
        p.send(&frame(WINDOW_UPDATE, 0, 3, &1_000_000u32.to_be_bytes()));
        let frames = p.frames();
        assert_eq!(data(&frames, 3).len(), 300_000);
        assert!(frames.iter().any(|f| f.0 == RST_STREAM && f.2 == 3 && f.3 == INTERNAL_ERROR.to_be_bytes()), "{frames:?}");
        assert_eq!((p.c.open(), p.c.tails), (0, 0));
        p.request(5, &get("/"));
        assert_eq!(data(&p.frames(), 5), b"hello");
    }

    #[test]
    fn responses_wait_for_the_windows() {
        let mut p = Peer::new();
        p.request(1, &get("/big"));
        let sent = |frames: &[Frame], stream: u32| frames.iter().filter(|f| f.0 == DATA && f.2 == stream).map(|f| f.3.len()).sum::<usize>();
        let frames = p.frames();
        // The window a connection starts with, in frames no larger than the client takes.
        assert_eq!(sent(&frames, 1), 65535);
        assert!(frames.iter().all(|f| f.3.len() <= MAX_FRAME && f.1 & END_STREAM == 0));
        assert_eq!(p.c.open(), 1);
        // Another response waits whole: the connection has no window left.
        p.request(3, &get("/"));
        assert_eq!(sent(&p.frames(), 3), 0);
        // The stream's window opens, not the connection's: nothing moves.
        p.send(&frame(WINDOW_UPDATE, 0, 1, &100_000u32.to_be_bytes()));
        assert!(p.frames().is_empty());
        // The connection's window opens: the stream that waited first goes first.
        p.send(&frame(WINDOW_UPDATE, 0, 0, &70_000u32.to_be_bytes()));
        let frames = p.frames();
        assert_eq!((sent(&frames, 1), sent(&frames, 3)), (70_000, 0));
        // The second stream has its own window (65535), and the connection now has enough.
        p.send(&frame(WINDOW_UPDATE, 0, 0, &1_000_000u32.to_be_bytes()));
        let frames = p.frames();
        assert_eq!((sent(&frames, 1), sent(&frames, 3)), (30_000, 5));
        assert!(frames.iter().any(|f| f.2 == 3 && f.1 & END_STREAM != 0));
        // The first one waits for its stream's window.
        p.send(&frame(WINDOW_UPDATE, 0, 1, &100_000u32.to_be_bytes()));
        let frames = p.frames();
        assert_eq!(sent(&frames, 1), 200_000 - 65535 - 70_000 - 30_000);
        assert_eq!(frames.last().unwrap().1, END_STREAM);
        assert_eq!(p.c.open(), 0);

        // The client changes the window of every stream: those open follow.
        let mut p = Peer::new();
        p.send(&frame(WINDOW_UPDATE, 0, 0, &1_000_000u32.to_be_bytes()));
        p.send(&frame(SETTINGS, 0, 0, &[0, 4, 0, 0, 0, 10]));
        p.request(1, &get("/big"));
        assert_eq!(sent(&p.frames(), 1), 10);
        p.send(&frame(SETTINGS, 0, 0, &[0, 4, 0, 0, 0x27, 0x10]));
        assert_eq!(sent(&p.frames(), 1), 9_990);
        // A client that gives up a response frees what waited for it.
        p.send(&frame(RST_STREAM, 0, 1, &CANCEL.to_be_bytes()));
        assert_eq!((p.c.open(), p.c.queued), (0, 0));
    }

    #[test]
    fn windows_that_cannot_be() {
        // More than a window may hold, on the connection and on a stream.
        let mut p = Peer::new();
        p.send(&frame(WINDOW_UPDATE, 0, 0, &0x7fff_ffffu32.to_be_bytes()));
        p.failed_with(FLOW_CONTROL_ERROR);
        let mut p = Peer::new();
        p.request(1, &get("/big"));
        p.frames();
        p.send(&frame(WINDOW_UPDATE, 0, 1, &1u32.to_be_bytes()));
        p.send(&frame(WINDOW_UPDATE, 0, 1, &0x7fff_ffffu32.to_be_bytes()));
        p.reset_of(1, FLOW_CONTROL_ERROR);
        assert_eq!((p.c.open(), p.c.queued), (0, 0));
        // An update of nothing.
        p.request(3, &get("/big"));
        p.frames();
        p.send(&frame(WINDOW_UPDATE, 0, 3, &0u32.to_be_bytes()));
        p.reset_of(3, PROTOCOL_ERROR);
        p.send(&frame(WINDOW_UPDATE, 0, 0, &0u32.to_be_bytes()));
        p.failed_with(PROTOCOL_ERROR);
        // A window of streams larger than a window, a frame of three bytes, a stream never opened.
        let mut p = Peer::new();
        p.send(&frame(SETTINGS, 0, 0, &[0, 4, 0x80, 0, 0, 0]));
        p.failed_with(FLOW_CONTROL_ERROR);
        let mut p = Peer::new();
        p.send(&frame(WINDOW_UPDATE, 0, 0, &[0, 0, 1]));
        p.failed_with(FRAME_SIZE_ERROR);
        let mut p = Peer::new();
        p.send(&frame(WINDOW_UPDATE, 0, 5, &1u32.to_be_bytes()));
        p.failed_with(PROTOCOL_ERROR);
        // A client that sends more than its windows allow.
        let mut p = Peer::new();
        p.send(&frame(HEADERS, END_HEADERS, 1, &block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")])));
        for _ in 0..6 {
            p.send(&frame(DATA, 0, 1, &[0; 16384]));
        }
        p.frames();
        p.send(&frame(DATA, 0, 1, &[0; 16384]));
        // (The body is also too long: either way the stream is over, and nothing was handled.)
        assert!(p.frames().iter().any(|f| f.0 == RST_STREAM && f.2 == 1));
        assert!(p.seen.is_empty());
    }

    #[test]
    fn frames_that_break_the_protocol() {
        let cases: Vec<(Vec<u8>, u32)> = vec![
            // A frame larger than we said we take.
            (frame(DATA, 0, 1, &vec![0; MAX_FRAME + 1]), FRAME_SIZE_ERROR),
            (frame(PING, 0, 0, b"1234"), FRAME_SIZE_ERROR),
            (frame(PING, 0, 1, b"12345678"), PROTOCOL_ERROR),
            (frame(SETTINGS, 0, 0, &[0, 1, 0]), FRAME_SIZE_ERROR),
            (frame(SETTINGS, ACK, 0, &[0, 1, 0, 0, 0, 0]), FRAME_SIZE_ERROR),
            (frame(SETTINGS, 0, 1, &[]), PROTOCOL_ERROR),
            (frame(SETTINGS, 0, 0, &[0, 2, 0, 0, 0, 2]), PROTOCOL_ERROR),
            (frame(SETTINGS, 0, 0, &[0, 5, 0, 0, 0, 1]), PROTOCOL_ERROR),
            (frame(HEADERS, END_HEADERS | END_STREAM, 0, &get("/")), PROTOCOL_ERROR),
            (frame(HEADERS, END_HEADERS | END_STREAM, 2, &get("/")), PROTOCOL_ERROR),
            (frame(HEADERS, END_HEADERS | PADDED, 1, &[200, 1, 2]), PROTOCOL_ERROR),
            (frame(DATA, 0, 0, b"x"), PROTOCOL_ERROR),
            (frame(DATA, 0, 1, b"x"), PROTOCOL_ERROR),
            (frame(RST_STREAM, 0, 1, &[0; 4]), PROTOCOL_ERROR),
            (frame(RST_STREAM, 0, 0, &[0; 4]), PROTOCOL_ERROR),
            (frame(PRIORITY, 0, 0, &[0; 5]), PROTOCOL_ERROR),
            (frame(PRIORITY, 0, 1, &[0; 4]), FRAME_SIZE_ERROR),
            (frame(PUSH_PROMISE, END_HEADERS, 1, &[0, 0, 0, 2]), PROTOCOL_ERROR),
            (frame(GOAWAY, 0, 1, &[0; 8]), PROTOCOL_ERROR),
        ];
        for (i, (bytes, code)) in cases.into_iter().enumerate() {
            let mut p = Peer::new();
            p.send(&bytes);
            let frames = p.frames();
            let last = frames.last().unwrap_or_else(|| panic!("case {i}: nothing was said"));
            assert_eq!((last.0, &last.3[4..8]), (GOAWAY, &code.to_be_bytes()[..]), "case {i}");
            assert!(p.c.over() && p.seen.is_empty(), "case {i}");
        }
        // Not HTTP/2 at all, and a first frame that is not the settings.
        let mut p = Peer::silent();
        p.send(b"GET / HTTP/1.1\r\n\r\n");
        assert!(p.c.over());
        let mut p = Peer::silent();
        p.send(PREFACE);
        p.send(&frame(PING, 0, 0, b"12345678"));
        assert!(p.c.over());
        // What we do not know, and what is no longer used, is left aside.
        let mut p = Peer::new();
        p.send(&frame(0x42, 0xff, 7, b"whatever"));
        p.send(&frame(PRIORITY, 0, 1, &[0; 5]));
        p.send(&frame(
            HEADERS,
            END_HEADERS | END_STREAM | PRIORITIZED | PADDED,
            1,
            &[&[2, 0, 0, 0, 0, 16][..], &get("/"), &[0, 0]].concat(),
        ));
        assert_eq!(p.seen.len(), 1);
        // A frame for a stream that is over.
        p.frames();
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 1, &get("/")));
        p.reset_of(1, STREAM_CLOSED);
        assert_eq!(p.seen.len(), 1);
    }

    #[test]
    fn floods_end_the_connection() {
        // Requests opened and given up at once (the "rapid reset" attack).
        let mut p = Peer::new();
        let mut stream = 1;
        for _ in 0..200 {
            p.request(stream, &get("/"));
            p.send(&frame(RST_STREAM, 0, stream, &CANCEL.to_be_bytes()));
            stream += 2;
        }
        assert!(!p.c.over());
        p.frames();
        p.request(stream, &get("/"));
        p.send(&frame(RST_STREAM, 0, stream, &CANCEL.to_be_bytes()));
        p.failed_with(ENHANCE_YOUR_CALM);
        assert_eq!(p.seen.len(), 201);

        // Pings, settings, and frames that carry nothing.
        for flood in [frame(PING, 0, 0, b"12345678"), frame(SETTINGS, 0, 0, &[]), frame(PRIORITY, 0, 1, &[0; 5]), frame(0x42, 0, 0, &[])] {
            let mut p = Peer::new();
            for _ in 0..ABUSE_LIMIT {
                p.send(&flood);
            }
            assert!(!p.c.over());
            p.frames();
            p.send(&flood);
            p.failed_with(ENHANCE_YOUR_CALM);
        }
        let mut p = Peer::new();
        p.send(&frame(HEADERS, END_HEADERS, 1, &block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")])));
        for _ in 0..=ABUSE_LIMIT {
            p.send(&frame(DATA, 0, 1, &[]));
        }
        p.failed_with(ENHANCE_YOUR_CALM);

        // Streams that are not requests, one after the other.
        let mut p = Peer::new();
        for i in 0..201 {
            p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 1 + 2 * i, &block(&[(":method", "GET")])));
        }
        p.failed_with(ENHANCE_YOUR_CALM);

        // A count that is not reached starts again after a while.
        let mut p = Peer::new();
        for _ in 0..600 {
            p.send(&frame(PING, 0, 0, b"12345678"));
        }
        p.c.abuse_since -= ABUSE_WINDOW + Duration::from_secs(1);
        for _ in 0..600 {
            p.send(&frame(PING, 0, 0, b"12345678"));
        }
        assert!(!p.c.over());
    }

    #[test]
    fn no_more_streams_than_announced() {
        let mut p = Peer::new();
        let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]);
        for i in 0..MAX_STREAMS as u32 {
            p.send(&frame(HEADERS, END_HEADERS, 1 + 2 * i, &post));
        }
        assert_eq!(p.c.open(), MAX_STREAMS);
        assert!(p.frames().is_empty());
        p.send(&frame(HEADERS, END_HEADERS | END_STREAM, 201, &get("/")));
        p.reset_of(201, REFUSED_STREAM);
        assert!(p.seen.is_empty());
        // One ends: there is room again.
        p.send(&frame(DATA, END_STREAM, 1, b"done"));
        p.request(203, &get("/"));
        assert_eq!(p.seen.len(), 2);
    }

    #[test]
    fn bodies_share_the_budget_of_the_connection() {
        let mut p = Peer::new();
        let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]);
        // Twelve bodies of 100 000 bytes are more than the connection keeps (100 000 + 1 MiB).
        let budget = 100_000 + (1 << 20);
        let mut sent = 0;
        let mut stream = 1;
        'all: loop {
            p.send(&frame(HEADERS, END_HEADERS, stream, &post));
            for _ in 0..10 {
                let n = 9_999.min(budget - sent);
                p.send(&frame(DATA, 0, stream, &vec![b'a'; n]));
                sent += n;
                if sent == budget {
                    break 'all;
                }
            }
            stream += 2;
        }
        assert!(!p.c.over() && p.seen.is_empty());
        // The oldest goes on; the others may be sent again, and what they held is given back.
        let frames = p.frames();
        let refused: Vec<u32> = frames.iter().filter(|f| f.0 == RST_STREAM && f.3 == REFUSED_STREAM.to_be_bytes()).map(|f| f.2).collect();
        assert_eq!(refused, (3..=stream).step_by(2).collect::<Vec<u32>>());
        let back: u32 =
            frames.iter().filter(|f| f.0 == WINDOW_UPDATE && f.2 == 0).map(|f| u32::from_be_bytes(f.3[..4].try_into().unwrap())).sum();
        assert_eq!(back as usize, sent - 99_990);
        assert_eq!(p.c.open(), 1);
        p.send(&frame(DATA, END_STREAM, 1, b"0123456789"));
        assert_eq!(p.seen[0].body.len(), 100_000);
    }

    #[test]
    fn requests_wait_while_responses_do_not_leave() {
        // A client with large windows that does not read: after 4 MiB, requests are kept, not handled.
        let mut p = Peer::new();
        p.send(&frame(SETTINGS, 0, 0, &[0, 4, 0x7f, 0xff, 0xff, 0xff]));
        p.send(&frame(WINDOW_UPDATE, 0, 0, &0x7000_0000u32.to_be_bytes()));
        p.reads = false;
        p.written = p.out.len();
        for i in 0..10 {
            p.request(1 + 2 * i, &get("/huge"));
        }
        assert_eq!(p.seen.len(), 4);
        assert_eq!(p.c.open(), 6);
        // What waited leaves: the requests are handled, in order.
        p.written = p.out.len();
        p.send(&[]);
        assert_eq!(p.seen.len(), 8);
        p.written = p.out.len();
        p.send(&[]);
        assert_eq!(p.seen.len(), 10);
        assert_eq!(p.c.open(), 0);
        // A client that reads nothing at all is not read either.
        let mut p = Peer::new();
        p.reads = false;
        p.written = 0;
        let ping = frame(PING, 0, 0, b"12345678");
        p.out.resize(PAUSE + 1, 0);
        assert_eq!(p.send(&ping), 0);
        p.written = p.out.len();
        assert_eq!(p.send(&ping), ping.len());
    }

    #[test]
    fn the_server_stops() {
        let mut p = Peer::new();
        p.request(1, &get("/"));
        p.request(3, &get("/big"));
        let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]);
        p.send(&frame(HEADERS, END_HEADERS, 5, &post));
        p.frames();
        p.c.shutdown(&mut p.out);
        // The last request handled is told; the one still arriving was not, and may be sent again.
        let frames = p.frames();
        assert_eq!(frames, [(GOAWAY, 0, 0, [3u32.to_be_bytes(), NO_ERROR.to_be_bytes()].concat())]);
        assert!(!p.c.over());
        // No new request is taken, and the response being sent is finished.
        p.request(7, &get("/"));
        assert_eq!(p.seen.len(), 2);
        p.send(&frame(WINDOW_UPDATE, 0, 0, &1_000_000u32.to_be_bytes()));
        p.send(&frame(WINDOW_UPDATE, 0, 3, &1_000_000u32.to_be_bytes()));
        let frames = p.frames();
        assert_eq!(frames.last().unwrap().1, END_STREAM);
        assert!(p.c.over());
        // Nothing open: the connection is over at once. Said once.
        let mut p = Peer::new();
        p.c.shutdown(&mut p.out);
        p.c.shutdown(&mut p.out);
        assert_eq!(p.frames().len(), 1);
        assert!(p.c.over());
        // A client that says it leaves: the connection ends when its streams have.
        let mut p = Peer::new();
        p.send(&frame(GOAWAY, 0, 0, &[0; 8]));
        assert!(p.c.over());
    }

    #[test]
    fn requests_that_do_not_arrive_are_given_up() {
        let mut p = Peer::new();
        let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]);
        p.send(&frame(HEADERS, END_HEADERS, 1, &post));
        p.send(&frame(DATA, 0, 1, b"abc"));
        p.request(3, &get("/big"));
        p.frames();
        p.c.expire(Instant::now(), &mut p.out);
        assert!(p.frames().is_empty());
        p.c.expire(Instant::now() + Duration::from_secs(31), &mut p.out);
        // The response that waits for a window is not a request that waits.
        p.reset_of(1, CANCEL);
        assert_eq!(p.c.open(), 1);
    }
}
