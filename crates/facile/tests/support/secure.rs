//! What the tests of HTTPS share: certificates made on the spot, an
//! application served over TLS by the real engine, and clients that speak
//! TLS (HTTP/1.1, WebSocket, and HTTP/2 with frames written by hand).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use facile::server::{self, hpack, tls::Acceptor};
use facile::testing::parse_response;

use super::sockets::{self, Server};
use super::Answer;

/// A certificate for `localhost`, signed by itself, and its key, in two PEM files.
pub struct Certificate {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub der: Vec<u8>,
}

/// Makes a new certificate in `dir`, in the files `<name>.pem` and `<name>-key.pem`.
pub fn certificate_in(dir: &Path, name: &str) -> Certificate {
    std::fs::create_dir_all(dir).unwrap();
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let (cert, key) = (dir.join(format!("{name}.pem")), dir.join(format!("{name}-key.pem")));
    std::fs::write(&cert, made.cert.pem()).unwrap();
    std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
    Certificate { cert, key, der: made.cert.der().to_vec() }
}

pub fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("facile-test-tls-{name}-{}", std::process::id()))
}

/// Serves `source` over HTTPS (HTTP/2 offered with `http2`) with a new certificate.
pub fn serve(name: &str, source: &str, workers: usize, http2: bool) -> (Server, Certificate) {
    serve_with(name, source, workers, http2, |_| {})
}

/// Like `serve`; `more` changes the engine's settings.
pub fn serve_with(name: &str, source: &str, workers: usize, http2: bool, more: impl FnOnce(&mut server::Config)) -> (Server, Certificate) {
    let certificate = certificate_in(&folder(name), "cert");
    // What `facile serve` says once it has a certificate, before the workers load the application.
    facile::runtime::set_https(true);
    let acceptor = Acceptor::from_files(&certificate.cert, &certificate.key, http2).expect("the certificate is read");
    let mut config = server::Config { workers, tls: Some(acceptor), ..server::Config::default() };
    more(&mut config);
    (sockets::serve_config(sockets::write_app(name, source), config), certificate)
}

/// An encrypted connection, from the client's side.
pub type Stream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// What a client that trusts this certificate, and only it, is set with.
pub fn client_config(certificate: &Certificate, protocols: &[&str]) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(certificate.der.clone())).unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = protocols.iter().map(|p| p.as_bytes().to_vec()).collect();
    Arc::new(config)
}

/// Connects and finishes the handshake, checking the certificate. `protocols`
/// is what the client offers (`["h2" "http/1.1"]`); the error is the
/// handshake's.
pub fn try_connect(port: u16, certificate: &Certificate, protocols: &[&str]) -> std::io::Result<Stream> {
    let tcp = TcpStream::connect(("127.0.0.1", port))?;
    tcp.set_read_timeout(Some(Duration::from_secs(10)))?;
    tcp.set_nodelay(true)?;
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let conn = rustls::ClientConnection::new(client_config(certificate, protocols), name).map_err(std::io::Error::other)?;
    let mut stream = rustls::StreamOwned::new(conn, tcp);
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock)?;
    }
    Ok(stream)
}

pub fn connect(port: u16, certificate: &Certificate, protocols: &[&str]) -> Stream {
    try_connect(port, certificate, protocols).expect("the TLS handshake")
}

/// The protocol the server chose during the handshake.
pub fn chosen(stream: &Stream) -> Option<String> {
    stream.conn.alpn_protocol().map(|p| String::from_utf8_lossy(p).into_owned())
}

/// Reads to the end of the connection: an end without TLS's goodbye is an end too.
pub fn read_all(stream: &mut Stream) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return bytes,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
        }
    }
}

/// An ordinary HTTP/1.1 request over TLS, on a connection of its own.
pub fn https(port: u16, certificate: &Certificate, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut stream = connect(port, certificate, &["http/1.1"]);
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
    let (status, headers, body) = parse_response(&read_all(&mut stream));
    Answer { status, headers, body }
}

// ----- HTTP/2, with frames written by hand -------------------------------------

pub const DATA: u8 = 0;
pub const HEADERS: u8 = 1;
pub const RST_STREAM: u8 = 3;
pub const SETTINGS: u8 = 4;
pub const PING: u8 = 6;
pub const GOAWAY: u8 = 7;
pub const WINDOW_UPDATE: u8 = 8;
pub const END_STREAM: u8 = 1;
pub const END_HEADERS: u8 = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub flags: u8,
    pub stream: u32,
    pub payload: Vec<u8>,
}

pub struct H2 {
    pub stream: Stream,
    buf: Vec<u8>,
    decoder: hpack::Decoder,
}

/// A header block written without any table: each field in full.
pub fn block(fields: &[(&str, &str)]) -> Vec<u8> {
    fn text(t: &[u8], out: &mut Vec<u8>) {
        let mut n = t.len();
        if n < 127 {
            out.push(n as u8);
        } else {
            out.push(127);
            n -= 127;
            while n >= 128 {
                out.push(n as u8 | 128);
                n >>= 7;
            }
            out.push(n as u8);
        }
        out.extend_from_slice(t);
    }
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push(0);
        text(name.as_bytes(), &mut out);
        text(value.as_bytes(), &mut out);
    }
    out
}

impl H2 {
    /// Connects, offering only HTTP/2, and sends what a client sends first.
    pub fn connect(port: u16, certificate: &Certificate) -> H2 {
        let stream = connect(port, certificate, &["h2"]);
        assert_eq!(chosen(&stream).as_deref(), Some("h2"));
        let mut h2 = H2 { stream, buf: Vec::new(), decoder: hpack::Decoder::default() };
        h2.stream.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n").unwrap();
        h2.send(SETTINGS, 0, 0, &[]);
        h2
    }

    pub fn send(&mut self, kind: u8, flags: u8, stream: u32, payload: &[u8]) {
        self.try_send(kind, flags, stream, payload).expect("the frame is sent");
    }

    /// Sends a frame: an error when the server no longer reads.
    pub fn try_send(&mut self, kind: u8, flags: u8, stream: u32, payload: &[u8]) -> std::io::Result<()> {
        let len = payload.len();
        let mut frame = vec![(len >> 16) as u8, (len >> 8) as u8, len as u8, kind, flags];
        frame.extend_from_slice(&stream.to_be_bytes());
        frame.extend_from_slice(payload);
        self.stream.write_all(&frame)
    }

    /// A request without a body.
    pub fn request(&mut self, stream: u32, method: &str, path: &str, headers: &[(&str, &str)]) {
        let mut fields = vec![(":method", method), (":scheme", "https"), (":path", path), (":authority", "localhost")];
        fields.extend_from_slice(headers);
        self.send(HEADERS, END_HEADERS | END_STREAM, stream, &block(&fields));
    }

    fn fill(&mut self, n: usize) -> bool {
        while self.buf.len() < n {
            let mut chunk = [0u8; 16384];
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
        if !self.fill(9) {
            return None;
        }
        let len = (self.buf[0] as usize) << 16 | (self.buf[1] as usize) << 8 | self.buf[2] as usize;
        let (kind, flags) = (self.buf[3], self.buf[4]);
        let stream = u32::from_be_bytes([self.buf[5], self.buf[6], self.buf[7], self.buf[8]]);
        assert!(self.fill(9 + len), "a frame cut short");
        let payload = self.buf[9..9 + len].to_vec();
        self.buf.drain(..9 + len);
        Some(Frame { kind, flags, stream, payload })
    }

    /// The next frame that is not about the connection itself (settings, windows).
    pub fn next_of_a_stream(&mut self) -> Option<Frame> {
        loop {
            let frame = self.next()?;
            if frame.stream != 0 || frame.kind == GOAWAY {
                return Some(frame);
            }
        }
    }

    pub fn fields(&mut self, block: &[u8]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        self.decoder
            .decode(block, &mut |n, v| out.push((String::from_utf8_lossy(n).into_owned(), String::from_utf8_lossy(v).into_owned())))
            .expect("a header block");
        out
    }

    /// The whole response on a stream (the frames of other streams are dropped).
    pub fn response(&mut self, stream: u32) -> Answer {
        self.response_bytes(stream).0
    }

    /// A request with a body: its headers, then its data in frames of 16 kB.
    pub fn request_with_body(&mut self, stream: u32, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) {
        let mut fields = vec![(":method", method), (":scheme", "https"), (":path", path), (":authority", "localhost")];
        fields.extend_from_slice(headers);
        self.send(HEADERS, END_HEADERS, stream, &block(&fields));
        let mut chunks = body.chunks(16384).peekable();
        if chunks.peek().is_none() {
            self.send(DATA, END_STREAM, stream, &[]);
        }
        while let Some(chunk) = chunks.next() {
            self.send(DATA, if chunks.peek().is_none() { END_STREAM } else { 0 }, stream, chunk);
        }
    }

    /// Like `response`, with the body as it came too.
    pub fn response_bytes(&mut self, stream: u32) -> (Answer, Vec<u8>) {
        let mut answer = Answer { status: 0, headers: Vec::new(), body: String::new() };
        let mut body = Vec::new();
        loop {
            let frame = self.next_of_a_stream().expect("a response");
            assert_ne!(frame.kind, GOAWAY, "the server ended the connection: {frame:?}");
            // The windows are given back as a client does, whichever stream the data is for.
            if frame.kind == DATA && !frame.payload.is_empty() {
                let n = (frame.payload.len() as u32).to_be_bytes();
                self.send(WINDOW_UPDATE, 0, 0, &n);
                if frame.flags & END_STREAM == 0 {
                    self.send(WINDOW_UPDATE, 0, frame.stream, &n);
                }
            }
            if frame.stream != stream {
                continue;
            }
            match frame.kind {
                HEADERS => {
                    assert_ne!(frame.flags & END_HEADERS, 0);
                    let mut fields = self.fields(&frame.payload);
                    assert_eq!(fields[0].0, ":status");
                    answer.status = fields.remove(0).1.parse().unwrap();
                    answer.headers = fields;
                }
                DATA => body.extend_from_slice(&frame.payload),
                RST_STREAM => panic!("the stream was reset: {:?}", frame.payload),
                _ => {}
            }
            if frame.flags & END_STREAM != 0 && matches!(frame.kind, HEADERS | DATA) {
                answer.body = String::from_utf8_lossy(&body).into_owned();
                return (answer, body);
            }
        }
    }
}
