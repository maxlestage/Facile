//! HTTPS served by the engine itself, against real clients: a TLS client
//! that checks the certificate (HTTP/1.1, WebSocket), `curl` for HTTP/2,
//! and an HTTP/2 client that writes its frames by hand for what a
//! well-behaved client never sends.
#![cfg(feature = "tls")]

mod support;

use std::io::{Read, Write};
use std::process::Command;
use std::time::Duration;

use facile::server::tls::Acceptor;
use facile::testing::parse_response;
use support::secure::{self, *};
use support::sockets::{self, Client, Frame as Message};

const APP: &str = r#"
fn home(req) = "bonjour"
fn big(req) = text(repeat("abcdefghij" 30000))
fn echo(req) = json({body: req.body() method: req.method cookie: req.cookie("b") host: req.header("host") agent: req.header("user-agent")})
fn login(req) = with_cookie(text("ok") "sid" "1")
fn session(req) = with_session(text("in") {user: 7})
fn moved(req) = redirect("/big")

fn echo_ws(event) = match event.type
  :message -> if event.binary then [ws.send_binary(event.data)] else [ws.send("echo: {event.text}")]
  _ -> []
end

fn chat(event) = match event.type
  :open -> [ws.join("room")]
  :message -> [ws.broadcast("room" event.text)]
  _ -> []
end

app("Secure")
  |> settings({secret: "une-cle-de-test-de-plus-de-trente-deux-octets"})
  |> middleware(mw.compress())
  |> on_get("/" home)
  |> on_get("/big" big)
  |> on_post("/echo" echo)
  |> on_get("/login" login)
  |> on_get("/session" session)
  |> on_get("/moved" moved)
  |> on_ws("/ws" echo_ws)
  |> on_ws("/chat" chat)
  |> metrics("/internal/metrics" {token: "un-jeton-de-plus-de-seize"})
"#;

fn metric(body: &str, name: &str) -> f64 {
    body.lines().find_map(|l| l.strip_prefix(name)).and_then(|v| v.trim().parse().ok()).unwrap_or_else(|| panic!("no {name} in:\n{body}"))
}

/// The responses of one connection that sent several requests.
fn responses(bytes: &[u8]) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let end = rest.windows(4).position(|w| w == b"\r\n\r\n").expect("a head") + 4;
        let (status, headers, _) = parse_response(&rest[..end]);
        let length: usize = headers.iter().find(|(k, _)| k == "content-length").map_or(0, |(_, v)| v.parse().unwrap());
        out.push((status, String::from_utf8_lossy(&rest[end..end + length]).into_owned()));
        rest = &rest[end + length..];
    }
    out
}

#[test]
fn http_1_1_over_tls() {
    let (server, cert) = secure::serve("h1", APP, 2, true);
    let a = https(server.port, &cert, "GET", "/", &[], "");
    assert_eq!((a.status, a.body.as_str()), (200, "bonjour"));
    // The same routes, bodies, headers and cookies as in plain HTTP.
    let a = https(server.port, &cert, "POST", "/echo?x=1", &[("Cookie", "a=1; b=2")], "salut");
    assert_eq!(a.status, 200);
    assert!(
        a.body.contains(r#""body":"salut""#) && a.body.contains(r#""cookie":"2""#) && a.body.contains(r#""method":"post""#),
        "{}",
        a.body
    );
    assert!(a.body.contains(&format!(r#""host":"localhost:{}""#, server.port)), "{}", a.body);
    assert_eq!(https(server.port, &cert, "GET", "/nowhere", &[], "").status, 404);
    // A response of many TLS records, whole; the second time from the cache of pure responses.
    for _ in 0..3 {
        let a = https(server.port, &cert, "GET", "/big", &[], "");
        assert_eq!((a.status, a.body.len()), (200, 300_000));
        assert!(a.body.starts_with("abcdefghijabcdefghij") && a.body.ends_with("abcdefghij"));
    }
    // Compressed for who asks.
    let a = https(server.port, &cert, "GET", "/big", &[("Accept-Encoding", "gzip")], "");
    assert_eq!(a.header("content-encoding"), Some("gzip"));
    assert!(a.header("content-length").unwrap().parse::<usize>().unwrap() < 5000);
    // The server speaks HTTPS: cookies are `Secure`, in development too.
    let a = https(server.port, &cert, "GET", "/login", &[], "");
    assert!(a.header("set-cookie").unwrap().ends_with("; Secure"), "{:?}", a.headers);
    let a = https(server.port, &cert, "GET", "/session", &[], "");
    assert!(a.header("set-cookie").unwrap().contains("; Secure"), "{:?}", a.headers);

    // Several requests on one connection, one after the other and all at once (pipelining).
    let mut stream = connect(server.port, &cert, &["http/1.1"]);
    assert_eq!(chosen(&stream).as_deref(), Some("http/1.1"));
    for _ in 0..3 {
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut head = [0u8; 4096];
        let n = stream.read(&mut head).unwrap();
        assert!(String::from_utf8_lossy(&head[..n]).ends_with("\r\n\r\nbonjour"));
    }
    let mut all = Vec::new();
    for i in 0..20 {
        all.extend_from_slice(format!("POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{i:02}").as_bytes());
    }
    all.extend_from_slice(b"GET /big HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(&all).unwrap();
    let answers = responses(&read_all(&mut stream));
    assert_eq!(answers.len(), 21);
    for (i, (status, body)) in answers[..20].iter().enumerate() {
        assert_eq!(*status, 200);
        assert!(body.contains(&format!(r#""body":"{i:02}""#)), "{body}");
    }
    assert_eq!(answers[20].1.len(), 300_000);

    // A body sent in pieces, slowly.
    let mut stream = connect(server.port, &cert, &[]);
    assert_eq!(chosen(&stream), None);
    stream.write_all(b"POST /echo HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
    for piece in ["4\r\nWiki\r\n", "5\r\npedia\r\n", "0\r\n\r\n"] {
        std::thread::sleep(Duration::from_millis(30));
        stream.write_all(piece.as_bytes()).unwrap();
    }
    assert!(String::from_utf8_lossy(&read_all(&mut stream)).contains(r#""body":"Wikipedia""#));

    // A large body: more than TLS or the socket take at once.
    let body = "z".repeat(3 << 20);
    let a = https(server.port, &cert, "POST", "/echo", &[], &body);
    assert_eq!(a.status, 200);
    assert_eq!(
        a.body.len(),
        body.len() + r#"{"body":"","method":"post","cookie":null,"host":"localhost:12345","agent":"facile-tests"}"#.len()
    );

    // The requests of HTTPS are counted like the others.
    let bearer = [("Authorization", "Bearer un-jeton-de-plus-de-seize")];
    let before = metric(&https(server.port, &cert, "GET", "/internal/metrics", &bearer, "").body, "facile_requests_total{status=\"4xx\"}");
    assert_eq!(https(server.port, &cert, "GET", "/nowhere", &[], "").status, 404);
    let after = metric(&https(server.port, &cert, "GET", "/internal/metrics", &bearer, "").body, "facile_requests_total{status=\"4xx\"}");
    assert_eq!(after, before + 1.0);
}

#[test]
fn what_is_not_tls_is_closed_and_the_server_goes_on() {
    let (server, cert) = secure::serve("not-tls", APP, 1, true);
    // A plain request on the port of HTTPS: no answer in HTTP, the connection ends.
    let mut plain = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    plain.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    plain.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer);
    assert!(!answer.starts_with(b"HTTP/"), "{:?}", String::from_utf8_lossy(&answer));
    // Noise, a handshake cut short, a connection that says nothing.
    let mut noise = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    noise.write_all(&[0x16, 0x03, 0x01, 0xff, 0xff, 1, 2, 3]).unwrap();
    let mut cut = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    cut.write_all(&[0x16, 0x03, 0x01, 0x02, 0x00, 0x01, 0x00, 0x01, 0xfc, 0x03, 0x03]).unwrap();
    drop(cut);
    let _silent = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    // A client that does not trust the certificate gives up; one that asks for another name too.
    let other = certificate_in(&folder("not-tls-other"), "other");
    assert!(try_connect(server.port, &other, &[]).is_err());
    // The server still answers.
    for _ in 0..3 {
        assert_eq!(https(server.port, &cert, "GET", "/", &[], "").body, "bonjour");
    }
}

#[test]
fn websocket_over_tls() {
    let (server, cert) = secure::serve("wss", APP, 2, true);
    // A browser opens a WebSocket on a connection that only offers HTTP/1.1.
    let stream = connect(server.port, &cert, &["http/1.1"]);
    let origin = format!("https://localhost:{}", server.port);
    let (mut socket, head) = Client::over(stream, server.port, "/ws", &[("Origin", origin.as_str())]);
    assert!(head.starts_with("http/1.1 101"));
    socket.text("salut");
    assert_eq!(socket.read_text(), "echo: salut");
    // A message of many TLS records, and many messages in one write.
    let large: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    socket.frame(0x82, &large);
    assert_eq!(socket.next(), Some(Message::Binary(large)));
    let mut burst = Vec::new();
    for i in 0..500 {
        burst.extend(sockets::masked(0x81, format!("message {i}").as_bytes()));
    }
    socket.raw(&burst);
    for i in 0..500 {
        assert_eq!(socket.read_text(), format!("echo: message {i}"));
    }
    socket.frame(0x89, b"ping");
    assert_eq!(socket.next(), Some(Message::Pong(b"ping".to_vec())));
    // The page of another site may not open a socket here, over TLS either.
    let stream = connect(server.port, &cert, &["http/1.1"]);
    let (_, head, _) = sockets::handshake_on(stream, server.port, "/ws", &[("Origin", "https://evil.example")]);
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");

    // Rooms: sockets over TLS on both workers hear each other.
    let mut members: Vec<Client<Stream>> =
        (0..8).map(|_| Client::over(connect(server.port, &cert, &[]), server.port, "/chat", &[]).0).collect();
    // (A socket is in the room once its worker has seen it open.)
    std::thread::sleep(Duration::from_millis(300));
    members[0].text("à tous");
    for member in members.iter_mut() {
        assert_eq!(member.read_text(), "à tous");
    }
    // A close is answered, and the connection ends.
    socket.close(1000, "bye");
    assert_eq!(socket.read_close().0, 1000);
    assert!(socket.ended());
}

/// What `curl` says of itself: `None` when it is not here, or cannot speak HTTP/2.
fn curl() -> Option<()> {
    let out = Command::new("curl").arg("--version").output().ok()?;
    String::from_utf8_lossy(&out.stdout).contains("HTTP2").then_some(())
}

/// Runs `curl` trusting only `cert`: its output, which must be a success.
fn curl_run(cert: &Certificate, args: &[&str]) -> String {
    let out = Command::new("curl")
        .args(["--silent", "--show-error", "--max-time", "30", "--noproxy", "*", "--cacert"])
        .arg(&cert.cert)
        .args(args)
        .output()
        .expect("curl runs");
    assert!(out.status.success(), "curl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn http_2_with_curl() {
    if curl().is_none() {
        eprintln!("curl with HTTP/2 is not installed: this test did nothing");
        return;
    }
    let (server, cert) = secure::serve("h2-curl", APP, 2, true);
    let url = |path: &str| format!("https://localhost:{}{path}", server.port);
    // The certificate is checked, and the client and the server agree on HTTP/2.
    assert_eq!(curl_run(&cert, &["--http2", "-w", " %{http_version} %{http_code}", &url("/")]), "bonjour 2 200");
    // A client that only speaks HTTP/1.1 is answered in HTTP/1.1, on the same port.
    assert_eq!(curl_run(&cert, &["--http1.1", "-w", " %{http_version} %{http_code}", &url("/")]), "bonjour 1.1 200");
    // Headers, cookies in several fields, a body.
    let out = curl_run(
        &cert,
        &["--http2", "-X", "POST", "-d", "salut", "-H", "Cookie: a=1", "-H", "Cookie: b=2", "-A", "un client", &url("/echo")],
    );
    assert!(out.contains(r#""body":"salut""#) && out.contains(r#""cookie":"2""#) && out.contains(r#""agent":"un client""#), "{out}");
    assert!(out.contains(&format!(r#""host":"localhost:{}""#, server.port)), "{out}");
    // The headers of a response: lower case, none of those of an HTTP/1.1 connection.
    let head = curl_run(&cert, &["--http2", "-I", &url("/login")]);
    assert!(head.starts_with("HTTP/2 200"), "{head}");
    assert!(
        head.contains("set-cookie: sid=1; Path=/; HttpOnly; SameSite=Lax; Secure\r\n") && head.contains("content-length: 2\r\n"),
        "{head}"
    );
    assert!(!head.to_ascii_lowercase().contains("connection:"), "{head}");
    assert_eq!(curl_run(&cert, &["--http2", "-o", "/dev/null", "-w", "%{http_code}", &url("/nowhere")]), "404");
    // A redirect followed on the same connection.
    let out = curl_run(&cert, &["--http2", "-L", "-o", "/dev/null", "-w", "%{http_code} %{size_download} %{num_connects}", &url("/moved")]);
    assert_eq!(out, "200 300000 1");
    // A large response (many frames, the client's windows), compressed for who asks.
    let dir = folder("h2-curl");
    let file = dir.join("big.txt");
    curl_run(&cert, &["--http2", "-o", file.to_str().unwrap(), &url("/big")]);
    let big = std::fs::read(&file).unwrap();
    assert_eq!(big.len(), 300_000);
    assert!(big.chunks(10).all(|c| c == b"abcdefghij"));
    let out = curl_run(&cert, &["--http2", "--compressed", "-o", "/dev/null", "-w", "%{size_download} %{http_version}", &url("/big")]);
    let (size, version) = out.split_once(' ').unwrap();
    assert!(size.parse::<usize>().unwrap() < 5000 && version == "2", "{out}");
    // A large body (the server's windows): 3 MiB, sent back.
    let upload = dir.join("upload.bin");
    std::fs::write(&upload, "u".repeat(3 << 20)).unwrap();
    let back = dir.join("back.json");
    let data = format!("@{}", upload.display());
    let out = curl_run(
        &cert,
        &[
            "--http2",
            "--data-binary",
            &data,
            "-H",
            "Expect:",
            "-o",
            back.to_str().unwrap(),
            "-w",
            "%{http_code} %{http_version}",
            &url("/echo"),
        ],
    );
    assert_eq!(out, "200 2");
    assert!(std::fs::read_to_string(&back).unwrap().contains(&"u".repeat(3 << 20)));
    // A body larger than the server takes is refused.
    std::fs::write(&upload, "u".repeat(9 << 20)).unwrap();
    let out = Command::new("curl")
        .args([
            "--silent",
            "--max-time",
            "30",
            "--noproxy",
            "*",
            "--http2",
            "--data-binary",
            &data,
            "-H",
            "Expect:",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--cacert",
        ])
        .arg(&cert.cert)
        .arg(url("/echo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "413");
    // Sixty requests at once on one connection (streams), large and small.
    let mut args = vec!["--http2".to_string(), "--parallel".into(), "--parallel-immediate".into(), "--parallel-max".into(), "60".into()];
    for i in 0..60 {
        args.extend(["-o".to_string(), dir.join(format!("out-{i}")).display().to_string(), url(if i % 3 == 0 { "/big" } else { "/" })]);
    }
    args.extend(["-w".to_string(), "%{http_version} %{http_code} %{num_connects}\n".to_string()]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = curl_run(&cert, &args);
    assert_eq!(out.lines().filter(|l| l.starts_with("2 200")).count(), 60, "{out}");
    for i in 0..60 {
        let got = std::fs::read(dir.join(format!("out-{i}"))).unwrap();
        assert_eq!(got.len(), if i % 3 == 0 { 300_000 } else { 7 }, "request {i}");
    }
    // The requests of HTTP/2 are counted like the others.
    let auth = "Authorization: Bearer un-jeton-de-plus-de-seize";
    let before = metric(&curl_run(&cert, &["--http2", "-H", auth, &url("/internal/metrics")]), "facile_requests_total{status=\"4xx\"}");
    curl_run(&cert, &["--http2", "-o", "/dev/null", &url("/nowhere")]);
    let after = metric(&curl_run(&cert, &["--http2", "-H", auth, &url("/internal/metrics")]), "facile_requests_total{status=\"4xx\"}");
    assert_eq!(after, before + 1.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_protocol_is_the_one_both_sides_speak() {
    let (server, cert) = secure::serve("alpn", APP, 1, true);
    // HTTP/2 first when the client offers both; HTTP/1.1 for a client that says nothing.
    assert_eq!(chosen(&connect(server.port, &cert, &["http/1.1", "h2"])).as_deref(), Some("h2"));
    assert_eq!(chosen(&connect(server.port, &cert, &["h2"])).as_deref(), Some("h2"));
    assert_eq!(chosen(&connect(server.port, &cert, &["http/1.1"])).as_deref(), Some("http/1.1"));
    assert_eq!(chosen(&connect(server.port, &cert, &[])), None);
    // With `{http2: false}`, HTTP/1.1 only: a client that speaks nothing else finds no protocol.
    let (old, cert) = secure::serve("alpn-h1", APP, 1, false);
    assert_eq!(chosen(&connect(old.port, &cert, &["h2", "http/1.1"])).as_deref(), Some("http/1.1"));
    assert!(try_connect(old.port, &cert, &["h2"]).is_err());
    assert_eq!(https(old.port, &cert, "GET", "/", &[], "").body, "bonjour");
    if curl().is_some() {
        let url = format!("https://localhost:{}/", old.port);
        assert_eq!(curl_run(&cert, &["--http2", "-w", " %{http_version}", &url]), "bonjour 1.1");
    }
}

#[test]
fn http_2_by_hand() {
    let (server, cert) = secure::serve("h2-raw", APP, 1, true);
    let mut h2 = H2::connect(server.port, &cert);
    // The server's settings come first: its limits.
    let first = h2.next().unwrap();
    assert_eq!((first.kind, first.flags, first.stream), (SETTINGS, 0, 0));
    assert_eq!(first.payload[..6], [0, 3, 0, 0, 0, 100]);
    h2.request(1, "GET", "/", &[("accept", "*/*")]);
    let a = h2.response(1);
    assert_eq!((a.status, a.body.as_str()), (200, "bonjour"));
    assert_eq!(a.header("content-length"), Some("7"));
    assert!(a.header("date").is_some());
    // Streams answered in any order, on one connection; the fields that repeat come from the table.
    h2.request(3, "GET", "/big", &[]);
    h2.request(5, "GET", "/login", &[]);
    h2.request(7, "HEAD", "/big", &[]);
    let a = h2.response(7);
    assert_eq!((a.status, a.header("content-length"), a.body.len()), (200, Some("300000"), 0));
    // (The frames of the streams 3 and 5 were dropped by `response(7)`: asked again.)
    h2.request(9, "GET", "/big", &[("accept-encoding", "gzip")]);
    let a = h2.response(9);
    assert_eq!(a.header("content-encoding"), Some("gzip"));
    // A WebSocket is opened in HTTP/1.1: an HTTP/2 stream is told so.
    h2.request(11, "GET", "/ws", &[]);
    let a = h2.response(11);
    assert_eq!(a.status, 426);
    assert!(a.body.contains("wss://"), "{}", a.body);
    // What is not a request resets its stream, and the connection goes on.
    h2.send(
        HEADERS,
        END_HEADERS | END_STREAM,
        13,
        &block(&[(":method", "GET"), (":scheme", "https"), (":path", "/"), ("connection", "close")]),
    );
    let reset = loop {
        // (What is left of the large responses asked above still arrives.)
        let frame = h2.next_of_a_stream().unwrap();
        if frame.kind == RST_STREAM {
            break frame;
        }
    };
    assert_eq!((reset.stream, reset.payload), (13, vec![0, 0, 0, 1]));
    h2.send(PING, 0, 0, b"12345678");
    loop {
        let frame = h2.next().unwrap();
        if frame.kind == PING {
            assert_eq!((frame.flags, frame.payload), (1, b"12345678".to_vec()));
            break;
        }
    }
    // Requests opened and given up at once: the client is told to calm down, and the connection ends.
    let mut stream = 15;
    for _ in 0..250 {
        let fields = block(&[(":method", "GET"), (":scheme", "https"), (":path", "/")]);
        // (Once the server has had enough, it no longer reads.)
        if h2
            .try_send(HEADERS, END_HEADERS | END_STREAM, stream, &fields)
            .and_then(|_| h2.try_send(RST_STREAM, 0, stream, &[0, 0, 0, 8]))
            .is_err()
        {
            break;
        }
        stream += 2;
    }
    let goaway = loop {
        match h2.next() {
            Some(frame) if frame.kind == GOAWAY => break frame,
            Some(_) => {}
            None => panic!("the connection ended without a word"),
        }
    };
    assert_eq!(goaway.payload[4..8], [0, 0, 0, 11]);
    while h2.next().is_some() {}
    // The server still answers the others.
    assert_eq!(https(server.port, &cert, "GET", "/", &[], "").body, "bonjour");
}

#[test]
fn certificates_that_cannot_be_used_say_why() {
    let dir = folder("bad-certs");
    let good = certificate_in(&dir, "good");
    let other = certificate_in(&dir, "other");
    let error = |cert: &std::path::Path, key: &std::path::Path| Acceptor::from_files(cert, key, true).err().expect("an error");
    assert!(Acceptor::from_files(&good.cert, &good.key, true).is_ok());
    let missing = error(&dir.join("nowhere.pem"), &good.key);
    assert!(missing.contains("nowhere.pem") && missing.contains("cannot be read"), "{missing}");
    let missing = error(&good.cert, &dir.join("nowhere-key.pem"));
    assert!(missing.contains("nowhere-key.pem") && missing.contains("private key"), "{missing}");
    // The two files given the wrong way round.
    let swapped = error(&good.key, &good.cert);
    assert!(swapped.contains("holds no certificate") && swapped.contains("BEGIN CERTIFICATE"), "{swapped}");
    let no_key = error(&good.cert, &good.cert);
    assert!(no_key.contains("holds no private key") && no_key.contains("good.pem"), "{no_key}");
    // The key of another certificate.
    let mismatch = error(&good.cert, &other.key);
    assert!(mismatch.contains("is not the key of the certificate"), "{mismatch}");
    // Not PEM at all, and PEM that holds nothing usable.
    let text = dir.join("text.pem");
    std::fs::write(&text, "not a certificate").unwrap();
    assert!(error(&text, &good.key).contains("holds no certificate"));
    let broken = dir.join("broken.pem");
    std::fs::write(&broken, "-----BEGIN CERTIFICATE-----\nnot base64!\n-----END CERTIFICATE-----\n").unwrap();
    let said = error(&broken, &good.key);
    assert!(said.contains("broken.pem"), "{said}");
    let empty_key = dir.join("empty-key.pem");
    std::fs::write(&empty_key, "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n").unwrap();
    let said = error(&good.cert, &empty_key);
    assert!(said.contains("empty-key.pem") && said.contains("cannot be used"), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_renewed_certificate_is_read_again() {
    let dir = folder("renew");
    let first = certificate_in(&dir, "cert");
    let acceptor = Acceptor::from_files(&first.cert, &first.key, true).unwrap();
    facile::runtime::set_https(true);
    let config = facile::server::Config { workers: 2, tls: Some(acceptor.clone()), ..facile::server::Config::default() };
    let server = sockets::serve_config(sockets::write_app("renew", APP), config);
    assert_eq!(https(server.port, &first, "GET", "/", &[], "").body, "bonjour");
    let mut kept = connect(server.port, &first, &["http/1.1"]);
    // The files change (a renewal): the connections that start afterwards are shown the new certificate.
    let second = certificate_in(&dir, "cert");
    acceptor.reload().unwrap();
    assert_eq!(https(server.port, &second, "GET", "/", &[], "").body, "bonjour");
    assert!(try_connect(server.port, &first, &[]).is_err());
    // A connection that was open goes on.
    kept.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    assert!(String::from_utf8_lossy(&read_all(&mut kept)).ends_with("bonjour"));
    // Files that cannot be used leave the certificate in service.
    std::fs::write(&second.key, "nothing").unwrap();
    assert!(acceptor.reload().unwrap_err().contains("holds no private key"));
    assert_eq!(https(server.port, &second, "GET", "/", &[], "").body, "bonjour");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_plain_port_sends_to_https() {
    let dir = folder("redirect-challenges");
    std::fs::create_dir_all(dir.join(".well-known/acme-challenge")).unwrap();
    std::fs::write(dir.join(".well-known/acme-challenge/a-token_123"), "a-token_123.signature").unwrap();
    std::fs::write(dir.join("secret.txt"), "secret").unwrap();
    let plain = sockets::free_port();
    let challenges = dir.clone();
    let (server, cert) = secure::serve_with("redirect", APP, 1, true, move |config| {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], plain));
        config.redirect = Some(facile::server::tls::Redirect { addr, port: 0, challenges: Some(challenges) });
    });
    sockets::wait_for(plain);
    let get = |target: &str, host: &str| sockets::http(plain, "GET", target, &[("Host", host)], "");
    // `sockets::http` sends its own Host first: the server reads the first one.
    let a = sockets::http(plain, "GET", "/big?x=1&y=2", &[], "");
    assert_eq!(a.status, 308);
    assert_eq!(a.header("location").unwrap(), format!("https://localhost:{}/big?x=1&y=2", server.port));
    assert_eq!(a.body, "");
    let a = sockets::http(plain, "POST", "/echo", &[], "data");
    assert_eq!(a.status, 308);
    // The files a certificate authority asks for are served in plain HTTP, and nothing else is.
    let a = get("/.well-known/acme-challenge/a-token_123", "example.com");
    assert_eq!((a.status, a.body.as_str()), (200, "a-token_123.signature"));
    for path in [
        "/.well-known/acme-challenge/unknown",
        "/.well-known/acme-challenge/..%2f..%2fsecret.txt",
        "/.well-known/acme-challenge/../../secret.txt",
        "/secret.txt",
    ] {
        let a = get(path, "example.com");
        assert_eq!(a.status, 308, "{path}");
        assert!(!a.body.contains("secret"));
    }
    // Over HTTPS, the application answers.
    assert_eq!(https(server.port, &cert, "GET", "/", &[], "").body, "bonjour");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_host_that_is_not_a_name_is_not_sent_anywhere() {
    use facile::server::Service;
    let mut redirect =
        facile::server::tls::Redirect { addr: std::net::SocketAddr::from(([127, 0, 0, 1], 80)), port: 443, challenges: None };
    let mut location = |host: &str| {
        let mut out = Vec::new();
        redirect.handle(&facile::testing::request("GET", "/a?b=c", &[("host", host)], ""), &mut out);
        let (status, headers, _) = parse_response(&out);
        (status, headers.into_iter().find(|(k, _)| k == "location").map(|(_, v)| v))
    };
    // The port of HTTPS is left out when it is the usual one; the port of the plain request is dropped.
    assert_eq!(location("example.com"), (308, Some("https://example.com/a?b=c".to_string())));
    assert_eq!(location("example.com:80"), (308, Some("https://example.com/a?b=c".to_string())));
    assert_eq!(location("[::1]:8080"), (308, Some("https://[::1]/a?b=c".to_string())));
    for host in ["", "evil.example/path", "a b", "user@evil.example", "evil.example\\x"] {
        assert_eq!(location(host), (400, None), "{host}");
    }
}

#[test]
fn settings_that_are_not_a_certificate_say_what_to_write() {
    let app = |tls: &str| format!("fn home(req) = \"ok\"\napp(\"Wrong\") |> on_get(\"/\" home) |> settings({{tls: {tls}}})\n");
    for (name, tls, expected) in [
        ("tls-text", "\"cert.pem\"", "`tls` gives the certificate and its private key, two PEM files"),
        ("tls-true", "true", "`{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`"),
        ("tls-no-key", "{cert: \"cert.pem\"}", "`tls` needs both the certificate and its private key"),
        ("tls-no-cert", "{key: \"key.pem\"}", "`tls` needs both the certificate and its private key"),
        ("tls-number", "{cert: 1 key: \"key.pem\"}", "`tls` names two PEM files, as texts"),
        ("tls-empty", "{cert: \"\" key: \"key.pem\"}", "`tls` names two PEM files, as texts"),
        ("tls-http2", "{cert: \"c\" key: \"k\" http2: :yes}", "`http2` is `true`"),
        ("tls-http3", "{cert: \"c\" key: \"k\" http3: 1}", "`http3` is `true` to serve HTTP/3 too"),
        ("tls-redirect", "{cert: \"c\" key: \"k\" redirect: 0}", "`redirect` is the port that answers plain HTTP"),
        ("tls-redirect-text", "{cert: \"c\" key: \"k\" redirect: \"80\"}", "`{redirect: 80}`"),
        ("tls-challenges", "{cert: \"c\" key: \"k\" challenges: true}", "`challenges` is the folder a certificate tool writes in"),
        (
            "tls-unknown",
            "{cert: \"c\" key: \"k\" certificate: \"c\"}",
            "`tls` has no `certificate`: it takes `cert`, `key`, `http2`, `http3`, `redirect` and `challenges`",
        ),
    ] {
        let said = support::load_error(name, &[("app.ry", &app(tls))]);
        assert!(said.contains(expected), "{name}: {said}");
    }
    // What is well written is read as written; the files are only opened when the server starts.
    support::with_app(
        "tls-settings",
        &[(
            "app.ry",
            &app("{cert: \"certs/fullchain.pem\" key: \"certs/privkey.pem\" http2: false http3: true redirect: 8080 challenges: \"acme\"}"),
        )],
        |rt| {
            let tls = rt.settings.tls.clone().expect("the settings of TLS");
            assert_eq!((tls.cert.as_str(), tls.key.as_str()), ("certs/fullchain.pem", "certs/privkey.pem"));
            assert_eq!((tls.http2, tls.http3, tls.redirect, tls.challenges.as_deref()), (false, true, Some(8080), Some("acme")));
        },
    );
    support::with_app("tls-defaults", &[("app.ry", &app("{cert: \"c.pem\" key: \"k.pem\"}"))], |rt| {
        let tls = rt.settings.tls.clone().unwrap();
        assert_eq!((tls.http2, tls.http3, tls.redirect, tls.challenges), (true, false, None, None));
    });
    support::with_app("tls-none", &[("app.ry", "fn home(req) = \"ok\"\napp(\"Plain\") |> on_get(\"/\" home)\n")], |rt| {
        assert!(rt.settings.tls.is_none());
    });
}

/// A `facile` built without HTTP/3 says how to get it, before it listens.
#[cfg(not(feature = "http3"))]
#[test]
fn http_3_is_asked_of_a_build_that_has_it() {
    let cert = certificate_in(&folder("no-http3"), "cert");
    let mut config = facile::server::Config::default();
    let said = facile::server::tls::setup(&mut config, &cert.cert, &cert.key, true, true, None, None).unwrap_err();
    assert!(said.contains("built without HTTP/3") && said.contains("--features http3"), "{said}");
    assert!(config.tls.is_none() && config.http3.is_none());
    // Without `http3`, the same files make a server that speaks HTTPS and HTTP/2.
    facile::server::tls::setup(&mut config, &cert.cert, &cert.key, true, false, Some(8080), None).unwrap();
    assert!(config.tls.as_ref().is_some_and(|tls| tls.http2()) && config.http3.is_none());
    assert_eq!(config.redirect.as_ref().map(|r| (r.addr.port(), r.port)), Some((8080, config.addr.port())));
}

/// A server whose connections may stay silent for a second, and whose requests must arrive within a second.
fn impatient(name: &str, keep_alive: u64) -> (sockets::Server, Certificate) {
    secure::serve_with(name, APP, 1, true, move |config| {
        config.keep_alive = Duration::from_secs(keep_alive);
        config.read_timeout = Duration::from_secs(1);
    })
}

#[test]
fn silent_connections_are_closed_as_tls_and_http_2_close() {
    let (server, cert) = impatient("idle", 1);
    // HTTP/1.1: TLS says goodbye (the client reads a clean end, not a cut).
    let mut h1 = connect(server.port, &cert, &["http/1.1"]);
    h1.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut chunk = [0u8; 4096];
    let n = h1.read(&mut chunk).unwrap();
    assert!(String::from_utf8_lossy(&chunk[..n]).ends_with("bonjour"));
    // HTTP/2: the client is told which requests were handled, then the same goodbye.
    let mut h2 = H2::connect(server.port, &cert);
    h2.request(1, "GET", "/", &[]);
    assert_eq!(h2.response(1).body, "bonjour");
    let started = std::time::Instant::now();
    assert_eq!(h1.read(&mut chunk).expect("the goodbye of TLS"), 0);
    let goaway = loop {
        let frame = h2.next().expect("a GOAWAY before the end");
        if frame.kind == GOAWAY {
            break frame;
        }
    };
    assert_eq!(goaway.payload, [0, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(h2.stream.read(&mut chunk).expect("the goodbye of TLS"), 0);
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
}

#[test]
fn a_request_that_does_not_arrive_is_given_up_alone() {
    let (server, cert) = impatient("slow-body", 60);
    let mut h2 = H2::connect(server.port, &cert);
    let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/echo")]);
    h2.send(HEADERS, END_HEADERS, 1, &post);
    h2.send(DATA, 0, 1, b"the beginning");
    let reset = h2.next_of_a_stream().expect("the stream is reset");
    // CANCEL: this request was given up; the connection is not.
    assert_eq!((reset.kind, reset.stream, reset.payload), (RST_STREAM, 1, vec![0, 0, 0, 8]));
    h2.request(3, "GET", "/", &[]);
    assert_eq!(h2.response(3).body, "bonjour");
    // The same patience in HTTP/1.1 over TLS: there, the connection is the request.
    let mut h1 = connect(server.port, &cert, &["http/1.1"]);
    h1.write_all(b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 100\r\n\r\nthe beginning").unwrap();
    let started = std::time::Instant::now();
    assert!(read_all(&mut h1).is_empty());
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[test]
fn a_handshake_that_does_not_end_is_given_up() {
    let (server, cert) = secure::serve("slow-handshake", APP, 1, true);
    let mut silent = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    silent.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    // The beginning of a handshake, and nothing more.
    silent.write_all(&[0x16, 0x03, 0x01]).unwrap();
    let started = std::time::Instant::now();
    let mut rest = Vec::new();
    let _ = silent.read_to_end(&mut rest);
    let waited = started.elapsed();
    // Ten seconds, counted by a clock that looks once a second.
    assert!(waited > Duration::from_secs(8) && waited < Duration::from_secs(14), "{waited:?}");
    assert_eq!(https(server.port, &cert, "GET", "/", &[], "").body, "bonjour");
}

/// Not a test: measures HTTP/2 against a server started elsewhere, for the
/// numbers of the documentation.
///
/// ```sh
/// TLS_CERT=cert.pem TLS_KEY=key.pem facile serve bench/app.ry --port 8443 --workers 2 &
/// H2_BENCH=8443 H2_BENCH_CERT=cert.pem cargo test --release --test https -- --ignored http_2_throughput --nocapture
/// ```
///
/// `H2_BENCH_CONNECTIONS` connections (32), each on its thread, send
/// `H2_BENCH_STREAMS` requests at once (16) and wait for their responses,
/// for `H2_BENCH_SECONDS` seconds (4).
#[test]
#[ignore]
fn http_2_throughput() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    let Ok(port) = std::env::var("H2_BENCH") else { return };
    let port: u16 = port.parse().expect("H2_BENCH is a port");
    let number = |name: &str, default: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
    let (connections, streams, seconds) =
        (number("H2_BENCH_CONNECTIONS", 32), number("H2_BENCH_STREAMS", 16), number("H2_BENCH_SECONDS", 4));
    let path = std::env::var("H2_BENCH_PATH").unwrap_or_else(|_| "/".to_string());
    let pem = std::env::var("H2_BENCH_CERT").expect("H2_BENCH_CERT is the server's certificate");
    use rustls::pki_types::pem::PemObject;
    let der = rustls::pki_types::CertificateDer::from_pem_file(&pem).expect("a certificate").to_vec();
    let done = Arc::new(AtomicU64::new(0));
    let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
    let threads: Vec<_> = (0..connections)
        .map(|_| {
            let (done, der, path) = (done.clone(), der.clone(), path.clone());
            std::thread::spawn(move || {
                let cert = Certificate { cert: Default::default(), key: Default::default(), der };
                let mut h2 = H2::connect(port, &cert);
                // The connection's window, opened once for the whole run.
                h2.send(WINDOW_UPDATE, 0, 0, &(0x7fff_ffffu32 - 65535).to_be_bytes());
                let fields = block(&[(":method", "GET"), (":scheme", "https"), (":path", &path), (":authority", "localhost")]);
                let mut stream = 1u32;
                while std::time::Instant::now() < deadline {
                    let mut batch = Vec::new();
                    for _ in 0..streams {
                        batch.extend_from_slice(&[0, 0, fields.len() as u8, HEADERS, END_HEADERS | END_STREAM]);
                        batch.extend_from_slice(&stream.to_be_bytes());
                        batch.extend_from_slice(&fields);
                        stream += 2;
                    }
                    h2.stream.write_all(&batch).unwrap();
                    let mut ended = 0;
                    while ended < streams {
                        let frame = h2.next().expect("a response");
                        assert_ne!(frame.kind, GOAWAY);
                        if matches!(frame.kind, HEADERS | DATA) && frame.flags & END_STREAM != 0 {
                            ended += 1;
                        }
                    }
                    done.fetch_add(streams, Ordering::Relaxed);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let total = done.load(Ordering::Relaxed);
    println!("HTTP/2 {path}: {} requests/s ({connections} connections, {streams} streams each, {seconds} s)", total / seconds);
}
