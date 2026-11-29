//! What the tests of sockets share: an application served by the real
//! engine on a port of its own, and a WebSocket client that writes its
//! frames by hand.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use facile::http::Request;
use facile::runtime::Runtime;
use facile::server::{self, ws, Service};
use facile::testing::parse_response;

// ----- a server on a port of its own ----------------------------------------

/// The application as the engine runs it, telling which workers accepted sockets.
pub struct Watched {
    inner: Box<dyn Service>,
    worker: usize,
    accepted: Arc<Mutex<Vec<usize>>>,
}

impl Service for Watched {
    fn handle(&mut self, req: &Request, out: &mut Vec<u8>) {
        self.inner.handle(req, out)
    }

    fn after_turn(&mut self) {
        self.inner.after_turn()
    }

    fn refused(&mut self, req: &Request, status: u16, out: &mut Vec<u8>) -> bool {
        self.inner.refused(req, status, out)
    }

    fn hub(&self) -> Option<Arc<ws::Hub>> {
        self.inner.hub()
    }

    fn tail(&mut self) -> Option<server::Tail> {
        self.inner.tail()
    }

    fn wait(&self, most: Duration) -> Duration {
        self.inner.wait(most)
    }

    fn accepted(&mut self) -> Option<ws::Accepted> {
        let a = self.inner.accepted();
        if a.is_some() {
            self.accepted.lock().unwrap().push(self.worker);
        }
        a
    }

    fn socket(&mut self, socket: &mut ws::Out<'_>, req: &Request, state: &mut dyn std::any::Any, event: ws::Event<'_>) {
        self.inner.socket(socket, req, state, event)
    }
}

pub struct Server {
    pub port: u16,
    /// The worker of each socket accepted, in order.
    pub accepted: Arc<Mutex<Vec<usize>>>,
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

pub fn wait_for(port: u16) {
    let started = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(started.elapsed() < Duration::from_secs(20), "the server does not listen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Serves the application at `entry` with this many workers, until the tests end.
pub fn serve_entry(entry: PathBuf, workers: usize) -> Server {
    serve_config(entry, server::Config { workers, ..server::Config::default() })
}

/// Serves the application at `entry` as `config` says, on a free port of this machine.
pub fn serve_config(entry: PathBuf, mut config: server::Config) -> Server {
    // Loaded once first, as `facile serve` does: the database, `on_start`.
    let first = entry.clone();
    super::on_worker(move || {
        let mut rt = Runtime::load(&first, false).expect("the application loads");
        rt.start(true).expect("it starts");
    });
    let port = free_port();
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let seen = accepted.clone();
    config.addr = SocketAddr::from(([127, 0, 0, 1], port));
    if let Some(redirect) = config.redirect.as_mut() {
        redirect.port = port;
    }
    std::thread::spawn(move || {
        server::serve(config, move |worker| {
            let mut rt = Runtime::load(&entry, true).expect("the application loads");
            rt.start(false).expect("it starts");
            Box::new(Watched { inner: rt.into_service(), worker, accepted: seen.clone() })
        })
        .expect("the server listens");
    });
    wait_for(port);
    Server { port, accepted }
}

pub fn write_app(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-test-ws-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ry"), source).unwrap();
    dir.join("app.ry")
}

pub fn serve(name: &str, source: &str, workers: usize) -> Server {
    serve_entry(write_app(name, source), workers)
}

// ----- a client that writes its frames by hand --------------------------------

#[derive(Debug, PartialEq, Clone)]
pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// The code (0 without one) and the reason.
    Close(u16, String),
}

pub struct Client<S = TcpStream> {
    pub stream: S,
    pub buf: Vec<u8>,
}

/// A frame as a client sends it: `first` is the first byte (FIN and the opcode).
pub fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
    let mask = [0x37, 0xfa, 0x21, 0x3d];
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

pub const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// Sends a handshake: the head of the answer, and what followed it.
pub fn handshake(port: u16, target: &str, headers: &[(&str, &str)]) -> (TcpStream, String, Vec<u8>) {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.set_nodelay(true).unwrap();
    handshake_on(stream, port, target, headers)
}

/// Sends a handshake on a connection that is open (a TLS one, say).
pub fn handshake_on<S: Read + Write>(mut stream: S, port: u16, target: &str, headers: &[(&str, &str)]) -> (S, String, Vec<u8>) {
    let mut head = format!("GET {target} HTTP/1.1\r\n");
    let mut given = |name: &str, value: &str| {
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    };
    given("Host", &format!("localhost:{port}"));
    given("User-Agent", "facile-tests");
    given("Upgrade", "websocket");
    given("Connection", "Upgrade");
    given("Sec-WebSocket-Key", KEY);
    given("Sec-WebSocket-Version", "13");
    for (k, v) in headers {
        // An empty value leaves the header out.
        if !v.is_empty() {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk).expect("the answer to the handshake");
        assert!(n > 0, "the server closed before answering: {:?}", String::from_utf8_lossy(&buf));
        buf.extend_from_slice(&chunk[..n]);
    };
    let rest = buf.split_off(end);
    (stream, String::from_utf8_lossy(&buf).into_owned(), rest)
}

/// The status and the whole answer of a handshake that is expected to be refused.
pub fn refused(port: u16, target: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let (mut stream, mut head, rest) = handshake(port, target, headers);
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    assert_ne!(status, 101, "the handshake was accepted: {head}");
    head.push_str(&String::from_utf8_lossy(&rest));
    // The body, when its end has not arrived with the head.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut more = [0u8; 4096];
    if let Ok(n) = stream.read(&mut more) {
        head.push_str(&String::from_utf8_lossy(&more[..n]));
    }
    (status, head.to_ascii_lowercase())
}

impl Client {
    pub fn connect(port: u16, target: &str) -> Client {
        Client::connect_with(port, target, &[]).0
    }

    /// The socket, and the head of the `101` answer.
    pub fn connect_with(port: u16, target: &str, headers: &[(&str, &str)]) -> (Client, String) {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.set_nodelay(true).unwrap();
        Client::over(stream, port, target, headers)
    }
}

impl<S: Read + Write> Client<S> {
    /// A socket on a connection that is open (a TLS one, say), and the head of the `101` answer.
    pub fn over(stream: S, port: u16, target: &str, headers: &[(&str, &str)]) -> (Client<S>, String) {
        let (stream, head, rest) = handshake_on(stream, port, target, headers);
        assert!(head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"), "{head}");
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("\r\nupgrade: websocket\r\n") && lower.contains("\r\nconnection: upgrade\r\n"), "{head}");
        // The key of RFC 6455 and its answer.
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key")) {
            assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{head}");
        }
        (Client { stream, buf: rest }, lower)
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    pub fn frame(&mut self, first: u8, payload: &[u8]) {
        self.raw(&masked(first, payload));
    }

    pub fn text(&mut self, text: &str) {
        self.frame(0x81, text.as_bytes());
    }

    pub fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        self.frame(0x88, &payload);
    }

    /// Reads until `n` bytes wait. False when the server closed the connection first.
    pub fn fill(&mut self, n: usize) -> bool {
        while self.buf.len() < n {
            let mut chunk = [0u8; 65536];
            match self.stream.read(&mut chunk) {
                Ok(0) => return false,
                Ok(k) => self.buf.extend_from_slice(&chunk[..k]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof) => return false,
                Err(e) => panic!("no frame arrived: {e}"),
            }
        }
        true
    }

    /// The next frame, or `None` when the server closed the connection.
    pub fn next(&mut self) -> Option<Frame> {
        if !self.fill(2) {
            return None;
        }
        let (first, second) = (self.buf[0], self.buf[1]);
        assert_eq!(first & 0x70, 0, "reserved bits");
        assert_eq!(first & 0x80, 0x80, "the server sends whole frames");
        assert_eq!(second & 0x80, 0, "a server does not mask");
        let (len, at) = match second & 0x7f {
            126 => {
                assert!(self.fill(4));
                (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4)
            }
            127 => {
                assert!(self.fill(10));
                (u64::from_be_bytes(self.buf[2..10].try_into().unwrap()) as usize, 10)
            }
            n => (n as usize, 2),
        };
        assert!(self.fill(at + len), "a frame cut short");
        let payload: Vec<u8> = self.buf[at..at + len].to_vec();
        self.buf.drain(..at + len);
        Some(match first & 0x0f {
            1 => Frame::Text(String::from_utf8(payload).expect("texts are UTF-8")),
            2 => Frame::Binary(payload),
            8 if payload.is_empty() => Frame::Close(0, String::new()),
            8 => Frame::Close(u16::from_be_bytes([payload[0], payload[1]]), String::from_utf8_lossy(&payload[2..]).into_owned()),
            9 => Frame::Ping(payload),
            10 => Frame::Pong(payload),
            op => panic!("opcode {op}"),
        })
    }

    /// The next text message.
    pub fn read_text(&mut self) -> String {
        match self.next() {
            Some(Frame::Text(t)) => t,
            other => panic!("a text was expected, not {other:?}"),
        }
    }

    /// The close frame the server sends next.
    pub fn read_close(&mut self) -> (u16, String) {
        match self.next() {
            Some(Frame::Close(code, reason)) => (code, reason),
            other => panic!("a close was expected, not {other:?}"),
        }
    }

    /// Whether the server closed the connection (nothing more arrives).
    pub fn ended(&mut self) -> bool {
        self.next().is_none()
    }
}

/// An ordinary request on a connection of its own.
pub fn http(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> super::Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut head = format!(
        "{method} {target} HTTP/1.1\r\nHost: localhost:{port}\r\nUser-Agent: facile-tests\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let (status, headers, body) = parse_response(&bytes);
    super::Answer { status, headers, body }
}

/// Waits until `f` is true (the server works on other threads).
pub fn eventually(what: &str, f: impl Fn() -> bool) {
    let started = Instant::now();
    while !f() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
