//! A small HTTP/1.1 client for a Nuage DB server: one connection kept open,
//! one request at a time, the answer read whole. Each worker has its own.
//!
//! It does what talking to that server needs and nothing else: `http://`
//! and `https://` (rustls, the certificate checked), `Content-Length` and
//! chunked answers, a connection the server closed opened again.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use facile_core::util::tr;

/// The longest answer read (a page of rows): past it, the request fails
/// instead of filling the memory.
const MAX_ANSWER: usize = 256 << 20;

enum Stream {
    Plain(TcpStream),
    #[cfg(feature = "tls")]
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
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
}

fn io(address: &Address, e: impl std::fmt::Display) -> String {
    tr(
        &format!("the Nuage DB server {} cannot be reached: {e}", address.display()),
        &format!("le serveur Nuage DB {} est injoignable : {e}", address.display()),
    )
}

impl Client {
    pub fn new(address: Address, token: Option<String>) -> Client {
        Client { address, token: token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()), stream: None, out: Vec::new() }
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
        let stream = if a.tls {
            #[cfg(feature = "tls")]
            {
                let config = super::super::tls::config(true)?;
                let name = rustls::pki_types::ServerName::try_from(a.host.clone()).map_err(|e| io(a, e))?;
                let client = rustls::ClientConnection::new(std::sync::Arc::new(config), name).map_err(|e| io(a, e))?;
                Stream::Tls(Box::new(rustls::StreamOwned::new(client, tcp)))
            }
            #[cfg(not(feature = "tls"))]
            {
                return Err(tr(
                    "this build of facile has no TLS for `https://`: build it with the feature `tls`",
                    "cette version de facile n'a pas TLS pour `https://` : compilez-la avec la fonctionnalité `tls`",
                ));
            }
        } else {
            Stream::Plain(tcp)
        };
        Ok(BufReader::with_capacity(16 << 10, stream))
    }

    /// One request, its answer. `headers` are added to the token's.
    pub fn request(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Answer, String> {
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
        // when nothing of an answer came back on it, the request goes again
        // on a new one, once.
        let reused = self.stream.is_some();
        let mut done = self.exchange(&out, method == "HEAD");
        if reused && matches!(done, Err(Lost::BeforeAnswer(_))) {
            self.stream = None;
            done = self.exchange(&out, method == "HEAD");
        }
        self.out = out;
        match done {
            Ok(answer) => Ok(answer),
            Err(Lost::BeforeAnswer(e) | Lost::Midway(e)) => {
                self.stream = None;
                Err(e)
            }
        }
    }

    fn exchange(&mut self, request: &[u8], head: bool) -> Result<Answer, Lost> {
        if self.stream.is_none() {
            self.stream = Some(self.connect().map_err(Lost::BeforeAnswer)?);
        }
        let a = self.address.clone();
        let stream = self.stream.as_mut().expect("a connection");
        let s = stream.get_mut();
        s.write_all(request).and_then(|()| s.flush()).map_err(|e| Lost::BeforeAnswer(io(&a, e)))?;
        // The status line: nothing read means the connection was closed before the request.
        let mut line = String::new();
        loop {
            line.clear();
            match stream.read_line(&mut line) {
                Ok(0) => return Err(Lost::BeforeAnswer(io(&a, "the connection was closed"))),
                Ok(_) => {}
                Err(e) => return Err(Lost::BeforeAnswer(io(&a, e))),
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

/// How an exchange failed: before any byte of the answer (the request may be
/// sent again on a new connection), or after.
enum Lost {
    BeforeAnswer(String),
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

    /// A server that answers each connection's requests from `answers`, in order.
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
                    r.get_mut().write_all(answer.as_bytes()).unwrap();
                }
                // The connection is closed here: the client has to open another.
            }
            seen
        });
        (Address { tls: false, host: "127.0.0.1".into(), port, base: String::new() }, handle)
    }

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
        let a = c.request("POST", "/v1/sql", &[("nuage-branch", "preview")], b"{}").unwrap();
        assert_eq!((a.status, a.body.as_slice()), (404, &b"abcde"[..]));
        // The server closed the connection: the next request goes on a new one.
        let a = c.request("PUT", "/v1/kv/a", &[("content-type", "text/plain")], b"v").unwrap();
        assert_eq!((a.status, a.body.len()), (201, 0));
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /v1/ping HTTP/1.1\r\nhost: 127.0.0.1:"), "{}", seen[0]);
        assert!(seen[0].contains("authorization: Bearer secret\r\n") && !seen[0].contains("content-length"), "{}", seen[0]);
        assert!(seen[1].contains("nuage-branch: preview\r\n") && seen[1].contains("content-type: application/json\r\n"), "{}", seen[1]);
        assert!(seen[1].ends_with("{}"), "{}", seen[1]);
        assert!(seen[2].contains("content-type: text/plain\r\n") && !seen[2].contains("application/json\r\n\r\n"), "{}", seen[2]);
        // No server any more: said with the address, without the token.
        let e = c.request("GET", "/v1/ping", &[], b"").unwrap_err();
        assert!(e.contains("http://127.0.0.1:") && !e.contains("secret"), "{e}");
    }
}
