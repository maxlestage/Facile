//! Compression: Brotli beside gzip, chosen by `Accept-Encoding` and its
//! qualities (`mw.compress`, static files, files compressed beforehand),
//! and request bodies sent compressed (`mw.decompress`), on every protocol.

mod support;

use std::io::{Read, Write};
use std::path::PathBuf;

use facile::runtime::Runtime;
use facile::testing::{parse_response_bytes, request_bytes};
use support::{on_worker, sockets};

const APP: &str = r#"
fn page(req) = text(repeat("Bonjour à tous, ceci se compresse bien. " 200))
fn tiny(req) = "court"
fn image(req) = binary(bytes(repeat("p" 4000)) "image/png")
fn echo(req) = {size: len(req.bytes()) text: req.body()}
fn parsed(req) = req.json()

app("Compression")
  |> on_get("/page" page)
  |> on_get("/tiny" tiny)
  |> on_get("/image" image)
  |> on_post("/echo" echo)
  |> on_post("/json" parsed)
  |> assets("/static" "public")
  |> middleware(mw.compress())
  |> middleware(mw.decompress())
"#;

const STYLE: &str = "body { color: rebeccapurple; margin: 0 auto; }\n";

/// An application folder: a style sheet, a script with its versions compressed
/// beforehand, and a large file of data with its gzip beside it.
fn folder(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-test-compression-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("public")).unwrap();
    std::fs::write(dir.join("app.ry"), source).unwrap();
    std::fs::write(dir.join("public/site.css"), STYLE.repeat(100)).unwrap();
    std::fs::write(dir.join("public/app.js"), "console.log(1);\n".repeat(200)).unwrap();
    std::fs::write(dir.join("public/app.js.br"), b"made beforehand, br").unwrap();
    std::fs::write(dir.join("public/app.js.gz"), b"made beforehand, gz").unwrap();
    let data = "{\"n\": 1}\n".repeat(1_100_000);
    std::fs::write(dir.join("public/data.json"), &data).unwrap();
    std::fs::write(dir.join("public/data.json.gz"), facile::http::gzip(data.as_bytes())).unwrap();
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

    /// The body as it was before it was compressed.
    fn plain(&self) -> Vec<u8> {
        let codings = self.header("content-encoding").unwrap_or("identity");
        facile::http::decode_body(codings, &self.body, 64 << 20).expect("a body that decompresses")
    }
}

fn raw(bytes: &[u8]) -> Raw {
    let (status, headers, body) = parse_response_bytes(bytes);
    Raw { status, headers, body: body.to_vec() }
}

fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Raw {
    raw(&rt.respond(&request_bytes(method, target, headers, body)))
}

fn with(name: &str, source: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let dir = folder(name, source);
    let entry = dir.join("app.ry");
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.start(true).expect("it starts");
        f(&mut rt);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

fn page_text() -> Vec<u8> {
    "Bonjour à tous, ceci se compresse bien. ".repeat(200).into_bytes()
}

#[test]
fn responses_in_the_coding_the_client_prefers() {
    with("responses", APP, |rt| {
        for _ in 0..2 {
            // Twice: made, then given again from the cache of pure responses.
            for (accept, coding) in [
                ("gzip, deflate, br", Some("br")),
                ("br;q=1.0, gzip;q=0.8", Some("br")),
                ("gzip;q=1.0, br;q=0.5", Some("gzip")),
                ("br;q=0, gzip", Some("gzip")),
                ("gzip", Some("gzip")),
                ("*", Some("br")),
                ("identity", None),
                ("", None),
            ] {
                let a = send(rt, "GET", "/page", &[("accept-encoding", accept)], b"");
                assert_eq!(a.status, 200);
                assert_eq!(a.header("content-encoding"), coding, "{accept:?}");
                assert_eq!(a.plain(), page_text(), "{accept:?}");
                if coding.is_some() {
                    assert_eq!(a.header("vary"), Some("accept-encoding"));
                    assert!(a.body.len() < page_text().len() / 5, "{accept}: {} bytes", a.body.len());
                }
            }
        }
        // Small bodies and images pass as they are.
        assert_eq!(send(rt, "GET", "/tiny", &[("accept-encoding", "br")], b"").header("content-encoding"), None);
        let a = send(rt, "GET", "/image", &[("accept-encoding", "br, gzip")], b"");
        assert_eq!((a.header("content-encoding"), a.body.len()), (None, 4000));
    });
}

#[test]
fn static_files_and_their_versions_compressed_beforehand() {
    with("statics", APP, |rt| {
        // A file compressed beforehand is sent as it was written, to who accepts it.
        let a = send(rt, "GET", "/static/app.js", &[("accept-encoding", "gzip, br")], b"");
        assert_eq!((a.header("content-encoding"), a.body.as_slice()), (Some("br"), &b"made beforehand, br"[..]));
        let a = send(rt, "GET", "/static/app.js", &[("accept-encoding", "gzip")], b"");
        assert_eq!((a.header("content-encoding"), a.body.as_slice()), (Some("gzip"), &b"made beforehand, gz"[..]));
        let a = send(rt, "GET", "/static/app.js", &[], b"");
        assert_eq!((a.header("content-encoding"), a.body.len()), (None, 3200));
        // A file compressed as it is served (gzip while developing: Brotli is made once, in production).
        let a = send(rt, "GET", "/static/site.css", &[("accept-encoding", "gzip")], b"");
        assert_eq!(a.header("content-encoding"), Some("gzip"));
        assert_eq!(a.plain(), STYLE.repeat(100).into_bytes());
        // A large file, from the disk: its gzip beside it, from the disk too.
        let data = "{\"n\": 1}\n".repeat(1_100_000).into_bytes();
        let a = send(rt, "GET", "/static/data.json", &[("accept-encoding", "br, gzip")], b"");
        assert_eq!(a.header("content-encoding"), Some("gzip"));
        assert!(a.body.len() < data.len() / 10);
        assert!(a.plain() == data);
        let a = send(rt, "GET", "/static/data.json", &[], b"");
        assert_eq!((a.header("content-encoding"), a.body.len()), (None, data.len()));
        // A part of a file is a part of the file itself.
        let a = send(rt, "GET", "/static/data.json", &[("accept-encoding", "gzip"), ("range", "bytes=0-8")], b"");
        assert_eq!((a.status, a.header("content-encoding"), a.body.as_slice()), (206, None, &data[..9]));
    });
}

#[test]
fn bodies_sent_compressed_are_read_decompressed() {
    with("bodies", APP, |rt| {
        let text = "Bonjour à tous ".repeat(500);
        let zlib = {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
            e.write_all(text.as_bytes()).unwrap();
            e.finish().unwrap()
        };
        for (coding, body) in [
            ("gzip", facile::http::gzip(text.as_bytes())),
            ("br", facile::http::brotli(text.as_bytes(), 4)),
            ("deflate", zlib),
            ("identity", text.clone().into_bytes()),
        ] {
            let a = send(rt, "POST", "/echo", &[("content-encoding", coding)], &body);
            assert_eq!(a.status, 200, "{coding}");
            let seen: serde_json::Value = serde_json::from_slice(&a.plain()).unwrap();
            assert_eq!((seen["size"].as_u64(), seen["text"].as_str()), (Some(text.len() as u64), Some(text.as_str())), "{coding}");
        }
        let json = facile::http::gzip(br#"{"title": "Lait", "done": false}"#);
        let a = send(rt, "POST", "/json", &[("content-encoding", "gzip"), ("content-type", "application/json")], &json);
        assert_eq!(String::from_utf8(a.plain()).unwrap(), r#"{"title":"Lait","done":false}"#);
        // A bomb: 64 MiB of zeros in a few kB stop at the limit of the body (8 MiB).
        let bomb = facile::http::brotli(&vec![0u8; 64 << 20], 4);
        let a = send(rt, "POST", "/echo", &[("content-encoding", "br")], &bomb);
        assert_eq!(a.status, 413);
        assert!(String::from_utf8_lossy(&a.body).contains("once decompressed"));
        // What its coding does not say, a coding not read here.
        assert_eq!(send(rt, "POST", "/echo", &[("content-encoding", "gzip")], b"not gzip").status, 400);
        let a = send(rt, "POST", "/echo", &[("content-encoding", "zstd")], b"x");
        assert_eq!((a.status, a.header("accept-encoding")), (415, Some("gzip, deflate, br")));
    });
}

#[test]
fn without_decompress_a_body_stays_as_it_came() {
    let source = APP.replace("  |> middleware(mw.decompress())\n", "");
    with("raw", &source, |rt| {
        let gz = facile::http::gzip(b"hello");
        let a = send(rt, "POST", "/echo", &[("content-encoding", "gzip")], &gz);
        let seen: serde_json::Value = serde_json::from_slice(&a.plain()).unwrap();
        assert_eq!(seen["size"].as_u64(), Some(gz.len() as u64));
    });
    let wrong = "app(\"W\") |> middleware(mw.decompress({max: \"big\"}))\n";
    assert!(support::load_error("decompress-options", &[("app.ry", wrong)]).contains("the only option is `max`"));
}

// ----- over the network -------------------------------------------------------

fn http(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Raw {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut head = format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    raw(&bytes)
}

#[test]
fn compression_over_http_1_1() {
    let dir = folder("http1", APP);
    let server = sockets::serve_entry(dir.join("app.ry"), 2);
    let a = http(server.port, "GET", "/page", &[("accept-encoding", "br")], b"");
    assert_eq!(a.header("content-encoding"), Some("br"));
    assert_eq!(a.plain(), page_text());
    let a = http(server.port, "POST", "/echo", &[("content-encoding", "br")], &facile::http::brotli(b"over the network", 4));
    assert!(String::from_utf8(a.plain()).unwrap().contains("\"text\":\"over the network\""));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "tls")]
mod secure {
    use super::*;
    use support::secure::{self, DATA, END_HEADERS, END_STREAM, H2, HEADERS};

    #[test]
    fn compression_over_tls_and_http_2() {
        let dir = folder("tls", APP);
        let certificate = secure::certificate_in(&dir, "cert");
        facile::runtime::set_https(true);
        let acceptor = facile::server::tls::Acceptor::from_files(&certificate.cert, &certificate.key, true).unwrap();
        let config = facile::server::Config { workers: 2, tls: Some(acceptor), ..facile::server::Config::default() };
        let server = sockets::serve_config(dir.join("app.ry"), config);
        // HTTP/1.1 over TLS.
        let mut stream = secure::connect(server.port, &certificate, &["http/1.1"]);
        stream.write_all(b"GET /page HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: br\r\nConnection: close\r\n\r\n").unwrap();
        let a = raw(&secure::read_all(&mut stream));
        assert_eq!((a.header("content-encoding"), a.plain()), (Some("br"), page_text()));
        // HTTP/2: a compressed response, and a compressed request.
        let mut h2 = H2::connect(server.port, &certificate);
        h2.request(1, "GET", "/page", &[("accept-encoding", "gzip;q=0.5, br")]);
        let (answer, body) = h2.response_bytes(1);
        assert_eq!(answer.header("content-encoding"), Some("br"));
        assert_eq!(facile::http::decode_body("br", &body, 1 << 20).unwrap(), page_text());
        let sent = facile::http::gzip("par HTTP/2".as_bytes());
        let fields = secure::block(&[
            (":method", "POST"),
            (":scheme", "https"),
            (":path", "/echo"),
            (":authority", "localhost"),
            ("content-encoding", "gzip"),
        ]);
        h2.send(HEADERS, END_HEADERS, 3, &fields);
        h2.send(DATA, END_STREAM, 3, &sent);
        let (_, body) = h2.response_bytes(3);
        assert!(String::from_utf8_lossy(&body).contains("\"text\":\"par HTTP/2\""), "{}", String::from_utf8_lossy(&body));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
