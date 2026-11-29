//! The server is told to stop (SIGTERM): what is being written is
//! finished, streams of events end, and a handler that does not return
//! does not hold it: 10 s after the order, it stops without waiting for
//! that handler. A program of its own: stopping is for the whole program.

mod support;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use facile::runtime::Runtime;
use facile::server;
use support::sockets;

const APP: &str = r#"
fn stuck(req) = do
  sleep(60)
  "too late"
end

fn live(req) = [sse.join("news") sse.send("welcome")]

fn home(req) = "bonjour"

app("Stop") |> on_get("/stuck" stuck) |> on_sse("/live" live) |> on_get("/" home)
"#;

#[test]
fn a_handler_that_never_returns_does_not_hold_the_server() {
    let entry = sockets::write_app("stop", APP);
    let port = sockets::free_port();
    let config = server::Config { workers: 4, addr: SocketAddr::from(([127, 0, 0, 1], port)), ..server::Config::default() };
    let first = entry.clone();
    support::on_worker(move || {
        let mut rt = Runtime::load(&first, false).expect("the application loads");
        rt.start(true).expect("it starts");
    });
    let serving = std::thread::spawn(move || {
        server::serve(config, move |_| {
            let mut rt = Runtime::load(&entry, true).expect("the application loads");
            rt.start(false).expect("it starts");
            rt.into_service()
        })
        .expect("the server listens");
        Instant::now()
    });
    sockets::wait_for(port);
    // A stream of events, then a handler that sleeps a minute.
    let mut live = TcpStream::connect(("127.0.0.1", port)).unwrap();
    live.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    live.write_all(b"GET /live HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut seen = Vec::new();
    let mut chunk = [0u8; 4096];
    while !String::from_utf8_lossy(&seen).contains("data: welcome") {
        let n = live.read(&mut chunk).unwrap();
        assert!(n > 0);
        seen.extend_from_slice(&chunk[..n]);
    }
    let mut stuck = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stuck.write_all(b"GET /stuck HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let told = Instant::now();
    server::stop();

    // The stream of events ends at once, with its last chunk (unless its worker is the stuck one).
    let mut rest = Vec::new();
    let _ = live.read_to_end(&mut rest);
    seen.extend_from_slice(&rest);
    let text = String::from_utf8_lossy(&seen).into_owned();
    assert!(text.ends_with("0\r\n\r\n") || told.elapsed() >= Duration::from_secs(10), "{text}");
    // The server stops 10 s after the order at most, and a little more: not 60 s.
    let stopped = serving.join().unwrap();
    let took = stopped.duration_since(told);
    assert!(took < Duration::from_secs(13), "the server took {took:?} to stop");
    drop(stuck);
}
