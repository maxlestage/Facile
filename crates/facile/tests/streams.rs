//! Bodies produced over time: `stream`, `sse.stream`, and the rooms of
//! Server-Sent Events (`on_sse`, `sse.publish`), on every protocol.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use facile::runtime::Runtime;
use facile::testing::{parse_response_bytes, request};
use support::{sockets, with_app};

const APP: &str = r#"
## Lines made one after the other, the last one at 5.
fn upto(n) = if n < 5 then Some(["line {n}\n" n + 1]) else None

fn numbered(req) = stream(0 upto {content_type: "application/x-ndjson"})

fn slow(req) = stream(0 upto {every: 100})

fn tick(n) = if n < 3 then Some([{event: "tick" data: {n: n} id: "{n}"} n + 1]) else None

fn ticks(req) = sse.stream(0 tick)

## Never ends: counts its steps, to show they wait for the client.
fn forever(n)
  seen = kv.incr("steps")
  Some([repeat("x" 100000) seen])
end

fn endless(req) = stream(0 forever)

fn steps(req) = {steps: unwrap_or(kv.get("steps") 0)}

## A room: who connects is told who it is, then gets what is published.
fn live(req) = match get(req.query "room")
  Some("secret") -> Err(:forbidden)
  room -> [sse.join(unwrap_or(room "news")) sse.send({event: "hello" data: "welcome"})]
end

fn publish(req) = {reached: sse.publish(unwrap_or(get(req.query "room") "news") req.body())}

fn count_room(req) = {clients: sse.count(unwrap_or(get(req.query "room") "news"))}

fn gate(req next) = if req.header("x-pass") == Some("no") then problem(401 "closed") else next(req)

app("Streams")
  |> on_get("/lines" numbered)
  |> on_get("/slow" slow)
  |> on_get("/ticks" ticks)
  |> on_get("/endless" endless)
  |> on_get("/steps" steps)
  |> on_sse("/live" live {retry: 3000 keep_alive: 1})
  |> on_sse("/gated" live {middlewares: [gate] max_connections: 1})
  |> on_post("/publish" publish)
  |> on_get("/count" count_room)
"#;

struct Raw {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Raw {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn ask(rt: &mut Runtime, target: &str, headers: &[(&str, &str)]) -> Raw {
    let out = rt.respond(&request("GET", target, headers, ""));
    let (status, headers, body) = parse_response_bytes(&out);
    Raw { status, headers, body: body.to_vec() }
}

#[test]
fn bodies_made_over_time_in_memory() {
    with_app("streams", &[("app.ry", APP)], |rt| {
        // In tests, a body made by a function is made whole.
        let a = ask(rt, "/lines", &[]);
        assert_eq!((a.status, a.header("content-type")), (200, Some("application/x-ndjson")));
        assert_eq!(a.text(), "line 0\nline 1\nline 2\nline 3\nline 4\n");
        assert_eq!(a.header("content-length"), None);
        assert_eq!(a.header("cache-control"), Some("no-cache"));
        let a = ask(rt, "/ticks", &[]);
        assert_eq!(a.header("content-type"), Some("text/event-stream"));
        assert_eq!(
            a.text(),
            "event: tick\nid: 0\ndata: {\"n\":0}\n\nevent: tick\nid: 1\ndata: {\"n\":1}\n\nevent: tick\nid: 2\ndata: {\"n\":2}\n\n"
        );
        // Never the same answer twice from the cache: each client gets its own.
        assert_eq!(ask(rt, "/lines", &[]).text(), ask(rt, "/lines", &[]).text());
        // A route of events: what the client gets when it connects.
        let a = ask(rt, "/live", &[]);
        assert_eq!((a.status, a.header("content-type")), (200, Some("text/event-stream")));
        assert_eq!(a.text(), "retry: 3000\n\nevent: hello\ndata: welcome\n\n");
        // Refused by the handler, or by a middleware of the route.
        assert_eq!(ask(rt, "/live?room=secret", &[]).status, 403);
        assert_eq!(ask(rt, "/gated", &[("x-pass", "no")]).status, 401);
        assert_eq!(ask(rt, "/gated", &[]).status, 200);
    });
}

#[test]
fn what_is_wrong_says_what_to_write() {
    for (source, says) in [
        ("fn h(req) = stream(0 fn(n) = Some([n]))", "a step gives `Some([piece next_state])`"),
        ("fn h(req) = stream(0 fn(n) = None {every: \"often\"})", "`every` is the least time between two steps"),
        ("fn h(req) = sse.stream(0 fn(n) = Some([{event: \"a\nb\" data: 1} n]))", "the name of an event is a text on one line"),
    ] {
        let source = format!("{source}\napp(\"S\") |> on_get(\"/\" h) |> on_error(fn(req message) = status(text(message) 500))\n");
        let says = says.to_string();
        with_app("streams-wrong", &[("app.ry", &source)], move |rt| {
            facile::rythme::io::capture();
            let a = ask(rt, "/", &[]);
            let shown = format!("{} {} {}", a.status, a.text(), facile::rythme::io::take_captured());
            assert!(shown.contains(&says), "{shown}");
        });
    }
    let bad = "fn h(req) = [sse.join(\"\")]\napp(\"S\") |> on_sse(\"/\" h {every: 3})\n";
    assert!(support::load_error("streams-options", &[("app.ry", bad)]).contains("`every` is not an option of `on_sse`"));
}

// ----- over the network -------------------------------------------------------

/// A client of a body that keeps coming: what arrived so far.
struct Reader<S: Read> {
    stream: S,
    got: Vec<u8>,
}

impl<S: Read> Reader<S> {
    /// Reads until `needle` arrived (after what was looked at before).
    fn until(&mut self, needle: &str) -> String {
        let started = Instant::now();
        while !String::from_utf8_lossy(&self.got).contains(needle) {
            assert!(started.elapsed() < Duration::from_secs(10), "`{needle}` never came: {}", String::from_utf8_lossy(&self.got));
            let mut chunk = [0u8; 16384];
            match self.stream.read(&mut chunk) {
                Ok(0) => panic!("the server closed before `{needle}`: {}", String::from_utf8_lossy(&self.got)),
                Ok(n) => self.got.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => panic!("{e}"),
            }
        }
        String::from_utf8_lossy(&self.got).into_owned()
    }
}

fn open(port: u16, target: &str) -> Reader<TcpStream> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    stream.write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n").as_bytes()).unwrap();
    Reader { stream, got: Vec::new() }
}

fn http(port: u16, method: &str, target: &str, body: &str) -> String {
    sockets::http(port, method, target, &[], body).body
}

#[test]
fn events_and_streams_over_http_1_1() {
    let server = sockets::serve("streams-http1", APP, 2);
    let port = server.port;
    // Two clients of one room, perhaps on two workers.
    let mut a = open(port, "/live");
    let head = a.until("data: welcome\n\n");
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("transfer-encoding: chunked\r\n") && head.contains("content-type: text/event-stream"), "{head}");
    assert!(!head.contains("content-length"), "{head}");
    let mut b = open(port, "/live");
    b.until("data: welcome\n\n");
    sockets::eventually("both clients are in the room", || http(port, "GET", "/count", "").contains("\"clients\":2"));
    // Published from another request: both get it, in chunks.
    assert!(http(port, "POST", "/publish", "first").contains("\"reached\":2"));
    assert!(a.until("data: first\n\n").contains("\r\ndata: first\n\n\r\n"));
    b.until("data: first\n\n");
    assert!(http(port, "POST", "/publish", "two\nlines").contains("\"reached\":2"));
    a.until("data: two\ndata: lines\n\n");
    // A quiet connection gets its comment (`keep_alive: 1`).
    a.until("\r\n:\n\n\r\n");
    // A client that leaves frees its place.
    drop(b);
    sockets::eventually("the client that left is gone", || http(port, "GET", "/count", "").contains("\"clients\":1"));
    assert!(http(port, "POST", "/publish", "after").contains("\"reached\":1"));
    a.until("data: after\n\n");
    // A route that takes one client: the second waits for its place.
    let mut gated = open(port, "/gated");
    gated.until("data: welcome");
    assert!(sockets::http(port, "GET", "/gated", &[], "").status == 503);
    drop(gated);
    sockets::eventually("the place is free again", || {
        let mut g = open(port, "/gated");
        std::thread::sleep(Duration::from_millis(50));
        let mut chunk = [0u8; 4096];
        g.stream.read(&mut chunk).map(|n| String::from_utf8_lossy(&chunk[..n]).contains("200 OK")).unwrap_or(false)
    });
    // A body made step by step, `every` 100 ms apart, then its end.
    let started = Instant::now();
    let mut slow = open(port, "/slow");
    let all = slow.until("0\r\n\r\n");
    assert!(started.elapsed() >= Duration::from_millis(400), "{:?}", started.elapsed());
    assert!(all.contains("line 0\n") && all.contains("line 4\n"), "{all}");
    let ticks = sockets::http(port, "GET", "/ticks", &[("connection", "close")], "");
    assert!(ticks.body.contains("event: tick\nid: 2\ndata: {\"n\":2}\n\n"), "{}", ticks.body);
}

#[test]
fn a_body_made_over_time_waits_for_its_client() {
    let server = sockets::serve("streams-pressure", APP, 1);
    let port = server.port;
    let mut reader = open(port, "/endless");
    reader.until("xxxx");
    // The client reads nothing more: the steps stop once what waits is enough.
    std::thread::sleep(Duration::from_millis(800));
    let steps = |b: String| b.split("\"steps\":").nth(1).and_then(|n| n.trim_end_matches('}').parse::<u64>().ok()).unwrap_or(0);
    let first = steps(http(port, "GET", "/steps", ""));
    std::thread::sleep(Duration::from_millis(500));
    let then = steps(http(port, "GET", "/steps", ""));
    assert_eq!(first, then, "the function goes on while its client does not read");
    assert!(first < 400, "{first} steps of 100 kB for a client that reads nothing");
    // The client goes: its stream is forgotten, the worker answers the others.
    drop(reader);
    std::thread::sleep(Duration::from_millis(200));
    assert!(http(port, "GET", "/steps", "").contains("steps"));
}

#[cfg(feature = "tls")]
mod secure {
    use super::*;
    use support::secure::{self, DATA, H2, HEADERS, RST_STREAM};

    #[test]
    fn events_over_tls_and_http_2() {
        let (server, cert) = secure::serve("streams-tls", APP, 2, true);
        let port = server.port;
        // HTTP/1.1 over TLS.
        let mut stream = secure::connect(port, &cert, &["http/1.1"]);
        stream.write_all(b"GET /live?room=tls HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        stream.sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut tls = Reader { stream, got: Vec::new() };
        tls.until("data: welcome\n\n");
        // HTTP/2: a stream that stays open, beside ordinary requests on the same connection.
        let mut h2 = H2::connect(port, &cert);
        h2.request(1, "GET", "/live?room=tls", &[]);
        let mut events = String::new();
        let mut status = 0;
        while !events.contains("data: welcome") {
            let f = h2.next().expect("a frame");
            match (f.kind, f.stream) {
                (HEADERS, 1) => status = h2.fields(&f.payload)[0].1.parse().unwrap(),
                (DATA, 1) => events.push_str(&String::from_utf8_lossy(&f.payload)),
                _ => {}
            }
        }
        assert_eq!(status, 200);
        let https = |method: &str, target: &str, body: &str| secure::https(port, &cert, method, target, &[], body).body;
        sockets::eventually("both clients are in the room", || https("GET", "/count?room=tls", "").contains("\"clients\":2"));
        assert!(https("POST", "/publish?room=tls", "over tls").contains("\"reached\":2"));
        tls.until("data: over tls\n\n");
        h2.request(3, "GET", "/lines", &[]);
        let mut seen_lines = String::new();
        let mut published = String::new();
        let mut ended = false;
        while !(ended && published.contains("data: over tls")) {
            let f = h2.next().expect("a frame");
            match (f.kind, f.stream) {
                (DATA, 1) => published.push_str(&String::from_utf8_lossy(&f.payload)),
                (DATA, 3) => {
                    seen_lines.push_str(&String::from_utf8_lossy(&f.payload));
                    ended |= f.flags & secure::END_STREAM != 0;
                }
                _ => {}
            }
        }
        assert_eq!(seen_lines, "line 0\nline 1\nline 2\nline 3\nline 4\n");
        // The client gives up the stream: it is no longer in the room.
        h2.send(RST_STREAM, 0, 1, &8u32.to_be_bytes());
        drop(tls);
        sockets::eventually("the clients that left are gone", || https("GET", "/count?room=tls", "").contains("\"clients\":0"));
    }
}
