//! Facile: the full-stack web framework for the Rythme language.
//!
//! Applications are written in Rythme (`app.ry`); this crate is the server
//! that runs them: the engine ([`server`]), the functions Rythme code calls
//! ([`host`]), the middlewares of `mw` ([`natives`]), the ORM ([`orm`]).

pub mod admin;
pub mod assets;
pub mod auth;
pub mod csp;
pub mod guards;
pub mod host;
pub mod http;
pub mod idempotency;
pub mod kv;
pub mod migrations;
pub mod multipart;
pub mod natives;
pub mod openapi;
pub mod ops;
pub mod orm;
pub mod pwa;
pub mod review;
pub mod router;
pub mod runtime;
pub mod secure;
pub mod server;
pub mod session;
pub mod statics;
pub mod templates;
pub mod testing;

pub use facile_core;
pub use rythme;

/// The stack of each worker: Rythme functions may recurse deeply.
pub const STACK_SIZE: usize = 256 << 20;
