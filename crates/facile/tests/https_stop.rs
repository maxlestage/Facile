//! A server that speaks HTTPS is told to stop: HTTP/2 says which requests
//! were handled, what was being sent is finished, and TLS says goodbye. A
//! program of its own: stopping is for the whole program.
#![cfg(feature = "tls")]

mod support;

use std::io::{Read, Write};

use support::secure::{self, *};

const APP: &str = r#"
fn home(req) = "bonjour"
fn big(req) = text(repeat("abcdefghij" 30000))

app("Stop") |> on_get("/" home) |> on_get("/big" big)
"#;

#[test]
fn the_server_stops_as_tls_and_http_2_stop() {
    let (server, cert) = secure::serve("stop", APP, 2, true);
    // An idle HTTP/1.1 connection, and one whose large response waits to be read.
    let mut idle = connect(server.port, &cert, &["http/1.1"]);
    idle.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut chunk = [0u8; 4096];
    let n = idle.read(&mut chunk).unwrap();
    assert!(String::from_utf8_lossy(&chunk[..n]).ends_with("bonjour"));
    let mut busy = connect(server.port, &cert, &["http/1.1"]);
    busy.write_all(b"GET /big HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    // An idle HTTP/2 connection, and one whose response waits for the client's window.
    let mut quiet = H2::connect(server.port, &cert);
    quiet.request(1, "GET", "/", &[]);
    assert_eq!(quiet.response(1).body, "bonjour");
    let mut waiting = H2::connect(server.port, &cert);
    waiting.request(1, "GET", "/", &[]);
    assert_eq!(waiting.response(1).body, "bonjour");
    waiting.request(3, "GET", "/big", &[]);
    let mut got = 0;
    while got < 65535 {
        let frame = waiting.next().expect("the beginning of the response");
        if frame.kind == DATA {
            got += frame.payload.len();
        }
    }
    // A request that is still arriving.
    let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/"), (":authority", "localhost")]);
    waiting.send(HEADERS, END_HEADERS, 5, &post);

    facile::server::stop();

    // HTTP/1.1: a clean end for the idle connection; the response being sent arrives whole.
    assert_eq!(idle.read(&mut chunk).expect("the goodbye of TLS"), 0);
    let all = read_all(&mut busy);
    let body = all.windows(4).position(|w| w == b"\r\n\r\n").expect("a head") + 4;
    assert_eq!(all.len() - body, 300_000);
    // HTTP/2: the last request handled is told, then the connection ends cleanly.
    let goaway = loop {
        let frame = quiet.next().expect("a GOAWAY before the end");
        if frame.kind == GOAWAY {
            break frame;
        }
    };
    assert_eq!(goaway.payload, [0, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(quiet.stream.read(&mut chunk).expect("the goodbye of TLS"), 0);
    // The response that waited is finished once its window opens; the request that was arriving is not taken.
    let goaway = loop {
        let frame = waiting.next().expect("a GOAWAY");
        if frame.kind == GOAWAY {
            break frame;
        }
    };
    assert_eq!(goaway.payload, [0, 0, 0, 3, 0, 0, 0, 0]);
    waiting.send(WINDOW_UPDATE, 0, 0, &1_000_000u32.to_be_bytes());
    waiting.send(WINDOW_UPDATE, 0, 3, &1_000_000u32.to_be_bytes());
    loop {
        let frame = waiting.next().expect("the rest of the response");
        assert_ne!(frame.stream, 5, "{frame:?}");
        if frame.kind == DATA {
            got += frame.payload.len();
            if frame.flags & END_STREAM != 0 {
                break;
            }
        }
    }
    assert_eq!(got, 300_000);
    assert_eq!(waiting.stream.read(&mut chunk).expect("the goodbye of TLS"), 0);
    // Nobody is listening any more.
    support::sockets::eventually("the port is closed", || std::net::TcpStream::connect(("127.0.0.1", server.port)).is_err());
}
