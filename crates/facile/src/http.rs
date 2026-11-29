//! Requests and responses, as the engine reads and writes them.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

/// A request whose head was read: its bytes are copied once, and the method,
/// the target and the headers are positions in them (no allocation each).
#[derive(Default, Clone)]
pub struct Request {
    pub head: Vec<u8>,
    pub method: (u32, u32),
    pub target: (u32, u32),
    /// Where the path ends in the target (the query starts after a `?`).
    pub path_end: u32,
    pub headers: Vec<((u32, u32), (u32, u32))>,
    pub body: Vec<u8>,
    pub http10: bool,
    pub keep_alive: bool,
    /// The request came over HTTPS served by this server (not by a proxy in front of it).
    pub secure: bool,
    pub peer: Option<std::net::IpAddr>,
    /// Not 0 for a request the engine refuses by itself over HTTP/2 or
    /// HTTP/3 (`413`): the function that answers asks the service's
    /// [`refused`](crate::server::Service::refused) instead of `handle`.
    pub refused: u16,
}

impl Request {
    /// A header value: bytes that are not UTF-8 read as empty.
    #[inline]
    fn slice(&self, (a, b): (u32, u32)) -> &str {
        std::str::from_utf8(&self.head[a as usize..b as usize]).unwrap_or("")
    }

    /// The method, the target and the header names: httparse gave them as
    /// `&str` (it only accepts ASCII there), and `head` is a copy of those bytes.
    #[inline]
    fn token(&self, (a, b): (u32, u32)) -> &str {
        let bytes = &self.head[a as usize..b as usize];
        debug_assert!(std::str::from_utf8(bytes).is_ok());
        // SAFETY: see above; `Request`s built elsewhere (tests) use valid UTF-8 too,
        // and a wrong position would at worst cut a character (checked in debug builds).
        unsafe { std::str::from_utf8_unchecked(bytes) }
    }

    pub fn method(&self) -> &str {
        self.token(self.method)
    }

    pub fn target(&self) -> &str {
        self.token(self.target)
    }

    pub fn target_bytes(&self) -> &[u8] {
        &self.head[self.target.0 as usize..self.target.1 as usize]
    }

    pub fn path(&self) -> &str {
        let t = self.target();
        &t[..(self.path_end - self.target.0) as usize]
    }

    pub fn query(&self) -> &str {
        if self.path_end < self.target.1 {
            &self.target()[(self.path_end - self.target.0 + 1) as usize..]
        } else {
            ""
        }
    }

    /// The first header of this name (names are compared without case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| self.token(*n).eq_ignore_ascii_case(name)).map(|(_, v)| self.slice(*v))
    }

    pub fn header_pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.headers.iter().map(|(n, v)| (self.token(*n), self.slice(*v)))
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookie_text(name).map(std::borrow::Cow::into_owned)
    }

    /// Like `cookie`, without a copy when there is nothing to decode.
    pub fn cookie_text(&self, name: &str) -> Option<std::borrow::Cow<'_, str>> {
        let all = self.header("cookie")?;
        all.split(';').find_map(|c| {
            let (k, v) = c.split_once('=')?;
            (k.trim() == name).then(|| decode(v.trim().trim_matches('"')))
        })
    }

    /// The client's address, read where `source` says (see [`IpSource`]).
    pub fn client_ip(&self, source: IpSource) -> String {
        self.with_client_ip(source, |ip| ip.to_string())
    }

    /// The client's address, read where `source` says: `None` when the
    /// request came without a connection (a request made by hand).
    pub fn client_addr(&self, source: IpSource) -> Option<std::net::IpAddr> {
        let named = match source {
            IpSource::Direct => None,
            IpSource::Forwarded => self.last_header("x-forwarded-for").and_then(|v| v.rsplit(',').next()).and_then(parse_ip),
            IpSource::Header(name) => self.last_header(name).and_then(parse_ip),
        };
        // An address that came as IPv4 inside IPv6 (`::ffff:1.2.3.4`) is that IPv4 address.
        named.or(self.peer).map(|ip| match ip {
            std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4),
            v4 => v4,
        })
    }

    /// Gives `f` the client's address, without making a `String` for an
    /// IPv4 address (the rate limit reads it at each request).
    pub fn with_client_ip<R>(&self, source: IpSource, f: impl FnOnce(&str) -> R) -> R {
        match self.client_addr(source) {
            Some(std::net::IpAddr::V4(a)) => {
                let mut buf = [0u8; 15];
                let n = write_ipv4(a, &mut buf);
                debug_assert!(buf[..n].iter().all(|b| b.is_ascii_digit() || *b == b'.'));
                // SAFETY: `write_ipv4` writes only ASCII digits and dots.
                f(unsafe { std::str::from_utf8_unchecked(&buf[..n]) })
            }
            Some(p) => f(&p.to_string()),
            None => f("0.0.0.0"),
        }
    }

    /// The last header of this name: the one written by the nearest proxy.
    fn last_header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rev().find(|(n, _)| self.token(*n).eq_ignore_ascii_case(name)).map(|(_, v)| self.slice(*v))
    }

    pub fn accepts_gzip(&self) -> bool {
        self.header("accept-encoding").is_some_and(|e| e.contains("gzip"))
    }

    /// The same request, with this body in place of the one that came
    /// compressed: neither its `Content-Encoding` nor its `Content-Length` are left.
    pub fn decoded(&self, body: Vec<u8>) -> Request {
        let mut r = self.clone();
        r.headers.retain(|(n, _)| {
            let name = self.token(*n);
            !name.eq_ignore_ascii_case("content-encoding") && !name.eq_ignore_ascii_case("content-length")
        });
        r.body = body;
        r
    }

    /// The coding to send a body in, of those at hand (`br`, `gzip`), by the
    /// qualities of `Accept-Encoding`.
    pub fn coding(&self, br: bool, gzip: bool) -> Coding {
        if !br && !gzip {
            return Coding::Identity;
        }
        coding(self.header("accept-encoding"), br, gzip)
    }
}

/// How a body travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    Br,
}

impl Coding {
    /// Its name in `Content-Encoding`.
    pub fn name(self) -> &'static str {
        match self {
            Coding::Identity => "identity",
            Coding::Gzip => "gzip",
            Coding::Br => "br",
        }
    }
}

/// Chooses between Brotli and gzip, those at hand, by the qualities a
/// client gives (`Accept-Encoding: br;q=1.0, gzip;q=0.8, *;q=0.1`): the
/// highest wins, Brotli when they are equal; `q=0` refuses one; `*` stands
/// for those not named.
pub fn coding(accept: Option<&str>, br: bool, gzip: bool) -> Coding {
    let Some(accept) = accept else { return Coding::Identity };
    let (mut q_br, mut q_gzip, mut q_any) = (None, None, None);
    for item in accept.split(',') {
        let mut parts = item.split(';');
        let name = parts.next().unwrap_or("").trim();
        let mut q = 1.0f32;
        for p in parts {
            if let Some(v) = p.trim().strip_prefix("q=").or_else(|| p.trim().strip_prefix("Q=")) {
                q = v.trim().parse().unwrap_or(0.0);
            }
        }
        if name.eq_ignore_ascii_case("br") {
            q_br = Some(q);
        } else if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
            q_gzip = Some(q);
        } else if name == "*" {
            q_any = Some(q);
        }
    }
    let q_br = if br { q_br.or(q_any).unwrap_or(0.0) } else { 0.0 };
    let q_gzip = if gzip { q_gzip.or(q_any).unwrap_or(0.0) } else { 0.0 };
    if q_br > 0.0 && q_br >= q_gzip {
        Coding::Br
    } else if q_gzip > 0.0 {
        Coding::Gzip
    } else {
        Coding::Identity
    }
}

/// Where the client's address is read (`settings(app {client_ip: :heroku})`).
///
/// A header is only believed when the application chose it: anyone can
/// write `X-Forwarded-For` in a request sent straight to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IpSource {
    /// The address of the connection.
    #[default]
    Direct,
    /// The last address of `X-Forwarded-For`: the one the nearest proxy
    /// added (Heroku's router, Render, an AWS load balancer, one Nginx).
    /// The addresses before it were written by the client.
    Forwarded,
    /// A header holding one address, set by the platform
    /// (`cf-connecting-ip`, `fly-client-ip`, `x-real-ip`).
    Header(&'static str),
}

/// An address as proxies write it: `1.2.3.4`, `1.2.3.4:5678`, `::1`, `[::1]`, `[::1]:443`.
fn parse_ip(s: &str) -> Option<std::net::IpAddr> {
    let s = s.trim();
    if let Ok(ip) = s.parse() {
        return Some(ip);
    }
    if let Ok(a) = s.parse::<std::net::SocketAddr>() {
        return Some(a.ip());
    }
    s.strip_prefix('[').and_then(|r| r.strip_suffix(']')).and_then(|r| r.parse().ok())
}

/// Writes `a.b.c.d` as `Ipv4Addr`'s `Display` does, without `fmt`: the
/// number of bytes written.
fn write_ipv4(a: std::net::Ipv4Addr, buf: &mut [u8; 15]) -> usize {
    let mut n = 0;
    for (i, o) in a.octets().into_iter().enumerate() {
        if i > 0 {
            buf[n] = b'.';
            n += 1;
        }
        if o >= 100 {
            buf[n] = b'0' + o / 100;
            n += 1;
        }
        if o >= 10 {
            buf[n] = b'0' + o / 10 % 10;
            n += 1;
        }
        buf[n] = b'0' + o % 10;
        n += 1;
    }
    n
}

/// A file answered from the disk (`send_file`, a large static file): what
/// is known of it without reading it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileBody {
    pub path: std::path::PathBuf,
    pub len: u64,
    /// When it last changed, in seconds since 1970.
    pub modified: Option<u64>,
}

impl FileBody {
    /// What the disk says of a file: `None` when it is not a file.
    pub fn of(path: &std::path::Path) -> Option<FileBody> {
        let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
        Some(FileBody { path: path.to_path_buf(), len: meta.len(), modified })
    }

    /// An `ETag` made of its length and its date: the file is not read for it.
    pub fn etag(&self) -> String {
        format!("\"{:x}-{:x}\"", self.len, self.modified.unwrap_or(0))
    }
}

/// A response body: shared bytes are given again without a copy.
#[derive(Clone)]
pub enum Body {
    Empty,
    /// A text made by Rythme code, given without a copy.
    Text(rythme::value::Text),
    Bytes(Vec<u8>),
    Shared(std::rc::Rc<[u8]>),
    Static(&'static [u8]),
    /// A file on the disk: read when the response is written, in pieces
    /// when it is large (it is not in `as_slice`).
    File(std::rc::Rc<FileBody>),
    /// A body made over time by a function of the application (`stream`,
    /// `sse.stream`): what it asked for, read when the response is written.
    Stream(rythme::value::Value),
}

impl Body {
    pub fn as_slice(&self) -> &[u8] {
        match self {
            Body::Empty | Body::File(_) | Body::Stream(_) => &[],
            Body::Text(t) => t.as_bytes(),
            Body::Bytes(b) => b,
            Body::Shared(b) => b,
            Body::Static(b) => b,
        }
    }

    /// Whether the body is a file still on the disk.
    pub fn is_file(&self) -> bool {
        matches!(self, Body::File(_))
    }

    /// Whether the body is not in memory: a file, or one made over time.
    pub fn is_elsewhere(&self) -> bool {
        matches!(self, Body::File(_) | Body::Stream(_))
    }

    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A header name or value: most are written in the code, given without a copy.
pub type HeaderText = std::borrow::Cow<'static, str>;

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(HeaderText, HeaderText)>,
    pub body: Body,
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            headers: vec![(HeaderText::Borrowed("content-type"), HeaderText::Borrowed(content_type))],
            body: Body::Bytes(body.into()),
        }
    }

    pub fn text(status: u16, s: impl Into<String>) -> Response {
        Response::new(status, "text/plain; charset=utf-8", s.into().into_bytes())
    }

    pub fn html(status: u16, s: impl Into<String>) -> Response {
        Response::new(status, "text/html; charset=utf-8", s.into().into_bytes())
    }

    pub fn json(status: u16, s: impl Into<String>) -> Response {
        Response::new(status, "application/json", s.into().into_bytes())
    }

    pub fn empty(status: u16) -> Response {
        Response { status, headers: Vec::new(), body: Body::Empty }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| &**v)
    }

    pub fn set_header(&mut self, name: &str, value: impl Into<HeaderText>) {
        let value = value.into();
        match self.headers.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(h) => h.1 = value,
            None => self.headers.push((HeaderText::Owned(name.to_ascii_lowercase()), value)),
        }
    }

    pub fn add_header(&mut self, name: &str, value: impl Into<HeaderText>) {
        self.headers.push((HeaderText::Owned(name.to_ascii_lowercase()), value.into()));
    }

    /// The status line and the headers, without `Date`, `Content-Length`,
    /// `Connection` and the empty line: what a cached response keeps.
    pub fn write_head(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(b"HTTP/1.1 ");
        out.extend_from_slice(&itoa3(self.status));
        out.push(b' ');
        out.extend_from_slice(reason(self.status).as_bytes());
        out.extend_from_slice(b"\r\n");
        for (k, v) in &self.headers {
            // Names and values were checked where they came from the
            // application (`with_header`, response records): no line breaks.
            // The engine writes these itself; the last one is Facile's own (an error for `on_error`).
            if matches!(&**k, "content-length" | "connection" | "date" | "transfer-encoding" | crate::host::respond::ERROR_MARK) {
                continue;
            }
            out.extend_from_slice(k.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(v.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
}

fn itoa3(n: u16) -> [u8; 3] {
    let n = n.clamp(100, 999);
    [b'0' + (n / 100) as u8, b'0' + (n / 10 % 10) as u8, b'0' + (n % 10) as u8]
}

/// Writes `Content-Length: n\r\n`.
pub fn write_length(len: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(b"content-length: ");
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut n = len;
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[i..]);
    out.extend_from_slice(b"\r\n");
}

pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Unknown",
    }
}

thread_local! {
    /// `date: ...\r\n` for the current second, written once a second.
    static DATE: RefCell<(u64, Vec<u8>)> = const { RefCell::new((0, Vec::new())) };
    /// The current second, read once per turn of the event loop (reading
    /// the clock for each response costs more than writing the response).
    static NOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn clock() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Reads the clock for the responses of this turn of the event loop.
pub fn tick() {
    NOW.with(|n| n.set(clock()));
}

/// Writes the `Date` header line of now.
pub fn write_date(out: &mut Vec<u8>) {
    let secs = match NOW.with(|n| n.get()) {
        0 => clock(),
        s => s,
    };
    DATE.with(|d| {
        let mut d = d.borrow_mut();
        if d.0 != secs || d.1.is_empty() {
            d.0 = secs;
            d.1 = format!("date: {}\r\n", http_date(secs)).into_bytes();
        }
        out.extend_from_slice(&d.1);
    });
}

/// A date as HTTP writes it: `Sun, 06 Nov 1994 08:49:37 GMT`.
pub fn http_date(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, rem / 60 % 60, rem % 60);
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days % 7) as usize];
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(mo - 1) as usize];
    let mut out = String::with_capacity(29);
    let _ = write!(out, "{weekday}, {d:02} {month} {y} {h:02}:{m:02}:{s:02} GMT");
    out
}

/// The seconds since 1970 of a date as HTTP writes it (`Sun, 06 Nov 1994
/// 08:49:37 GMT`); the two older forms are read too (`Sunday, 06-Nov-94
/// 08:49:37 GMT`, `Sun Nov  6 08:49:37 1994`).
pub fn parse_http_date(s: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let s = s.trim();
    let words: Vec<&str> = s.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    let (day, month, year, time) = match words.as_slice() {
        // IMF-fixdate.
        [_, d, m, y, t, "GMT"] => (d.parse::<u64>().ok()?, *m, y.parse::<i64>().ok()?, *t),
        // RFC 850: `06-Nov-94`.
        [_, dmy, t, "GMT"] => {
            let mut p = dmy.split('-');
            let (d, m, y) = (p.next()?.parse::<u64>().ok()?, p.next()?, p.next()?.parse::<i64>().ok()?);
            (
                d,
                m,
                if y < 70 {
                    2000 + y
                } else if y < 100 {
                    1900 + y
                } else {
                    y
                },
                *t,
            )
        }
        // asctime.
        [_, m, d, t, y] => (d.parse::<u64>().ok()?, *m, y.parse::<i64>().ok()?, *t),
        _ => return None,
    };
    let month = MONTHS.iter().position(|m| *m == month)? as i64 + 1;
    let mut hms = time.split(':').map(|x| x.parse::<u64>().ok());
    let (h, mi, se) = (hms.next()??, hms.next()??, hms.next()??);
    if !(1..=31).contains(&day) || h > 23 || mi > 59 || se > 60 || year < 1970 {
        return None;
    }
    // Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days).ok().map(|d| d * 86400 + h * 3600 + mi * 60 + se)
}

/// What a `Range` header asks of a body of `len` bytes.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Ranged {
    /// The whole body: no `Range`, or one that is ignored (several ranges,
    /// another unit, a header that cannot be read).
    Whole,
    /// The bytes from the first to the last, both included.
    Part(u64, u64),
    /// A range that starts past the end: `416`.
    Unsatisfiable,
}

/// Reads `Range: bytes=0-99`, `bytes=100-` and `bytes=-500` (the last 500).
pub fn range(header: Option<&str>, len: u64) -> Ranged {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Ranged::Whole };
    // Several ranges would be a multipart response: the whole body is simpler, and allowed.
    if spec.contains(',') {
        return Ranged::Whole;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return Ranged::Whole };
    let (a, b) = (a.trim(), b.trim());
    let number = |t: &str| (!t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())).then(|| t.parse::<u64>().ok()).flatten();
    match (a.is_empty(), number(a), number(b)) {
        // The last bytes.
        (true, _, Some(n)) => {
            if n == 0 || len == 0 {
                Ranged::Unsatisfiable
            } else {
                Ranged::Part(len - n.min(len), len - 1)
            }
        }
        (false, Some(first), last) if b.is_empty() || last.is_some() => {
            if last.is_some_and(|l| l < first) {
                return Ranged::Whole;
            }
            if first >= len {
                return Ranged::Unsatisfiable;
            }
            Ranged::Part(first, last.unwrap_or(len - 1).min(len - 1))
        }
        _ => Ranged::Whole,
    }
}

/// Whether a `Range` may be answered: without `If-Range`, or with the
/// `ETag` or the date of this very version.
pub fn if_range(req: &Request, etag: &str, modified: Option<u64>) -> bool {
    match req.header("if-range").map(str::trim) {
        None => true,
        Some(tag) if tag.starts_with('"') => tag == etag,
        // A weak tag never matches here (RFC 9110, 13.1.5).
        Some(tag) if tag.starts_with("W/") => false,
        Some(date) => modified.is_some() && parse_http_date(date) == modified,
    }
}

/// Whether the client holds this version already, by its date
/// (`If-Modified-Since`, read only without `If-None-Match`).
pub fn unmodified_since(req: &Request, modified: Option<u64>) -> bool {
    let Some(modified) = modified else { return false };
    req.header("if-none-match").is_none()
        && req.header("if-modified-since").and_then(parse_http_date).is_some_and(|since| modified <= since)
}

/// Whether a header value holds a line break (`\r` or `\n`), which would
/// start another header. Every byte is read, without stopping at the first
/// one found: the compiler then compares them 16 or 32 at a time.
pub fn breaks_line(s: &str) -> bool {
    s.bytes().fold(false, |found, b| found | (b == b'\r') | (b == b'\n'))
}

/// Whether a header name holds a line break, a `:` or a space (read like
/// `breaks_line`).
pub fn bad_in_name(s: &str) -> bool {
    s.bytes().fold(false, |found, b| found | (b == b'\r') | (b == b'\n') | (b == b':') | (b == b' '))
}

/// `%41` and `+` in a URL part, as text.
pub fn percent_decode(s: &str) -> String {
    decode(s).into_owned()
}

/// Like `percent_decode`, without a copy when there is nothing to decode.
pub fn decode(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains(['%', '+']) {
        return std::borrow::Cow::Borrowed(s);
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(a), Some(b)) => {
                        out.push((a * 16 + b) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    std::borrow::Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

/// `a=1&b=deux` as pairs.
pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(p), String::new()),
        })
        .collect()
}

/// The media type of a file, by its extension.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        "ry" | "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "xml" => "application/xml",
        "csv" => "text/csv; charset=utf-8",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        _ => "application/octet-stream",
    }
}

/// Whether gzip makes this kind of content smaller.
pub fn compressible(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || content_type.starts_with("application/json")
        || content_type.starts_with("application/javascript")
        || content_type.starts_with("application/manifest")
        || content_type.starts_with("application/xml")
        || content_type.starts_with("application/wasm")
        || content_type.starts_with("image/svg")
        || content_type.starts_with("model/gltf+json")
}

pub fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::with_capacity(data.len() / 3), flate2::Compression::new(6));
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// Brotli at this quality (0 to 11): 4 for a response made now, about as
/// fast as gzip and smaller; 9 for what is compressed once and kept.
pub fn brotli(data: &[u8], quality: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 3);
    let params = brotli::enc::BrotliEncoderParams { quality: quality.min(11) as i32, lgwin: 22, ..Default::default() };
    let _ = brotli::BrotliCompress(&mut &data[..], &mut out, &params);
    out
}

/// Why a compressed body was not read.
#[derive(Debug, PartialEq, Eq)]
pub enum Undecoded {
    /// A coding that is not gzip, deflate nor br.
    Unknown(String),
    /// Larger than the limit, once decompressed.
    TooLarge,
    /// Not what its coding says.
    Malformed,
}

/// The body of a request whose `Content-Encoding` is `codings`
/// (`gzip`, `deflate`, `br`, several in the order they were applied):
/// decompressed, and never more than `limit` bytes, whatever it holds.
pub fn decode_body(codings: &str, body: &[u8], limit: usize) -> Result<Vec<u8>, Undecoded> {
    use std::io::Read;
    let list: Vec<&str> = codings.split(',').map(str::trim).filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("identity")).collect();
    if list.len() > 2 {
        return Err(Undecoded::Unknown(codings.to_string()));
    }
    let mut bytes = body.to_vec();
    for coding in list.iter().rev() {
        let mut out = Vec::new();
        // One byte more than allowed tells it is too large, without reading the rest.
        let most = limit as u64 + 1;
        let read = match coding.to_ascii_lowercase().as_str() {
            "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(&bytes[..]).take(most).read_to_end(&mut out),
            "deflate" => flate2::read::ZlibDecoder::new(&bytes[..]).take(most).read_to_end(&mut out),
            "br" => brotli::Decompressor::new(&bytes[..], 4096).take(most).read_to_end(&mut out),
            other => return Err(Undecoded::Unknown(other.to_string())),
        };
        if out.len() > limit {
            return Err(Undecoded::TooLarge);
        }
        read.map_err(|_| Undecoded::Malformed)?;
        bytes = out;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(http_date(784111777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    }

    #[test]
    fn codings_by_quality() {
        let c = |h: &str| coding(Some(h), true, true);
        assert_eq!(coding(None, true, true), Coding::Identity);
        assert_eq!(c("gzip, deflate, br"), Coding::Br);
        assert_eq!(c("gzip"), Coding::Gzip);
        assert_eq!(c("br;q=0.5, gzip;q=0.8"), Coding::Gzip);
        assert_eq!(c("br;q=1.0, gzip;q=1.0"), Coding::Br);
        assert_eq!(c("br;q=0, gzip;q=0"), Coding::Identity);
        assert_eq!(c("*"), Coding::Br);
        assert_eq!(c("gzip;q=0.2, *;q=0.5"), Coding::Br);
        assert_eq!(c("identity"), Coding::Identity);
        assert_eq!(c("BR"), Coding::Br);
        assert_eq!(coding(Some("br"), false, true), Coding::Identity);
        assert_eq!(coding(Some("br, gzip"), false, true), Coding::Gzip);
    }

    #[test]
    fn bodies_decompressed_under_a_limit() {
        let text = "Bonjour à tous ".repeat(1000).into_bytes();
        assert_eq!(decode_body("gzip", &gzip(&text), 1 << 20).unwrap(), text);
        assert_eq!(decode_body("br", &brotli(&text, 4), 1 << 20).unwrap(), text);
        let zlib = {
            use std::io::Write;
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
            e.write_all(&text).unwrap();
            e.finish().unwrap()
        };
        assert_eq!(decode_body("deflate", &zlib, 1 << 20).unwrap(), text);
        // Two codings, applied in order: undone in the other.
        assert_eq!(decode_body("br, gzip", &gzip(&brotli(&text, 4)), 1 << 20).unwrap(), text);
        // A bomb: 64 MiB of zeros in a few kB, stopped at the limit.
        let zeros = vec![0u8; 64 << 20];
        let bomb = brotli(&zeros, 4);
        assert!(bomb.len() < 64 << 10, "{}", bomb.len());
        assert_eq!(decode_body("br", &bomb, 1 << 20), Err(Undecoded::TooLarge));
        assert_eq!(decode_body("gzip", &gzip(&zeros), 1 << 20), Err(Undecoded::TooLarge));
        assert_eq!(decode_body("gzip", &gzip(&text), text.len()).unwrap(), text);
        assert_eq!(decode_body("gzip", &gzip(&text), text.len() - 1), Err(Undecoded::TooLarge));
        assert_eq!(decode_body("gzip", b"not gzip", 1000), Err(Undecoded::Malformed));
        assert_eq!(decode_body("br", b"\xff\xff\xff", 1000), Err(Undecoded::Malformed));
        assert_eq!(decode_body("zstd", b"x", 1000), Err(Undecoded::Unknown("zstd".into())));
        assert_eq!(decode_body("identity", b"plain", 1000).unwrap(), b"plain");
    }

    #[test]
    fn dates_read_back() {
        for secs in [0, 784111777, 951782400, 1_700_000_000, 4_102_444_800, 1_709_164_799] {
            assert_eq!(parse_http_date(&http_date(secs)), Some(secs), "{}", http_date(secs));
        }
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), Some(784111777));
        for wrong in ["", "yesterday", "Sun, 06 Nov 1994 08:49:37 CET", "Sun, 32 Nov 1994 08:49:37 GMT", "Sun, 06 Foo 1994 08:49:37 GMT"] {
            assert_eq!(parse_http_date(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn ranges() {
        let r = |h: &str| range(Some(h), 1000);
        assert_eq!(range(None, 1000), Ranged::Whole);
        assert_eq!(r("bytes=0-99"), Ranged::Part(0, 99));
        assert_eq!(r("bytes=900-"), Ranged::Part(900, 999));
        assert_eq!(r("bytes=900-5000"), Ranged::Part(900, 999));
        assert_eq!(r("bytes=-100"), Ranged::Part(900, 999));
        assert_eq!(r("bytes=-5000"), Ranged::Part(0, 999));
        assert_eq!(r("bytes=999-999"), Ranged::Part(999, 999));
        assert_eq!(r("bytes=1000-"), Ranged::Unsatisfiable);
        assert_eq!(r("bytes=-0"), Ranged::Unsatisfiable);
        assert_eq!(range(Some("bytes=0-"), 0), Ranged::Unsatisfiable);
        // Ignored: the whole body.
        for h in ["bytes=0-1,5-6", "items=0-1", "bytes=a-b", "bytes=5-1", "bytes=-", "bytes=+1-2", "0-99"] {
            assert_eq!(r(h), Ranged::Whole, "{h}");
        }
    }

    #[test]
    fn ipv4_as_display_writes_it() {
        let mut buf = [0u8; 15];
        for a in [[0, 0, 0, 0], [127, 0, 0, 1], [255, 255, 255, 255], [10, 9, 99, 100], [1, 20, 199, 250], [203, 0, 113, 7]] {
            let ip = std::net::Ipv4Addr::from(a);
            let n = write_ipv4(ip, &mut buf);
            assert_eq!(&buf[..n], ip.to_string().as_bytes());
        }
        for x in (0..=u32::MAX).step_by(65_521) {
            let ip = std::net::Ipv4Addr::from(x);
            let n = write_ipv4(ip, &mut buf);
            assert_eq!(&buf[..n], ip.to_string().as_bytes());
        }
    }

    fn from(peer: Option<&str>, headers: &[(&str, &str)]) -> Request {
        let mut head = String::from("GET / HTTP/1.1\r\n");
        let mut r = Request::default();
        for (k, v) in headers {
            let n = head.len() as u32;
            head.push_str(&format!("{k}: {v}"));
            let k = k.len() as u32;
            r.headers.push(((n, n + k), (n + k + 2, n + k + 2 + v.len() as u32)));
            head.push_str("\r\n");
        }
        r.head = head.into_bytes();
        r.peer = peer.map(|p| p.parse().unwrap());
        r
    }

    #[test]
    fn client_ip_from_the_connection_unless_a_proxy_is_named() {
        // Straight from the socket: what the client wrote in a header is not read.
        let r = from(Some("10.0.0.7"), &[("X-Forwarded-For", "6.6.6.6"), ("CF-Connecting-IP", "6.6.6.6")]);
        assert_eq!(r.client_ip(IpSource::Direct), "10.0.0.7");
        assert_eq!(from(None, &[]).client_ip(IpSource::Direct), "0.0.0.0");
        assert_eq!(from(Some("::1"), &[]).client_ip(IpSource::Direct), "::1");
        assert_eq!(from(Some("::ffff:1.2.3.4"), &[]).client_ip(IpSource::Direct), "1.2.3.4");
        assert_eq!(from(Some("2001:db8::7"), &[]).client_ip(IpSource::Forwarded), "2001:db8::7");
    }

    #[test]
    fn client_ip_behind_a_proxy_is_the_address_the_proxy_wrote() {
        let peer = Some("10.0.0.7");
        // The last address is the proxy's word; the ones before it are the client's.
        for (xff, ip) in [
            ("203.0.113.7", "203.0.113.7"),
            ("6.6.6.6, 203.0.113.7", "203.0.113.7"),
            (" 6.6.6.6 ,1.1.1.1 , 203.0.113.7 ", "203.0.113.7"),
            ("6.6.6.6, 203.0.113.7:4711", "203.0.113.7"),
            ("6.6.6.6, [2001:db8::7]:443", "2001:db8::7"),
            ("6.6.6.6, ::ffff:203.0.113.7", "203.0.113.7"),
            // Nothing usable: the address of the connection.
            ("", "10.0.0.7"),
            ("203.0.113.7, ", "10.0.0.7"),
            ("unknown", "10.0.0.7"),
            ("203.0.113.7, <script>", "10.0.0.7"),
        ] {
            assert_eq!(from(peer, &[("X-Forwarded-For", xff)]).client_ip(IpSource::Forwarded), ip, "{xff:?}");
        }
        // Several lines are one list: the last line is the nearest proxy's.
        let r = from(peer, &[("x-forwarded-for", "6.6.6.6"), ("X-Forwarded-For", "203.0.113.7")]);
        assert_eq!(r.client_ip(IpSource::Forwarded), "203.0.113.7");
        assert_eq!(from(peer, &[]).client_ip(IpSource::Forwarded), "10.0.0.7");
        // A header with one address, set by the platform.
        let r = from(peer, &[("X-Forwarded-For", "6.6.6.6"), ("CF-Connecting-IP", "203.0.113.9"), ("Fly-Client-IP", "203.0.113.10")]);
        assert_eq!(r.client_ip(IpSource::Header("cf-connecting-ip")), "203.0.113.9");
        assert_eq!(r.client_ip(IpSource::Header("fly-client-ip")), "203.0.113.10");
        assert_eq!(r.client_ip(IpSource::Header("x-real-ip")), "10.0.0.7");
        assert_eq!(from(peer, &[("X-Real-IP", "1.2.3.4, 5.6.7.8")]).client_ip(IpSource::Header("x-real-ip")), "10.0.0.7");
    }

    #[test]
    fn client_ip_with_and_without_a_copy() {
        let peers = [None, Some("127.0.0.1"), Some("10.0.0.255"), Some("::1"), Some("::ffff:1.2.3.4"), Some("2001:db8::7")];
        let forwarded = [None, Some("203.0.113.7"), Some(" 203.0.113.7 , 10.0.0.1"), Some(""), Some(" , 1.1.1.1"), Some("x")];
        for peer in peers {
            for xff in forwarded {
                let headers: Vec<(&str, &str)> = xff.iter().map(|v| ("X-Forwarded-For", *v)).collect();
                let r = from(peer, &headers);
                for source in [IpSource::Direct, IpSource::Forwarded, IpSource::Header("x-forwarded-for")] {
                    let text = r.client_ip(source);
                    assert_eq!(r.with_client_ip(source, |s| s.to_string()), text, "{peer:?} {xff:?}");
                    assert!(text.parse::<std::net::IpAddr>().is_ok(), "{text}");
                }
            }
        }
    }

    #[test]
    fn line_breaks_as_contains_finds_them() {
        let texts =
            ["", "a", "\r", "\n", "x\r\ny", "session=abc; Path=/; HttpOnly", "a:b", "a b", "\u{e9}\u{d}", "\u{10d}\u{10a}", "\u{2028}"];
        let long: Vec<String> = (0..80).map(|i| format!("{}\n{}", "v".repeat(i), "w".repeat(80 - i))).collect();
        for t in texts.iter().copied().chain(long.iter().map(|s| s.as_str())) {
            assert_eq!(breaks_line(t), t.contains(['\r', '\n']), "{t:?}");
            assert_eq!(bad_in_name(t), t.contains(['\r', '\n', ':', ' ']), "{t:?}");
        }
    }

    #[test]
    fn decoding() {
        assert_eq!(percent_decode("a%20b+c"), "a b c");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%e2%82%ac"), "€");
        assert_eq!(parse_query("a=1&b=&c"), vec![("a".into(), "1".into()), ("b".into(), "".into()), ("c".into(), "".into())]);
    }
}
