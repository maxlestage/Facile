//! QUIC in the engine, for HTTP/3: a UDP socket per worker in the worker's
//! own event loop, and quinn-proto, the QUIC of quinn as a state machine
//! (no runtime, no thread): it is given the datagrams that arrive and the
//! time, and says which datagrams to send and when to come back.
//!
//! Each worker has its socket on the same port (`SO_REUSEPORT`): the system
//! gives all the datagrams of one client address to the same worker, which
//! keeps its connections. A client whose address changes (another network)
//! is not followed to another worker: it connects again.
//!
//! A server without HTTP/3 has none of this.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use facile_core::util::tr;
use mio::net::UdpSocket;
use mio::{Interest, Registry, Token};
use quinn_proto::{ConnectionHandle, DatagramEvent, Endpoint, EndpointConfig, Event, ServerConfig, StreamEvent, TransportConfig, VarInt};

use super::{h2, h3, tls, Config, Service};
use crate::http::Request;

/// The token of the UDP socket in a worker's event loop.
pub(super) const TOKEN: Token = Token(usize::MAX - 2);

/// What the workers share to speak HTTP/3: the certificate, the limits,
/// and the keys that let any of them answer for the others.
#[derive(Clone)]
pub struct Http3 {
    server: Arc<ServerConfig>,
    endpoint: Arc<EndpointConfig>,
    /// Past this many connections on a worker, a client must first show
    /// that its address is its own (a "retry": a forged address never
    /// answers). 2,048 unless changed.
    pub validate_above: usize,
}

impl Http3 {
    /// HTTP/3 with the certificate of `acceptor`, within the limits of `config`.
    pub fn new(acceptor: &tls::Acceptor, config: &Config) -> Result<Http3, String> {
        let said = |e: &dyn std::fmt::Display| tr(&format!("HTTP/3 cannot start: {e}"), &format!("HTTP/3 ne peut pas démarrer : {e}"));
        // QUIC only knows TLS 1.3; a request is never taken before the handshake ends (no 0-RTT: it could be replayed).
        let mut crypto = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| said(&e))?
            .with_no_client_auth()
            .with_cert_resolver(acceptor.resolver());
        crypto.alpn_protocols = vec![b"h3".to_vec()];
        crypto.max_early_data_size = 0;
        let crypto = quinn_proto::crypto::rustls::QuicServerConfig::try_from(crypto).map_err(|e| said(&e))?;
        let mut server = ServerConfig::with_crypto(Arc::new(crypto));
        let mut transport = TransportConfig::default();
        let window = |n: usize| VarInt::from_u64(n as u64).unwrap_or(VarInt::MAX);
        transport
            .max_concurrent_bidi_streams(h3::MAX_STREAMS.into())
            // The control stream and the two of QPACK, and room for those a client adds.
            .max_concurrent_uni_streams(8u32.into())
            // What arrives and is not read yet, on a stream and on the whole connection.
            .stream_receive_window(window(config.max_body.clamp(65536, 1 << 20)))
            .receive_window(window(config.max_body.saturating_add(1 << 20)))
            .max_idle_timeout(quinn_proto::IdleTimeout::try_from(config.keep_alive).ok())
            // Datagrams stay within what every path carries: nothing here asks the system not to cut larger ones.
            .mtu_discovery_config(None);
        server.transport_config(Arc::new(transport));
        Ok(Http3 { server: Arc::new(server), endpoint: Arc::new(EndpointConfig::default()), validate_above: VALIDATE_ABOVE })
    }
}

/// A QUIC connection and its HTTP/3.
struct Peer {
    quic: quinn_proto::Connection,
    h3: h3::Connection,
    /// When quinn-proto asked to be called back, and the earliest time the worker noted for it.
    timeout: Option<Instant>,
    scheduled: Option<Instant>,
}

/// The QUIC side of a worker.
pub(super) struct Quic {
    socket: UdpSocket,
    endpoint: Endpoint,
    validate_above: usize,
    limits: h2::Limits,
    /// The connections, by the number quinn-proto gave them.
    peers: Vec<Option<Box<Peer>>>,
    open: usize,
    /// When each connection asked to be called back (and times that no longer hold).
    timers: BinaryHeap<Reverse<(Instant, usize)>>,
    /// The connections to drive at the end of the turn, and those that
    /// still had work when their turn ended.
    dirty: Vec<usize>,
    again: Vec<usize>,
    /// Datagrams were left unread on the socket.
    unread: bool,
    datagram: Vec<u8>,
    out: Vec<u8>,
    stopping: bool,
}

/// The most datagrams read in one turn: the connections of HTTP/1.1 and HTTP/2 have their turn too.
const BURST: usize = 1024;
/// See [`Http3::validate_above`]; past `MAX_CONNECTIONS` on a worker, new connections are refused.
const VALIDATE_ABOVE: usize = 2048;
const MAX_CONNECTIONS: usize = 65536;

/// The UDP socket of a worker.
pub(super) fn socket(addr: SocketAddr) -> io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    socket.set_reuse_port(true)?;
    // Many clients share this socket: room for a burst of their datagrams.
    let _ = socket.set_recv_buffer_size(4 << 20);
    let _ = socket.set_send_buffer_size(4 << 20);
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    Ok(socket.into())
}

impl Quic {
    /// The socket of a worker, when the server speaks HTTP/3.
    pub(super) fn start(registry: &Registry, config: &Config, socket: Option<std::net::UdpSocket>) -> io::Result<Option<Quic>> {
        let (Some(http3), Some(socket)) = (&config.http3, socket) else { return Ok(None) };
        let mut socket = UdpSocket::from_std(socket);
        registry.register(&mut socket, TOKEN, Interest::READABLE)?;
        Ok(Some(Quic {
            socket,
            endpoint: Endpoint::new(http3.endpoint.clone(), Some(http3.server.clone()), false, None),
            validate_above: http3.validate_above,
            limits: h2::Limits { max_head: config.max_head, max_body: config.max_body, read_timeout: config.read_timeout },
            peers: Vec::new(),
            open: 0,
            timers: BinaryHeap::new(),
            dirty: Vec::new(),
            again: Vec::new(),
            unread: false,
            datagram: vec![0; 65536],
            out: Vec::with_capacity(2048),
            stopping: false,
        }))
    }

    /// How long the loop may sleep: until the next connection asks to be called back, `most` at most.
    pub(super) fn wait(&self, most: Duration) -> Duration {
        // (`dirty`: a connection was closed as the server stops, or swept: what it has to say leaves now.)
        if self.unread || !self.again.is_empty() || !self.dirty.is_empty() {
            return Duration::ZERO;
        }
        match self.timers.peek() {
            Some(Reverse((at, _))) => at.saturating_duration_since(Instant::now()).min(most),
            None => most,
        }
    }

    /// Whether no connection is left.
    pub(super) fn idle(&self) -> bool {
        self.open == 0
    }

    fn send(&mut self, to: SocketAddr, size: usize) {
        // A full socket drops the datagram: QUIC sends again what was lost.
        let _ = self.socket.send_to(&self.out[..size], to);
        self.out.clear();
    }

    /// A feed of a connection was given something.
    pub(super) fn wake(&mut self, handle: usize) {
        self.touch(handle);
    }

    fn touch(&mut self, handle: usize) {
        if !self.dirty.contains(&handle) {
            self.dirty.push(handle);
        }
    }

    /// A turn of the event loop: the datagrams that arrived when `readable`,
    /// the connections whose time has come, then what each has to say.
    pub(super) fn turn(&mut self, readable: bool, req: &mut Request, service: &mut dyn Service) {
        let now = Instant::now();
        if readable || self.unread {
            self.receive(now);
        }
        // What was already waiting to be said comes before the timers: a connection closed a moment
        // ago would otherwise be forgotten, its time over, before its client is told.
        while let Some(handle) = self.dirty.pop() {
            self.drive(handle, now, req, service);
        }
        while let Some(Reverse((at, handle))) = self.timers.peek().copied() {
            if at > now {
                break;
            }
            self.timers.pop();
            let Some(Some(peer)) = self.peers.get_mut(handle) else { continue };
            // A time noted for this connection that still holds: it may have asked for another since.
            if peer.scheduled != Some(at) {
                continue;
            }
            peer.scheduled = None;
            match peer.timeout {
                Some(due) if due <= now => {
                    peer.quic.handle_timeout(now);
                    self.touch(handle);
                }
                Some(later) => {
                    peer.scheduled = Some(later);
                    self.timers.push(Reverse((later, handle)));
                }
                None => {}
            }
        }
        self.dirty.append(&mut self.again);
        while let Some(handle) = self.dirty.pop() {
            self.drive(handle, now, req, service);
        }
    }

    /// Reads every datagram that arrived, and gives each to its connection.
    fn receive(&mut self, now: Instant) {
        // The socket tells once that datagrams arrived: what is left for the next turn is remembered.
        self.unread = true;
        for _ in 0..BURST {
            let (n, from) = match self.socket.recv_from(&mut self.datagram) {
                Ok(got) => got,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.unread = false;
                    return;
                }
                // An error left by a datagram sent before: the next read tells what arrived.
                Err(_) => continue,
            };
            let data = bytes::BytesMut::from(&self.datagram[..n]);
            match self.endpoint.handle(now, from, None, None, data, &mut self.out) {
                Some(DatagramEvent::ConnectionEvent(handle, event)) => {
                    if let Some(Some(peer)) = self.peers.get_mut(handle.0) {
                        peer.quic.handle_event(event);
                        self.touch(handle.0);
                    }
                }
                Some(DatagramEvent::NewConnection(incoming)) => {
                    if self.stopping || self.open >= MAX_CONNECTIONS {
                        let refusal = self.endpoint.refuse(incoming, &mut self.out);
                        self.send(refusal.destination, refusal.size);
                        continue;
                    }
                    if self.open >= self.validate_above && !incoming.remote_address_validated() && incoming.may_retry() {
                        if let Ok(retry) = self.endpoint.retry(incoming, &mut self.out) {
                            self.send(retry.destination, retry.size);
                        }
                        self.out.clear();
                        continue;
                    }
                    match self.endpoint.accept(incoming, now, &mut self.out, None) {
                        Ok((handle, quic)) => {
                            if self.peers.len() <= handle.0 {
                                self.peers.resize_with(handle.0 + 1, || None);
                            }
                            self.peers[handle.0] =
                                Some(Box::new(Peer { quic, h3: h3::Connection::new(self.limits), timeout: None, scheduled: None }));
                            self.open += 1;
                            self.touch(handle.0);
                        }
                        Err(e) => {
                            if let Some(answer) = e.response {
                                self.send(answer.destination, answer.size);
                            }
                            self.out.clear();
                        }
                    }
                }
                Some(DatagramEvent::Response(answer)) => self.send(answer.destination, answer.size),
                None => {}
            }
        }
    }

    /// Lets a connection do all it can now: its events, its streams, its datagrams.
    fn drive(&mut self, handle: usize, now: Instant, req: &mut Request, service: &mut dyn Service) {
        let Some(Some(mut peer)) = self.peers.get_mut(handle).map(Option::take) else { return };
        let mut drained = false;
        let remote = peer.quic.remote_address();
        req.peer = Some(remote.ip());
        let handle_request = &mut |r: &Request, out: &mut Vec<u8>| {
            if r.refused != 0 {
                // Nothing written: the engine's own answer.
                service.refused(r, r.refused, out);
                return None;
            }
            service.handle(r, out);
            let tail = service.tail();
            if let Some(t) = &tail {
                super::adopt(t, handle | super::QUIC_KEY);
            }
            tail
        };
        // A few rounds: what a step does may give work to the one before.
        let mut progress = false;
        for _ in 0..16 {
            progress = false;
            while let Some(event) = peer.quic.poll() {
                progress = true;
                let (quic, h3) = (&mut peer.quic, &mut peer.h3);
                match event {
                    Event::Connected => h3.start(quic),
                    Event::Stream(StreamEvent::Opened { dir }) => h3.opened(quic, dir, req, &mut *handle_request),
                    Event::Stream(StreamEvent::Readable { id }) => h3.readable(quic, id, req, &mut *handle_request),
                    Event::Stream(StreamEvent::Writable { id }) => h3.writable(quic, id),
                    Event::Stream(StreamEvent::Finished { id }) => h3.finished(id),
                    Event::Stream(StreamEvent::Stopped { id, .. }) => h3.stopped(quic, id),
                    _ => {}
                }
            }
            peer.h3.feeds(&mut peer.quic);
            peer.h3.pump(&mut peer.quic, &mut *handle_request);
            while let Some(datagram) = peer.quic.poll_transmit(now, 1, &mut self.out) {
                progress = true;
                self.send(datagram.destination, datagram.size);
            }
            while let Some(event) = peer.quic.poll_endpoint_events() {
                progress = true;
                drained |= event.is_drained();
                if let Some(back) = self.endpoint.handle_event(ConnectionHandle(handle), event) {
                    peer.quic.handle_event(back);
                }
            }
            if !progress || drained {
                break;
            }
        }
        if drained {
            self.open -= 1;
            return;
        }
        if progress {
            // Not done: the next turn goes on, after the other connections had theirs.
            self.again.push(handle);
        }
        peer.timeout = peer.quic.poll_timeout();
        if let Some(at) = peer.timeout {
            // Noted once: a time that moves later is found again when the earlier one comes.
            if peer.scheduled.is_none_or(|noted| at < noted) {
                peer.scheduled = Some(at);
                self.timers.push(Reverse((at, handle)));
            }
        }
        self.peers[handle] = Some(peer);
    }

    /// Once a second: the requests that did not arrive in time are given up.
    pub(super) fn sweep(&mut self, now: Instant) {
        for handle in 0..self.peers.len() {
            if let Some(peer) = self.peers[handle].as_mut() {
                if peer.h3.open() > 0 {
                    peer.h3.tick(now);
                    peer.h3.expire(&mut peer.quic, now);
                    self.touch(handle);
                }
            }
        }
    }

    /// The server stops: every client is told, no new connection is taken.
    pub(super) fn shutdown(&mut self) {
        self.stopping = true;
        for handle in 0..self.peers.len() {
            if let Some(peer) = self.peers[handle].as_mut() {
                peer.h3.shutdown(&mut peer.quic);
                self.touch(handle);
            }
        }
    }
}
