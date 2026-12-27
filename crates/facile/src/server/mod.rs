//! The engine: one thread per core, each with its own event loop (epoll on
//! Linux, kqueue on macOS), its own listening socket (`SO_REUSEPORT`, the
//! kernel spreads the connections) and its own Rythme interpreter. Nothing is
//! shared between threads, nothing is locked on the way of a request.
//!
//! Requests sent one after the other on a connection (pipelining) are all
//! answered in one write. Heads are parsed with httparse, without allocating.

use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mio::net::{TcpListener, TcpStream};
use mio::{Events, Interest, Poll, Token};
use slab::Slab;

use crate::http::{self, Request, Response};

pub mod feed;
#[cfg(feature = "tls")]
pub mod h2;
#[cfg(feature = "http3")]
pub mod h3;
#[cfg(feature = "tls")]
pub mod hpack;
#[cfg(feature = "tls")]
pub mod huffman;
#[cfg(feature = "http3")]
pub mod quic;
#[cfg(not(feature = "http3"))]
#[path = "no_quic.rs"]
pub mod quic;
#[cfg(feature = "tls")]
pub mod tls;
#[cfg(not(feature = "tls"))]
#[path = "no_tls.rs"]
pub mod tls;
pub mod ws;

/// The rest of a response body that the service did not write in `out`:
/// the engine reads it as the client takes it (the socket, the windows of
/// HTTP/2 and HTTP/3), so that a large file never sits whole in memory.
pub enum Tail {
    /// `left` more bytes of a file, from where it is.
    File { file: std::fs::File, left: u64 },
    /// A body produced over time (Server-Sent Events, `stream`), as long
    /// as it lasts: in HTTP/1.1, sent in chunks (`chunked`).
    Feed { feed: Arc<feed::Feed>, chunked: bool, ended: bool },
}

/// What a [`Tail`] gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Fill {
    /// Bytes were written; more may follow.
    More,
    /// Nothing now; more later (a feed that waits for its producer).
    Wait,
    /// Nothing is left: the response is whole.
    End,
    /// It cannot give what the head of its response promised (a file that
    /// became shorter, a read that failed): the response is cut, and its
    /// connection (or its stream) ends.
    Broken,
}

impl Tail {
    pub fn file(file: std::fs::File, left: u64) -> Tail {
        Tail::File { file, left }
    }

    pub fn feed(feed: Arc<feed::Feed>) -> Tail {
        Tail::Feed { feed, chunked: false, ended: false }
    }

    /// The feed of a tail that is one.
    pub fn as_feed(&self) -> Option<&Arc<feed::Feed>> {
        match self {
            Tail::Feed { feed, .. } => Some(feed),
            Tail::File { .. } => None,
        }
    }

    /// Writes at most `max` more bytes at the end of `out`.
    pub fn fill(&mut self, out: &mut Vec<u8>, max: usize) -> Fill {
        match self {
            Tail::File { file, left } => {
                if *left == 0 {
                    return Fill::End;
                }
                let n = (*left).min(max.max(1) as u64) as usize;
                let at = out.len();
                out.resize(at + n, 0);
                let mut got = 0;
                while got < n {
                    match file.read(&mut out[at + got..]) {
                        Ok(0) => break,
                        Ok(k) => got += k,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                out.truncate(at + got);
                if got == 0 {
                    return Fill::Broken;
                }
                *left -= got as u64;
                Fill::More
            }
            Tail::Feed { ended: true, .. } => Fill::End,
            Tail::Feed { feed, chunked: false, .. } => feed.take(out, max),
            Tail::Feed { feed, chunked: true, ended } => {
                // A chunk: its size in hexadecimal (eight digits, written once its size is known), its bytes.
                let at = out.len();
                out.extend_from_slice(b"00000000\r\n");
                match feed.take(out, max) {
                    Fill::More => {
                        let n = out.len() - at - 10;
                        for (i, d) in out[at..at + 8].iter_mut().enumerate() {
                            *d = b"0123456789abcdef"[(n >> (28 - 4 * i)) & 15];
                        }
                        out.extend_from_slice(b"\r\n");
                        Fill::More
                    }
                    Fill::Wait => {
                        out.truncate(at);
                        Fill::Wait
                    }
                    Fill::End | Fill::Broken => {
                        out.truncate(at);
                        out.extend_from_slice(b"0\r\n\r\n");
                        *ended = true;
                        Fill::More
                    }
                }
            }
        }
    }
}

/// A number of a QUIC connection where a number of a connection is asked
/// (the feeds of HTTP/3 streams), told apart from those of TCP.
pub(crate) const QUIC_KEY: usize = 1 << (usize::BITS - 2);

thread_local! {
    /// What wakes this worker for its feeds.
    static READY: std::cell::RefCell<Option<Arc<feed::Ready>>> = const { std::cell::RefCell::new(None) };
}

/// A tail the engine takes: when it is a feed, it tells this worker about
/// the connection numbered `key`.
pub(crate) fn adopt(tail: &Tail, key: usize) {
    if let Some(feed) = tail.as_feed() {
        READY.with(|r| {
            if let Some(ready) = &*r.borrow() {
                feed.adopt(ready, key);
            }
        });
    }
}

/// While less than this waits to be written, a tail gives more.
pub const TAIL_LOW: usize = 64 * 1024;
/// What a tail gives at once.
pub const TAIL_CHUNK: usize = 256 * 1024;

/// What a worker does with the requests it reads.
pub trait Service {
    /// Writes the whole response to `req` (status line, headers, body) at the end of `out`.
    fn handle(&mut self, req: &Request, out: &mut Vec<u8>);
    /// Asked right after `handle`: the rest of the body of the response it
    /// wrote, when it did not write all of it (a large file). Its head then
    /// says how long the body is. A service that never leaves a tail has
    /// nothing to do (the default).
    fn tail(&mut self) -> Option<Tail> {
        None
    }
    /// How long the worker may sleep, `most` at most: a service whose
    /// bodies are made over time asks to be called back (`after_turn`).
    fn wait(&self, most: Duration) -> Duration {
        most
    }
    /// Called after each turn of the event loop (to write the logs, say).
    fn after_turn(&mut self) {}
    /// The engine refuses a request by itself (`413`: its body is larger
    /// than the limit): the service may write the whole answer at the end
    /// of `out` (true), or leave it to the engine (false, the default).
    /// `req` has its head, without its body.
    fn refused(&mut self, _req: &Request, _status: u16, _out: &mut Vec<u8>) -> bool {
        false
    }
    /// The rooms of the service's WebSocket routes. A service without
    /// WebSocket has none (the default): the engine then never looks for an
    /// upgrade, and its connections only ever speak HTTP.
    fn hub(&self) -> Option<Arc<ws::Hub>> {
        None
    }
    /// Asked right after `handle`, of a service that has a hub: the socket
    /// that `handle` just accepted, when the response it wrote is the `101`
    /// of a WebSocket handshake. The connection then leaves HTTP.
    fn accepted(&mut self) -> Option<ws::Accepted> {
        None
    }
    /// An event of a socket (opened, a message, closed). `req` is the
    /// request of its handshake, `state` what [`ws::Accepted`] carried;
    /// what the service wants done goes through `socket`.
    fn socket(&mut self, _socket: &mut ws::Out<'_>, _req: &Request, _state: &mut dyn std::any::Any, _event: ws::Event<'_>) {}
}

#[derive(Clone)]
pub struct Config {
    pub addr: SocketAddr,
    pub workers: usize,
    /// Largest request head, in bytes.
    pub max_head: usize,
    /// Largest request body, in bytes.
    pub max_body: usize,
    /// A connection without a request for this long is closed.
    pub keep_alive: Duration,
    /// A request must arrive whole within this time (slow clients).
    pub read_timeout: Duration,
    /// HTTPS: the certificate shown to clients. Connections then start
    /// with a TLS handshake; without one, the server speaks plain HTTP.
    pub tls: Option<tls::Acceptor>,
    /// With `tls`: a port that answers plain HTTP by sending to HTTPS.
    pub redirect: Option<tls::Redirect>,
    /// With `tls`: HTTP/3 too, on the UDP port of the same number.
    pub http3: Option<quic::Http3>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            addr: SocketAddr::from(([0, 0, 0, 0], 3000)),
            workers: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
            max_head: 16 * 1024,
            max_body: 8 * 1024 * 1024,
            keep_alive: Duration::from_secs(75),
            read_timeout: Duration::from_secs(30),
            tls: None,
            redirect: None,
            http3: None,
        }
    }
}

/// Set by SIGTERM (Docker, systemd) or Ctrl-C: the workers finish and stop.
static STOP: AtomicBool = AtomicBool::new(false);

/// Once told to stop, a worker gives what is being written this long to leave.
const GRACE: Duration = Duration::from_secs(10);

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// The signals are those of `serve`.
static SERVING: AtomicBool = AtomicBool::new(false);

/// Before a handler starts another program (`run`, `ask`). The first time Rythme
/// watches one, it takes the signals that stop a program, to pass them on: a server told
/// to stop would then be cut in the middle of its answers. That first time is done here,
/// with `watch_nothing`, which makes Rythme watch a program that does nothing (and says
/// if it did); the signals are then given back to the server.
#[cfg(unix)]
pub fn keep_the_signals(watch_nothing: impl FnOnce() -> bool) {
    static KEPT: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    if !SERVING.load(Ordering::SeqCst) {
        return;
    }
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if *kept {
        return;
    }
    let signals = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];
    // SAFETY: `sigaction` writes what a signal does in a place made for it.
    let ours = signals.map(|s| unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigaction(s, std::ptr::null(), &mut action);
        action
    });
    *kept = watch_nothing();
    for (s, action) in signals.iter().zip(&ours) {
        // SAFETY: what `sigaction` wrote above, unchanged.
        unsafe { libc::sigaction(*s, action, std::ptr::null_mut()) };
    }
}

#[cfg(not(unix))]
pub fn keep_the_signals(_: impl FnOnce() -> bool) {}

/// Runs `make(worker)` on each worker thread to get its service, then
/// serves until stopped. Returns when every worker stopped.
pub fn serve<F>(config: Config, make: F) -> io::Result<()>
where
    F: Fn(usize) -> Box<dyn Service> + Send + Sync + 'static,
{
    let flag = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        let _ = signal_hook::flag::register(sig, flag.clone());
    }
    SERVING.store(true, Ordering::SeqCst);
    // With a certificate, SIGHUP reads its files again (after a renewal).
    let renewed = Arc::new(AtomicBool::new(false));
    if config.tls.is_some() {
        let _ = signal_hook::flag::register(signal_hook::consts::SIGHUP, renewed.clone());
    }
    {
        let flag = flag.clone();
        let tls = config.tls.clone();
        std::thread::spawn(move || loop {
            if flag.load(Ordering::Relaxed) {
                STOP.store(true, Ordering::SeqCst);
                return;
            }
            if renewed.swap(false, Ordering::Relaxed) {
                if let Some(tls) = &tls {
                    tls::reloaded(tls);
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        });
    }
    // The workers share the port (`SO_REUSEPORT`), and so could another
    // program that asks the same: a socket that does not share it is bound
    // first, and only if nothing listens there yet. A second server is refused.
    free(config.addr)?;
    // One socket per worker when the system spreads connections between them;
    // otherwise one socket that every worker listens to.
    // The first one is kept for the first worker: closing a socket that listens
    // cuts the clients who are already waiting there.
    let (mut first, shared) = match listener(config.addr, true) {
        Ok(l) => (Some(l), None),
        Err(_) => (None, Some(listener(config.addr, false)?)),
    };
    let make = Arc::new(make);
    let mut threads = Vec::new();
    // The plain port that sends to HTTPS: a small service of its own, on one thread.
    if let Some(redirect) = config.redirect.clone().filter(|_| config.tls.is_some()) {
        let socket = listener(redirect.addr, false)
            .map_err(|e| io::Error::new(e.kind(), format!("{e} (the port {} that redirects to HTTPS)", redirect.addr.port())))?;
        let plain =
            Config { addr: redirect.addr, workers: 1, max_body: 64 * 1024, tls: None, redirect: None, http3: None, ..config.clone() };
        threads.push(std::thread::Builder::new().name("facile-redirect".into()).spawn(move || {
            if let Err(e) = run_worker(&plain, socket, None, Box::new(redirect)) {
                eprintln!("facile: redirect: {e}");
            }
        })?);
    }
    for w in 0..config.workers.max(1) {
        let config = config.clone();
        let make = make.clone();
        let socket = match &shared {
            Some(s) => s.try_clone()?,
            None => match first.take() {
                Some(l) => l,
                None => listener(config.addr, true)?,
            },
        };
        // HTTP/3: a UDP socket per worker on the same port (the system gives each
        // client's datagrams to one of them); where it cannot spread them, one worker has it.
        let datagrams = match &config.http3 {
            Some(_) if shared.is_none() || w == 0 => {
                Some(quic::socket(config.addr).map_err(|e| io::Error::new(e.kind(), format!("{e} (UDP, for HTTP/3)")))?)
            }
            _ => None,
        };
        threads.push(std::thread::Builder::new().name(format!("facile-{w}")).stack_size(crate::STACK_SIZE).spawn(move || {
            crate::runtime::prepare_thread();
            let service = make(w);
            if let Err(e) = run_worker(&config, socket, datagrams, service) {
                eprintln!("facile: worker {w}: {e}");
            }
        })?);
    }
    // Every worker ends once its connections are done, 10 s at most after
    // the server was told to stop; one still inside a handler then (a
    // handler that never returns) does not hold the server: it is left,
    // and goes with the process.
    let mut stopping: Option<Instant> = None;
    loop {
        threads.retain(|t| !t.is_finished());
        if threads.is_empty() {
            return Ok(());
        }
        if STOP.load(Ordering::Relaxed) {
            let since = *stopping.get_or_insert_with(Instant::now);
            if since.elapsed() > GRACE + Duration::from_secs(1) {
                eprintln!(
                    "facile: {}",
                    facile_core::util::tr(
                        &format!("{} worker(s) still answering a request {} s after the order to stop: the server stops without waiting for them", threads.len(), GRACE.as_secs()),
                        &format!("{} worker(s) encore en train de répondre {} s après l'ordre d'arrêt : le serveur s'arrête sans les attendre", threads.len(), GRACE.as_secs()),
                    )
                );
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `Err` when another socket listens on this address already: another
/// program, or another server of this one. The workers of one server share
/// the port; a second server cannot, because this socket does not share it.
pub fn free(addr: SocketAddr) -> io::Result<()> {
    match look(addr) {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => Err(e),
        _ => Ok(()),
    }
}

/// The socket of [`free`]. It does not listen: a client that connects now is
/// refused and tries again; accepted, it would be cut a moment later.
fn look(addr: SocketAddr) -> io::Result<socket2::Socket> {
    bound(addr, false)
}

fn listener(addr: SocketAddr, reuse_port: bool) -> io::Result<std::net::TcpListener> {
    let socket = bound(addr, reuse_port)?;
    socket.listen(4096)?;
    Ok(socket.into())
}

fn bound(addr: SocketAddr, reuse_port: bool) -> io::Result<socket2::Socket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    if reuse_port {
        socket.set_reuse_port(true)?;
    }
    #[cfg(not(all(unix, not(any(target_os = "solaris", target_os = "illumos")))))]
    if reuse_port {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "SO_REUSEPORT"));
    }
    socket.set_tcp_nodelay(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    Ok(socket)
}

const LISTENER: Token = Token(usize::MAX);
/// Another worker left something in this worker's inbox (WebSocket rooms).
const WAKER: Token = Token(usize::MAX - 1);

/// How long a worker sleeps when nothing happens.
const IDLE: Duration = Duration::from_millis(500);

/// How long a worker keeps looking for events after a busy turn.
const SPIN: Duration = Duration::from_micros(15);

struct Conn {
    /// Its number in the worker's connections.
    key: usize,
    stream: TcpStream,
    peer: SocketAddr,
    /// Always initialized up to its length; the bytes read are `rbuf[..rlen]`.
    rbuf: Vec<u8>,
    rlen: usize,
    wbuf: Vec<u8>,
    wpos: usize,
    /// The last time a request was read or a byte written.
    last: Instant,
    /// When the request being read started arriving.
    started: Option<Instant>,
    close_after_write: bool,
    writable: bool,
    sent_continue: bool,
    /// The connection left HTTP for WebSocket: its frames, its rooms.
    ws: Option<Box<ws::Socket>>,
    /// The connection is encrypted (the server has a certificate): what is
    /// read and written goes through TLS.
    tls: Option<Box<tls::Session>>,
    /// The rest of the body of the response being written (HTTP/1.1): the
    /// requests that follow wait for it.
    tail: Option<Box<Tail>>,
    /// Requests arrived while a tail was being written: answered after it.
    waiting: bool,
}

impl Conn {
    /// Whether something still waits to be written to the socket.
    #[inline]
    fn pending(&self) -> bool {
        self.wpos < self.wbuf.len() || self.tls.as_ref().is_some_and(|t| t.wants_write()) || self.tail.is_some()
    }

    /// How long the connection may stay without a request.
    #[inline]
    fn patience(&self, config: &Config) -> Duration {
        self.tls.as_ref().and_then(|t| t.patience()).unwrap_or(config.keep_alive)
    }
}

/// Forgets a connection; a socket's `Close` event is given, and its rooms left.
fn remove(poll: &Poll, conns: &mut Slab<Conn>, key: usize, sockets: &mut Option<ws::Local>, service: &mut dyn Service) {
    let Some(mut c) = conns.try_remove(key) else { return };
    if let Some(t) = c.tls.as_mut() {
        t.close(&mut c.stream);
    }
    let _ = poll.registry().deregister(&mut c.stream);
    if let (Some(mut socket), Some(local)) = (c.ws.take(), sockets.as_mut()) {
        ws::closed(conns, key, &mut socket, local, service);
    }
}

fn run_worker(
    config: &Config,
    socket: std::net::TcpListener,
    datagrams: Option<std::net::UdpSocket>,
    mut service: Box<dyn Service>,
) -> io::Result<()> {
    let mut poll = Poll::new()?;
    let mut events = Events::with_capacity(1024);
    let mut listener = TcpListener::from_std(socket);
    poll.registry().register(&mut listener, LISTENER, Interest::READABLE)?;
    let mut conns: Slab<Conn> = Slab::with_capacity(1024);
    // The worker's seat in the rooms of the service, when it has WebSocket routes.
    // What wakes the worker: for its sockets' rooms, for its feeds.
    let waker = Arc::new(mio::Waker::new(poll.registry(), WAKER)?);
    let ready = feed::Ready::new(waker.clone());
    READY.with(|r| *r.borrow_mut() = Some(ready.clone()));
    let mut sockets = service.hub().map(|hub| ws::Local::new(hub, waker));
    let upgrades = sockets.is_some();
    // The UDP socket of HTTP/3, when the server speaks it.
    let mut quic = quic::Quic::start(poll.registry(), config, datagrams)?;
    let mut req = Request::default();
    let mut last_sweep = Instant::now();
    let mut listening = true;
    let mut busy = false;
    let secure = config.tls.is_some();
    let mut stopped = None;
    loop {
        if STOP.load(Ordering::Relaxed) {
            let now = Instant::now();
            if listening {
                let _ = poll.registry().deregister(&mut listener);
                listening = false;
                stopped = Some(now);
                // Sockets are told the server goes away.
                if upgrades {
                    ws::shutdown(&poll, &mut conns, &mut sockets, service.as_mut());
                }
                // Bodies produced over time end now: their clients get the end.
                for (_, c) in conns.iter_mut() {
                    if let Some(feed) = c.tail.as_ref().and_then(|t| t.as_feed()) {
                        feed.close();
                    }
                }
                // So are the clients of HTTP/2, and TLS says goodbye.
                if secure {
                    tls::shutdown(&mut conns);
                }
                if let Some(quic) = quic.as_mut() {
                    quic.shutdown();
                }
            }
            // Finish what is being written, then stop.
            conns.retain(|_, c| (c.pending() || c.tls.as_ref().is_some_and(|t| t.busy(now))) && ws::lingers(c, now));
            if (conns.is_empty() && quic.as_ref().is_none_or(|q| q.idle())) || stopped.is_some_and(|t| now.duration_since(t) > GRACE) {
                return Ok(());
            }
        }
        // Right after a busy turn, more requests are usually on their way:
        // look again for a few microseconds before sleeping, since waking a
        // sleeping thread costs more than these looks (and adds latency).
        let mut found = false;
        if busy {
            let spin = Instant::now();
            while spin.elapsed() < SPIN {
                match poll.poll(&mut events, Some(Duration::ZERO)) {
                    Ok(()) if !events.is_empty() => {
                        found = true;
                        break;
                    }
                    Ok(()) => std::hint::spin_loop(),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if !found {
            // (A QUIC connection may ask to be called back sooner.)
            let wait = service.wait(quic.as_ref().map_or(IDLE, |q| q.wait(IDLE)));
            match poll.poll(&mut events, Some(wait)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        busy = !events.is_empty();
        if busy {
            http::tick();
        }
        let mut datagrams = false;
        for event in events.iter() {
            if event.token() == LISTENER {
                accept(&poll, &mut listener, &mut conns, config);
                continue;
            }
            if event.token() == WAKER {
                // The inbox is read after the events of the turn.
                continue;
            }
            let key = event.token().0;
            let Some(mut conn) = conns.get_mut(key) else {
                // Not a connection: datagrams arrived on the socket of HTTP/3, perhaps.
                datagrams |= key == quic::TOKEN.0;
                continue;
            };
            let mut alive = true;
            if event.is_writable() || conn.writable {
                alive = flush(conn) && feed(conn);
            }
            let was_socket = conn.ws.is_some();
            if !was_socket {
                if alive && (event.is_readable() || event.is_read_closed()) {
                    alive = read(conn, config);
                }
                if alive {
                    alive = answer(conn, config, &mut req, service.as_mut(), upgrades);
                }
                if alive {
                    alive = flush(conn) && feed(conn);
                }
                // A tail written whole: the requests that waited for it are answered.
                while alive && conn.waiting && conn.tail.is_none() {
                    conn.waiting = false;
                    alive = answer(conn, config, &mut req, service.as_mut(), upgrades) && flush(conn) && feed(conn);
                }
                // Over TLS, what was left unread because the buffer was full is read once there is room.
                while alive && conn.tls.as_ref().is_some_and(|t| t.unread) && !conn.close_after_write {
                    let before = conn.rlen;
                    alive = read(conn, config) && answer(conn, config, &mut req, service.as_mut(), upgrades) && flush(conn);
                    if conn.rlen >= before && conn.rlen > 0 {
                        break;
                    }
                }
            }
            // A socket (opened, perhaps, by the handshake just answered): its
            // frames are read, what it is sent leaves, and the frames that
            // waited for that are read in turn.
            if conn.ws.is_some() {
                if let Some(local) = sockets.as_mut() {
                    let service = service.as_mut();
                    alive = alive
                        && if was_socket { ws::turn(&mut conns, key, local, service) } else { ws::opened(&mut conns, key, local, service) }
                        && ws::drive(&mut conns, key, local, service);
                }
                let Some(again) = conns.get_mut(key) else { continue };
                conn = again;
            }
            // All was written to a connection that ends: closed now (an HTTP/2
            // connection first waits a moment for its client to close).
            let over = alive && conn.close_after_write && !conn.pending() && !tls::linger(conn);
            if alive && !over {
                alive = interest(&poll, key, conn);
            }
            if !alive || over {
                remove(&poll, &mut conns, key, &mut sockets, service.as_mut());
            }
        }
        if upgrades {
            ws::after_events(&poll, &mut conns, &mut sockets, service.as_mut());
        }
        // Feeds that were given something: their connections take it.
        if ready.any() {
            for key in ready.take() {
                if key & QUIC_KEY != 0 {
                    if let Some(quic) = quic.as_mut() {
                        quic.wake(key & !QUIC_KEY);
                    }
                    continue;
                }
                let Some(conn) = conns.get_mut(key) else { continue };
                if conn.ws.is_some() {
                    continue;
                }
                let mut alive = if conn.tls.as_ref().is_some_and(|t| t.h2()) {
                    answer(conn, config, &mut req, service.as_mut(), upgrades) && flush(conn)
                } else {
                    flush(conn) && feed(conn)
                };
                while alive && conn.waiting && conn.tail.is_none() {
                    conn.waiting = false;
                    alive = answer(conn, config, &mut req, service.as_mut(), upgrades) && flush(conn) && feed(conn);
                }
                let over = alive && conn.close_after_write && !conn.pending() && !tls::linger(conn);
                if alive && !over {
                    alive = interest(&poll, key, conn);
                }
                if !alive || over {
                    remove(&poll, &mut conns, key, &mut sockets, service.as_mut());
                }
            }
        }
        if let Some(quic) = quic.as_mut() {
            quic.turn(datagrams, &mut req, service.as_mut());
        }
        service.after_turn();
        let now = Instant::now();
        if now.duration_since(last_sweep) >= Duration::from_secs(1) {
            last_sweep = now;
            let stale: Vec<usize> = conns
                .iter()
                .filter(|(_, c)| {
                    c.ws.is_none()
                        && match c.started {
                            Some(t) => now.duration_since(t) > config.read_timeout,
                            None => now.duration_since(c.last) > c.patience(config),
                        }
                })
                .map(|(k, _)| k)
                .collect();
            // Feeds that stayed silent get their keep-alive comment.
            for (_, c) in conns.iter_mut() {
                if let Some(feed) = c.tail.as_ref().and_then(|t| t.as_feed()) {
                    feed.tick(now);
                }
            }
            if secure {
                tls::tick(&mut conns, now);
            }
            for k in stale {
                let mut c = conns.remove(k);
                if secure {
                    c.close_after_write = true;
                    tls::farewell(&mut c);
                }
                let _ = poll.registry().deregister(&mut c.stream);
            }
            if secure {
                tls::sweep(&poll, &mut conns, now);
            }
            if let Some(quic) = quic.as_mut() {
                quic.sweep(now);
            }
            if upgrades {
                ws::sweep(&poll, &mut conns, &mut sockets, service.as_mut(), now);
            }
        }
    }
}

fn accept(poll: &Poll, listener: &mut TcpListener, conns: &mut Slab<Conn>, config: &Config) {
    loop {
        match listener.accept() {
            Ok((mut stream, peer)) => {
                let _ = stream.set_nodelay(true);
                let tls = match &config.tls {
                    None => None,
                    Some(acceptor) => match acceptor.session() {
                        Some(session) => Some(session),
                        None => continue,
                    },
                };
                let entry = conns.vacant_entry();
                let token = Token(entry.key());
                if poll.registry().register(&mut stream, token, Interest::READABLE).is_err() {
                    continue;
                }
                entry.insert(Conn {
                    key: token.0,
                    stream,
                    peer,
                    rbuf: vec![0; 4096],
                    rlen: 0,
                    wbuf: Vec::with_capacity(4096),
                    wpos: 0,
                    last: Instant::now(),
                    started: None,
                    close_after_write: false,
                    writable: false,
                    sent_continue: false,
                    ws: None,
                    tls,
                    tail: None,
                    waiting: false,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            // Out of file descriptors, say: try again at the next event.
            Err(_) => return,
        }
    }
}

/// Reads what arrived on a connection at the end of its buffer: from the
/// socket, or through TLS.
#[inline]
fn recv(conn: &mut Conn) -> io::Result<usize> {
    let rlen = conn.rlen;
    match conn.tls.as_mut() {
        None => conn.stream.read(&mut conn.rbuf[rlen..]),
        Some(t) => t.recv(&mut conn.stream, &mut conn.rbuf[rlen..]),
    }
}

/// Reads all that arrived. False when the connection is over.
fn read(conn: &mut Conn, config: &Config) -> bool {
    let limit = config.max_head + config.max_body + 64 * 1024;
    loop {
        if conn.rlen >= limit {
            // `process` answers 413 or 431 and closes. Over TLS, more may
            // wait that no event will tell again.
            if let Some(t) = conn.tls.as_mut() {
                t.unread = true;
            }
            return true;
        }
        if conn.rbuf.len() - conn.rlen < 2048 {
            let grown = (conn.rbuf.len() * 2).min(limit + 4096);
            conn.rbuf.resize(grown, 0);
        }
        match recv(conn) {
            Ok(0) => {
                // The client closed its side: answer what was read, then close.
                conn.close_after_write = true;
                // A body produced over time has no end of its own: the client that leaves ends it.
                if conn.tail.as_ref().is_some_and(|t| t.as_feed().is_some()) {
                    return false;
                }
                return conn.rlen > 0 || conn.pending();
            }
            Ok(n) => {
                let room = conn.rbuf.len() - conn.rlen;
                conn.rlen += n;
                if conn.started.is_none() {
                    conn.started = Some(Instant::now());
                }
                // Less than the room given: the socket is empty now. Events are
                // edge-triggered, so bytes arriving later wake the loop again:
                // no need for a read that would only say "nothing more".
                // (Over TLS, a short read only ends a record.)
                if n < room && conn.tls.is_none() {
                    return true;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if let Some(t) = conn.tls.as_mut() {
                    t.unread = false;
                }
                return true;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// Writes what is waiting. False when the connection is over.
fn flush(conn: &mut Conn) -> bool {
    if let Some(t) = conn.tls.as_mut() {
        let before = conn.wpos;
        return match t.flush(&mut conn.stream, &conn.wbuf, &mut conn.wpos) {
            Ok(all) => {
                if conn.wpos > before {
                    conn.last = Instant::now();
                }
                if all {
                    conn.wbuf.clear();
                    conn.wpos = 0;
                }
                true
            }
            Err(_) => false,
        };
    }
    while conn.wpos < conn.wbuf.len() {
        match conn.stream.write(&conn.wbuf[conn.wpos..]) {
            Ok(0) => return false,
            Ok(n) => {
                conn.wpos += n;
                conn.last = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    conn.wbuf.clear();
    conn.wpos = 0;
    true
}

/// Gives the socket more of the tail of the response being written, as
/// long as it takes it. False when the connection is over (the tail could
/// not give what its head promised: the client sees a body cut short).
fn feed(conn: &mut Conn) -> bool {
    while let Some(tail) = conn.tail.as_mut() {
        // The socket waits to take what was given: more comes at its next writable event.
        if conn.wbuf.len() - conn.wpos >= TAIL_LOW || conn.tls.as_ref().is_some_and(|t| t.wants_write()) {
            return true;
        }
        // What already left is dropped, so the buffer stays as small as the tail's pieces.
        if conn.wpos > 0 {
            conn.wbuf.drain(..conn.wpos);
            conn.wpos = 0;
        }
        match tail.fill(&mut conn.wbuf, TAIL_CHUNK) {
            Fill::More => {}
            // More later: the feed wakes the worker.
            Fill::Wait => return true,
            Fill::End => conn.tail = None,
            Fill::Broken => return false,
        }
        if !flush(conn) {
            return false;
        }
    }
    true
}

/// Asks for write events only while something waits to be written.
fn interest(poll: &Poll, key: usize, conn: &mut Conn) -> bool {
    let pending = conn.pending();
    if pending != conn.writable {
        conn.writable = pending;
        let i = if pending { Interest::READABLE | Interest::WRITABLE } else { Interest::READABLE };
        if poll.registry().reregister(&mut conn.stream, Token(key), i).is_err() {
            return false;
        }
    }
    true
}

/// A response written by the engine itself (malformed requests).
fn engine_response(status: u16, msg: &str, out: &mut Vec<u8>) {
    let mut r = Response::text(status, msg);
    r.set_header("connection", "close");
    r.write_head(out);
    http::write_date(out);
    http::write_length(r.body.len(), out);
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(r.body.as_slice());
}

/// `413`: the body of the request is larger than the limit. The service
/// may answer it (`on_error`); the connection is closed after the answer.
fn too_large(conn: &mut Conn, req: &mut Request, http10: bool, service: &mut dyn Service) {
    req.body.clear();
    req.http10 = http10;
    req.keep_alive = false;
    req.secure = conn.tls.is_some();
    req.peer = Some(conn.peer.ip());
    if !service.refused(req, 413, &mut conn.wbuf) {
        engine_response(413, "Content Too Large", &mut conn.wbuf);
    }
    conn.close_after_write = true;
    conn.rlen = 0;
}

/// Answers what was read on a connection: the requests of HTTP/1.1, or the
/// frames of HTTP/2 when the client chose it during the TLS handshake.
#[inline]
fn answer(conn: &mut Conn, config: &Config, req: &mut Request, service: &mut dyn Service, upgrades: bool) -> bool {
    if conn.tls.as_ref().is_some_and(|t| t.h2()) {
        return tls::http2(conn, config, req, service);
    }
    process(conn, config, req, service, upgrades)
}

/// Answers every whole request in the buffer. False when the connection
/// must be closed now. With `upgrades` (the service has WebSocket routes),
/// a request the service accepted as a handshake ends HTTP on the
/// connection: what follows it are frames.
fn process(conn: &mut Conn, config: &Config, req: &mut Request, service: &mut dyn Service, upgrades: bool) -> bool {
    let mut start = 0;
    // The requests that follow a response whose body is still being written wait for it.
    if conn.tail.is_some() {
        conn.waiting = conn.rlen > 0;
        return true;
    }
    // Stop reading requests while the client does not read the answers.
    while start < conn.rlen && conn.wbuf.len() - conn.wpos < 4 << 20 && !conn.close_after_write_now() {
        let buf = &conn.rbuf[start..conn.rlen];
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut headers);
        let head_len = match parsed.parse(buf) {
            Ok(httparse::Status::Complete(n)) => n,
            Ok(httparse::Status::Partial) => {
                if buf.len() > config.max_head {
                    engine_response(431, "Request Header Fields Too Large", &mut conn.wbuf);
                    conn.close_after_write = true;
                    conn.rlen = 0;
                    return true;
                }
                break;
            }
            Err(httparse::Error::TooManyHeaders) => {
                engine_response(431, "Request Header Fields Too Large", &mut conn.wbuf);
                conn.close_after_write = true;
                conn.rlen = 0;
                return true;
            }
            Err(_) => {
                engine_response(400, "Bad Request", &mut conn.wbuf);
                conn.close_after_write = true;
                conn.rlen = 0;
                return true;
            }
        };
        if head_len > config.max_head {
            engine_response(431, "Request Header Fields Too Large", &mut conn.wbuf);
            conn.close_after_write = true;
            conn.rlen = 0;
            return true;
        }
        let base = buf.as_ptr() as usize;
        let at = |s: &str| -> (u32, u32) {
            let a = s.as_ptr() as usize - base;
            (a as u32, (a + s.len()) as u32)
        };
        let http10 = parsed.version == Some(0);
        req.head.clear();
        req.head.extend_from_slice(&buf[..head_len]);
        req.method = at(parsed.method.unwrap_or("GET"));
        let target = parsed.path.unwrap_or("/");
        req.target = at(target);
        req.path_end = req.target.0 + target.find('?').unwrap_or(target.len()) as u32;
        req.headers.clear();
        let mut length: Option<usize> = None;
        let mut chunked = false;
        let mut close = http10;
        let mut expect_continue = false;
        for h in parsed.headers.iter() {
            // httparse checked the bytes of names and values; ours are UTF-8 or read as empty.
            let value = std::str::from_utf8(h.value).unwrap_or("");
            let a = h.value.as_ptr() as usize - base;
            req.headers.push((at(h.name), (a as u32, (a + h.value.len()) as u32)));
            if h.name.eq_ignore_ascii_case("content-length") {
                match value.trim().parse::<usize>() {
                    Ok(n) if length.is_none_or(|l| l == n) => length = Some(n),
                    _ => {
                        engine_response(400, "Bad Request", &mut conn.wbuf);
                        conn.close_after_write = true;
                        conn.rlen = 0;
                        return true;
                    }
                }
            } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = value.to_ascii_lowercase().contains("chunked");
            } else if h.name.eq_ignore_ascii_case("connection") {
                let v = value.to_ascii_lowercase();
                if v.contains("close") {
                    close = true;
                } else if v.contains("keep-alive") {
                    close = false;
                }
            } else if h.name.eq_ignore_ascii_case("expect") {
                expect_continue = value.eq_ignore_ascii_case("100-continue");
            }
        }
        // Both is how requests are smuggled past proxies: refused.
        if chunked && length.is_some() {
            engine_response(400, "Bad Request", &mut conn.wbuf);
            conn.close_after_write = true;
            conn.rlen = 0;
            return true;
        }
        req.body.clear();
        let consumed;
        if chunked {
            match decode_chunked(&buf[head_len..], &mut req.body, config.max_body) {
                Chunked::Done(n) => consumed = head_len + n,
                Chunked::Partial => {
                    if expect_continue && !conn.sent_continue {
                        conn.wbuf.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
                        conn.sent_continue = true;
                    }
                    break;
                }
                Chunked::TooLarge => {
                    too_large(conn, req, http10, service);
                    return true;
                }
                Chunked::Bad => {
                    engine_response(400, "Bad Request", &mut conn.wbuf);
                    conn.close_after_write = true;
                    conn.rlen = 0;
                    return true;
                }
            }
        } else {
            let n = length.unwrap_or(0);
            if n > config.max_body {
                too_large(conn, req, http10, service);
                return true;
            }
            if buf.len() < head_len + n {
                if expect_continue && !conn.sent_continue {
                    conn.wbuf.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
                    conn.sent_continue = true;
                }
                break;
            }
            req.body.extend_from_slice(&buf[head_len..head_len + n]);
            consumed = head_len + n;
        }
        req.http10 = http10;
        req.keep_alive = !close;
        req.secure = conn.tls.is_some();
        req.peer = Some(conn.peer.ip());
        service.handle(req, &mut conn.wbuf);
        start += consumed;
        conn.sent_continue = false;
        conn.last = Instant::now();
        if let Some(mut tail) = service.tail() {
            if let Tail::Feed { chunked, .. } = &mut tail {
                if http10 {
                    // Without chunks, the end of the body is the end of the connection.
                    close = true;
                } else if conn.wbuf.ends_with(b"\r\n\r\n") {
                    let at = conn.wbuf.len() - 2;
                    conn.wbuf.splice(at..at, b"transfer-encoding: chunked\r\n".iter().copied());
                    *chunked = true;
                } else {
                    close = true;
                }
            }
            adopt(&tail, conn.key);
            conn.tail = Some(Box::new(tail));
            if close {
                conn.close_after_write = true;
                start = conn.rlen;
            }
            conn.waiting = start < conn.rlen;
            break;
        }
        if upgrades {
            if let Some(accepted) = service.accepted() {
                conn.ws = Some(ws::Socket::new(accepted, req));
                break;
            }
        }
        if close {
            conn.close_after_write = true;
            start = conn.rlen;
        }
    }
    if start > 0 {
        conn.rbuf.copy_within(start..conn.rlen, 0);
        conn.rlen -= start;
    }
    conn.started = if conn.rlen == 0 { None } else { conn.started.or(Some(Instant::now())) };
    true
}

impl Conn {
    fn close_after_write_now(&self) -> bool {
        // After a `Connection: close`, nothing more is read.
        self.close_after_write && self.rlen == 0
    }
}

enum Chunked {
    /// The whole body, and the number of bytes it took.
    Done(usize),
    Partial,
    TooLarge,
    Bad,
}

/// Decodes a `Transfer-Encoding: chunked` body.
fn decode_chunked(buf: &[u8], out: &mut Vec<u8>, max: usize) -> Chunked {
    let mut i = 0;
    loop {
        let Some(eol) = buf[i..].windows(2).position(|w| w == b"\r\n") else {
            return if buf.len() - i > 64 { Chunked::Bad } else { Chunked::Partial };
        };
        let line = &buf[i..i + eol];
        let size_part = line.split(|&b| b == b';').next().unwrap_or(b"");
        let Ok(size_text) = std::str::from_utf8(size_part) else { return Chunked::Bad };
        let Ok(size) = usize::from_str_radix(size_text.trim(), 16) else { return Chunked::Bad };
        i += eol + 2;
        if size == 0 {
            // Trailers, up to an empty line.
            loop {
                let Some(eol) = buf[i..].windows(2).position(|w| w == b"\r\n") else { return Chunked::Partial };
                i += eol + 2;
                if eol == 0 {
                    return Chunked::Done(i);
                }
            }
        }
        if out.len() + size > max {
            return Chunked::TooLarge;
        }
        if buf.len() < i + size + 2 {
            return Chunked::Partial;
        }
        out.extend_from_slice(&buf[i..i + size]);
        if &buf[i + size..i + size + 2] != b"\r\n" {
            return Chunked::Bad;
        }
        i += size + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looking if the port is free takes no client in, and still sees a server there.
    #[test]
    fn looking_if_the_port_is_free_takes_no_connection() {
        let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let looking = look(addr).unwrap();
        assert!(std::net::TcpStream::connect(addr).is_err(), "a connection was accepted");
        drop(looking);
        let _server = listener(addr, true).unwrap();
        assert_eq!(free(addr).unwrap_err().kind(), io::ErrorKind::AddrInUse);
        assert!(std::net::TcpStream::connect(addr).is_ok());
    }

    #[test]
    fn chunked_bodies() {
        let mut out = Vec::new();
        assert!(matches!(decode_chunked(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\nGET", &mut out, 100), Chunked::Done(24)));
        assert_eq!(out, b"Wikipedia");
        out.clear();
        assert!(matches!(decode_chunked(b"4\r\nWik", &mut out, 100), Chunked::Partial));
        out.clear();
        assert!(matches!(decode_chunked(b"zz\r\n", &mut out, 100), Chunked::Bad));
        out.clear();
        assert!(matches!(decode_chunked(b"ff\r\n", &mut out, 100), Chunked::TooLarge));
    }
}
