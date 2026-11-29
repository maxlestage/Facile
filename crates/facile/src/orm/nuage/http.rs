//! A small HTTP/1.1 client for a Nuage DB server: one connection kept open,
//! one request at a time, the answer read whole. Each worker has its own.
//!
//! It does what talking to that server needs and nothing else: `http://`
//! and `https://` (rustls, the certificate checked), `Content-Length` and
//! chunked answers, a connection the server closed opened again.
//!
//! A request is never applied twice by this client's doing. A connection
//! kept open that the server closed meanwhile is seen before anything is
//! written, and the request goes on a new one. Once bytes of a request
//! have left, a connection that ends without an answer says nothing of
//! what the server did: a request that only reads is sent again, once; a
//! write is not, and its error says so.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use facile_core::util::tr;

/// The longest answer read (a page of rows): past it, the request fails
/// instead of filling the memory.
const MAX_ANSWER: usize = 256 << 20;

/// A connection that counts the bytes it handed to the system: whether
/// anything of a request left is read there.
struct Socket {
    tcp: TcpStream,
    sent: u64,
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.tcp.read(buf)
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.tcp.write(buf)?;
        self.sent += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

enum Stream {
    Plain(Socket),
    #[cfg(feature = "tls")]
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, Socket>>),
}

impl Stream {
    fn socket(&self) -> &Socket {
        match self {
            Stream::Plain(s) => s,
            #[cfg(feature = "tls")]
            Stream::Tls(s) => &s.sock,
        }
    }
}

/// Whether a connection kept open can no longer carry a request: the
/// server closed it, or left on it something that is no answer to anything
/// (the notice that a TLS session ends). Asked without waiting, before a
/// request is written on it.
fn stale(stream: &BufReader<Stream>) -> bool {
    if !stream.buffer().is_empty() {
        return true;
    }
    let tcp = &stream.get_ref().socket().tcp;
    if tcp.set_nonblocking(true).is_err() {
        return true;
    }
    // Nothing to read and nothing closed: the one answer that would make the read wait.
    let idle = matches!(tcp.peek(&mut [0u8; 1]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
    tcp.set_nonblocking(false).is_err() || !idle
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// Where a server is: `https://host:port/base`.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// What its paths start with (no `/` at the end); empty most of the time.
    pub base: String,
}

impl Address {
    pub fn parse(url: &str) -> Result<Address, String> {
        let bad = || {
            tr(
                &format!("`{url}` is not the address of a Nuage DB server: write https://host or http://host:8080"),
                &format!("`{url}` n'est pas l'adresse d'un serveur Nuage DB : écrivez https://hôte ou http://hôte:8080"),
            )
        };
        let (tls, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
            (Some(r), _) => (true, r),
            (_, Some(r)) => (false, r),
            _ => return Err(bad()),
        };
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        // A token never goes in the address: it would end in logs.
        if authority.contains('@') {
            return Err(tr(
                "the address of a Nuage DB server holds no token: put it in NUAGE_TOKEN",
                "l'adresse d'un serveur Nuage DB ne porte pas de jeton : mettez-le dans NUAGE_TOKEN",
            ));
        }
        let default = if tls { 443 } else { 80 };
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (h, after) = v6.split_once(']').ok_or_else(bad)?;
            (h, after.strip_prefix(':').map(|p| p.parse().map_err(|_| bad())).transpose()?.unwrap_or(default))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h, p.parse().map_err(|_| bad())?),
                None => (authority, default),
            }
        };
        if host.is_empty() {
            return Err(bad());
        }
        Ok(Address { tls, host: host.to_string(), port, base: path.trim_end_matches('/').to_string() })
    }

    /// The address as it is shown (never with a token: it has none).
    pub fn display(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        let default = if self.tls { 443 } else { 80 };
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == default {
            format!("{scheme}://{host}{}", self.base)
        } else {
            format!("{scheme}://{host}:{}{}", self.port, self.base)
        }
    }
}

/// What a server answered.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    /// Its `nuage-ttl-ms` header, when it has one (a key that expires).
    pub ttl_ms: Option<u64>,
}

pub struct Client {
    address: Address,
    /// `Authorization: Bearer ...`, sent with every request.
    token: Option<String>,
    stream: Option<BufReader<Stream>>,
    /// The request being written, kept from one request to the next.
    out: Vec<u8>,
    /// Which certificates are trusted, when it is not the usual authorities
    /// (the tests, whose server signs its own).
    #[cfg(feature = "tls")]
    trust: Option<std::sync::Arc<rustls::ClientConfig>>,
}

fn io(address: &Address, e: impl std::fmt::Display) -> String {
    tr(
        &format!("the Nuage DB server {} cannot be reached: {e}", address.display()),
        &format!("le serveur Nuage DB {} est injoignable : {e}", address.display()),
    )
}

impl Client {
    pub fn new(address: Address, token: Option<String>) -> Client {
        Client {
            address,
            token: token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
            stream: None,
            out: Vec::new(),
            #[cfg(feature = "tls")]
            trust: None,
        }
    }

    pub fn address(&self) -> &Address {
        &self.address
    }

    fn connect(&self) -> Result<BufReader<Stream>, String> {
        let a = &self.address;
        let target = (a.host.as_str(), a.port);
        let addrs = target.to_socket_addrs().map_err(|e| io(a, e))?;
        let mut last = None;
        let mut tcp = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let tcp = tcp.ok_or_else(|| io(a, last.map(|e| e.to_string()).unwrap_or_else(|| "no address".into())))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(60)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(60)));
        let mut socket = Socket { tcp, sent: 0 };
        let stream = if a.tls {
            #[cfg(feature = "tls")]
            {
                let config = match &self.trust {
                    Some(config) => config.clone(),
                    None => std::sync::Arc::new(super::super::tls::config(true)?),
                };
                let name = rustls::pki_types::ServerName::try_from(a.host.clone()).map_err(|e| io(a, e))?;
                let mut client = rustls::ClientConnection::new(config, name).map_err(|e| io(a, e))?;
                // The handshake now: a certificate that is refused is a server that
                // cannot be reached, not a request whose fate is unknown.
                while client.is_handshaking() {
                    client.complete_io(&mut socket).map_err(|e| io(a, e))?;
                }
                Stream::Tls(Box::new(rustls::StreamOwned::new(client, socket)))
            }
            #[cfg(not(feature = "tls"))]
            {
                return Err(tr(
                    "this build of facile has no TLS for `https://`: build it with the feature `tls`",
                    "cette version de facile n'a pas TLS pour `https://` : compilez-la avec la fonctionnalité `tls`",
                ));
            }
        } else {
            Stream::Plain(socket)
        };
        Ok(BufReader::with_capacity(16 << 10, stream))
    }

    /// The address of the server, as messages show it.
    pub fn shown(&self) -> String {
        self.address.display()
    }

    /// One request, its answer. `headers` are added to the token's. A `GET`
    /// or a `HEAD` only reads; anything else is a write (see [`Client::read`]).
    pub fn request(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Answer, String> {
        self.send(method, path, headers, body, matches!(method, "GET" | "HEAD"))
    }

    /// A request that changes nothing on the server whatever its method (a
    /// `SELECT` sent with `POST`): it may be sent twice.
    pub fn read(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Answer, String> {
        self.send(method, path, headers, body, true)
    }

    fn send(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], reads: bool) -> Result<Answer, String> {
        let a = &self.address;
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        out.extend_from_slice(method.as_bytes());
        out.push(b' ');
        out.extend_from_slice(a.base.as_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(b" HTTP/1.1\r\nhost: ");
        out.extend_from_slice(a.host.as_bytes());
        let default = if a.tls { 443 } else { 80 };
        if a.port != default {
            out.extend_from_slice(format!(":{}", a.port).as_bytes());
        }
        out.extend_from_slice(b"\r\nuser-agent: facile/");
        out.extend_from_slice(env!("CARGO_PKG_VERSION").as_bytes());
        out.extend_from_slice(b"\r\naccept: application/json\r\n");
        if let Some(t) = &self.token {
            out.extend_from_slice(b"authorization: Bearer ");
            out.extend_from_slice(t.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        for (k, v) in headers {
            out.extend_from_slice(k.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(v.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if !body.is_empty() || method != "GET" {
            out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
        }
        if !body.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            out.extend_from_slice(b"content-type: application/json\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        // A connection kept open may have been closed by the server since:
        // seen here, before a byte of the request is written, the request
        // goes on a new one.
        if self.stream.as_ref().is_some_and(stale) {
            self.stream = None;
        }
        let reused = self.stream.is_some();
        let mut done = self.exchange(&out, method == "HEAD");
        // The server may still close between that look and the writing.
        // Sent again, once, on a new connection: what never left, and what
        // only reads. A write that left and got no answer may have been
        // applied: sending it again could apply it twice.
        let again = match &done {
            Err(Lost::Unsent(_)) => reused,
            Err(Lost::Unanswered(_)) => reused && reads,
            _ => false,
        };
        if again {
            self.stream = None;
            done = self.exchange(&out, method == "HEAD");
        }
        self.out = out;
        if done.is_err() {
            self.stream = None;
        }
        match done {
            Ok(answer) => Ok(answer),
            Err(Lost::Unanswered(e)) if !reads => Err(tr(
                &format!("{e}. The connection ended before the answer: whether the server applied this write is not known, so it was not sent again. Read what it was to change before writing it again"),
                &format!("{e}. La connexion s'est terminée avant la réponse : on ne sait pas si le serveur a appliqué cette écriture, elle n'a donc pas été renvoyée. Relisez ce qu'elle devait changer avant de l'écrire à nouveau"),
            )),
            Err(Lost::Unsent(e) | Lost::Unanswered(e) | Lost::Midway(e)) => Err(e),
        }
    }

    fn exchange(&mut self, request: &[u8], head: bool) -> Result<Answer, Lost> {
        if self.stream.is_none() {
            self.stream = Some(self.connect().map_err(Lost::Unsent)?);
        }
        let a = self.address.clone();
        let stream = self.stream.as_mut().expect("a connection");
        let s = stream.get_mut();
        let before = s.socket().sent;
        if let Err(e) = s.write_all(request).and_then(|()| s.flush()) {
            // Not one byte handed to the system: the server cannot have read the request.
            let unsent = s.socket().sent == before;
            return Err(if unsent { Lost::Unsent(io(&a, e)) } else { Lost::Unanswered(io(&a, e)) });
        }
        let mut line = String::new();
        loop {
            line.clear();
            match stream.read_line(&mut line) {
                Ok(0) => return Err(Lost::Unanswered(io(&a, "the connection was closed"))),
                Ok(_) => {}
                Err(e) => return Err(Lost::Unanswered(io(&a, e))),
            }
            let status: u16 = line.split(' ').nth(1).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let mut length: Option<usize> = None;
            let (mut chunked, mut close, mut ttl_ms) = (false, false, None);
            loop {
                line.clear();
                let n = stream.read_line(&mut line).map_err(|e| Lost::Midway(io(&a, e)))?;
                let h = line.trim_end();
                if n == 0 || h.is_empty() {
                    break;
                }
                let Some((k, v)) = h.split_once(':') else { continue };
                let v = v.trim();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => length = v.parse().ok(),
                    "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                    "connection" => close = v.eq_ignore_ascii_case("close"),
                    "nuage-ttl-ms" => ttl_ms = v.parse().ok(),
                    _ => {}
                }
            }
            if status == 0 {
                return Err(Lost::Midway(io(&a, "the answer is not HTTP")));
            }
            // `100 Continue` and its kin: the answer follows.
            if (100..200).contains(&status) {
                continue;
            }
            let mut body = Vec::new();
            if head || status == 204 || status == 304 {
                // No body.
            } else if chunked {
                read_chunks(stream, &mut body).map_err(|e| Lost::Midway(io(&a, e)))?;
            } else if let Some(n) = length {
                if n > MAX_ANSWER {
                    return Err(Lost::Midway(io(&a, format!("an answer of {n} bytes is too large"))));
                }
                body.resize(n, 0);
                stream.read_exact(&mut body).map_err(|e| Lost::Midway(io(&a, e)))?;
            } else {
                // Neither a length nor chunks: the body ends with the connection.
                stream.take(MAX_ANSWER as u64 + 1).read_to_end(&mut body).map_err(|e| Lost::Midway(io(&a, e)))?;
                close = true;
            }
            if close {
                self.stream = None;
            }
            return Ok(Answer { status, body, ttl_ms });
        }
    }
}

/// How an exchange failed.
enum Lost {
    /// No byte of the request left: the server cannot have read it.
    Unsent(String),
    /// The request left, whole or in part, and no byte of an answer came
    /// back: the server may have applied it, or not.
    Unanswered(String),
    /// The answer started and did not end.
    Midway(String),
}

fn read_chunks(r: &mut impl BufRead, body: &mut Vec<u8>) -> std::io::Result<()> {
    let bad = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_string());
    let mut line = String::new();
    loop {
        line.clear();
        r.read_line(&mut line)?;
        let size = line.trim().split(';').next().unwrap_or("");
        let n = usize::from_str_radix(size, 16).map_err(|_| bad("a chunk without its size"))?;
        if n == 0 {
            // The trailers, up to the empty line.
            loop {
                line.clear();
                if r.read_line(&mut line)? == 0 || line.trim_end().is_empty() {
                    return Ok(());
                }
            }
        }
        if body.len() + n > MAX_ANSWER {
            return Err(bad("the answer is too large"));
        }
        let at = body.len();
        body.resize(at + n, 0);
        r.read_exact(&mut body[at..])?;
        line.clear();
        r.read_line(&mut line)?;
    }
}

/// A text as one segment of a path or one value of a query: everything but
/// letters, digits and `-._~` is written `%XX`.
pub fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn addresses() {
        let a = Address::parse("https://db.example.com").unwrap();
        assert_eq!((a.tls, a.host.as_str(), a.port, a.base.as_str()), (true, "db.example.com", 443, ""));
        assert_eq!(a.display(), "https://db.example.com");
        let a = Address::parse("http://localhost:8080/").unwrap();
        assert_eq!((a.tls, a.host.as_str(), a.port, a.base.as_str()), (false, "localhost", 8080, ""));
        assert_eq!(a.display(), "http://localhost:8080");
        let a = Address::parse("http://[::1]:9000/nuage/").unwrap();
        assert_eq!((a.host.as_str(), a.port, a.base.as_str()), ("::1", 9000, "/nuage"));
        assert_eq!(a.display(), "http://[::1]:9000/nuage");
        for bad in ["db.example.com", "ftp://x", "http://", "http://host:port", "https://token@host"] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
        assert!(Address::parse("https://secret@host").unwrap_err().contains("NUAGE_TOKEN"));
        assert_eq!(percent("session:42/a b"), "session%3A42%2Fa%20b");
    }

    /// In a script: the server reads the request, then closes without answering.
    const HANG_UP: &str = "";

    /// A server that answers each connection's requests from `answers`, in
    /// order, then closes the connection. It gives the requests it read.
    fn serve(answers: Vec<Vec<&'static str>>) -> (Address, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for connection in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut r = BufReader::new(stream);
                for answer in connection {
                    let mut head = String::new();
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = v.trim().parse().unwrap();
                        }
                        head.push_str(&line);
                    }
                    let mut body = vec![0; length];
                    r.read_exact(&mut body).unwrap();
                    seen.push(format!("{head}{}", String::from_utf8_lossy(&body)));
                    if answer == HANG_UP {
                        break;
                    }
                    r.get_mut().write_all(answer.as_bytes()).unwrap();
                }
                // The connection is closed here: the client has to open another.
            }
            seen
        });
        (Address { tls: false, host: "127.0.0.1".into(), port, base: String::new() }, handle)
    }

    /// Waits until the client's connection is seen closed by the server.
    fn closed_by_the_server(c: &Client) {
        for _ in 0..2000 {
            if c.stream.as_ref().is_some_and(stale) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the server did not close the connection");
    }

    const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";

    #[test]
    fn requests_answers_and_a_connection_opened_again() {
        let (address, server) = serve(vec![
            vec![
                "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nNuage-TTL-ms: 1500\r\n\r\nok",
                "HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n",
            ],
            vec!["HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Created\r\ncontent-length: 0\r\n\r\n"],
        ]);
        let mut c = Client::new(address, Some(" secret \n".into()));
        let a = c.request("GET", "/v1/ping", &[], b"").unwrap();
        assert_eq!((a.status, a.body.as_slice(), a.ttl_ms), (200, &b"ok"[..], Some(1500)));
        // A connection that is open and idle is used again.
        assert!(!stale(c.stream.as_ref().unwrap()));
        let a = c.request("POST", "/v1/sql", &[("nuage-branch", "preview")], b"{}").unwrap();
        assert_eq!((a.status, a.body.as_slice()), (404, &b"abcde"[..]));
        // The server closed the connection: seen before anything is written,
        // so even a write goes on a new one, once.
        closed_by_the_server(&c);
        let a = c.request("PUT", "/v1/kv/a", &[("content-type", "text/plain")], b"v").unwrap();
        assert_eq!((a.status, a.body.len()), (201, 0));
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen[0].starts_with("GET /v1/ping HTTP/1.1\r\nhost: 127.0.0.1:"), "{}", seen[0]);
        assert!(seen[0].contains("authorization: Bearer secret\r\n") && !seen[0].contains("content-length"), "{}", seen[0]);
        assert!(seen[1].contains("nuage-branch: preview\r\n") && seen[1].contains("content-type: application/json\r\n"), "{}", seen[1]);
        assert!(seen[1].ends_with("{}"), "{}", seen[1]);
        assert!(seen[2].contains("content-type: text/plain\r\n") && !seen[2].contains("application/json\r\n\r\n"), "{}", seen[2]);
        // No server any more: said with the address, without the token.
        let e = c.request("GET", "/v1/ping", &[], b"").unwrap_err();
        assert!(e.contains("http://127.0.0.1:") && !e.contains("secret"), "{e}");
    }

    #[test]
    fn a_write_the_server_read_is_not_sent_again() {
        // The first connection answers once, then reads a write and closes
        // without a word. A client that sent the write again would have it
        // answered by the second connection.
        let (address, server) = serve(vec![vec![OK, HANG_UP], vec![OK, OK]]);
        let mut c = Client::new(address, None);
        assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().status, 200);
        let e = c.request("POST", "/v1/sql", &[], b"{\"sql\": \"UPDATE t SET n = n + 1\"}").unwrap_err();
        assert!(e.contains("http://127.0.0.1:") && e.contains("whether the server applied this write is not known"), "{e}");
        // The client goes on, on a new connection.
        assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().status, 200);
        assert_eq!(c.request("DELETE", "/v1/kv", &[], b"").unwrap().status, 200);
        let seen = server.join().unwrap();
        let firsts: Vec<&str> = seen.iter().map(|r| r.lines().next().unwrap()).collect();
        assert_eq!(firsts, ["GET /v1/ping HTTP/1.1", "POST /v1/sql HTTP/1.1", "GET /v1/ping HTTP/1.1", "DELETE /v1/kv HTTP/1.1"]);
        assert_eq!(seen.iter().filter(|r| r.contains("UPDATE t")).count(), 1, "{seen:?}");
    }

    #[test]
    fn a_read_the_server_did_not_answer_is_sent_again_once() {
        let (address, server) = serve(vec![vec![OK, HANG_UP], vec![OK, HANG_UP], vec![HANG_UP]]);
        let mut c = Client::new(address, None);
        assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().status, 200);
        // A `SELECT` goes with `POST`: said to be a read, it is asked again.
        assert_eq!(c.read("POST", "/v1/sql", &[], b"{\"sql\": \"SELECT 1\"}").unwrap().body, b"ok");
        // Once: the second connection lost too is an error, and the plain one.
        let e = c.request("GET", "/v1/ping", &[], b"").unwrap_err();
        assert!(e.contains("the connection was closed") && !e.contains("this write"), "{e}");
        let seen = server.join().unwrap();
        let firsts: Vec<&str> = seen.iter().map(|r| r.lines().next().unwrap()).collect();
        assert_eq!(
            firsts,
            ["GET /v1/ping HTTP/1.1", "POST /v1/sql HTTP/1.1", "POST /v1/sql HTTP/1.1", "GET /v1/ping HTTP/1.1", "GET /v1/ping HTTP/1.1"]
        );
    }

    #[test]
    fn a_first_request_without_an_answer_is_an_error() {
        // A new connection that ends without an answer: nothing says another would do better.
        let (address, server) = serve(vec![vec![HANG_UP]]);
        let mut c = Client::new(address, None);
        let e = c.request("POST", "/v1/kv/hits?incr=1", &[], b"").unwrap_err();
        assert!(e.contains("is not known"), "{e}");
        assert_eq!(server.join().unwrap().len(), 1);
    }

    /// The same over TLS: a server with a certificate of its own, which
    /// the client is told to trust.
    #[cfg(feature = "tls")]
    mod over_tls {
        use super::*;
        use std::sync::Arc;

        /// How a scripted connection ends: with TLS's goodbye, or cut.
        #[derive(Clone, Copy)]
        enum End {
            Goodbye,
            Cut,
        }

        fn serve_tls(answers: Vec<(Vec<&'static str>, End)>) -> (Client, std::thread::JoinHandle<Vec<String>>) {
            let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
            let certificate = made.cert.der().clone();
            let key = rustls::pki_types::PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
            let provider = || Arc::new(rustls::crypto::ring::default_provider());
            let server = rustls::ServerConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![certificate.clone()], key)
                .unwrap();
            let server = Arc::new(server);
            let mut roots = rustls::RootCertStore::empty();
            roots.add(certificate).unwrap();
            let trust = rustls::ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = std::thread::spawn(move || {
                let mut seen = Vec::new();
                for (connection, end) in answers {
                    let (tcp, _) = listener.accept().unwrap();
                    let tls = rustls::StreamOwned::new(rustls::ServerConnection::new(server.clone()).unwrap(), tcp);
                    let mut r = BufReader::new(tls);
                    for answer in connection {
                        let mut head = String::new();
                        let mut length = 0;
                        loop {
                            let mut line = String::new();
                            if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                                length = v.trim().parse().unwrap();
                            }
                            head.push_str(&line);
                        }
                        let mut body = vec![0; length];
                        r.read_exact(&mut body).unwrap();
                        seen.push(format!("{head}{}", String::from_utf8_lossy(&body)));
                        if answer == HANG_UP {
                            break;
                        }
                        r.get_mut().write_all(answer.as_bytes()).unwrap();
                    }
                    if let End::Goodbye = end {
                        let tls = r.get_mut();
                        tls.conn.send_close_notify();
                        let _ = tls.conn.complete_io(&mut tls.sock);
                    }
                }
                seen
            });
            let mut client = Client::new(Address { tls: true, host: "localhost".into(), port, base: String::new() }, Some("secret".into()));
            client.trust = Some(Arc::new(trust));
            (client, handle)
        }

        fn firsts(seen: &[String]) -> Vec<&str> {
            seen.iter().map(|r| r.lines().next().unwrap()).collect()
        }

        #[test]
        fn a_connection_kept_open_is_used_again_and_a_closed_one_replaced() {
            let (mut c, server) = serve_tls(vec![(vec![OK, OK], End::Goodbye), (vec![OK], End::Cut), (vec![OK], End::Cut)]);
            assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().body, b"ok");
            // What a TLS 1.3 server sends after the handshake (its session tickets)
            // was read with the answer: the connection is idle, not stale.
            let Some(Stream::Tls(tls)) = c.stream.as_ref().map(|s| s.get_ref()) else { panic!("a TLS connection") };
            assert_eq!(tls.conn.protocol_version(), Some(rustls::ProtocolVersion::TLSv1_3));
            assert!(!stale(c.stream.as_ref().unwrap()));
            assert_eq!(c.request("POST", "/v1/sql", &[], b"{}").unwrap().status, 200);
            // The server said goodbye and closed: seen before writing, so the write goes on a new connection, once.
            closed_by_the_server(&c);
            assert_eq!(c.request("POST", "/v1/kv/hits?incr=1", &[], b"").unwrap().status, 200);
            // A connection cut without a goodbye is seen the same way.
            closed_by_the_server(&c);
            assert_eq!(c.request("DELETE", "/v1/kv", &[], b"").unwrap().status, 200);
            let seen = server.join().unwrap();
            assert_eq!(
                firsts(&seen),
                ["GET /v1/ping HTTP/1.1", "POST /v1/sql HTTP/1.1", "POST /v1/kv/hits?incr=1 HTTP/1.1", "DELETE /v1/kv HTTP/1.1"]
            );
            assert!(seen[0].contains("host: localhost:") && seen[0].contains("authorization: Bearer secret\r\n"), "{}", seen[0]);
        }

        #[test]
        fn a_write_the_server_read_is_not_sent_again() {
            for end in [End::Goodbye, End::Cut] {
                let (mut c, server) = serve_tls(vec![(vec![OK, HANG_UP], end), (vec![OK, OK], End::Cut)]);
                assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().status, 200);
                let e = c.request("POST", "/v1/sql", &[], b"{\"sql\": \"UPDATE t SET n = n + 1\"}").unwrap_err();
                assert!(e.contains("https://localhost:") && e.contains("whether the server applied this write is not known"), "{e}");
                assert!(!e.contains("secret"), "{e}");
                // A read that got no answer is asked again, on a new connection.
                assert_eq!(c.request("GET", "/v1/ping", &[], b"").unwrap().status, 200);
                assert_eq!(c.read("POST", "/v1/sql", &[], b"{\"sql\": \"SELECT 1\"}").unwrap().status, 200);
                let seen = server.join().unwrap();
                assert_eq!(
                    firsts(&seen),
                    ["GET /v1/ping HTTP/1.1", "POST /v1/sql HTTP/1.1", "GET /v1/ping HTTP/1.1", "POST /v1/sql HTTP/1.1"]
                );
                assert_eq!(seen.iter().filter(|r| r.contains("UPDATE t")).count(), 1, "{seen:?}");
            }
        }

        #[test]
        fn a_certificate_that_is_not_trusted_is_a_server_that_cannot_be_reached() {
            let (mut c, server) = serve_tls(vec![(vec![], End::Cut)]);
            // The usual authorities did not sign it.
            c.trust = None;
            let e = c.request("POST", "/v1/sql", &[], b"{}").unwrap_err();
            assert!(e.contains("cannot be reached") && !e.contains("this write"), "{e}");
            assert!(server.join().unwrap().is_empty());
        }
    }
}
