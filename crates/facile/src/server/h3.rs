//! HTTP/3 (RFC 9114) on a QUIC connection, and QPACK (RFC 9204), how it
//! writes header fields.
//!
//! QUIC itself (packets, encryption, loss, the windows of streams) is
//! quinn-proto's work, a state machine without a runtime that the worker's
//! event loop drives ([`super::quic`]). Here are the streams of HTTP/3:
//! the control stream and its settings, and one stream per request. Each
//! request becomes the same [`Request`] as in HTTP/1.1 and is answered by
//! the service the same way.
//!
//! QPACK is used without its dynamic table (our settings say so, which is
//! also what a client must assume before it reads them): fields are named
//! in the static table or written out, so a header block never waits for
//! another stream.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use quinn_proto::{Connection as Quic, Dir, ReadError, StreamId, VarInt, WriteError};
use rustc_hash::FxHashMap;

use super::h2::{response_fields, Fate, Handle, Limits, Reading};
use super::hpack::{integer, write_integer, write_text, Bad};
use super::huffman;
use super::{Fill, Tail, TAIL_CHUNK};
use crate::http::Request;

pub const NO_ERROR: u32 = 0x100;
pub const GENERAL_PROTOCOL_ERROR: u32 = 0x101;
pub const STREAM_CREATION_ERROR: u32 = 0x103;
pub const CLOSED_CRITICAL_STREAM: u32 = 0x104;
pub const FRAME_UNEXPECTED: u32 = 0x105;
pub const FRAME_ERROR: u32 = 0x106;
pub const EXCESSIVE_LOAD: u32 = 0x107;
pub const MISSING_SETTINGS: u32 = 0x10a;
pub const REQUEST_REJECTED: u32 = 0x10b;
pub const REQUEST_CANCELLED: u32 = 0x10c;
pub const REQUEST_INCOMPLETE: u32 = 0x10d;
pub const MESSAGE_ERROR: u32 = 0x10e;
pub const QPACK_DECOMPRESSION_FAILED: u32 = 0x200;

const DATA: u64 = 0;
const HEADERS: u64 = 1;
const SETTINGS: u64 = 4;
const GOAWAY: u64 = 7;

/// The streams a client may have open at once.
pub const MAX_STREAMS: u32 = 100;
/// Requests wait while this much of the responses waits to leave.
const HIGH: usize = 4 << 20;
/// What a client gives up or gets refused is counted over this long; past
/// this many, the connection ends (see [`super::h2`]).
const ABUSE_WINDOW: Duration = Duration::from_secs(10);
const ABUSE_LIMIT: u32 = 200;

/// The table of QPACK that every connection knows (RFC 9204, appendix A).
#[rustfmt::skip]
pub const STATIC: [(&str, &str); 99] = [
    (":authority", ""),
    (":path", "/"),
    ("age", "0"),
    ("content-disposition", ""),
    ("content-length", "0"),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("referer", ""),
    ("set-cookie", ""),
    (":method", "CONNECT"),
    (":method", "DELETE"),
    (":method", "GET"),
    (":method", "HEAD"),
    (":method", "OPTIONS"),
    (":method", "POST"),
    (":method", "PUT"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "103"),
    (":status", "200"),
    (":status", "304"),
    (":status", "404"),
    (":status", "503"),
    ("accept", "*/*"),
    ("accept", "application/dns-message"),
    ("accept-encoding", "gzip, deflate, br"),
    ("accept-ranges", "bytes"),
    ("access-control-allow-headers", "cache-control"),
    ("access-control-allow-headers", "content-type"),
    ("access-control-allow-origin", "*"),
    ("cache-control", "max-age=0"),
    ("cache-control", "max-age=2592000"),
    ("cache-control", "max-age=604800"),
    ("cache-control", "no-cache"),
    ("cache-control", "no-store"),
    ("cache-control", "public, max-age=31536000"),
    ("content-encoding", "br"),
    ("content-encoding", "gzip"),
    ("content-type", "application/dns-message"),
    ("content-type", "application/javascript"),
    ("content-type", "application/json"),
    ("content-type", "application/x-www-form-urlencoded"),
    ("content-type", "image/gif"),
    ("content-type", "image/jpeg"),
    ("content-type", "image/png"),
    ("content-type", "text/css"),
    ("content-type", "text/html; charset=utf-8"),
    ("content-type", "text/plain"),
    ("content-type", "text/plain;charset=utf-8"),
    ("range", "bytes=0-"),
    ("strict-transport-security", "max-age=31536000"),
    ("strict-transport-security", "max-age=31536000; includesubdomains"),
    ("strict-transport-security", "max-age=31536000; includesubdomains; preload"),
    ("vary", "accept-encoding"),
    ("vary", "origin"),
    ("x-content-type-options", "nosniff"),
    ("x-xss-protection", "1; mode=block"),
    (":status", "100"),
    (":status", "204"),
    (":status", "206"),
    (":status", "302"),
    (":status", "400"),
    (":status", "403"),
    (":status", "421"),
    (":status", "425"),
    (":status", "500"),
    ("accept-language", ""),
    ("access-control-allow-credentials", "FALSE"),
    ("access-control-allow-credentials", "TRUE"),
    ("access-control-allow-headers", "*"),
    ("access-control-allow-methods", "get"),
    ("access-control-allow-methods", "get, post, options"),
    ("access-control-allow-methods", "options"),
    ("access-control-expose-headers", "content-length"),
    ("access-control-request-headers", "content-type"),
    ("access-control-request-method", "get"),
    ("access-control-request-method", "post"),
    ("alt-svc", "clear"),
    ("authorization", ""),
    ("content-security-policy", "script-src 'none'; object-src 'none'; base-uri 'none'"),
    ("early-data", "1"),
    ("expect-ct", ""),
    ("forwarded", ""),
    ("if-range", ""),
    ("origin", ""),
    ("purpose", "prefetch"),
    ("server", ""),
    ("timing-allow-origin", "*"),
    ("upgrade-insecure-requests", "1"),
    ("user-agent", ""),
    ("x-forwarded-for", ""),
    ("x-frame-options", "deny"),
    ("x-frame-options", "sameorigin"),
];

type Text = &'static [u8];
type Places = (FxHashMap<(Text, Text), usize>, FxHashMap<Text, usize>);

/// Where each field of the static table is, and the first field of each name.
fn places() -> &'static Places {
    static PLACES: OnceLock<Places> = OnceLock::new();
    PLACES.get_or_init(|| {
        let (mut fields, mut names) = (FxHashMap::default(), FxHashMap::default());
        for (i, (name, value)) in STATIC.iter().enumerate() {
            fields.entry((name.as_bytes(), value.as_bytes())).or_insert(i);
            names.entry(name.as_bytes()).or_insert(i);
        }
        (fields, names)
    })
}

/// Reads an integer of QUIC (1, 2, 4 or 8 bytes). `None` when it has not all arrived.
pub fn varint(buf: &[u8], at: &mut usize) -> Option<u64> {
    let first = *buf.get(*at)?;
    let len = 1usize << (first >> 6);
    let bytes = buf.get(*at..*at + len)?;
    let mut value = (first & 0x3f) as u64;
    for b in &bytes[1..] {
        value = value << 8 | *b as u64;
    }
    *at += len;
    Some(value)
}

pub fn write_varint(value: u64, out: &mut Vec<u8>) {
    if value < 1 << 6 {
        out.push(value as u8);
    } else if value < 1 << 14 {
        out.extend_from_slice(&(value as u16 | 0x4000).to_be_bytes());
    } else if value < 1 << 30 {
        out.extend_from_slice(&(value as u32 | 0x8000_0000).to_be_bytes());
    } else {
        out.extend_from_slice(&(value | 0xc000_0000_0000_0000).to_be_bytes());
    }
}

/// Reads a text of a field section: `huffman` says how it is written.
fn text<'a>(block: &'a [u8], at: &mut usize, len: usize, coded: bool, into: &'a mut Vec<u8>) -> Result<&'a [u8], Bad> {
    let end = at.checked_add(len).filter(|e| *e <= block.len()).ok_or(Bad)?;
    let start = std::mem::replace(at, end);
    if !coded {
        return Ok(&block[start..end]);
    }
    into.clear();
    if !huffman::decode(&block[start..end], into) {
        return Err(Bad);
    }
    Ok(&into[..])
}

/// Gives each field of a field section to `field`. Only the static table
/// may be named: we keep no other.
pub fn decode_fields(block: &[u8], field: &mut dyn FnMut(&[u8], &[u8])) -> Result<(), Bad> {
    let mut at = 0;
    // The fields the section needs from the dynamic table: none, since there is none.
    if integer(block, &mut at, 8)? != 0 {
        return Err(Bad);
    }
    integer(block, &mut at, 7)?;
    let (mut name_buf, mut value_buf) = (Vec::new(), Vec::new());
    while at < block.len() {
        let first = block[at];
        if first & 0x80 != 0 {
            // A field of the static table.
            if first & 0x40 == 0 {
                return Err(Bad);
            }
            let (name, value) = STATIC.get(integer(block, &mut at, 6)?).ok_or(Bad)?;
            field(name.as_bytes(), value.as_bytes());
        } else if first & 0x40 != 0 {
            // A value written out, for a name of the static table.
            if first & 0x10 == 0 {
                return Err(Bad);
            }
            let (name, _) = STATIC.get(integer(block, &mut at, 4)?).ok_or(Bad)?;
            let coded = *block.get(at).ok_or(Bad)? & 0x80 != 0;
            let len = integer(block, &mut at, 7)?;
            let value = text(block, &mut at, len, coded, &mut value_buf)?;
            field(name.as_bytes(), value);
        } else if first & 0x20 != 0 {
            // A name and a value written out.
            let coded = first & 0x08 != 0;
            let len = integer(block, &mut at, 3)?;
            let name = text(block, &mut at, len, coded, &mut name_buf)?;
            let coded = *block.get(at).ok_or(Bad)? & 0x80 != 0;
            let len = integer(block, &mut at, 7)?;
            let value = text(block, &mut at, len, coded, &mut value_buf)?;
            field(name, value);
        } else {
            // A field named after the section's own additions to a table we do not keep.
            return Err(Bad);
        }
    }
    Ok(())
}

/// Starts a field section with the status of a response.
pub fn encode_status(status: u16, out: &mut Vec<u8>) {
    // No field of a dynamic table is needed.
    out.extend_from_slice(&[0, 0]);
    let s = status.clamp(100, 999);
    let digits = [b'0' + (s / 100) as u8, b'0' + (s / 10 % 10) as u8, b'0' + (s % 10) as u8];
    encode_field(b":status", &digits, out);
}

/// Adds a field to a section. The name is in lower case.
pub fn encode_field(name: &[u8], value: &[u8], out: &mut Vec<u8>) {
    let (fields, names) = places();
    if let Some(i) = fields.get(&(name, value)) {
        return write_integer(*i, 6, 0xc0, out);
    }
    // A cookie is marked as never to be kept in a table, here or by a proxy on the way.
    let never = if name == b"set-cookie" { 0x20 } else { 0 };
    match names.get(name) {
        Some(i) => write_integer(*i, 4, 0x50 | never, out),
        None => {
            let short = huffman::encoded_len(name);
            if short < name.len() {
                write_integer(short, 3, 0x28 | never >> 1, out);
                huffman::encode(name, out);
            } else {
                write_integer(name.len(), 3, 0x20 | never >> 1, out);
                out.extend_from_slice(name);
            }
        }
    }
    write_text(value, out);
}

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    /// Its header block is arriving.
    Head,
    /// Its body is arriving.
    Body,
    /// Its trailers came: nothing but the end may follow.
    Trailers,
    /// Arrived whole: handled once fewer responses wait.
    Ready,
    /// Answered: the rest of the response leaves as the client's windows open.
    Sending,
}

/// A request stream.
struct Stream {
    id: StreamId,
    phase: Phase,
    /// What arrived and is not read yet (a frame that is not whole).
    buf: Vec<u8>,
    req: Option<Box<Request>>,
    expected: Option<usize>,
    /// What is left to arrive of the `DATA` frame being read, and of a frame that is skipped.
    data_left: u64,
    skip_left: u64,
    started: Instant,
    /// The response, and how much of it QUIC took.
    out: Vec<u8>,
    sent: usize,
    /// The rest of its body, read as QUIC takes what was read (a large file).
    tail: Option<Box<Tail>>,
}

/// A stream the client opened towards us.
struct Uni {
    id: StreamId,
    /// Its kind is known: the control stream, or one whose bytes are dropped.
    control: Option<bool>,
    buf: Vec<u8>,
}

/// How a read of a stream ended.
enum Read {
    /// More may come.
    Blocked,
    Finished,
    Reset,
}

/// Reads all that arrived on a stream at the end of `into`.
fn read(quic: &mut Quic, id: StreamId, into: &mut Vec<u8>) -> Read {
    let mut recv = quic.recv_stream(id);
    let Ok(mut chunks) = recv.read(true) else { return Read::Reset };
    let end = loop {
        match chunks.next(usize::MAX) {
            Ok(Some(chunk)) => into.extend_from_slice(&chunk.bytes),
            Ok(None) => break Read::Finished,
            Err(ReadError::Blocked) => break Read::Blocked,
            Err(ReadError::Reset(_)) => break Read::Reset,
        }
    };
    let _ = chunks.finalize();
    end
}

/// An HTTP/3 connection, as the server sees it.
pub struct Connection {
    limits: Limits,
    /// Our control stream.
    control: Option<StreamId>,
    /// The client's control stream was opened, and its settings read.
    peer_control: bool,
    settled: bool,
    uni: Vec<Uni>,
    streams: Vec<Stream>,
    /// The streams whose response QUIC took whole, until the client has it all.
    leaving_streams: Vec<StreamId>,
    /// The bytes of the bodies arriving, and of the responses waiting; how many requests wait for room.
    held: usize,
    queued: usize,
    ready: usize,
    /// The stream after the last one whose request was handled.
    handled: u64,
    abuse: u32,
    abuse_since: Instant,
    /// The client was told no new request is taken (the server stops).
    leaving: bool,
    /// The connection was closed from here.
    over: bool,
    worked: bool,
    scratch: Vec<u8>,
    block: Vec<u8>,
}

impl Connection {
    pub fn new(limits: Limits) -> Connection {
        Connection {
            limits,
            control: None,
            peer_control: false,
            settled: false,
            uni: Vec::new(),
            streams: Vec::new(),
            leaving_streams: Vec::new(),
            held: 0,
            queued: 0,
            ready: 0,
            handled: 0,
            abuse: 0,
            abuse_since: Instant::now(),
            leaving: false,
            over: false,
            worked: false,
            scratch: Vec::new(),
            block: Vec::new(),
        }
    }

    /// Whether a request was handled since the last call.
    pub fn worked(&mut self) -> bool {
        std::mem::take(&mut self.worked)
    }

    /// How many request streams are open.
    pub fn open(&self) -> usize {
        self.streams.len()
    }

    /// The handshake ended: our control stream and its settings, and the
    /// two streams QPACK asks for (nothing travels on them without a dynamic table).
    pub fn start(&mut self, quic: &mut Quic) {
        if self.control.is_some() {
            return;
        }
        let mut settings = Vec::new();
        // The largest list of header fields we take.
        write_varint(6, &mut settings);
        write_varint(self.limits.max_head as u64, &mut settings);
        let mut first = vec![0];
        write_varint(SETTINGS, &mut first);
        write_varint(settings.len() as u64, &mut first);
        first.extend_from_slice(&settings);
        for (i, bytes) in [&first[..], &[2u8][..], &[3u8][..]].into_iter().enumerate() {
            let Some(id) = quic.streams().open(Dir::Uni) else { return self.fail(quic, GENERAL_PROTOCOL_ERROR) };
            let _ = quic.send_stream(id).write(bytes);
            if i == 0 {
                self.control = Some(id);
            }
        }
    }

    /// A connection error: the client is told why, and the connection ends.
    fn fail(&mut self, quic: &mut Quic, code: u32) {
        if !std::mem::replace(&mut self.over, true) {
            quic.close(Instant::now(), VarInt::from_u32(code), Default::default());
            self.streams.clear();
            self.uni.clear();
        }
    }

    /// Counts what a client gives up or gets refused.
    fn strike(&mut self, quic: &mut Quic) {
        let now = Instant::now();
        if now.duration_since(self.abuse_since) > ABUSE_WINDOW {
            self.abuse_since = now;
            self.abuse = 0;
        }
        self.abuse += 1;
        if self.abuse > ABUSE_LIMIT {
            self.fail(quic, EXCESSIVE_LOAD);
        }
    }

    /// The client opened streams: those of requests, and its own towards us.
    pub fn opened(&mut self, quic: &mut Quic, dir: Dir, req: &mut Request, handle: &mut Handle<'_>) {
        while let Some(id) = quic.streams().accept(dir) {
            if self.over {
                continue;
            }
            match dir {
                Dir::Bi => {
                    if self.leaving {
                        // Told by the `GOAWAY`: not taken.
                        let _ = quic.recv_stream(id).stop(VarInt::from_u32(REQUEST_REJECTED));
                        let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_REJECTED));
                        continue;
                    }
                    self.streams.push(Stream {
                        id,
                        phase: Phase::Head,
                        buf: Vec::new(),
                        req: None,
                        expected: None,
                        data_left: 0,
                        skip_left: 0,
                        started: Instant::now(),
                        out: Vec::new(),
                        sent: 0,
                        tail: None,
                    });
                }
                Dir::Uni => self.uni.push(Uni { id, control: None, buf: Vec::new() }),
            }
            // What came with the opening of the stream.
            self.readable(quic, id, req, handle);
        }
    }

    /// Bytes arrived on a stream.
    pub fn readable(&mut self, quic: &mut Quic, id: StreamId, req: &mut Request, handle: &mut Handle<'_>) {
        if self.over {
            return;
        }
        if id.dir() == Dir::Uni {
            return self.readable_uni(quic, id);
        }
        let Some(i) = self.streams.iter().position(|s| s.id == id) else { return };
        if !matches!(self.streams[i].phase, Phase::Head | Phase::Body | Phase::Trailers) {
            return;
        }
        let mut buf = std::mem::take(&mut self.streams[i].buf);
        let end = read(quic, id, &mut buf);
        if matches!(end, Read::Reset) {
            // The client gave the request up.
            self.forget(i);
            let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_CANCELLED));
            return self.strike(quic);
        }
        let parsed = self.frames(quic, i, &mut buf, req);
        let Some(i) = self.streams.iter().position(|s| s.id == id) else { return };
        self.streams[i].buf = buf;
        match parsed {
            Parsed::Gone => {}
            Parsed::More if matches!(end, Read::Blocked) => {}
            // The stream ended inside a frame, or before its header block.
            Parsed::More => {
                let headless = self.streams[i].phase == Phase::Head && self.streams[i].buf.is_empty();
                self.forget(i);
                let code = if headless { REQUEST_INCOMPLETE } else { FRAME_ERROR };
                let _ = quic.send_stream(id).reset(VarInt::from_u32(code));
                self.strike(quic);
            }
            Parsed::TooLarge => self.too_large(quic, i, handle),
            Parsed::Whole if matches!(end, Read::Finished) => self.finish(quic, i, handle),
            Parsed::Whole => {}
        }
        self.shed(quic);
    }

    /// Reads the whole frames of a request stream from `buf`.
    fn frames(&mut self, quic: &mut Quic, i: usize, buf: &mut Vec<u8>, req: &mut Request) -> Parsed {
        let id = self.streams[i].id;
        let max_body = self.limits.max_body;
        let mut at = 0;
        let parsed = loop {
            let s = &mut self.streams[i];
            let left = buf.len() - at;
            if s.data_left > 0 {
                let n = (s.data_left.min(left as u64)) as usize;
                let Some(r) = s.req.as_mut() else { break Parsed::Gone };
                if r.body.len() + n > max_body {
                    break Parsed::TooLarge;
                }
                r.body.extend_from_slice(&buf[at..at + n]);
                s.data_left -= n as u64;
                self.held += n;
                at += n;
                if s.data_left > 0 {
                    break Parsed::More;
                }
                continue;
            }
            if s.skip_left > 0 {
                let n = (s.skip_left.min(left as u64)) as usize;
                s.skip_left -= n as u64;
                at += n;
                if s.skip_left > 0 {
                    break Parsed::More;
                }
                continue;
            }
            if left == 0 {
                break Parsed::Whole;
            }
            let mut head = at;
            let (Some(kind), Some(len)) = (varint(buf, &mut head), varint(buf, &mut head)) else { break Parsed::More };
            match kind {
                DATA if s.phase == Phase::Body => {
                    s.data_left = len;
                    at = head;
                }
                HEADERS if s.phase == Phase::Head => {
                    // QPACK without a table cannot make a block much smaller than its fields.
                    if len as usize > self.limits.max_head {
                        self.refuse(quic, i, 431);
                        break Parsed::Gone;
                    }
                    let Some(block) = buf.get(head..head + len as usize) else { break Parsed::More };
                    at = head + len as usize;
                    req.head.clear();
                    req.headers.clear();
                    req.body.clear();
                    // HTTP/3 is only spoken over QUIC, which is always encrypted.
                    req.http10 = false;
                    req.keep_alive = true;
                    req.secure = true;
                    let mut reading = Reading::new(req, self.limits.max_head);
                    if decode_fields(block, &mut |name, value| reading.field(name, value)).is_err() {
                        self.fail(quic, QPACK_DECOMPRESSION_FAILED);
                        break Parsed::Gone;
                    }
                    let (fate, length, _) = reading.end();
                    match fate {
                        Fate::Fine => {}
                        Fate::Malformed => {
                            self.forget(i);
                            let _ = quic.recv_stream(id).stop(VarInt::from_u32(MESSAGE_ERROR));
                            let _ = quic.send_stream(id).reset(VarInt::from_u32(MESSAGE_ERROR));
                            self.strike(quic);
                            break Parsed::Gone;
                        }
                        Fate::TooLarge => {
                            self.refuse(quic, i, 431);
                            break Parsed::Gone;
                        }
                    }
                    if length.is_some_and(|n| n > max_body) {
                        self.streams[i].req = Some(Box::new(req.clone()));
                        break Parsed::TooLarge;
                    }
                    let s = &mut self.streams[i];
                    s.req = Some(Box::new(req.clone()));
                    s.expected = length;
                    s.phase = Phase::Body;
                }
                // Trailers: read past, they end the body.
                HEADERS if s.phase == Phase::Body => {
                    if len as usize > self.limits.max_head {
                        self.refuse(quic, i, 431);
                        break Parsed::Gone;
                    }
                    s.skip_left = len;
                    s.phase = Phase::Trailers;
                    at = head;
                }
                // Frames of the control stream, of HTTP/2, or out of order.
                DATA | HEADERS | 2..=9 | 13 => {
                    self.fail(quic, FRAME_UNEXPECTED);
                    break Parsed::Gone;
                }
                // What we do not know is left aside.
                _ => {
                    s.skip_left = len;
                    at = head;
                }
            }
        };
        buf.drain(..at.min(buf.len()));
        parsed
    }

    /// Answers a request the engine refuses itself, and reads no more of it.
    fn refuse(&mut self, quic: &mut Quic, i: usize, status: u16) {
        let id = self.streams[i].id;
        self.forget(i);
        let mut block = std::mem::take(&mut self.block);
        block.clear();
        encode_status(status, &mut block);
        encode_field(b"content-length", b"0", &mut block);
        let mut frame = Vec::with_capacity(block.len() + 4);
        write_varint(HEADERS, &mut frame);
        write_varint(block.len() as u64, &mut frame);
        frame.extend_from_slice(&block);
        self.block = block;
        let _ = quic.send_stream(id).write(&frame);
        let _ = quic.send_stream(id).finish();
        let _ = quic.recv_stream(id).stop(VarInt::from_u32(NO_ERROR));
        self.strike(quic);
    }

    /// Forgets a stream whose request was not handled, or whose response is dropped.
    fn forget(&mut self, i: usize) {
        let s = self.streams.remove(i);
        match s.phase {
            Phase::Sending => self.queued -= s.out.len() - s.sent,
            phase => {
                if phase == Phase::Ready {
                    self.ready = self.ready.saturating_sub(1);
                }
                self.held -= s.req.as_ref().map_or(0, |r| r.body.len()).min(self.held);
            }
        }
    }

    /// The bodies arriving are more than a connection keeps: the oldest
    /// goes on, the others may be sent again.
    fn shed(&mut self, quic: &mut Quic) {
        let budget = self.limits.max_body.saturating_add(1 << 20);
        if self.held <= budget {
            return;
        }
        let mut kept = false;
        let mut i = 0;
        while i < self.streams.len() {
            let s = &self.streams[i];
            if matches!(s.phase, Phase::Head | Phase::Body | Phase::Trailers) && std::mem::replace(&mut kept, true) {
                let id = s.id;
                self.forget(i);
                let _ = quic.recv_stream(id).stop(VarInt::from_u32(REQUEST_REJECTED));
                let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_REJECTED));
            } else {
                i += 1;
            }
        }
    }

    /// The client ended a request: handled now, or once fewer responses wait.
    fn finish(&mut self, quic: &mut Quic, i: usize, handle: &mut Handle<'_>) {
        let s = &self.streams[i];
        let id = s.id;
        let got = s.req.as_ref().map(|r| r.body.len());
        // A body that is not as long as it said is how requests are smuggled.
        if got.is_none() || s.expected.is_some_and(|n| Some(n) != got) {
            self.forget(i);
            let _ = quic.send_stream(id).reset(VarInt::from_u32(MESSAGE_ERROR));
            return self.strike(quic);
        }
        if self.ready > 0 || self.queued >= HIGH {
            self.streams[i].phase = Phase::Ready;
            self.ready += 1;
            return;
        }
        self.serve(quic, i, handle);
    }

    /// `413`: the body of the request is larger than the limit. The service
    /// may answer it (`on_error`, asked through `req.refused`); otherwise the
    /// engine's own answer. The rest of the body is not read.
    fn too_large(&mut self, quic: &mut Quic, i: usize, handle: &mut Handle<'_>) {
        let Some(mut req) = self.streams[i].req.take() else { return self.refuse(quic, i, 413) };
        self.held -= req.body.len().min(self.held);
        req.body.clear();
        req.refused = 413;
        let mut response = std::mem::take(&mut self.scratch);
        response.clear();
        let _ = handle(&req, &mut response);
        if response.is_empty() {
            self.scratch = response;
            return self.refuse(quic, i, 413);
        }
        let id = self.streams[i].id;
        let _ = quic.recv_stream(id).stop(VarInt::from_u32(NO_ERROR));
        self.strike(quic);
        if let Some(i) = self.streams.iter().position(|s| s.id == id) {
            self.write(quic, i, response, None);
        }
    }

    /// Gives a whole request to the service and writes its response.
    fn serve(&mut self, quic: &mut Quic, i: usize, handle: &mut Handle<'_>) {
        let Some(req) = self.streams[i].req.take() else { return };
        self.held -= req.body.len().min(self.held);
        let mut response = std::mem::take(&mut self.scratch);
        response.clear();
        let tail = handle(&req, &mut response).map(Box::new);
        self.write(quic, i, response, tail);
    }

    /// Writes the response of the service to the stream `i`.
    fn write(&mut self, quic: &mut Quic, i: usize, mut response: Vec<u8>, tail: Option<Box<Tail>>) {
        let id = self.streams[i].id;
        self.worked = true;
        self.handled = self.handled.max(id.index() * 4 + 4);
        let mut block = std::mem::take(&mut self.block);
        block.clear();
        let mut first = true;
        let body = response_fields(&response, &mut |status, name, value| {
            if std::mem::take(&mut first) {
                encode_status(status, &mut block);
            }
            if !name.is_empty() {
                encode_field(name, value, &mut block);
            }
        });
        let s = &mut self.streams[i];
        s.out.clear();
        s.sent = 0;
        s.tail = tail;
        match body {
            Some(body) => {
                write_varint(HEADERS, &mut s.out);
                write_varint(block.len() as u64, &mut s.out);
                s.out.extend_from_slice(&block);
                if !body.is_empty() {
                    write_varint(DATA, &mut s.out);
                    write_varint(body.len() as u64, &mut s.out);
                    s.out.extend_from_slice(body);
                }
                s.phase = Phase::Sending;
                self.queued += s.out.len();
            }
            None => {
                let _ = quic.send_stream(id).reset(VarInt::from_u32(0x102));
            }
        }
        let failed = body.is_none();
        self.block = block;
        if response.capacity() > 1 << 20 {
            response = Vec::new();
        }
        self.scratch = response;
        if failed {
            self.streams.remove(i);
            return;
        }
        self.send(quic, i);
    }

    /// Gives QUIC as much of a response as it takes. The stream is over
    /// when all of it was taken.
    fn send(&mut self, quic: &mut Quic, i: usize) {
        let s = &mut self.streams[i];
        let mut gone = false;
        loop {
            while s.sent < s.out.len() {
                match quic.send_stream(s.id).write(&s.out[s.sent..]) {
                    Ok(n) => {
                        s.sent += n;
                        self.queued -= n;
                    }
                    Err(WriteError::Blocked) => return,
                    // The client no longer wants it.
                    Err(_) => {
                        gone = true;
                        break;
                    }
                }
            }
            // QUIC took all that was read: the next piece of the tail, as a `DATA` frame.
            let Some(tail) = s.tail.as_mut().filter(|_| !gone) else { break };
            let mut piece = std::mem::take(&mut self.block);
            piece.clear();
            let filled = tail.fill(&mut piece, TAIL_CHUNK);
            s.out.clear();
            s.sent = 0;
            match filled {
                Fill::More => {
                    write_varint(DATA, &mut s.out);
                    write_varint(piece.len() as u64, &mut s.out);
                    s.out.extend_from_slice(&piece);
                    self.queued += s.out.len();
                }
                // More later: the feed wakes the worker, and [`Connection::feeds`] comes back here.
                Fill::Wait => {
                    self.block = piece;
                    return;
                }
                Fill::End => s.tail = None,
                Fill::Broken => {
                    s.tail = None;
                    let _ = quic.send_stream(s.id).reset(VarInt::from_u32(0x102));
                    gone = true;
                }
            }
            if piece.capacity() > 1 << 20 {
                piece = Vec::new();
            }
            self.block = piece;
        }
        if !gone && quic.send_stream(s.id).finish().is_ok() {
            // QUIC has it all; the client, not yet.
            self.leaving_streams.push(s.id);
        }
        self.queued -= s.out.len() - s.sent;
        self.streams.remove(i);
    }

    /// The streams whose body is produced over time take what their feeds were given.
    pub fn feeds(&mut self, quic: &mut Quic) {
        let ids: Vec<StreamId> = self.streams.iter().filter(|s| s.phase == Phase::Sending && s.tail.is_some()).map(|s| s.id).collect();
        for id in ids {
            if let Some(i) = self.streams.iter().position(|s| s.id == id) {
                self.send(quic, i);
            }
        }
    }

    /// Once a second: the feeds of its streams that stayed silent get their keep-alive comment.
    pub fn tick(&mut self, now: Instant) {
        for s in &self.streams {
            if let Some(feed) = s.tail.as_ref().and_then(|t| t.as_feed()) {
                feed.tick(now);
            }
        }
    }

    /// A stream can take more of its response.
    pub fn writable(&mut self, quic: &mut Quic, id: StreamId) {
        if let Some(i) = self.streams.iter().position(|s| s.id == id && s.phase == Phase::Sending) {
            self.send(quic, i);
        }
    }

    /// The client has the whole response of a stream.
    pub fn finished(&mut self, id: StreamId) {
        self.leaving_streams.retain(|s| *s != id);
    }

    /// The client no longer reads a response.
    pub fn stopped(&mut self, quic: &mut Quic, id: StreamId) {
        self.leaving_streams.retain(|s| *s != id);
        if let Some(i) = self.streams.iter().position(|s| s.id == id) {
            self.forget(i);
            let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_CANCELLED));
            let _ = quic.recv_stream(id).stop(VarInt::from_u32(REQUEST_CANCELLED));
            self.strike(quic);
        }
    }

    /// Handles the requests that waited for room.
    pub fn pump(&mut self, quic: &mut Quic, handle: &mut Handle<'_>) {
        while self.ready > 0 && self.queued < HIGH && !self.over {
            let Some(i) = self.streams.iter().position(|s| s.phase == Phase::Ready) else {
                self.ready = 0;
                break;
            };
            self.ready -= 1;
            self.serve(quic, i, handle);
        }
        if self.leaving && self.streams.is_empty() && self.leaving_streams.is_empty() && !self.over {
            self.over = true;
            quic.close(Instant::now(), VarInt::from_u32(NO_ERROR), Default::default());
        }
    }

    /// A stream the client opened towards us: its control stream, those of
    /// QPACK (nothing we need is said on them), or one we do not know.
    fn readable_uni(&mut self, quic: &mut Quic, id: StreamId) {
        let Some(i) = self.uni.iter().position(|u| u.id == id) else { return };
        let mut buf = std::mem::take(&mut self.uni[i].buf);
        let end = read(quic, id, &mut buf);
        let mut at = 0;
        if self.uni[i].control.is_none() {
            let Some(kind) = varint(&buf, &mut at) else {
                self.uni[i].buf = buf;
                return;
            };
            match kind {
                0 => {
                    if std::mem::replace(&mut self.peer_control, true) {
                        return self.fail(quic, STREAM_CREATION_ERROR);
                    }
                    self.uni[i].control = Some(true);
                }
                // The streams of QPACK: without a dynamic table, what they say changes nothing.
                2 | 3 => self.uni[i].control = Some(false),
                // A server is never pushed to; the rest is unknown.
                _ => {
                    let _ = quic.recv_stream(id).stop(VarInt::from_u32(STREAM_CREATION_ERROR));
                    self.uni.remove(i);
                    return;
                }
            }
        }
        if self.uni[i].control == Some(false) {
            // Read and dropped.
            if !matches!(end, Read::Blocked) {
                return self.fail(quic, CLOSED_CRITICAL_STREAM);
            }
            return;
        }
        // The control stream: settings first, then frames we have no use for.
        loop {
            let mut head = at;
            let (Some(kind), Some(len)) = (varint(&buf, &mut head), varint(&buf, &mut head)) else { break };
            if len > 4096 {
                return self.fail(quic, EXCESSIVE_LOAD);
            }
            if buf.len() - head < len as usize {
                break;
            }
            match (kind, self.settled) {
                (SETTINGS, false) => self.settled = true,
                (_, false) => return self.fail(quic, MISSING_SETTINGS),
                (SETTINGS | DATA | HEADERS, true) | (2 | 5 | 6 | 8 | 9, true) => return self.fail(quic, FRAME_UNEXPECTED),
                _ => {}
            }
            at = head + len as usize;
        }
        buf.drain(..at);
        if !matches!(end, Read::Blocked) {
            return self.fail(quic, CLOSED_CRITICAL_STREAM);
        }
        if let Some(u) = self.uni.get_mut(i) {
            u.buf = buf;
        }
    }

    /// The server stops: the client is told which requests were handled,
    /// those still arriving are refused, the responses being sent are finished.
    pub fn shutdown(&mut self, quic: &mut Quic) {
        if self.leaving || self.over {
            return;
        }
        self.leaving = true;
        for s in &self.streams {
            if let Some(feed) = s.tail.as_ref().and_then(|t| t.as_feed()) {
                feed.close();
            }
        }
        if let Some(control) = self.control {
            let mut frame = Vec::new();
            write_varint(GOAWAY, &mut frame);
            let mut id = Vec::new();
            write_varint(self.handled, &mut id);
            write_varint(id.len() as u64, &mut frame);
            frame.extend_from_slice(&id);
            let _ = quic.send_stream(control).write(&frame);
        }
        let mut i = 0;
        while i < self.streams.len() {
            if self.streams[i].phase == Phase::Sending {
                i += 1;
                continue;
            }
            let id = self.streams[i].id;
            self.forget(i);
            let _ = quic.recv_stream(id).stop(VarInt::from_u32(REQUEST_REJECTED));
            let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_REJECTED));
        }
        self.ready = 0;
        if self.streams.is_empty() && self.leaving_streams.is_empty() {
            self.over = true;
            quic.close(Instant::now(), VarInt::from_u32(NO_ERROR), Default::default());
        }
    }

    /// The requests that did not arrive whole in time are given up.
    pub fn expire(&mut self, quic: &mut Quic, now: Instant) {
        let timeout = self.limits.read_timeout;
        let mut i = 0;
        while i < self.streams.len() {
            let s = &self.streams[i];
            if matches!(s.phase, Phase::Head | Phase::Body | Phase::Trailers) && now.duration_since(s.started) > timeout {
                let id = s.id;
                self.forget(i);
                let _ = quic.recv_stream(id).stop(VarInt::from_u32(REQUEST_CANCELLED));
                let _ = quic.send_stream(id).reset(VarInt::from_u32(REQUEST_CANCELLED));
            } else {
                i += 1;
            }
        }
    }
}

/// What reading the frames of a request stream gave.
enum Parsed {
    /// Every frame that arrived is whole.
    Whole,
    /// A frame has not all arrived.
    More,
    /// The stream is over (refused, or the connection ended).
    Gone,
    /// The body is larger than the limit: refused, with what the service answers.
    TooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(block: &[u8]) -> Result<Vec<(String, String)>, Bad> {
        let mut out = Vec::new();
        decode_fields(block, &mut |n, v| out.push((String::from_utf8_lossy(n).into_owned(), String::from_utf8_lossy(v).into_owned())))?;
        Ok(out)
    }

    #[test]
    fn integers_of_quic() {
        // RFC 9000, appendix A.1.
        for (bytes, value) in [
            (&[0xc2, 0x19, 0x7c, 0x5e, 0xff, 0x14, 0xe8, 0x8c][..], 151_288_809_941_952_652u64),
            (&[0x9d, 0x7f, 0x3e, 0x7d], 494_878_333),
            (&[0x7b, 0xbd], 15_293),
            (&[0x25], 37),
            (&[0x40, 0x25], 37),
        ] {
            assert_eq!(varint(bytes, &mut 0), Some(value));
            // Cut short: not yet known.
            assert_eq!(varint(&bytes[..bytes.len() - 1], &mut 0), None);
        }
        for value in [0, 1, 63, 64, 16383, 16384, (1 << 30) - 1, 1 << 30, (1 << 62) - 1] {
            let mut out = Vec::new();
            write_varint(value, &mut out);
            let mut at = 0;
            assert_eq!(varint(&out, &mut at), Some(value));
            assert_eq!(at, out.len());
        }
    }

    #[test]
    fn the_static_table_of_the_rfc() {
        assert_eq!(STATIC[0], (":authority", ""));
        assert_eq!(STATIC[17], (":method", "GET"));
        assert_eq!(STATIC[25], (":status", "200"));
        assert_eq!(STATIC[52], ("content-type", "text/html; charset=utf-8"));
        assert_eq!(STATIC[98], ("x-frame-options", "sameorigin"));
        // RFC 9204, appendix B.1: `:path: /index.html`, the name from the static table.
        assert_eq!(
            fields(&[0, 0, 0x51, 0x0b, 0x2f, 0x69, 0x6e, 0x64, 0x65, 0x78, 0x2e, 0x68, 0x74, 0x6d, 0x6c]).unwrap(),
            [(":path".to_string(), "/index.html".to_string())]
        );
    }

    #[test]
    fn field_sections_come_back_as_they_were_written() {
        let list = [
            ("content-type", "text/html; charset=utf-8"),
            ("content-type", "application/problem+json"),
            ("content-security-policy", "default-src 'self'"),
            ("set-cookie", "session=abc; HttpOnly"),
            ("x-custom", "Été"),
            ("x-frame-options", "sameorigin"),
            ("date", "Sat, 28 Nov 2026 10:00:00 GMT"),
            ("content-length", "12"),
            ("zz", ""),
        ];
        for status in [200u16, 204, 404, 418, 503] {
            let mut block = Vec::new();
            encode_status(status, &mut block);
            for (n, v) in list {
                encode_field(n.as_bytes(), v.as_bytes(), &mut block);
            }
            let mut expected: Vec<(String, String)> = list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            expected.insert(0, (":status".to_string(), status.to_string()));
            assert_eq!(fields(&block).unwrap(), expected);
        }
        // A status of the table is one byte after the two of the section.
        let mut block = Vec::new();
        encode_status(200, &mut block);
        assert_eq!(block, [0, 0, 0xc0 | 25]);
        // A cookie is marked as never to be kept in a table.
        let mut block = Vec::new();
        encode_field(b"set-cookie", b"a=1", &mut block);
        assert_eq!(block[0] & 0xf0, 0x70);
    }

    #[test]
    fn sections_that_cannot_be_read() {
        // Fields of a dynamic table (we keep none), in each form; a place the static table does not have;
        // a text longer than the section; a text that is not in the Huffman code; a section cut short.
        for bad in [
            &[1, 0, 0xc0][..],
            &[0, 0, 0x80],
            &[0, 0, 0x40, 1, b'a'],
            &[0, 0, 0x10],
            &[0, 0, 0x00, 1, b'a'],
            &[0, 0, 0xff, 0x7f],
            &[0, 0, 0x51, 5, b'a'],
            &[0, 0, 0x51, 0x81, 0xff],
            &[0],
            &[],
        ] {
            assert_eq!(fields(bad), Err(Bad), "{bad:?}");
        }
        assert!(fields(&[0, 0]).unwrap().is_empty());
    }
}
