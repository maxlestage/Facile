//! Files: large ones are read from the disk as each client takes them,
//! never held whole in memory; `Range`, `If-Range`, `Last-Modified` and
//! `If-Modified-Since`, for `assets` and `send_file`, on every protocol.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facile::runtime::Runtime;
use facile::testing::{parse_response_bytes, request};
use support::{on_worker, sockets};

const APP: &str = r#"
## A file of the disk, from a path of the request, kept inside its folder.
fn piece(req) = send_file(req.params.name {root: "files"})

## The same, through a middleware written in Rythme.
fn stamp(req next) = next(req) |> with_header("x-seen" "yes")

guarded = app("Guarded")
  |> on_get("/*name" piece)
  |> middleware(stamp)

app("Files")
  |> on_get("/files/*name" piece)
  |> mount("/guarded" guarded)
  |> assets("/static" "files")
"#;

/// The same application, with a middleware around everything: static files go through it.
fn wrapped() -> String {
    format!("{}  |> middleware(stamp)\n", APP)
}

/// A content that is not the same at any two places, so that a part read at the wrong place shows.
fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 7 + i / 251) % 256) as u8).collect()
}

const SMALL: usize = 10_000;
const BIG: usize = 3 << 20;

/// An application folder with `files/small.bin` and `files/big.bin`.
fn folder(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-test-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(dir.join("app.ry"), source).unwrap();
    std::fs::write(dir.join("files/small.bin"), pattern(SMALL)).unwrap();
    std::fs::write(dir.join("files/big.bin"), pattern(BIG)).unwrap();
    std::fs::write(dir.join("files/.env"), "SECRET=1").unwrap();
    dir
}

struct Raw {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Raw {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn raw(bytes: &[u8]) -> Raw {
    let (status, headers, body) = parse_response_bytes(bytes);
    Raw { status, headers, body: body.to_vec() }
}

fn ask(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)]) -> Raw {
    raw(&rt.respond(&request(method, target, headers, "")))
}

fn with_files(name: &str, source: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let dir = folder(name, source);
    let entry = dir.join("app.ry");
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.start(true).expect("it starts");
        f(&mut rt);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// What every way of serving a file answers, the same.
fn ranges_and_dates(rt: &mut Runtime, base: &str, middleware: bool) {
    let small = pattern(SMALL);
    let big = pattern(BIG);
    let seen = |a: &Raw| assert_eq!(a.header("x-seen").is_some(), middleware, "{base}: {:?}", a.headers);
    // Whole, with what a client needs to ask for a part, or for a newer version.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[]);
    assert_eq!((a.status, a.body.len()), (200, SMALL), "{base}");
    assert_eq!(a.body, small);
    assert_eq!(a.header("accept-ranges"), Some("bytes"), "{base}");
    seen(&a);
    let date = a.header("last-modified").expect("a date").to_string();
    let etag = a.header("etag").expect("an etag").to_string();
    assert!(facile::http::parse_http_date(&date).is_some(), "{date}");
    // A part.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=100-199")]);
    assert_eq!((a.status, a.header("content-range")), (206, Some("bytes 100-199/10000")), "{base}");
    assert_eq!((a.header("content-length"), a.body.as_slice()), (Some("100"), &small[100..200]));
    seen(&a);
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=-10")]);
    assert_eq!((a.status, a.body.as_slice()), (206, &small[SMALL - 10..]));
    // Past the end: 416, and the length.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=20000-")]);
    assert_eq!((a.status, a.header("content-range"), a.body.len()), (416, Some("bytes */10000"), 0), "{base}");
    // Several ranges, or a range that cannot be read: the whole file.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=0-1,5-6")]);
    assert_eq!((a.status, a.body.len()), (200, SMALL));
    // `If-Range`: the part of this version only; otherwise the whole new version.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=0-9"), ("if-range", &etag)]);
    assert_eq!((a.status, a.body.len()), (206, 10), "{base}");
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=0-9"), ("if-range", "\"another\"")]);
    assert_eq!((a.status, a.body.len()), (200, SMALL));
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=0-9"), ("if-range", &date)]);
    assert_eq!((a.status, a.body.len()), (206, 10));
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("range", "bytes=0-9"), ("if-range", "Thu, 01 Jan 1970 00:00:00 GMT")]);
    assert_eq!((a.status, a.body.len()), (200, SMALL));
    // `If-Modified-Since`: 304 when the file is not newer; `If-None-Match` wins over it.
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("if-modified-since", &date)]);
    assert_eq!((a.status, a.body.len()), (304, 0), "{base}");
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("if-modified-since", "Thu, 01 Jan 1970 00:00:00 GMT")]);
    assert_eq!(a.status, 200);
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("if-modified-since", &date), ("if-none-match", "\"another\"")]);
    assert_eq!(a.status, 200);
    let a = ask(rt, "GET", &format!("{base}/small.bin"), &[("if-none-match", &etag)]);
    assert_eq!(a.status, 304);
    // A large file: whole, a part far in it, its head only.
    let a = ask(rt, "GET", &format!("{base}/big.bin"), &[]);
    assert_eq!((a.status, a.header("content-length")), (200, Some(BIG.to_string().as_str())), "{base}");
    assert!(a.body == big, "{base}: the large file came back changed");
    seen(&a);
    let a = ask(rt, "GET", &format!("{base}/big.bin"), &[("range", "bytes=2000000-2000099")]);
    assert_eq!((a.status, a.body.as_slice()), (206, &big[2_000_000..2_000_100]), "{base}");
    assert_eq!(a.header("content-range"), Some(format!("bytes 2000000-2000099/{BIG}").as_str()));
    let a = ask(rt, "HEAD", &format!("{base}/big.bin"), &[]);
    assert_eq!((a.status, a.header("content-length"), a.body.len()), (200, Some(BIG.to_string().as_str()), 0));
    let big_etag = ask(rt, "GET", &format!("{base}/big.bin"), &[("range", "bytes=0-0")]).header("etag").unwrap().to_string();
    assert_eq!(ask(rt, "GET", &format!("{base}/big.bin"), &[("if-none-match", &big_etag)]).status, 304);
    // Hidden files stay hidden.
    assert_eq!(ask(rt, "GET", &format!("{base}/.env"), &[]).status, 404);
}

#[test]
fn static_files_send_file_and_middlewares_answer_ranges_and_dates() {
    with_files("ranges", APP, |rt| {
        ranges_and_dates(rt, "/static", false);
        ranges_and_dates(rt, "/files", false);
        ranges_and_dates(rt, "/guarded", true);
    });
    with_files("ranges-wrapped", &wrapped(), |rt| {
        ranges_and_dates(rt, "/static", true);
        ranges_and_dates(rt, "/files", true);
    });
}

#[test]
fn a_file_that_is_gone_is_not_found() {
    with_files("gone", APP, |rt| {
        let gone = facile::runtime::resolve("files/big.bin");
        std::fs::remove_file(gone).unwrap();
        assert_eq!(ask(rt, "GET", "/files/big.bin", &[]).status, 404);
        assert_eq!(ask(rt, "GET", "/static/big.bin", &[]).status, 404);
    });
}

// ----- over the network -------------------------------------------------------

/// The resident memory of this process, in bytes.
fn resident() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

fn serve(name: &str, workers: usize) -> (sockets::Server, PathBuf) {
    let dir = folder(name, APP);
    (sockets::serve_entry(dir.join("app.ry"), workers), dir)
}

fn get(port: u16, target: &str, headers: &[(&str, &str)]) -> Raw {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut head = format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    raw(&bytes)
}

/// A large file of zeros, made without writing them (a sparse file).
fn huge(dir: &Path, len: u64) {
    let f = std::fs::File::create(dir.join("files/huge.bin")).unwrap();
    f.set_len(len).unwrap();
}

#[test]
fn a_large_file_leaves_as_the_client_reads_it_over_http_1_1() {
    let (server, dir) = serve("files-http1", 2);
    const HUGE: u64 = 256 << 20;
    huge(&dir, HUGE);
    for path in ["/static/huge.bin", "/files/huge.bin"] {
        // A client that reads slowly: the server reads the file as it goes, it does not hold it.
        let before = resident();
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes()).unwrap();
        let mut first = vec![0u8; 1 << 20];
        stream.read_exact(&mut first).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let grown = resident().saturating_sub(before);
        assert!(grown < 64 << 20, "{path}: the server holds {grown} bytes for a file of {HUGE}");
        let end = first.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert!(String::from_utf8_lossy(&first[..end]).contains(&format!("content-length: {HUGE}")));
        // Read to the end: every byte came, then the connection serves the next request.
        let mut got = (first.len() - end) as u64;
        let mut chunk = vec![0u8; 1 << 20];
        while got < HUGE {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "{path}: the body was cut at {got}");
            assert!(chunk[..n].iter().all(|b| *b == 0));
            got += n as u64;
        }
        assert_eq!(got, HUGE);
        stream.write_all(b"GET /static/small.bin HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
        let a = raw(&rest);
        assert_eq!((a.status, a.body), (200, pattern(SMALL)), "{path}");
    }
    // Requests sent one after the other at once: each answered whole, in order.
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream
        .write_all(
            b"GET /static/big.bin HTTP/1.1\r\nHost: l\r\n\r\nGET /files/small.bin HTTP/1.1\r\nHost: l\r\nRange: bytes=0-9\r\n\r\nGET /static/big.bin HTTP/1.1\r\nHost: l\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let mut all = Vec::new();
    let _ = stream.read_to_end(&mut all);
    let first = raw(&all);
    assert_eq!(first.status, 200);
    assert_eq!(&first.body[..BIG], pattern(BIG).as_slice());
    let rest = &first.body[BIG..];
    let second = raw(rest);
    assert_eq!((second.status, &second.body[..10]), (206, &pattern(SMALL)[..10]));
    let third = raw(&second.body[10..]);
    assert_eq!((third.status, third.body.len()), (200, BIG));
    assert!(third.body == pattern(BIG));
    // A part, from the network.
    let a = get(server.port, "/static/big.bin", &[("range", "bytes=1000000-1000999")]);
    assert_eq!((a.status, a.body.as_slice()), (206, &pattern(BIG)[1_000_000..1_001_000]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "tls")]
mod secure {
    use super::*;
    use support::secure::{self, DATA, END_STREAM, H2, HEADERS, WINDOW_UPDATE};

    /// The responses of several streams sent at once: their status and their body.
    fn all_of(h2: &mut H2, streams: &[u32]) -> Vec<(u32, u16, Vec<u8>)> {
        let mut answers: Vec<(u32, u16, Vec<u8>)> = streams.iter().map(|s| (*s, 0, Vec::new())).collect();
        let mut open = streams.len();
        while open > 0 {
            let frame = h2.next().expect("a frame");
            let Some(at) = answers.iter().position(|a| a.0 == frame.stream) else { continue };
            if frame.kind == DATA && !frame.payload.is_empty() {
                let n = (frame.payload.len() as u32).to_be_bytes();
                h2.send(WINDOW_UPDATE, 0, 0, &n);
                h2.send(WINDOW_UPDATE, 0, frame.stream, &n);
                answers[at].2.extend_from_slice(&frame.payload);
            }
            if frame.kind == HEADERS {
                let fields = h2.fields(&frame.payload);
                answers[at].1 = fields[0].1.parse().unwrap();
            }
            if frame.flags & END_STREAM != 0 {
                open -= 1;
            }
        }
        answers
    }

    #[test]
    fn large_files_and_ranges_over_tls_and_http_2() {
        let dir = folder("files-tls", APP);
        let (server, cert) = {
            let certificate = secure::certificate_in(&dir, "cert");
            facile::runtime::set_https(true);
            let acceptor = facile::server::tls::Acceptor::from_files(&certificate.cert, &certificate.key, true).unwrap();
            let config = facile::server::Config { workers: 2, tls: Some(acceptor), ..facile::server::Config::default() };
            (sockets::serve_config(dir.join("app.ry"), config), certificate)
        };
        let big = pattern(BIG);
        // HTTP/1.1 over TLS.
        for path in ["/static/big.bin", "/files/big.bin"] {
            let mut stream = secure::connect(server.port, &cert, &["http/1.1"]);
            stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
            let a = raw(&secure::read_all(&mut stream));
            assert_eq!((a.status, a.body.len()), (200, BIG), "{path}");
            assert!(a.body == big);
            let mut stream = secure::connect(server.port, &cert, &["http/1.1"]);
            stream
                .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nRange: bytes=-5\r\nConnection: close\r\n\r\n").as_bytes())
                .unwrap();
            let a = raw(&secure::read_all(&mut stream));
            assert_eq!((a.status, a.body.as_slice()), (206, &big[BIG - 5..]));
        }
        // HTTP/2: the client's windows decide; several large files at once on one connection.
        let mut h2 = H2::connect(server.port, &cert);
        h2.send(WINDOW_UPDATE, 0, 0, &(16u32 << 20).to_be_bytes());
        h2.request(1, "GET", "/static/big.bin", &[]);
        h2.request(3, "GET", "/files/big.bin", &[]);
        h2.request(5, "GET", "/files/big.bin", &[("range", "bytes=10-19")]);
        let answers = all_of(&mut h2, &[1, 3, 5]);
        for (stream, status, body) in answers {
            match stream {
                5 => assert_eq!((status, body.as_slice()), (206, &big[10..20])),
                _ => {
                    assert_eq!((status, body.len()), (200, BIG), "{stream}");
                    assert!(body == big);
                }
            }
        }
        h2.request(7, "GET", "/static/small.bin", &[("range", "bytes=50000-")]);
        assert_eq!(h2.response(7).status, 416);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
