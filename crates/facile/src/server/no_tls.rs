//! What stands for [`super::tls`] in a build without the `tls` feature: a
//! server that cannot be given a certificate. None of these types has a
//! value, so nothing here ever runs.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mio::net::TcpStream;
use mio::Poll;
use slab::Slab;

use super::{Config, Conn, Service};
use crate::http::Request;

/// A certificate: none can be read without the `tls` feature.
#[derive(Clone)]
pub struct Acceptor(Infallible);

impl Acceptor {
    pub(super) fn session(&self) -> Option<Box<Session>> {
        match self.0 {}
    }
}

/// A server cannot be given a certificate without the `tls` feature.
pub fn setup(_: &mut Config, _: &Path, _: &Path, _: bool, _: bool, _: Option<u16>, _: Option<PathBuf>) -> Result<(), String> {
    Err(facile_core::util::tr(
        "this `facile` was built without TLS: build it with the `tls` feature to serve HTTPS, or put a proxy in front of it",
        "ce `facile` a été compilé sans TLS : compilez-le avec la fonctionnalité `tls` pour servir en HTTPS, ou placez un proxy devant lui",
    ))
}

pub(super) struct Session {
    never: Infallible,
    pub(super) unread: bool,
}

impl Session {
    pub(super) fn h2(&self) -> bool {
        match self.never {}
    }

    pub(super) fn wants_write(&self) -> bool {
        match self.never {}
    }

    pub(super) fn patience(&self) -> Option<Duration> {
        match self.never {}
    }

    pub(super) fn busy(&self, _: Instant) -> bool {
        match self.never {}
    }

    pub(super) fn recv(&mut self, _: &mut TcpStream, _: &mut [u8]) -> io::Result<usize> {
        match self.never {}
    }

    pub(super) fn flush(&mut self, _: &mut TcpStream, _: &[u8], _: &mut usize) -> io::Result<bool> {
        match self.never {}
    }

    pub(super) fn close(&mut self, _: &mut TcpStream) {
        match self.never {}
    }
}

pub(super) fn http2(_: &mut Conn, _: &Config, _: &mut Request, _: &mut dyn Service) -> bool {
    false
}

pub(super) fn sweep(_: &Poll, _: &mut Slab<Conn>, _: Instant) {}

pub(super) fn tick(_: &mut Slab<Conn>, _: Instant) {}

pub(super) fn farewell(_: &mut Conn) {}

pub(super) fn linger(_: &mut Conn) -> bool {
    false
}

pub(super) fn shutdown(_: &mut Slab<Conn>) {}

pub(super) fn reloaded(_: &Acceptor) {}

/// The plain port of a server that speaks HTTPS: there is none without the `tls` feature.
#[derive(Clone)]
pub struct Redirect {
    pub addr: SocketAddr,
    never: Infallible,
}

impl Service for Redirect {
    fn handle(&mut self, _: &Request, _: &mut Vec<u8>) {
        match self.never {}
    }
}
