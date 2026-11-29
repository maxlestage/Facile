//! HTTP/3 served by the engine, against a client that is not ours: quinn
//! (QUIC) and h3 (HTTP/3), the libraries of the Rust ecosystem.
#![cfg(feature = "http3")]

mod support;

use std::sync::Arc;
use std::time::Duration;

use bytes::{Buf, Bytes};
use facile::server::quic::Http3;
use support::secure::{self, Certificate};
use support::sockets::Server;
use support::Answer;

const APP: &str = r#"
fn home(req) = "bonjour"
fn big(req) = text(repeat("abcdefghij" 30000))
fn echo(req) = json({body: req.body() method: req.method cookie: req.cookie("b") host: req.header("host") agent: req.header("user-agent")})
fn login(req) = with_cookie(text("ok") "sid" "1")
fn bytes_back(req) = binary(req.bytes() "image/png")

fn photo(req)
  sent = req.multipart()?
  file = sent.files[0]
  binary(file.bytes() file.content_type) |> with_header("x-caption" sent.fields.caption)
end

app("Quic")
  |> middleware(mw.compress())
  |> on_get("/" home)
  |> on_get("/big" big)
  |> on_post("/echo" echo)
  |> on_get("/login" login)
  |> on_post("/bytes" bytes_back)
  |> on_post("/photo" photo)
  |> metrics("/internal/metrics" {token: "un-jeton-de-plus-de-seize"})
"#;

/// Serves `APP` over HTTPS, HTTP/2 and HTTP/3 (the UDP port of the same number).
fn serve(name: &str, workers: usize) -> (Server, Certificate) {
    secure::serve_with(name, APP, workers, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    })
}

type Send = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;

/// A QUIC connection to the server, checking its certificate, and what sends requests on it.
async fn connect(port: u16, cert: &Certificate) -> (quinn::Endpoint, Send) {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(cert.der.clone())).unwrap();
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let config = quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap()));
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(config);
    let connection = endpoint.connect(([127, 0, 0, 1], port).into(), "localhost").unwrap().await.expect("the QUIC handshake");
    let (mut driver, send) = h3::client::new(h3_quinn::Connection::new(connection)).await.expect("HTTP/3 starts");
    tokio::spawn(async move {
        let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });
    (endpoint, send)
}

/// A request and its whole response.
async fn ask(send: &mut Send, port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Answer {
    ask_bytes(send, port, method, target, headers, body).await.0
}

/// Like `ask`, with the body of the response as it came too.
async fn ask_bytes(send: &mut Send, port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> (Answer, Vec<u8>) {
    let mut request = http::Request::builder().method(method).uri(format!("https://localhost:{port}{target}"));
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    let mut stream = send.send_request(request.body(()).unwrap()).await.expect("the request is sent");
    if !body.is_empty() {
        stream.send_data(Bytes::copy_from_slice(body)).await.expect("the body is sent");
    }
    stream.finish().await.expect("the request ends");
    let response = stream.recv_response().await.expect("a response");
    let mut bytes = Vec::new();
    while let Some(mut chunk) = stream.recv_data().await.expect("the body of the response") {
        bytes.extend_from_slice(&chunk.copy_to_bytes(chunk.remaining()));
    }
    let answer = Answer {
        status: response.status().as_u16(),
        headers: response.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect(),
        body: String::from_utf8_lossy(&bytes).into_owned(),
    };
    (answer, bytes)
}

fn run<T>(f: impl std::future::Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async { tokio::time::timeout(Duration::from_secs(60), f).await.expect("the test ends in time") })
}

#[test]
fn bytes_and_forms_with_files_over_http_3() {
    let (server, cert) = serve("h3-bodies", 1);
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        let bytes: Vec<u8> = (0..=255).chain([0xff, 0xfe, 0x00, 0xc3, 0x28]).collect();
        let (a, body) = ask_bytes(&mut send, port, "POST", "/bytes", &[], &bytes).await;
        assert_eq!((a.status, a.header("content-type")), (200, Some("image/png")));
        assert_eq!(body, bytes);
        let form = facile::multipart::write("xyz", &[("caption", None, b"Brest"), ("photo", Some(("p.png", "image/png")), &bytes)]);
        let (a, body) = ask_bytes(&mut send, port, "POST", "/photo", &[("content-type", "multipart/form-data; boundary=xyz")], &form).await;
        assert_eq!((a.status, a.header("x-caption")), (200, Some("Brest")));
        assert_eq!(body, bytes);
        let a = ask(&mut send, port, "POST", "/photo", &[("content-type", "multipart/form-data; boundary=xyz")], b"--xyz\r\nbroken").await;
        assert_eq!(a.status, 400);
    });
}

#[test]
fn large_files_and_ranges_over_http_3() {
    let source = "fn piece(req) = send_file(req.params.name {root: \"files\"})\napp(\"Files\") |> on_get(\"/files/*name\" piece) |> assets(\"/static\" \"files\")\n";
    let (server, cert) = secure::serve_with("h3-files", source, 1, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    // Files are looked for at each request while developing: written once the server listens.
    let dir = std::env::temp_dir().join(format!("facile-test-ws-h3-files-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("files")).unwrap();
    let big: Vec<u8> = (0..(3usize << 20)).map(|i| ((i * 7 + i / 251) % 256) as u8).collect();
    std::fs::write(dir.join("files/big.bin"), &big).unwrap();
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        for path in ["/static/big.bin", "/files/big.bin"] {
            let (a, body) = ask_bytes(&mut send, port, "GET", path, &[], b"").await;
            assert_eq!((a.status, body.len()), (200, big.len()), "{path}");
            assert!(body == big, "{path}: the large file came back changed");
            assert_eq!(a.header("accept-ranges"), Some("bytes"));
            let (a, body) = ask_bytes(&mut send, port, "GET", path, &[("range", "bytes=2000000-2000009")], b"").await;
            assert_eq!((a.status, body.as_slice()), (206, &big[2_000_000..2_000_010]), "{path}");
            let a = ask(&mut send, port, "GET", path, &[("range", "bytes=9000000-")], b"").await;
            assert_eq!(a.status, 416);
        }
    });
}

#[test]
fn events_over_http_3() {
    let source = r#"
fn live(req) = [sse.join("h3") sse.send("welcome")]
fn publish(req) = {reached: sse.publish("h3" req.body())}
fn upto(n) = if n < 3 then Some(["piece {n}\n" n + 1]) else None
fn pieces(req) = stream(0 upto)
app("Events") |> on_sse("/live" live) |> on_post("/publish" publish) |> on_get("/pieces" pieces)
"#;
    let (server, cert) = secure::serve_with("h3-events", source, 1, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        let request = http::Request::builder().method("GET").uri(format!("https://localhost:{port}/live")).body(()).unwrap();
        let mut live = send.send_request(request).await.expect("the request is sent");
        live.finish().await.expect("the request ends");
        let response = live.recv_response().await.expect("a response");
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(response.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("text/event-stream"));
        let mut got = String::new();
        async fn more(live: &mut h3::client::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>, got: &mut String, needle: &str) {
            while !got.contains(needle) {
                let mut chunk = live.recv_data().await.expect("the body").expect("more of the body");
                got.push_str(&String::from_utf8_lossy(&chunk.copy_to_bytes(chunk.remaining())));
            }
        }
        more(&mut live, &mut got, "data: welcome\n\n").await;
        // Published by another request of the same connection.
        let a = ask(&mut send, port, "POST", "/publish", &[], b"over quic").await;
        assert!(a.body.contains("\"reached\":1"), "{}", a.body);
        more(&mut live, &mut got, "data: over quic\n\n").await;
        let a = ask(&mut send, port, "GET", "/pieces", &[], b"").await;
        assert_eq!((a.status, a.body.as_str()), (200, "piece 0\npiece 1\npiece 2\n"));
    });
}

#[test]
fn compression_over_http_3() {
    let source = "fn big(req) = text(repeat(\"abcdefghij\" 30000))\nfn echo(req) = req.body()\napp(\"Compressed\") |> on_get(\"/big\" big) |> on_post(\"/echo\" echo) |> middleware(mw.compress()) |> middleware(mw.decompress())\n";
    let (server, cert) = secure::serve_with("h3-compression", source, 1, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        let (a, body) = ask_bytes(&mut send, port, "GET", "/big", &[("accept-encoding", "gzip;q=0.8, br")], b"").await;
        assert_eq!(a.header("content-encoding"), Some("br"));
        assert_eq!(facile::http::decode_body("br", &body, 1 << 20).unwrap(), "abcdefghij".repeat(30000).into_bytes());
        let a = ask(&mut send, port, "POST", "/echo", &[("content-encoding", "br")], &facile::http::brotli(b"over quic", 4)).await;
        assert_eq!(a.body, "over quic");
    });
}

#[test]
fn time_limits_over_http_3() {
    let source = "fn spin(n) = spin(n + 1)\nfn forever(req) = \"{spin(0)}\"\nfn quick(req) = \"quick\"\napp(\"Limits\") |> on_get(\"/forever\" forever [mw.timeout(0.3)]) |> on_get(\"/quick\" quick [mw.concurrency(1)])\n";
    let (server, cert) = secure::serve_with("h3-limits", source, 1, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        let a = ask(&mut send, port, "GET", "/forever", &[], b"").await;
        assert_eq!(a.status, 503, "{}", a.body);
        // One at a time is room enough for requests that follow each other.
        for _ in 0..3 {
            assert_eq!(ask(&mut send, port, "GET", "/quick", &[], b"").await.body, "quick");
        }
    });
}

/// What `facile serve` says once it speaks HTTP/3: responses tell browsers (the first call decides for the program).
const ADVERTISED: u16 = 4433;

#[test]
fn requests_and_responses_over_http_3() {
    facile::runtime::set_http3(ADVERTISED);
    let (server, cert) = serve("h3", 2);
    let port = server.port;
    run(async {
        let (_endpoint, mut send) = connect(port, &cert).await;
        let a = ask(&mut send, port, "GET", "/", &[], b"").await;
        assert_eq!((a.status, a.body.as_str()), (200, "bonjour"));
        assert_eq!(a.header("content-length"), Some("7"));
        assert!(a.header("date").is_some());
        // The same routes, bodies, headers and cookies as in HTTP/1.1.
        let a =
            ask(&mut send, port, "POST", "/echo?x=1", &[("cookie", "a=1"), ("cookie", "b=2"), ("user-agent", "un client")], b"salut").await;
        assert_eq!(a.status, 200);
        assert!(
            a.body.contains(r#""body":"salut""#) && a.body.contains(r#""cookie":"2""#) && a.body.contains(r#""agent":"un client""#),
            "{}",
            a.body
        );
        assert!(a.body.contains(&format!(r#""host":"localhost:{port}""#)), "{}", a.body);
        assert_eq!(ask(&mut send, port, "GET", "/nowhere", &[], b"").await.status, 404);
        let a = ask(&mut send, port, "HEAD", "/big", &[], b"").await;
        assert_eq!((a.status, a.header("content-length"), a.body.len()), (200, Some("300000"), 0));
        // A response of many datagrams, whole; then from the cache of pure responses; compressed for who asks.
        for _ in 0..3 {
            let a = ask(&mut send, port, "GET", "/big", &[], b"").await;
            assert_eq!((a.status, a.body.len()), (200, 300_000));
            assert!(a.body.as_bytes().chunks(10).all(|c| c == b"abcdefghij"));
        }
        let a = ask(&mut send, port, "GET", "/big", &[("accept-encoding", "gzip")], b"").await;
        assert_eq!(a.header("content-encoding"), Some("gzip"));
        // Cookies are `Secure`; the response says where HTTP/3 is spoken.
        let a = ask(&mut send, port, "GET", "/login", &[], b"").await;
        assert!(a.header("set-cookie").unwrap().ends_with("; Secure"), "{:?}", a.headers);
        assert_eq!(a.header("alt-svc"), Some(format!("h3=\":{ADVERTISED}\"; ma=86400").as_str()));
        // A large body, sent back.
        let body = vec![b'u'; 3 << 20];
        let a = ask(&mut send, port, "POST", "/echo", &[], &body).await;
        assert_eq!(a.status, 200);
        assert!(a.body.len() > body.len() && a.body.contains(&"u".repeat(100_000)));
        // Sixty requests at once on one connection, large and small.
        let tasks: Vec<_> = (0..60)
            .map(|i| {
                let mut send = send.clone();
                tokio::spawn(async move { (i, ask(&mut send, port, "GET", if i % 3 == 0 { "/big" } else { "/" }, &[], b"").await) })
            })
            .collect();
        for task in tasks {
            let (i, a) = task.await.unwrap();
            assert_eq!((a.status, a.body.len()), (200, if i % 3 == 0 { 300_000 } else { 7 }), "request {i}");
        }
        // The requests of HTTP/3 are counted like the others.
        let bearer = [("authorization", "Bearer un-jeton-de-plus-de-seize")];
        let count = |a: &Answer| {
            a.body
                .lines()
                .find_map(|l| l.strip_prefix("facile_requests_total{status=\"4xx\"}"))
                .and_then(|v| v.trim().parse::<f64>().ok())
                .expect("the metric")
        };
        let before = count(&ask(&mut send, port, "GET", "/internal/metrics", &bearer, b"").await);
        assert_eq!(ask(&mut send, port, "GET", "/nowhere", &[], b"").await.status, 404);
        assert_eq!(count(&ask(&mut send, port, "GET", "/internal/metrics", &bearer, b"").await), before + 1.0);
        // Other clients, each with its address: whichever worker gets them answers.
        for _ in 0..8 {
            let (_endpoint, mut other) = connect(port, &cert).await;
            assert_eq!(ask(&mut other, port, "GET", "/", &[], b"").await.body, "bonjour");
        }
    });
    // The same server answers HTTP/1.1 and HTTP/2 over TLS on the TCP port, and says HTTP/3 is there.
    let a = secure::https(port, &cert, "GET", "/", &[], "");
    assert_eq!((a.status, a.body.as_str()), (200, "bonjour"));
    assert_eq!(a.header("alt-svc"), Some(format!("h3=\":{ADVERTISED}\"; ma=86400").as_str()));
    let mut h2 = secure::H2::connect(port, &cert);
    h2.request(1, "GET", "/", &[]);
    assert_eq!(h2.response(1).header("alt-svc"), Some(format!("h3=\":{ADVERTISED}\"; ma=86400").as_str()));
}

// ----- what a well-behaved client never sends ---------------------------------------

use facile::server::h3::{decode_fields, encode_field, varint, write_varint};

/// A QUIC connection that speaks HTTP/3 by hand.
async fn raw(port: u16, cert: &Certificate) -> (quinn::Endpoint, quinn::Connection) {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(cert.der.clone())).unwrap();
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let config = quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap()));
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(config);
    let connection = endpoint.connect(([127, 0, 0, 1], port).into(), "localhost").unwrap().await.expect("the QUIC handshake");
    (endpoint, connection)
}

/// A connection whose client sent its control stream and its settings.
async fn settled(port: u16, cert: &Certificate) -> (quinn::Endpoint, quinn::Connection, quinn::SendStream) {
    let (endpoint, connection) = raw(port, cert).await;
    let mut control = connection.open_uni().await.unwrap();
    control.write_all(&[0, 4, 0]).await.unwrap();
    (endpoint, connection, control)
}

fn frame(kind: u64, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(kind, &mut out);
    write_varint(payload.len() as u64, &mut out);
    out.extend_from_slice(payload);
    out
}

/// A field section, as a client that keeps no table writes it.
fn section(fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = vec![0, 0];
    for (name, value) in fields {
        encode_field(name.as_bytes(), value.as_bytes(), &mut out);
    }
    out
}

fn get(path: &str) -> Vec<u8> {
    frame(1, &section(&[(":method", "GET"), (":scheme", "https"), (":path", path), (":authority", "localhost")]))
}

/// How a request stream ended: its response, or the code it was reset with.
#[derive(Debug, PartialEq)]
enum Ended {
    Response(u16, Vec<u8>),
    Reset(u64),
    /// The connection was closed, with this code.
    Closed(u64),
}

/// Sends `bytes` on a new request stream, ends it, and reads what comes back.
async fn exchange(connection: &quinn::Connection, bytes: &[u8]) -> Ended {
    let Ok((mut send, mut receive)) = connection.open_bi().await else { return closed(connection).await };
    let _ = send.write_all(bytes).await;
    let _ = send.finish();
    match receive.read_to_end(8 << 20).await {
        Ok(all) => {
            let (mut at, mut status, mut body) = (0, 0, Vec::new());
            while at < all.len() {
                let (kind, len) = (varint(&all, &mut at).unwrap(), varint(&all, &mut at).unwrap() as usize);
                let payload = &all[at..at + len];
                at += len;
                match kind {
                    1 => decode_fields(payload, &mut |name, value| {
                        if name == b":status" {
                            status = std::str::from_utf8(value).unwrap().parse().unwrap();
                        }
                    })
                    .expect("a field section"),
                    0 => body.extend_from_slice(payload),
                    _ => {}
                }
            }
            Ended::Response(status, body)
        }
        Err(quinn::ReadToEndError::Read(quinn::ReadError::Reset(code))) => Ended::Reset(code.into_inner()),
        Err(_) => closed(connection).await,
    }
}

async fn closed(connection: &quinn::Connection) -> Ended {
    match connection.closed().await {
        quinn::ConnectionError::ApplicationClosed(close) => Ended::Closed(close.error_code.into_inner()),
        other => panic!("the connection ended otherwise: {other:?}"),
    }
}

#[test]
fn what_is_not_http_3_is_refused() {
    let (server, cert) = serve("h3-raw", 1);
    let port = server.port;
    run(async {
        let (_endpoint, connection, _control) = settled(port, &cert).await;
        // By hand, as the client above does it.
        assert_eq!(exchange(&connection, &get("/")).await, Ended::Response(200, b"bonjour".to_vec()));
        let post = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo"), ("content-length", "5")]));
        let Ended::Response(200, body) = exchange(&connection, &[post.clone(), frame(0, b"sal"), frame(0, b"ut")].concat()).await else {
            panic!()
        };
        assert!(String::from_utf8_lossy(&body).contains(r#""body":"salut""#));
        // Frames and streams we do not know are left aside (clients send some on purpose), trailers are read past.
        let mut odd = connection.open_uni().await.unwrap();
        odd.write_all(&[0x21, 1, 2, 3]).await.unwrap();
        let grease = frame(0x21, b"whatever");
        let trailers = frame(1, &section(&[("x-checksum", "abc")]));
        let all = [grease.clone(), post.clone(), grease.clone(), frame(0, b"salut"), trailers, grease].concat();
        assert!(matches!(exchange(&connection, &all).await, Ended::Response(200, _)));
        // What is not a request resets its stream (H3_MESSAGE_ERROR), and the connection goes on.
        for fields in [
            vec![(":method", "GET"), (":scheme", "https")],
            vec![(":method", "GET"), (":scheme", "https"), (":path", "/"), ("connection", "close")],
            vec![(":method", "GET"), (":scheme", "https"), (":path", "/"), ("Accept", "*/*")],
            vec![(":method", "GET"), (":scheme", "https"), (":path", "/a b")],
            vec![(":method", "GET"), (":scheme", "https"), ("accept", "*/*"), (":path", "/")],
            vec![(":method", "GET"), (":scheme", "https"), (":path", "/"), ("x-a", "line\r\nbreak")],
        ] {
            assert_eq!(exchange(&connection, &frame(1, &section(&fields))).await, Ended::Reset(0x10e), "{fields:?}");
        }
        // A body that is not as long as it said; a stream that ends before its request, or inside a frame.
        assert_eq!(exchange(&connection, &[post.clone(), frame(0, b"sa")].concat()).await, Ended::Reset(0x10e));
        assert_eq!(exchange(&connection, &[]).await, Ended::Reset(0x10e));
        assert_eq!(exchange(&connection, &get("/")[..5]).await, Ended::Reset(0x106));
        // More header fields than a request may have, a body larger than the server takes: answered, not read.
        let long = "v".repeat(20_000);
        let large = frame(1, &section(&[(":method", "GET"), (":scheme", "https"), (":path", "/"), ("x-long", &long)]));
        assert_eq!(exchange(&connection, &large).await, Ended::Response(431, vec![]));
        let huge = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo"), ("content-length", "9000000")]));
        assert_eq!(exchange(&connection, &huge).await, Ended::Response(413, vec![]));
        let open = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]));
        let (mut send, mut receive) = connection.open_bi().await.unwrap();
        send.write_all(&open).await.unwrap();
        let chunk = frame(0, &vec![b'x'; 1 << 20]);
        for _ in 0..9 {
            if send.write_all(&chunk).await.is_err() {
                break;
            }
        }
        let answer = receive.read_to_end(1 << 20).await.expect("the refusal");
        let mut status = String::new();
        decode_fields(&answer[2..], &mut |name, value| {
            if name == b":status" {
                status = String::from_utf8_lossy(value).into_owned();
            }
        })
        .unwrap();
        assert_eq!(status, "413");
        // The connection still answers.
        assert_eq!(exchange(&connection, &get("/")).await, Ended::Response(200, b"bonjour".to_vec()));
    });
    // What breaks the connection itself closes it, with the code that says why.
    let cases: Vec<(&str, Vec<u8>, u64)> = vec![
        // A field named in a table we do not keep.
        ("a dynamic table", frame(1, &[0, 0, 0x80]), 0x200),
        ("a section that cannot be read", frame(1, &[0, 0, 0x51, 0x7f]), 0x200),
        // A body before its request, a frame of the control stream on a request stream.
        ("data first", frame(0, b"body"), 0x105),
        ("settings on a request", frame(4, &[]), 0x105),
        ("data after trailers", [get("/"), frame(1, &section(&[("x-t", "1")])), frame(0, b"late")].concat(), 0x105),
    ];
    for (what, bytes, code) in cases {
        run(async {
            let (_endpoint, connection, _control) = settled(port, &cert).await;
            assert_eq!(exchange(&connection, &bytes).await, Ended::Closed(code), "{what}");
        });
    }
    run(async {
        // The control stream: two of them, one that does not start with the settings, one that ends.
        let (_endpoint, connection, _control) = settled(port, &cert).await;
        let mut second = connection.open_uni().await.unwrap();
        second.write_all(&[0, 4, 0]).await.unwrap();
        assert_eq!(closed(&connection).await, Ended::Closed(0x103));
        let (_endpoint, connection) = raw(port, &cert).await;
        let mut control = connection.open_uni().await.unwrap();
        control.write_all(&[0, 7, 1, 0]).await.unwrap();
        assert_eq!(closed(&connection).await, Ended::Closed(0x10a));
        let (_endpoint, connection, mut control) = settled(port, &cert).await;
        control.finish().unwrap();
        assert_eq!(closed(&connection).await, Ended::Closed(0x104));
        // Requests opened and given up at once: past two hundred, the connection ends (H3_EXCESSIVE_LOAD).
        let (_endpoint, connection, _control) = settled(port, &cert).await;
        for _ in 0..300 {
            let Ok((mut send, _receive)) = connection.open_bi().await else { break };
            let _ = send.write_all(&get("/")[..3]).await;
            let _ = send.reset(0x10cu32.into());
        }
        assert_eq!(closed(&connection).await, Ended::Closed(0x107));
        // The server still answers the others.
        let (_endpoint, connection, _control) = settled(port, &cert).await;
        assert_eq!(exchange(&connection, &get("/")).await, Ended::Response(200, b"bonjour".to_vec()));
    });
}

#[test]
fn a_request_that_does_not_arrive_is_given_up_alone() {
    let (server, cert) = secure::serve_with("h3-slow", APP, 1, true, |config| {
        config.read_timeout = Duration::from_secs(1);
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    run(async {
        let (_endpoint, connection, _control) = settled(server.port, &cert).await;
        let (mut send, mut receive) = connection.open_bi().await.unwrap();
        let post = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]));
        send.write_all(&[post, frame(0, b"the beginning")].concat()).await.unwrap();
        // H3_REQUEST_CANCELLED: this request was given up; the connection is not.
        match receive.read_to_end(1 << 20).await {
            Err(quinn::ReadToEndError::Read(quinn::ReadError::Reset(code))) => assert_eq!(code.into_inner(), 0x10c),
            other => panic!("the stream was not reset: {other:?}"),
        }
        assert_eq!(exchange(&connection, &get("/")).await, Ended::Response(200, b"bonjour".to_vec()));
    });
}

#[test]
fn a_client_shows_that_its_address_is_its_own() {
    // What a worker asks of new clients once it holds many connections, asked here of every client.
    let (server, cert) = secure::serve_with("h3-retry", APP, 2, true, |config| {
        let acceptor = config.tls.as_ref().expect("a certificate");
        let mut http3 = Http3::new(acceptor, config).expect("HTTP/3 starts");
        http3.validate_above = 0;
        config.http3 = Some(http3);
    });
    run(async {
        for _ in 0..4 {
            let (_endpoint, mut send) = connect(server.port, &cert).await;
            assert_eq!(ask(&mut send, server.port, "GET", "/", &[], b"").await.body, "bonjour");
            let a = ask(&mut send, server.port, "GET", "/big", &[], b"").await;
            assert_eq!(a.body.len(), 300_000);
        }
    });
}

/// `on_error` answers the `413` of a body too large over HTTP/3 too: said by
/// its length, or seen as the body arrives; the connection goes on.
#[test]
fn on_error_sees_a_body_too_large_over_http_3() {
    let source = "fn errors(req status message) = json({status: status message: message method: req.method})\n\napp(\"Large\") |> on_post(\"/\" fn(req) = \"ok\") |> on_error(errors)\n";
    let (server, cert) = secure::serve_with("h3-on-error", source, 1, true, |config| {
        config.max_body = 1000;
        let acceptor = config.tls.as_ref().expect("a certificate");
        config.http3 = Some(Http3::new(acceptor, config).expect("HTTP/3 starts"));
    });
    let port = server.port;
    let said = b"{\"status\":413,\"message\":\"the body of the request is too large\",\"method\":\"post\"}".to_vec();
    run(async {
        let (_endpoint, connection, _control) = settled(port, &cert).await;
        let announced = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/"), ("content-length", "5000")]));
        assert_eq!(exchange(&connection, &announced).await, Ended::Response(413, said.clone()));
        let open = frame(1, &section(&[(":method", "POST"), (":scheme", "https"), (":path", "/")]));
        assert_eq!(exchange(&connection, &[open.clone(), frame(0, &[b'x'; 3000])].concat()).await, Ended::Response(413, said.clone()));
        assert_eq!(exchange(&connection, &[open, frame(0, b"small")].concat()).await, Ended::Response(200, b"ok".to_vec()));
    });
}
