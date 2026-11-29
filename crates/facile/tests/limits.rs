//! Time and concurrency: `mw.timeout`, `mw.concurrency`.

mod support;

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use support::{get, load_error, sockets, with_app};

const APP: &str = r#"
notes = model("notes" {title: field(:text)})

## A computation that never ends.
fn spin(n) = spin(n + 1)
fn forever(req) = "{spin(0)}"

## Waits, then writes: past its time, the write is refused.
fn late(req) = do
  sleep(0.4)
  db.insert(notes {title: "too late"})?
  "written"
end

fn how_many(req) = {notes: db.count(notes)}

fn quick(req) = "quick"

fn slow(req) = do
  sleep(0.3)
  "slow"
end

group = app("Group") |> on_get("/inside" forever) |> middleware(mw.timeout(0.3))

app("Limits")
  |> models([notes])
  |> on_get("/forever" forever [mw.timeout(0.3)])
  |> on_get("/late" late [mw.timeout(0.2)])
  |> on_get("/count" how_many)
  |> on_get("/quick" quick [mw.timeout(5)])
  |> on_get("/slow" slow [mw.concurrency(1)])
  |> mount("/group" group)
  |> settings({cache: false})
"#;

#[test]
fn a_request_that_takes_too_long_gets_503() {
    with_app("timeout", &[("app.ry", APP)], |rt| {
        // A computation that runs away is stopped.
        let started = Instant::now();
        let a = get(rt, "/forever");
        assert_eq!(a.status, 503, "{}", a.body);
        assert!(a.body.contains("longer than 0.3 s"), "{}", a.body);
        assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
        // The same in a group.
        assert_eq!(get(rt, "/group/inside").status, 503);
        // A handler that waits: once it is late, the database refuses what it asks.
        let a = get(rt, "/late");
        assert_eq!(a.status, 503, "{}", a.body);
        assert_eq!(get(rt, "/count").body, "{\"notes\":0}", "the late write was not made");
        // In time: as usual, and the next requests have no limit left over.
        assert_eq!(get(rt, "/quick").body, "quick");
        assert_eq!(get(rt, "/count").status, 200);
    });
}

#[test]
fn limits_that_cannot_be_read_say_what_to_write() {
    for (written, says) in [
        ("mw.timeout(0)", "a number of seconds, more than 0"),
        ("mw.timeout(\"10\")", "a number of seconds, more than 0"),
        ("mw.concurrency(0)", "a whole number, 1 or more"),
    ] {
        let source = format!("app(\"L\") |> middleware({written})\n");
        let shown = load_error("limits-wrong", &[("app.ry", &source)]);
        assert!(shown.contains(says), "{written}: {shown}");
    }
    // The decompression is for the whole application.
    let shown = load_error("decompress-route", &[("app.ry", "fn ok(req) = \"ok\"\napp(\"L\") |> on_post(\"/\" ok [mw.decompress()])\n")]);
    assert!(shown.contains("works for the whole application"), "{shown}");
}

fn ask(port: u16, target: &str) -> (u16, String, Option<String>) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let (status, headers, body) = facile::testing::parse_response(&bytes);
    let retry = headers.iter().find(|(k, _)| k == "retry-after").map(|(_, v)| v.clone());
    (status, body, retry)
}

#[test]
fn more_requests_in_progress_than_allowed_get_503() {
    let server = sockets::serve("limits-concurrency", APP, 4);
    let port = server.port;
    // Eight at once, on four workers: one at a time is in progress, the others are told to come back.
    let answers: Vec<_> = (0..8).map(|_| std::thread::spawn(move || ask(port, "/slow"))).collect();
    let answers: Vec<_> = answers.into_iter().map(|t| t.join().unwrap()).collect();
    let ok = answers.iter().filter(|a| a.0 == 200).count();
    let refused: Vec<_> = answers.iter().filter(|a| a.0 == 503).collect();
    assert!(ok >= 1 && !refused.is_empty(), "{answers:?}");
    assert_eq!(ok + refused.len(), 8, "{answers:?}");
    assert!(refused.iter().all(|a| a.2.as_deref() == Some("1") && a.1.contains("in progress")), "{answers:?}");
    // Once they are done, there is room again; the other routes never waited for it.
    assert_eq!(ask(port, "/slow").0, 200);
    assert_eq!(ask(port, "/count").0, 200);
}

#[cfg(feature = "tls")]
#[test]
fn limits_over_tls_and_http_2() {
    let (server, cert) = support::secure::serve("limits-tls", APP, 2, true);
    let a = support::secure::https(server.port, &cert, "GET", "/forever", &[], "");
    assert_eq!(a.status, 503, "{}", a.body);
    let mut h2 = support::secure::H2::connect(server.port, &cert);
    h2.request(1, "GET", "/late", &[]);
    assert_eq!(h2.response(1).status, 503);
    h2.request(3, "GET", "/quick", &[]);
    assert_eq!(h2.response(3).body, "quick");
}
