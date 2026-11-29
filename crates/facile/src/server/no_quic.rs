//! What stands for [`super::quic`] in a build without the `http3` feature:
//! none of these types has a value, so nothing here ever runs.

use std::convert::Infallible;
use std::io;
use std::time::{Duration, Instant};

use mio::Registry;

use super::{tls, Config, Service};
use crate::http::Request;

pub(super) const TOKEN: mio::Token = mio::Token(usize::MAX - 2);

/// HTTP/3: not in a build without the `http3` feature.
#[derive(Clone)]
pub struct Http3(Infallible);

impl Http3 {
    pub fn new(_: &tls::Acceptor, _: &Config) -> Result<Http3, String> {
        Err(facile_core::util::tr(
            "this `facile` was built without HTTP/3: build it with `--features http3`, or leave `http3` out (HTTP/2 is served)",
            "ce `facile` a été compilé sans HTTP/3 : compilez-le avec `--features http3`, ou retirez `http3` (HTTP/2 est servi)",
        ))
    }
}

pub(super) fn socket(_: std::net::SocketAddr) -> io::Result<std::net::UdpSocket> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) struct Quic(Infallible);

impl Quic {
    pub(super) fn start(_: &Registry, _: &Config, _: Option<std::net::UdpSocket>) -> io::Result<Option<Quic>> {
        Ok(None)
    }

    pub(super) fn wait(&self, _: Duration) -> Duration {
        match self.0 {}
    }

    pub(super) fn idle(&self) -> bool {
        match self.0 {}
    }

    pub(super) fn turn(&mut self, _: bool, _: &mut Request, _: &mut dyn Service) {
        match self.0 {}
    }

    pub(super) fn sweep(&mut self, _: Instant) {
        match self.0 {}
    }

    pub(super) fn shutdown(&mut self) {
        match self.0 {}
    }

    pub(super) fn wake(&mut self, _: usize) {
        match self.0 {}
    }
}
