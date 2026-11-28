//! WebSocket against the real engine, with a client that writes its frames
//! by hand: handshakes accepted and refused, messages in one frame and in
//! several, pings, closes and their codes, limits, rooms shared by the
//! workers, and an ordinary route that publishes to a room.

mod support;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use facile::http::Request;
use facile::runtime::Runtime;
use facile::server::{self, ws, Service};
use facile::testing::parse_response;

// ----- a server on a port of its own ----------------------------------------

/// The application as the engine runs it, telling which workers accepted sockets.
struct Watched {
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

    fn hub(&self) -> Option<Arc<ws::Hub>> {
        self.inner.hub()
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

struct Server {
    port: u16,
    /// The worker of each socket accepted, in order.
    accepted: Arc<Mutex<Vec<usize>>>,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn wait_for(port: u16) {
    let started = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(started.elapsed() < Duration::from_secs(20), "the server does not listen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Serves the application at `entry` with this many workers, until the tests end.
fn serve_entry(entry: PathBuf, workers: usize) -> Server {
    // Loaded once first, as `facile serve` does: the database, `on_start`.
    let first = entry.clone();
    support::on_worker(move || {
        let mut rt = Runtime::load(&first, false).expect("the application loads");
        rt.start(true).expect("it starts");
    });
    let port = free_port();
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let seen = accepted.clone();
    std::thread::spawn(move || {
        let config = server::Config { addr: SocketAddr::from(([127, 0, 0, 1], port)), workers, ..server::Config::default() };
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

fn write_app(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-test-ws-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ry"), source).unwrap();
    dir.join("app.ry")
}

fn serve(name: &str, source: &str, workers: usize) -> Server {
    serve_entry(write_app(name, source), workers)
}

// ----- a client that writes its frames by hand --------------------------------

#[derive(Debug, PartialEq, Clone)]
enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// The code (0 without one) and the reason.
    Close(u16, String),
}

struct Client {
    stream: TcpStream,
    buf: Vec<u8>,
}

/// A frame as a client sends it: `first` is the first byte (FIN and the opcode).
fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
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

const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// Sends a handshake: the head of the answer, and what followed it.
fn handshake(port: u16, target: &str, headers: &[(&str, &str)]) -> (TcpStream, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.set_nodelay(true).unwrap();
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
fn refused(port: u16, target: &str, headers: &[(&str, &str)]) -> (u16, String) {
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
    fn connect(port: u16, target: &str) -> Client {
        Client::connect_with(port, target, &[]).0
    }

    /// The socket, and the head of the `101` answer.
    fn connect_with(port: u16, target: &str, headers: &[(&str, &str)]) -> (Client, String) {
        let (stream, head, rest) = handshake(port, target, headers);
        assert!(head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"), "{head}");
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("\r\nupgrade: websocket\r\n") && lower.contains("\r\nconnection: upgrade\r\n"), "{head}");
        // The key of RFC 6455 and its answer.
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key")) {
            assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{head}");
        }
        (Client { stream, buf: rest }, lower)
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    fn frame(&mut self, first: u8, payload: &[u8]) {
        self.raw(&masked(first, payload));
    }

    fn text(&mut self, text: &str) {
        self.frame(0x81, text.as_bytes());
    }

    fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        self.frame(0x88, &payload);
    }

    /// Reads until `n` bytes wait. False when the server closed the connection first.
    fn fill(&mut self, n: usize) -> bool {
        while self.buf.len() < n {
            let mut chunk = [0u8; 65536];
            match self.stream.read(&mut chunk) {
                Ok(0) => return false,
                Ok(k) => self.buf.extend_from_slice(&chunk[..k]),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return false,
                Err(e) => panic!("no frame arrived: {e}"),
            }
        }
        true
    }

    /// The next frame, or `None` when the server closed the connection.
    fn next(&mut self) -> Option<Frame> {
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
    fn read_text(&mut self) -> String {
        match self.next() {
            Some(Frame::Text(t)) => t,
            other => panic!("a text was expected, not {other:?}"),
        }
    }

    /// The close frame the server sends next.
    fn read_close(&mut self) -> (u16, String) {
        match self.next() {
            Some(Frame::Close(code, reason)) => (code, reason),
            other => panic!("a close was expected, not {other:?}"),
        }
    }

    /// Whether the server closed the connection (nothing more arrives).
    fn ended(&mut self) -> bool {
        self.next().is_none()
    }
}

/// An ordinary request on a connection of its own.
fn http(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> support::Answer {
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
    support::Answer { status, headers, body }
}

/// Waits until `f` is true (the server works on other threads).
fn eventually(what: &str, f: impl Fn() -> bool) {
    let started = Instant::now();
    while !f() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ----- the applications ---------------------------------------------------------

const SOCKETS: &str = r#"
fn echo(event) = match event.type
  :message -> if event.binary then [ws.send_binary(event.data)] else [ws.send("echo: {event.text}")]
  _ -> []
end

fn game(event) = match event.type
  :message -> match event.json()
    Ok(move) -> [ws.send({ok: true x: move.x y: move.y})]
    Err(e) -> [ws.send_json({ok: false error: e})]
  end
  _ -> []
end

fn hello(event) = match event.type
  :open -> [ws.send("hello {event.req.member}") ws.send_json("a text")]
  _ -> []
end

fn only_members(req next) = match req.header("x-member")
  Some(name) -> next({..req member: name})
  None -> Err(:unauthorized)
end

fn room(event)
  name = event.req.params.name
  here = event.req.params.room
  match event.type
    :open -> [ws.join(here) ws.broadcast(here "* {name} joined")]
    :message -> match event.text
      "/quit" -> [ws.send("bye") ws.close(4001 "quit") ws.send("never sent")]
      "/leave" -> [ws.leave(here) ws.send("left")]
      "/join" -> [ws.join(here) ws.join("side") ws.send("joined")]
      "/rooms" -> [ws.send(event.rooms)]
      "/others" -> [ws.broadcast(here "{name} to the others" {except: event.id})]
      "/bytes" -> [ws.broadcast(here bytes("abc") {binary: true})]
      "/boom" -> [ws.send("before") ws.send(1 // 0)]
      "/wrong" -> "not a list of actions"
      "/nothing" -> ()
      "/agent" -> [ws.send(unwrap_or(event.req.header("user-agent") "none"))]
      said -> [ws.broadcast(here "{name}: {said}")]
    end
    :close -> [ws.broadcast(here "* {name} left ({event.code} {event.reason})")]
  end
end

fn notify(req) = match req.json()
  Ok(notice) -> {reached: ws.publish(req.query.room notice.text)}
  Err(e) -> Err(e)
end

fn tick(req) = {reached: ws.publish(req.query.room "tick")}
fn others(req) = {reached: ws.publish(req.query.room {from: "http"} {except: parse_int(req.query.id) |> unwrap_or(0)})}
fn online(req) = {online: ws.count(req.query.room)}
fn plain(req) = "plain"

live = app("Live") |> on_ws("/echo" echo)

app("Sockets")
  |> on_ws("/echo" echo)
  |> on_ws("/game" game)
  |> on_ws("/room/:room/:name" room)
  |> on_ws("/small" echo {max_message: 64})
  |> on_ws("/any" echo {origins: :any})
  |> on_ws("/partner" echo {origins: ["https://partner.example" :same]})
  |> on_ws("/spoken" echo {protocols: ["chat.v2" "chat.v1"]})
  |> on_ws("/few" echo {max_connections: 2})
  |> on_ws("/quiet/:room/:name" room {idle: 1 ping: 0})
  |> on_ws("/pinged" echo {ping: 1})
  |> on_ws("/members" hello {middlewares: [only_members]})
  |> on_ws("/limited" echo {middlewares: [mw.rate_limit(2)]})
  |> mount("/live" live)
  |> on_post("/notify" notify)
  |> on_get("/tick" tick)
  |> on_get("/others" others)
  |> on_get("/online" online)
  |> on_get("/plain" plain)
"#;

fn sockets() -> u16 {
    static SERVER: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *SERVER.get_or_init(|| serve("sockets", SOCKETS, 2).port)
}

// ----- handshakes ---------------------------------------------------------------

#[test]
fn a_handshake_opens_a_socket_and_plain_requests_are_told_to_upgrade() {
    let port = sockets();
    let mut c = Client::connect(port, "/echo");
    c.text("hello");
    assert_eq!(c.read_text(), "echo: hello");
    // Header names and values have no case; a mounted application has its sockets too.
    let (mut c, _) = Client::connect_with(port, "/live/echo", &[("upgrade", "WebSocket"), ("connection", "keep-alive, UPGRADE")]);
    c.text("mounted");
    assert_eq!(c.read_text(), "echo: mounted");
    // A browser that opens the address, a program that asks for it.
    let a = http(port, "GET", "/echo", &[], "");
    assert_eq!((a.status, a.header("upgrade")), (426, Some("websocket")), "{}", a.body);
    assert!(a.body.contains("ws://"), "{}", a.body);
    assert_eq!(http(port, "POST", "/echo", &[], "x").status, 405);
    // The other routes still answer.
    assert_eq!(http(port, "GET", "/plain", &[], "").body, "plain");
}

#[test]
fn handshakes_that_are_not_right_are_refused() {
    let port = sockets();
    // Another version: the answer names the one spoken here.
    let (status, answer) = refused(port, "/echo", &[("Sec-WebSocket-Version", "8")]);
    assert_eq!(status, 426);
    assert!(answer.contains("sec-websocket-version: 13"), "{answer}");
    // No key, or a key that is not sixteen bytes.
    assert_eq!(refused(port, "/echo", &[("Sec-WebSocket-Key", "")]).0, 400);
    assert_eq!(refused(port, "/echo", &[("Sec-WebSocket-Key", "c2hvcnQ=")]).0, 400);
    assert_eq!(refused(port, "/echo", &[("Sec-WebSocket-Key", "not base64 at all!")]).0, 400);
    // `Upgrade` without `Connection: upgrade` is an ordinary request.
    assert_eq!(refused(port, "/echo", &[("Connection", "keep-alive")]).0, 426);
    assert_eq!(refused(port, "/echo", &[("Upgrade", "h2c")]).0, 426);
    // No route there.
    assert_eq!(refused(port, "/nowhere", &[]).0, 404);
    // After a refusal the connection still speaks HTTP: nothing was upgraded.
    let (mut stream, head, _) = handshake(port, "/echo", &[("Sec-WebSocket-Version", "8")]);
    assert!(head.starts_with("HTTP/1.1 426"), "{head}");
    let mut drop = [0u8; 4096];
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = stream.read(&mut drop);
    stream.write_all(format!("GET /plain HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    assert_eq!(parse_response(&bytes).2, "plain");
}

#[test]
fn only_pages_of_allowed_origins_open_a_socket() {
    let port = sockets();
    let same = format!("http://localhost:{port}");
    // The application's own pages, and the programs that are not browsers (no Origin).
    Client::connect_with(port, "/echo", &[("Origin", &same)]);
    Client::connect_with(port, "/echo", &[("Origin", &same.to_uppercase().replace("HTTP", "http"))]);
    Client::connect(port, "/echo");
    // A page of another site, which the browser would send the cookies with.
    for origin in ["https://evil.example", "null", &format!("http://localhost:{}", port + 1), "http://localhost.evil.example"] {
        let (status, answer) = refused(port, "/echo", &[("Origin", origin)]);
        assert_eq!(status, 403, "{origin}: {answer}");
        assert!(answer.contains("origin"), "{answer}");
    }
    // `origins`: the sites named, `:same` among them, or every site.
    Client::connect_with(port, "/partner", &[("Origin", "https://partner.example")]);
    Client::connect_with(port, "/partner", &[("Origin", "https://PARTNER.example/")]);
    Client::connect_with(port, "/partner", &[("Origin", &same)]);
    assert_eq!(refused(port, "/partner", &[("Origin", "https://evil.example")]).0, 403);
    assert_eq!(refused(port, "/partner", &[("Origin", "https://partner.example.evil.example")]).0, 403);
    Client::connect_with(port, "/any", &[("Origin", "https://anything.example")]);
}

#[test]
fn subprotocols() {
    let port = sockets();
    // The first one the client offers that the route speaks.
    let (_, head) = Client::connect_with(port, "/spoken", &[("Sec-WebSocket-Protocol", "soap, chat.v1, chat.v2")]);
    assert!(head.contains("\r\nsec-websocket-protocol: chat.v1\r\n"), "{head}");
    let (_, head) = Client::connect_with(port, "/spoken", &[("Sec-WebSocket-Protocol", "soap")]);
    assert!(!head.contains("sec-websocket-protocol"), "{head}");
    let (_, head) = Client::connect_with(port, "/echo", &[("Sec-WebSocket-Protocol", "chat.v1")]);
    assert!(!head.contains("sec-websocket-protocol"), "{head}");
}

#[test]
fn middlewares_run_before_the_socket_opens() {
    let port = sockets();
    // Written in Rythme: one that answers without `next` refuses the socket...
    let (status, _) = refused(port, "/members", &[]);
    assert_eq!(status, 401);
    // ...and what it adds to the request is in the events.
    let (mut c, _) = Client::connect_with(port, "/members", &[("X-Member", "Ada")]);
    assert_eq!(c.read_text(), "hello Ada");
    assert_eq!(c.read_text(), "\"a text\"", "`ws.send_json` sends a text with its quotes");
    // One of `mw`, for this route only: two handshakes a minute.
    Client::connect(port, "/limited");
    Client::connect(port, "/limited");
    let (status, answer) = refused(port, "/limited", &[]);
    assert_eq!(status, 429, "{answer}");
    Client::connect(port, "/echo");
}

const SHIELDED: &str = r#"
fn echo(event) = match event.type
  :message -> [ws.send(event.text)]
  _ -> []
end

app("Shielded")
  |> on_ws("/echo" echo)
  |> middleware(mw.shield({rate_limit: 4}))
"#;

#[test]
fn the_shield_guards_the_handshake() {
    let port = serve("shielded", SHIELDED, 2).port;
    // The firewall reads the target, the robots are known by their agent.
    let (status, _) = refused(port, "/echo?q=<script>alert(1)</script>", &[]);
    assert_eq!(status, 403);
    assert_eq!(refused(port, "/echo", &[("User-Agent", "sqlmap/1.7")]).0, 404);
    // The rate limit counts handshakes like any request: four a minute here, on both workers.
    let mut open = Vec::new();
    let mut last = 0;
    for _ in 0..6 {
        let (stream, head, _) = handshake(port, "/echo", &[]);
        last = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        open.push(stream);
    }
    assert_eq!(last, 429, "the sixth handshake of the minute");
}

// ----- messages -----------------------------------------------------------------

#[test]
fn text_binary_and_json_messages() {
    let port = sockets();
    let mut c = Client::connect(port, "/echo");
    c.text("");
    assert_eq!(c.read_text(), "echo: ");
    c.text("héllo ✓");
    assert_eq!(c.read_text(), "echo: héllo ✓");
    // Lengths written on one, two and eight bytes.
    for n in [125usize, 126, 65535, 65536, 200_000] {
        let text = "x".repeat(n);
        c.text(&text);
        assert_eq!(c.read_text().len(), n + 6, "{n}");
    }
    c.frame(0x82, &[0, 1, 2, 250, 255]);
    assert_eq!(c.next(), Some(Frame::Binary(vec![0, 1, 2, 250, 255])));
    // Several frames written at once are answered in order.
    let mut burst = Vec::new();
    for i in 0..50 {
        burst.extend(masked(0x81, format!("n{i}").as_bytes()));
    }
    c.raw(&burst);
    for i in 0..50 {
        assert_eq!(c.read_text(), format!("echo: n{i}"));
    }
    // JSON: `event.json()` reads the message, a record is sent as JSON.
    let mut g = Client::connect(port, "/game");
    g.text(r#"{"x": 3, "y": 4}"#);
    assert_eq!(g.read_text(), r#"{"ok":true,"x":3,"y":4}"#);
    g.text("{not json");
    let answer = g.read_text();
    assert!(answer.starts_with(r#"{"ok":false,"error":"the message is not JSON"#), "{answer}");
}

#[test]
fn messages_in_several_frames_and_pings_between_them() {
    let port = sockets();
    let mut c = Client::connect(port, "/echo");
    c.frame(0x01, b"frag");
    c.frame(0x00, "men".as_bytes());
    // A control frame may come between the frames of a message.
    c.frame(0x89, b"are you there");
    assert_eq!(c.next(), Some(Frame::Pong(b"are you there".to_vec())));
    c.frame(0x80, b"ted");
    assert_eq!(c.read_text(), "echo: fragmented");
    // A character cut between two frames is whole once the message is.
    let euro = "€".as_bytes();
    c.frame(0x01, &euro[..1]);
    c.frame(0x80, &euro[1..]);
    assert_eq!(c.read_text(), "echo: €");
    // A binary message in three frames, the last one empty.
    c.frame(0x02, &[1, 2]);
    c.frame(0x00, &[3]);
    c.frame(0x80, &[]);
    assert_eq!(c.next(), Some(Frame::Binary(vec![1, 2, 3])));
    // A frame that arrives byte by byte.
    for b in masked(0x81, b"slowly") {
        c.raw(&[b]);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(c.read_text(), "echo: slowly");
    // An unsolicited pong is ignored; an empty ping is answered.
    c.frame(0x8a, b"nobody asked");
    c.frame(0x89, b"");
    assert_eq!(c.next(), Some(Frame::Pong(Vec::new())));
}

// ----- closing ------------------------------------------------------------------

#[test]
fn closes_and_their_codes() {
    let port = sockets();
    // The client closes: its code is answered, then the connection ends.
    let mut c = Client::connect(port, "/echo");
    c.close(1000, "done");
    assert_eq!(c.read_close(), (1000, String::new()));
    assert!(c.ended());
    // Without a code: a normal close is answered.
    let mut c = Client::connect(port, "/echo");
    c.frame(0x88, &[]);
    assert_eq!(c.read_close().0, 1000);
    assert!(c.ended());
    // A code of the application.
    let mut c = Client::connect(port, "/echo");
    c.close(4321, "mine");
    assert_eq!(c.read_close().0, 4321);
    // Codes that may not travel, a close of one byte, a reason that is not UTF-8.
    for (payload, code) in [
        (vec![0x03, 0xed], 1002),
        (vec![0x03, 0xee], 1002),
        (vec![0x00, 0x01], 1002),
        (vec![0x03], 1002),
        (vec![0x03, 0xe8, 0xff, 0xfe], 1007),
    ] {
        let mut c = Client::connect(port, "/echo");
        c.frame(0x88, &payload);
        assert_eq!(c.read_close().0, code, "{payload:?}");
        assert!(c.ended());
    }
    // The handler closes: what it sent before arrives, what follows the close does not.
    let mut c = Client::connect(port, "/room/closes/zoe");
    assert_eq!(c.read_text(), "* zoe joined");
    c.text("/quit");
    assert_eq!(c.read_text(), "bye");
    assert_eq!(c.read_close(), (4001, "quit".to_string()));
    c.text("after the close");
    c.close(4001, "");
    assert!(c.ended(), "nothing is sent after a close, and the connection ends once the client answered");
}

#[test]
fn what_a_client_may_not_send_ends_the_socket() {
    let port = sockets();
    let cases: Vec<(&str, Vec<u8>, u16)> = vec![
        ("a frame that is not masked", vec![0x81, 0x02, b'h', b'i'], 1002),
        ("a reserved bit", masked(0xc1, b"hi"), 1002),
        ("an unknown opcode", masked(0x83, b"hi"), 1002),
        ("a continuation of nothing", masked(0x80, b"hi"), 1002),
        ("a ping in two frames", masked(0x09, b"hi"), 1002),
        ("a ping of more than 125 bytes", masked(0x89, &[b'x'; 126]), 1002),
        ("a text that is not UTF-8", masked(0x81, &[0xff, 0xfe, 0xfd]), 1007),
        ("a length of more than 63 bits", vec![0x81, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1, 2, 3, 4], 1009),
    ];
    for (what, bytes, code) in cases {
        let mut c = Client::connect(port, "/echo");
        c.raw(&bytes);
        assert_eq!(c.read_close().0, code, "{what}");
        assert!(c.ended(), "{what}");
    }
    // A new message before the end of the one in several frames.
    let mut c = Client::connect(port, "/echo");
    c.frame(0x01, b"first");
    c.frame(0x81, b"second");
    assert_eq!(c.read_close().0, 1002);
    // A text in several frames that is not UTF-8 once whole.
    let mut c = Client::connect(port, "/echo");
    c.frame(0x01, &[0xe2, 0x82]);
    c.frame(0x80, &[0x28]);
    assert_eq!(c.read_close().0, 1007);
    // The server still answers the others.
    let mut c = Client::connect(port, "/echo");
    c.text("still here");
    assert_eq!(c.read_text(), "echo: still here");
}

#[test]
fn a_handler_that_fails_closes_its_socket_only() {
    let port = sockets();
    let mut a = Client::connect(port, "/room/fails/ada");
    assert_eq!(a.read_text(), "* ada joined");
    let mut b = Client::connect(port, "/room/fails/bob");
    assert_eq!(b.read_text(), "* bob joined");
    assert_eq!(a.read_text(), "* bob joined");
    // An error of Rythme: nothing of the list is done, the socket is told 1011.
    b.text("/boom");
    assert_eq!(b.read_close().0, 1011);
    assert_eq!(a.read_text(), "* bob left (1011 )");
    // What is returned is not a list of actions.
    let mut b = Client::connect(port, "/room/fails/bob");
    assert_eq!(b.read_text(), "* bob joined");
    assert_eq!(a.read_text(), "* bob joined");
    b.text("/wrong");
    assert_eq!(b.read_close().0, 1011);
    assert_eq!(a.read_text(), "* bob left (1011 )");
    // `()` is nothing to do, and the socket lives.
    a.text("/nothing");
    a.text("still here");
    assert_eq!(a.read_text(), "ada: still here");
    // The request of the handshake is still read in later events.
    a.text("/agent");
    assert_eq!(a.read_text(), "facile-tests");
}

// ----- limits -------------------------------------------------------------------

#[test]
fn a_message_too_big_is_refused() {
    let port = sockets();
    let mut c = Client::connect(port, "/small");
    c.text(&"x".repeat(64));
    assert_eq!(c.read_text().len(), 70);
    // One byte more: said at once, and the frame is dropped as it arrives.
    c.text(&"x".repeat(65));
    assert_eq!(c.read_close().0, 1009);
    c.close(1009, "");
    assert!(c.ended());
    // In several frames: the sum counts.
    let mut c = Client::connect(port, "/small");
    c.frame(0x01, &[b'x'; 40]);
    c.frame(0x80, &[b'x'; 25]);
    assert_eq!(c.read_close().0, 1009);
    // A frame that announces far more than it will ever send: refused on its head.
    let mut c = Client::connect(port, "/small");
    c.raw(&[0x81, 0xfe, 0xff, 0xff, 1, 2, 3, 4]);
    assert_eq!(c.read_close().0, 1009);
    // The default is 1 MiB.
    let mut c = Client::connect(port, "/echo");
    c.text(&"x".repeat((1 << 20) - 6));
    assert_eq!(c.read_text().len(), 1 << 20);
    c.raw(&masked(0x81, &vec![b'x'; (1 << 20) + 1])[..4096]);
    assert_eq!(c.read_close().0, 1009);
}

#[test]
fn a_route_has_its_most_sockets() {
    let port = sockets();
    let a = Client::connect(port, "/few");
    let _b = Client::connect(port, "/few");
    let (status, answer) = refused(port, "/few", &[]);
    assert_eq!(status, 503, "{answer}");
    assert!(answer.contains("retry-after: 5"), "{answer}");
    // The other routes count their own.
    Client::connect(port, "/echo");
    // A socket that ends leaves its place.
    drop(a);
    eventually("the place of a closed socket is free again", || {
        let (_, head, _) = handshake(port, "/few", &[]);
        head.starts_with("HTTP/1.1 101")
    });
}

#[test]
fn silent_sockets_are_pinged_and_closed() {
    let port = sockets();
    // `ping: 1`: a ping each second of silence; answered, the socket lives.
    let mut c = Client::connect(port, "/pinged");
    let started = Instant::now();
    assert_eq!(c.next(), Some(Frame::Ping(Vec::new())));
    assert!(started.elapsed() >= Duration::from_millis(900) && started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    c.frame(0x8a, b"");
    c.text("alive");
    assert_eq!(c.read_text(), "echo: alive");
    // `idle: 1`: a socket from which nothing arrives is closed, and its handler told.
    let mut watcher = Client::connect(port, "/quiet/silence/watcher");
    assert_eq!(watcher.read_text(), "* watcher joined");
    let mut quiet = Client::connect(port, "/quiet/silence/quiet");
    assert_eq!(quiet.read_text(), "* quiet joined");
    assert_eq!(watcher.read_text(), "* quiet joined");
    // The watcher talks, and stays; a pong counts as a sign of life too.
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(400));
        watcher.frame(0x8a, b"");
    }
    assert_eq!(quiet.read_close(), (1001, "idle".to_string()));
    assert_eq!(watcher.read_text(), "* quiet left (1001 idle)");
    watcher.text("alone");
    assert_eq!(watcher.read_text(), "watcher: alone");
}

// ----- rooms --------------------------------------------------------------------

/// Sockets in the room until both workers have some.
fn on_both_workers(server: &Server, path: impl Fn(usize) -> String) -> Vec<Client> {
    let mut clients: Vec<Client> = Vec::new();
    loop {
        let i = clients.len();
        let mut c = Client::connect(server.port, &path(i));
        // Everyone is told, the newcomer too.
        for other in clients.iter_mut() {
            assert_eq!(other.read_text(), format!("* c{i} joined"));
        }
        assert_eq!(c.read_text(), format!("* c{i} joined"));
        clients.push(c);
        let accepted = server.accepted.lock().unwrap();
        if clients.len() >= 4 && accepted.contains(&0) && accepted.contains(&1) {
            return clients;
        }
        assert!(clients.len() < 64, "every connection went to the same worker");
    }
}

#[test]
fn a_room_reaches_the_sockets_of_every_worker_in_order() {
    let server = serve("rooms", SOCKETS, 2);
    let port = server.port;
    let mut clients = on_both_workers(&server, |i| format!("/room/hall/c{i}"));
    let n = clients.len();
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, format!("{{\"online\":{n}}}"));
    // One speaks: all hear it, the speaker too.
    clients[0].text("hello");
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), "c0: hello");
    }
    // `except`: all but the speaker; a binary broadcast.
    clients[1].text("/others");
    clients[1].text("/bytes");
    for (i, c) in clients.iter_mut().enumerate() {
        if i != 1 {
            assert_eq!(c.read_text(), "c1 to the others");
        }
        assert_eq!(c.next(), Some(Frame::Binary(b"abc".to_vec())));
    }
    // Two speak at once, from two workers: everyone hears the same conversation, in the same order.
    let (first, last) = (0, n - 1);
    let mut burst_a = Vec::new();
    let mut burst_b = Vec::new();
    for i in 0..200 {
        burst_a.extend(masked(0x81, format!("a{i}").as_bytes()));
        burst_b.extend(masked(0x81, format!("b{i}").as_bytes()));
    }
    clients[first].raw(&burst_a);
    clients[last].raw(&burst_b);
    let heard: Vec<Vec<String>> = clients.iter_mut().map(|c| (0..400).map(|_| c.read_text()).collect()).collect();
    for h in &heard[1..] {
        assert_eq!(h, &heard[0], "the same order for every socket");
    }
    let of = |who: &str| heard[0].iter().filter(|l| l.starts_with(who)).cloned().collect::<Vec<_>>();
    assert_eq!(of(&format!("c{first}: ")), (0..200).map(|i| format!("c{first}: a{i}")).collect::<Vec<_>>());
    assert_eq!(of(&format!("c{last}: ")), (0..200).map(|i| format!("c{last}: b{i}")).collect::<Vec<_>>());
    // Rooms: left, joined again (twice is once), and another one.
    clients[0].text("/rooms");
    assert_eq!(clients[0].read_text(), r#"["hall"]"#);
    clients[0].text("/leave");
    assert_eq!(clients[0].read_text(), "left");
    clients[0].text("/rooms");
    assert_eq!(clients[0].read_text(), "[]");
    clients[1].text("without c0");
    for c in clients.iter_mut().skip(1) {
        assert_eq!(c.read_text(), "c1: without c0");
    }
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, format!("{{\"online\":{}}}", n - 1));
    clients[0].text("/join");
    assert_eq!(clients[0].read_text(), "joined");
    clients[0].text("/join");
    assert_eq!(clients[0].read_text(), "joined");
    clients[0].text("/rooms");
    assert_eq!(clients[0].read_text(), r#"["hall","side"]"#);
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, format!("{{\"online\":{n}}}"));
    clients[1].text("with c0 again");
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), "c1: with c0 again", "one message each: joining twice is being there once");
    }
    // One leaves with a close, one is lost: the others are told, with the code.
    let mut gone = clients.pop().unwrap();
    gone.close(1000, "bye");
    assert_eq!(gone.read_close().0, 1000);
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), format!("* c{} left (1000 bye)", n - 1));
    }
    drop(clients.pop());
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), format!("* c{} left (1006 )", n - 2));
    }
    eventually("the room counts who is left", || {
        http(port, "GET", "/online?room=hall", &[], "").body == format!("{{\"online\":{}}}", n - 2)
    });
}

#[test]
fn an_ordinary_route_publishes_to_a_room() {
    let server = serve("publish", SOCKETS, 2);
    let port = server.port;
    let mut clients = on_both_workers(&server, |i| format!("/room/hall/c{i}"));
    let n = clients.len();
    // After a POST: every socket of the room, whichever worker answered the request.
    for round in 0..4 {
        let a = http(
            port,
            "POST",
            "/notify?room=hall",
            &[("content-type", "application/json")],
            &format!("{{\"text\": \"order {round} paid\"}}"),
        );
        assert_eq!((a.status, a.body.as_str()), (200, format!("{{\"reached\":{n}}}").as_str()));
        for c in clients.iter_mut() {
            assert_eq!(c.read_text(), format!("order {round} paid"));
        }
    }
    // A `GET` that publishes is never answered from the cache of pure responses:
    // each request publishes again. The same for what counts the sockets.
    for _ in 0..3 {
        assert_eq!(http(port, "GET", "/tick?room=hall", &[], "").body, format!("{{\"reached\":{n}}}"));
    }
    for c in clients.iter_mut() {
        for _ in 0..3 {
            assert_eq!(c.read_text(), "tick");
        }
    }
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, format!("{{\"online\":{n}}}"));
    drop(clients.pop());
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), format!("* c{} left (1006 )", n - 1));
    }
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, format!("{{\"online\":{}}}", n - 1));
    // A record is published as JSON; nobody in the room: nobody reached.
    assert_eq!(http(port, "GET", "/others?room=hall&id=0", &[], "").body, format!("{{\"reached\":{}}}", n - 1));
    for c in clients.iter_mut() {
        assert_eq!(c.read_text(), r#"{"from":"http"}"#);
    }
}

#[test]
fn a_socket_that_does_not_read_is_dropped() {
    let server = serve("slow", SOCKETS, 1);
    let port = server.port;
    let mut slow = Client::connect(port, "/room/hall/slow");
    assert_eq!(slow.read_text(), "* slow joined");
    let mut fast = Client::connect(port, "/room/hall/fast");
    assert_eq!(fast.read_text(), "* fast joined");
    // `fast` talks a lot and listens; `slow` reads nothing.
    let line = "y".repeat(60_000);
    let mut left = None;
    for _ in 0..600 {
        fast.text(&line);
        loop {
            match fast.read_text() {
                t if t.starts_with("* slow left") => left = Some(t),
                t => {
                    assert_eq!(t.len(), 60_006);
                    break;
                }
            }
        }
    }
    // 36 MB were sent to the room: `slow` let more than 8 MiB wait, and was removed.
    let left = left.expect("the socket that reads nothing was removed");
    assert_eq!(left, "* slow left (1006 )");
    assert_eq!(http(port, "GET", "/online?room=hall", &[], "").body, r#"{"online":1}"#);
    // What it reads now is what had left the server before it was removed
    // (the last frame may be cut), then the end.
    let mut read = slow.buf.len();
    let mut chunk = vec![0u8; 1 << 16];
    while let Ok(n) = slow.stream.read(&mut chunk) {
        if n == 0 {
            break;
        }
        read += n;
    }
    assert!(read > 60_000 && read < 30 << 20, "{read}");
    fast.text("still here");
    assert_eq!(fast.read_text(), "fast: still here");
}

// ----- accounts ------------------------------------------------------------------

const MEMBERS: &str = r#"
fn who(event) = match event.type
  :open -> match event.req.user()
    Some(u) -> [ws.join("members") ws.send("hello {u.name}")]
    None -> [ws.send("hello stranger") ws.close(4401 "log in first")]
  end
  :message -> match event.req.user()
    Some(u) -> [ws.broadcast("members" "{u.name}: {event.text}")]
    None -> []
  end
  _ -> []
end

fn visits(req)
  session = req.session()
  json({ok: true}) |> with_session({..session cart: 3})
end

fn cart(event) = match event.type
  :open -> [ws.send(event.req.session())]
  _ -> []
end

app("Members")
  |> auth.accounts({secret: "the key of the tests of the sockets, long enough" hasher: :fast_for_tests})
  |> on_ws("/who" who)
  |> on_ws("/members" who {middlewares: [auth.login_required]})
  |> on_ws("/cart" cart)
  |> on_get("/visit" visits)
"#;

/// The cookies a response sets, as a browser sends them back.
fn cookies(a: &support::Answer) -> String {
    a.all("set-cookie").iter().map(|line| line.split(';').next().unwrap_or("")).collect::<Vec<_>>().join("; ")
}

#[test]
fn the_user_and_the_session_of_the_handshake() {
    let port = serve("members", MEMBERS, 1).port;
    // Nobody is logged in: the socket opens, and its handler sees no user.
    let mut c = Client::connect(port, "/who");
    assert_eq!(c.read_text(), "hello stranger");
    assert_eq!(c.read_close(), (4401, "log in first".to_string()));
    // `auth.login_required` refuses the handshake itself.
    let (status, answer) = refused(port, "/members", &[]);
    assert!(status == 303 || status == 401, "{status} {answer}");
    // Signing up logs in: the cookie travels with the handshake.
    let form = "name=Ada&email=ada%40example.com&password=long%20enough%20here&password_confirmation=long%20enough%20here";
    let a = http(port, "POST", "/register", &[("content-type", "application/x-www-form-urlencoded")], form);
    assert_eq!(a.status, 303, "{}", a.body);
    let cookie = cookies(&a);
    assert!(cookie.contains("facile_user="), "{cookie}");
    for path in ["/who", "/members"] {
        let (mut c, _) = Client::connect_with(port, path, &[("Cookie", &cookie)]);
        assert_eq!(c.read_text(), "hello Ada", "{path}");
        // The user is read again at each event.
        c.text("here");
        assert_eq!(c.read_text(), "Ada: here");
    }
    // A cookie that was changed is no login.
    let changed = cookie.replacen(';', "x;", 1);
    assert_ne!(changed, cookie);
    let (mut c, _) = Client::connect_with(port, "/who", &[("Cookie", &changed)]);
    assert_eq!(c.read_text(), "hello stranger");
    // The session too.
    let a = http(port, "GET", "/visit", &[], "");
    let (mut c, _) = Client::connect_with(port, "/cart", &[("Cookie", &cookies(&a))]);
    assert_eq!(c.read_text(), r#"{"cart":3}"#);
}

// ----- the chat of the browser test ---------------------------------------------

#[test]
fn the_chat_application() {
    let server = serve_entry(support::apps().join("chat/app.ry"), 2);
    let port = server.port;
    let mut ada = Client::connect(port, "/chat/ada");
    assert_eq!(ada.read_text(), "* ada joined");
    let mut grace = Client::connect(port, "/chat/grace");
    assert_eq!(grace.read_text(), "* grace joined");
    assert_eq!(ada.read_text(), "* grace joined");
    ada.text("hello");
    assert_eq!(grace.read_text(), "ada: hello");
    assert_eq!(ada.read_text(), "ada: hello");
    let a = http(port, "POST", "/announce", &[("content-type", "application/json")], r#"{"text": "lunch"}"#);
    assert_eq!((a.status, a.body.as_str()), (200, r#"{"reached":2}"#));
    assert_eq!(ada.read_text(), "notice: lunch");
    assert_eq!(grace.read_text(), "notice: lunch");
    // The page: its island is there, and the policy of the shield lets it open its socket.
    let a = http(port, "GET", "/?name=ada", &[], "");
    assert!(a.body.contains("<facile-island data-component=\"chat\""), "{}", a.body);
    assert!(a.header("content-security-policy").is_some_and(|p| p.contains("connect-src 'self'")), "{:?}", a.headers);
    grace.text("/kick");
    assert_eq!(grace.read_close(), (4000, "kicked".to_string()));
    assert_eq!(ada.read_text(), "* grace left");
    assert_eq!(http(port, "GET", "/online", &[], "").body, r#"{"online":1}"#);
}

// ----- what the application wrote -------------------------------------------------

#[test]
fn options_that_are_wrong_are_said_when_the_application_loads() {
    let app = |options: &str| format!("fn h(event) = []\napp(\"X\") |> on_ws(\"/live\" h {options})\n");
    for (options, said) in [
        ("{max_message: 0}", "`max_message` is the largest message, in bytes"),
        ("{max_message: 100000000}", "`max_message` is the largest message, in bytes"),
        ("{idle: \"soon\"}", "`idle` is a number of seconds"),
        ("{ping: -1}", "`ping` is a number of seconds"),
        ("{origins: [\"chat.example.com\"]}", "`origins` lists the sites"),
        ("{origins: []}", "`origins` lists the sites"),
        ("{protocols: \"chat\"}", "`protocols` lists the subprotocols"),
        ("{max_connections: 0}", "`max_connections` is the most sockets"),
        ("{max_mesage: 10}", "`max_mesage` is not an option of `on_ws`"),
        ("[h]", "the options are a record"),
        ("{middlewares: [mw.logger()]}", "`mw.logger()` works for the whole application"),
    ] {
        let error = support::load_error("ws-options", &[("app.ry", &app(options))]);
        assert!(error.contains(said), "{options}: {error}");
    }
    let error = support::load_error("ws-handler", &[("app.ry", "app(\"X\") |> on_ws(\"/live\" \"chat\")\n")]);
    assert!(error.contains("argument 3 must be a function"), "{error}");
    let error = support::load_error("ws-path", &[("app.ry", "fn h(event) = []\napp(\"X\") |> on_ws(\"live\" h)\n")]);
    assert!(error.contains("starts with `/`"), "{error}");
}

#[test]
fn without_the_engine_a_handshake_is_answered_and_actions_are_values() {
    const APP: &str = r#"
fn h(event) = []
fn actions(req) = [ws.send("a") ws.send({n: 1}) ws.send_json("a") ws.send_binary([1 2]) ws.join("r") ws.leave("r") ws.broadcast("r" "m") ws.broadcast("r" "m" {except: 7}) ws.close() ws.close(4000 "why")]
fn wrong(req) = match req.query.what
  "room" -> ws.join("")
  "bytes" -> ws.send_binary([1 256])
  "code" -> ws.close(1005)
  "reason" -> ws.close(1000 repeat("x" 124))
  "except" -> ws.broadcast("r" "m" {excepte: 1})
  _ -> ws.publish("r" "m" {binary: true})
end
fn counted(req) = {n: ws.count("r") reached: ws.publish("r" "m")}
app("X")
  |> on_ws("/live" h)
  |> on_get("/actions" actions)
  |> on_get("/wrong" wrong)
  |> on_get("/counted" counted)
  |> api_docs("/openapi.json")
"#;
    support::with_app("ws-values", &[("app.ry", APP)], |rt| {
        assert!(rt.routes.contains(&("WS".to_string(), "/live".to_string())), "{:?}", rt.routes);
        let upgrade = [("upgrade", "websocket"), ("connection", "Upgrade"), ("sec-websocket-key", KEY), ("sec-websocket-version", "13")];
        let a = support::send(rt, "GET", "/live", &upgrade, "");
        assert_eq!((a.status, a.header("sec-websocket-accept")), (101, Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")));
        assert_eq!(support::get(rt, "/live").status, 426);
        assert_eq!(support::send(rt, "HEAD", "/live", &[], "").status, 426);
        // The actions are plain values: a handler can be tested by what it returns.
        let a = support::get(rt, "/actions");
        assert_eq!(
            a.body,
            concat!(
                r#"[{"ws":"send","text":"a"},{"ws":"send","text":"{\"n\":1}"},{"ws":"send","text":"\"a\""},{"ws":"binary","data":[1,2]},"#,
                r#"{"ws":"join","room":"r"},{"ws":"leave","room":"r"},{"ws":"broadcast","room":"r","text":"m","except":0},"#,
                r#"{"ws":"broadcast","room":"r","text":"m","except":7},{"ws":"close","code":1000,"text":""},{"ws":"close","code":4000,"text":"why"}]"#
            )
        );
        for (what, said) in [
            ("room", "a room is named by a text of 1 to 200 bytes"),
            ("bytes", "a binary message is a list of bytes"),
            ("code", "the code of a close is 1000"),
            ("reason", "the reason of a close is a text of at most 123 bytes"),
            ("except", "the options are `{except: event.id}`"),
            ("publish", "a binary message is a list of bytes"),
        ] {
            let a = support::get(rt, &format!("/wrong?what={what}"));
            assert!(a.status == 500 && a.body.contains(said), "{what}: {}", a.body);
        }
        // Nobody listens without the engine; what reads or writes the rooms is never kept.
        assert_eq!(support::get(rt, "/counted").body, r#"{"n":0,"reached":0}"#);
        // A socket is not an operation of the API.
        let docs = support::get(rt, "/openapi.json").body;
        assert!(docs.contains("/actions") && !docs.contains("/live"), "{docs}");
    });
    // `ws.publish` needs a room to exist somewhere: an application without `on_ws` is told.
    support::with_app("ws-none", &[("app.ry", "fn p(req) = ws.publish(\"r\" \"m\")\napp(\"X\") |> on_get(\"/p\" p)\n")], |rt| {
        let a = support::get(rt, "/p");
        assert!(a.status == 500 && a.body.contains("the application has no WebSocket route"), "{}", a.body);
    });
}

// ----- stopping -------------------------------------------------------------------

#[test]
fn stopping_the_server_closes_the_sockets() {
    use std::process::{Command, Stdio};
    let entry = write_app("stop", SOCKETS);
    let port = free_port();
    let mut server = Command::new(env!("CARGO_BIN_EXE_facile"))
        .arg("serve")
        .arg(entry.parent().unwrap_or(Path::new(".")))
        .args(["--port", &port.to_string(), "--workers", "2"])
        .env_remove("PORT")
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    wait_for(port);
    let mut clients: Vec<Client> = (0..6).map(|i| Client::connect(port, &format!("/room/hall/c{i}"))).collect();
    for (i, c) in clients.iter_mut().enumerate() {
        for later in i..6 {
            assert_eq!(c.read_text(), format!("* c{later} joined"));
        }
    }
    // SIGTERM, as a host stops a server: every socket is told the server goes away.
    assert!(Command::new("kill").args(["-TERM", &server.id().to_string()]).status().unwrap().success());
    for c in clients.iter_mut() {
        loop {
            match c.next() {
                // The others leaving, as their handlers say it.
                Some(Frame::Text(t)) => assert!(t.contains(" left (1001 "), "{t}"),
                Some(Frame::Close(code, _)) => {
                    assert_eq!(code, 1001);
                    break;
                }
                other => panic!("a close was expected, not {other:?}"),
            }
        }
        assert!(c.ended());
    }
    let started = Instant::now();
    loop {
        match server.try_wait().unwrap() {
            Some(status) => {
                assert!(status.success(), "{status}");
                break;
            }
            None => {
                assert!(started.elapsed() < Duration::from_secs(10), "the server did not stop");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}
