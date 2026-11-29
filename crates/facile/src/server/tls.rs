//! HTTPS in the engine: TLS with rustls, driven by the worker's own event
//! loop (no thread, no runtime of its own).
//!
//! A connection of a server that has a certificate starts with a TLS
//! handshake. What the engine reads from it and writes to it then goes
//! through a [`Session`]: the HTTP/1.1 and WebSocket code see the same
//! buffers as on a plain connection. A client that chose `h2` during the
//! handshake speaks HTTP/2 ([`super::h2`]).
//!
//! A server without a certificate has no session on its connections, and
//! none of this runs.

use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use facile_core::util::tr;
use mio::net::TcpStream;
use mio::Poll;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use slab::Slab;

use super::{flush, h2, interest, Config, Conn, Service};
use crate::http::Request;

/// A client gets this long to finish its handshake.
pub(super) const HANDSHAKE: Duration = Duration::from_secs(10);

/// Once the server has said that an HTTP/2 connection ends, the client gets
/// this long to close it.
const LINGER: Duration = Duration::from_secs(2);

/// The certificate shown to clients: read again from its files by [`Acceptor::reload`].
#[derive(Debug)]
struct Shown {
    cert: PathBuf,
    key: PathBuf,
    current: RwLock<Arc<CertifiedKey>>,
}

impl rustls::server::ResolvesServerCert for Shown {
    fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current.read().unwrap_or_else(|e| e.into_inner()).clone())
    }
}

/// How the connections of a server that speaks HTTPS start: its
/// certificate, and the protocols it offers.
#[derive(Clone)]
pub struct Acceptor {
    config: Arc<rustls::ServerConfig>,
    shown: Arc<Shown>,
}

/// Reads a certificate chain and its private key, both in PEM, and checks
/// that they go together.
fn load(cert: &Path, key: &Path) -> Result<CertifiedKey, String> {
    use rustls::pki_types::pem::Error as Pem;
    let unreadable = |what_en: &str, what_fr: &str, path: &Path, e: &dyn std::fmt::Display| {
        tr(
            &format!("the {what_en} `{}` cannot be read: {e}", path.display()),
            &format!("{what_fr} `{}` est illisible : {e}", path.display()),
        )
    };
    let no_certificate = || {
        tr(
            &format!(
                "`{}` holds no certificate: give the PEM file of the certificate and of those that signed it, which starts with `-----BEGIN CERTIFICATE-----` (Let's Encrypt writes it as `fullchain.pem`)",
                cert.display()
            ),
            &format!(
                "`{}` ne contient aucun certificat : donnez le fichier PEM du certificat et de ceux qui l'ont signé, qui commence par `-----BEGIN CERTIFICATE-----` (Let's Encrypt l'écrit dans `fullchain.pem`)",
                cert.display()
            ),
        )
    };
    let chain: Vec<CertificateDer<'static>> = match CertificateDer::pem_file_iter(cert) {
        Ok(found) => found.collect::<Result<_, _>>().map_err(|e| match e {
            Pem::NoItemsFound => no_certificate(),
            e => unreadable("certificate", "le certificat", cert, &e),
        })?,
        Err(Pem::Io(e)) => return Err(unreadable("certificate", "le certificat", cert, &e)),
        Err(e) => return Err(unreadable("certificate", "le certificat", cert, &e)),
    };
    if chain.is_empty() {
        return Err(no_certificate());
    }
    let private = PrivateKeyDer::from_pem_file(key).map_err(|e| match e {
        Pem::NoItemsFound => tr(
            &format!(
                "`{}` holds no private key: give the PEM file of the key of the certificate, which starts with `-----BEGIN PRIVATE KEY-----` (Let's Encrypt writes it as `privkey.pem`)",
                key.display()
            ),
            &format!(
                "`{}` ne contient aucune clé privée : donnez le fichier PEM de la clé du certificat, qui commence par `-----BEGIN PRIVATE KEY-----` (Let's Encrypt l'écrit dans `privkey.pem`)",
                key.display()
            ),
        ),
        Pem::Io(e) => unreadable("private key", "la clé privée", key, &e),
        e => unreadable("private key", "la clé privée", key, &e),
    })?;
    let mismatch = || {
        tr(
            &format!(
                "the private key `{}` is not the key of the certificate `{}`: give the two files made together, the certificate first in its file",
                key.display(),
                cert.display()
            ),
            &format!(
                "la clé privée `{}` n'est pas celle du certificat `{}` : donnez les deux fichiers faits ensemble, le certificat en premier dans son fichier",
                key.display(),
                cert.display()
            ),
        )
    };
    let provider = rustls::crypto::ring::default_provider();
    let certified = CertifiedKey::from_der(chain, private, &provider).map_err(|e| {
        if matches!(e, rustls::Error::InconsistentKeys(rustls::InconsistentKeys::KeyMismatch)) {
            return mismatch();
        }
        tr(
            &format!("the private key `{}` cannot be used: {e} (RSA, ECDSA P-256 or P-384, and Ed25519 keys are)", key.display()),
            &format!("la clé privée `{}` est inutilisable : {e} (les clés RSA, ECDSA P-256 ou P-384 et Ed25519 le sont)", key.display()),
        )
    })?;
    match certified.keys_match() {
        Ok(()) | Err(rustls::Error::InconsistentKeys(rustls::InconsistentKeys::Unknown)) => {}
        Err(rustls::Error::InconsistentKeys(_)) => return Err(mismatch()),
        Err(e) => {
            return Err(tr(
                &format!("the certificate `{}` cannot be read: {e}", cert.display()),
                &format!("le certificat `{}` est illisible : {e}", cert.display()),
            ))
        }
    }
    Ok(certified)
}

impl Acceptor {
    /// Reads the certificate (with the certificates that signed it) and
    /// its private key from two PEM files. With `http2`, clients that offer
    /// HTTP/2 get it; HTTP/1.1 is always offered.
    pub fn from_files(cert: &Path, key: &Path, http2: bool) -> Result<Acceptor, String> {
        let certified = load(cert, key)?;
        let shown = Arc::new(Shown { cert: cert.to_path_buf(), key: key.to_path_buf(), current: RwLock::new(Arc::new(certified)) });
        let said = |e: rustls::Error| tr(&format!("TLS cannot start: {e}"), &format!("TLS ne peut pas démarrer : {e}"));
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(said)?
            .with_no_client_auth()
            .with_cert_resolver(shown.clone());
        // A client that comes back skips most of the handshake, whichever worker it reaches.
        config.ticketer = rustls::crypto::ring::Ticketer::new().map_err(said)?;
        config.alpn_protocols = if http2 { vec![b"h2".to_vec(), b"http/1.1".to_vec()] } else { vec![b"http/1.1".to_vec()] };
        Ok(Acceptor { config: Arc::new(config), shown })
    }

    /// Reads the files again (a renewed certificate): the connections that
    /// start from now on are shown the new one. An error leaves the
    /// certificate in use as it is.
    pub fn reload(&self) -> Result<(), String> {
        let certified = load(&self.shown.cert, &self.shown.key)?;
        *self.shown.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(certified);
        Ok(())
    }

    /// What shows the certificate to clients, for another protocol (QUIC).
    #[cfg(feature = "http3")]
    pub(super) fn resolver(&self) -> Arc<dyn rustls::server::ResolvesServerCert> {
        self.shown.clone()
    }

    /// Whether clients are offered HTTP/2.
    pub fn http2(&self) -> bool {
        self.config.alpn_protocols.iter().any(|p| p == b"h2")
    }

    /// The TLS side of a connection that was just accepted.
    pub(super) fn session(&self) -> Option<Box<Session>> {
        let tls = rustls::ServerConnection::new(self.config.clone()).ok()?;
        Some(Box::new(Session { tls, handshaking: true, h2: false, unread: false, http2: None, goodbye: false, lingering: None }))
    }
}

/// Gives a server its certificate: `cert` and `key` are two PEM files.
/// With `http3`, HTTP/3 is served too, on the UDP port of the same number.
/// With `redirect`, that port answers plain HTTP by sending to HTTPS (and
/// serves the files of `challenges`, see [`Redirect`]).
pub fn setup(
    config: &mut Config,
    cert: &Path,
    key: &Path,
    http2: bool,
    http3: bool,
    redirect: Option<u16>,
    challenges: Option<PathBuf>,
) -> Result<(), String> {
    let acceptor = Acceptor::from_files(cert, key, http2)?;
    if http3 {
        config.http3 = Some(super::quic::Http3::new(&acceptor, config)?);
    }
    config.tls = Some(acceptor);
    config.redirect = redirect.map(|port| Redirect { addr: SocketAddr::new(config.addr.ip(), port), port: config.addr.port(), challenges });
    Ok(())
}

/// The TLS side of a connection.
pub(super) struct Session {
    tls: rustls::ServerConnection,
    handshaking: bool,
    /// The client chose HTTP/2 during the handshake.
    h2: bool,
    /// Reading stopped because the buffer was full: more may wait.
    pub(super) unread: bool,
    http2: Option<Box<h2::Connection>>,
    /// TLS's closing message was sent.
    goodbye: bool,
    /// Since when the connection only waits for the client to close it.
    lingering: Option<Instant>,
}

impl Session {
    /// Whether the connection speaks HTTP/2.
    #[inline]
    pub(super) fn h2(&self) -> bool {
        self.h2
    }

    /// Whether TLS records wait to be written to the socket.
    #[inline]
    pub(super) fn wants_write(&self) -> bool {
        self.tls.wants_write()
    }

    /// How long the connection may stay without a request, when that is
    /// not the time of a connection that waits for one.
    #[inline]
    pub(super) fn patience(&self) -> Option<Duration> {
        if self.handshaking {
            Some(HANDSHAKE)
        } else if self.lingering.is_some() {
            Some(LINGER)
        } else {
            None
        }
    }

    /// Whether the connection is kept while the server stops: streams of
    /// HTTP/2 are still open, or the client was just told it ends.
    pub(super) fn busy(&self, now: Instant) -> bool {
        self.http2.as_ref().is_some_and(|h| h.open() > 0) || self.lingering.is_some_and(|since| now.duration_since(since) < LINGER)
    }

    /// Reads decrypted bytes into `buf`, like a socket's `read`: `Ok(0)`
    /// when the client closed, `WouldBlock` when nothing more arrived.
    pub(super) fn recv(&mut self, stream: &mut TcpStream, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.tls.reader().read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                // The connection was cut without the closing message of TLS.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(e) => return Err(e),
            }
            match self.tls.read_tls(stream) {
                Ok(0) => return Ok(0),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            if let Err(e) = self.tls.process_new_packets() {
                // The client is told what was wrong (an alert), when that can still be written.
                let _ = self.tls.write_tls(stream);
                return Err(io::Error::new(io::ErrorKind::InvalidData, e));
            }
            if self.handshaking && !self.tls.is_handshaking() {
                self.handshaking = false;
                self.h2 = self.tls.alpn_protocol() == Some(b"h2");
            }
        }
    }

    /// Encrypts `wbuf[*wpos..]` and writes what the socket takes. `Ok(true)`
    /// when all of `wbuf` was given to TLS (records may still wait:
    /// [`Session::wants_write`]).
    pub(super) fn flush(&mut self, stream: &mut TcpStream, wbuf: &[u8], wpos: &mut usize) -> io::Result<bool> {
        loop {
            let mut taken = 0;
            if *wpos < wbuf.len() {
                // rustls keeps a bounded amount: the rest stays in `wbuf`.
                taken = self.tls.writer().write(&wbuf[*wpos..])?;
                *wpos += taken;
            }
            while self.tls.wants_write() {
                match self.tls.write_tls(stream) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(*wpos >= wbuf.len()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            if *wpos >= wbuf.len() || taken == 0 {
                return Ok(*wpos >= wbuf.len());
            }
        }
    }

    /// Says goodbye as TLS does, when the socket takes it.
    pub(super) fn close(&mut self, stream: &mut TcpStream) {
        if !std::mem::replace(&mut self.goodbye, true) {
            self.tls.send_close_notify();
        }
        let _ = self.tls.write_tls(stream);
    }
}

fn limits(config: &Config) -> h2::Limits {
    h2::Limits { max_head: config.max_head, max_body: config.max_body, read_timeout: config.read_timeout }
}

/// Answers the frames of an HTTP/2 connection. False when it must be closed now.
pub(super) fn http2(conn: &mut Conn, config: &Config, req: &mut Request, service: &mut dyn Service) -> bool {
    let Some(session) = conn.tls.as_mut() else { return false };
    let wbuf = &mut conn.wbuf;
    let h2 = session.http2.get_or_insert_with(|| Box::new(h2::Connection::new(limits(config), wbuf)));
    req.peer = Some(conn.peer.ip());
    let key = conn.key;
    let read = h2.receive(&conn.rbuf[..conn.rlen], wbuf, conn.wpos, req, &mut |r, out| {
        if r.refused != 0 {
            // Nothing written: the engine's own answer.
            service.refused(r, r.refused, out);
            return None;
        }
        service.handle(r, out);
        let tail = service.tail();
        if let Some(t) = &tail {
            super::adopt(t, key);
        }
        tail
    });
    if read > 0 {
        conn.rbuf.copy_within(read..conn.rlen, 0);
        conn.rlen -= read;
    }
    if h2.worked() {
        conn.last = Instant::now();
    }
    if h2.over() {
        conn.close_after_write = true;
    }
    // The requests still arriving have their own time limit: see `sweep`.
    conn.started = None;
    true
}

/// Once a second: the feeds of HTTP/2 streams that stayed silent get their keep-alive comment.
pub(super) fn tick(conns: &mut Slab<Conn>, now: Instant) {
    for (_, conn) in conns.iter_mut() {
        if let Some(h2) = conn.tls.as_mut().and_then(|t| t.http2.as_mut()) {
            h2.tick(now);
        }
    }
}

/// Once a second, on a server that speaks HTTPS: the requests of HTTP/2
/// that did not arrive in time are given up.
pub(super) fn sweep(poll: &Poll, conns: &mut Slab<Conn>, now: Instant) {
    for (key, conn) in conns.iter_mut() {
        let Some(h2) = conn.tls.as_mut().and_then(|t| t.http2.as_mut()) else { continue };
        if h2.open() == 0 {
            continue;
        }
        let before = conn.wbuf.len();
        h2.expire(now, &mut conn.wbuf);
        if conn.wbuf.len() > before && flush(conn) {
            let _ = interest(poll, key, conn);
        }
    }
}

/// A connection is closed for having stayed idle, or the server stops:
/// HTTP/2 says which requests were handled, and TLS says goodbye.
pub(super) fn farewell(conn: &mut Conn) {
    let Some(session) = conn.tls.as_mut() else { return };
    if let Some(h2) = session.http2.as_mut() {
        h2.shutdown(&mut conn.wbuf);
        if h2.over() {
            conn.close_after_write = true;
        }
    }
    if flush(conn) && !conn.pending() && conn.close_after_write {
        if let Some(session) = conn.tls.as_mut() {
            session.close(&mut conn.stream);
        }
        linger(conn);
    }
}

/// Everything was written to a connection that ends. An HTTP/2 connection
/// the server ends itself is not closed at once: frames the client sent in
/// the meantime, left unread, would make the system reset the connection,
/// and the client could lose what it was just told (which requests were
/// handled, or why the connection ends). The server says it writes no more,
/// and drops what arrives until the client closes, for a short while. True
/// when the connection is kept for that.
pub(super) fn linger(conn: &mut Conn) -> bool {
    let Some(session) = conn.tls.as_mut() else { return false };
    if !session.h2 {
        return false;
    }
    if session.lingering.is_none() {
        session.close(&mut conn.stream);
        if session.wants_write() {
            // The goodbye of TLS waits for the socket: a write event comes back here.
            return true;
        }
        let _ = conn.stream.shutdown(std::net::Shutdown::Write);
        session.lingering = Some(Instant::now());
        conn.last = Instant::now();
    }
    true
}

/// The server stops: every connection is told.
pub(super) fn shutdown(conns: &mut Slab<Conn>) {
    for (_, conn) in conns.iter_mut() {
        if conn.tls.is_some() && conn.ws.is_none() {
            // Nothing more is asked on HTTP/1.1 either.
            if conn.tls.as_ref().is_some_and(|t| !t.h2) {
                conn.close_after_write = true;
            }
            farewell(conn);
        }
    }
}

/// SIGHUP: the files of the certificate are read again.
pub(super) fn reloaded(acceptor: &Acceptor) {
    match acceptor.reload() {
        Ok(()) => println!("facile: {}", tr("the certificate was read again", "le certificat a été relu")),
        Err(e) => eprintln!("facile: {e}\n{}", tr("the certificate in use is kept", "le certificat en service est gardé")),
    }
}

/// The plain port of a server that speaks HTTPS: every request is sent to
/// the same address over HTTPS, but the files an authority asks for to
/// check that the domain is ours (`/.well-known/acme-challenge/`).
#[derive(Clone)]
pub struct Redirect {
    /// Where plain HTTP is listened to.
    pub addr: SocketAddr,
    /// The port HTTPS is served on.
    pub port: u16,
    /// The folder a certificate tool writes its challenges in (certbot's `--webroot -w`).
    pub challenges: Option<PathBuf>,
}

impl Redirect {
    fn challenge(&self, path: &str) -> Option<Vec<u8>> {
        let token = path.strip_prefix("/.well-known/acme-challenge/")?;
        // A token is letters, digits, `-` and `_`: never a path.
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return None;
        }
        std::fs::read(self.challenges.as_ref()?.join(".well-known/acme-challenge").join(token)).ok()
    }
}

impl Service for Redirect {
    fn handle(&mut self, req: &Request, out: &mut Vec<u8>) {
        let response = match self.challenge(req.path()) {
            Some(file) => crate::http::Response::new(200, "text/plain", file),
            None => {
                // The name the client asked for, without its port.
                let host = req.header("host").unwrap_or("");
                let name = match host.rfind(':') {
                    Some(i) if !host.ends_with(']') => &host[..i],
                    _ => host,
                };
                let valid =
                    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'));
                if !valid {
                    crate::http::Response::text(400, "Bad Request")
                } else {
                    let mut r = crate::http::Response::empty(308);
                    let port = if self.port == 443 { String::new() } else { format!(":{}", self.port) };
                    r.set_header("location", format!("https://{name}{port}{}", req.target()));
                    r
                }
            }
        };
        response.write_head(out);
        if !req.keep_alive {
            out.extend_from_slice(b"connection: close\r\n");
        }
        crate::http::write_date(out);
        crate::http::write_length(response.body.len(), out);
        out.extend_from_slice(b"\r\n");
        if req.method() != "HEAD" {
            out.extend_from_slice(response.body.as_slice());
        }
    }
}
