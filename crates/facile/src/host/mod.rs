//! The functions Facile adds to Rythme.

pub mod admin;
pub mod app;
pub mod auth;
pub mod chain;
pub mod client;
pub mod mw;
pub mod ops;
pub mod page;
pub mod pure;
pub mod request;
pub mod respond;
pub mod session;
pub mod store;
pub mod stream;
pub mod template;
pub mod ws;

use rythme::interp::Interp;

/// Defines every function of Facile in an interpreter (and so for its checker).
pub fn install(it: &mut Interp) {
    pure::install(it);
    facile_core::view::define(it);
    facile_core::util::define(it, app::APP);
    facile_core::util::define(it, ops::OPS);
    facile_core::util::define(it, admin::ADMIN);
    facile_core::util::define(it, respond::RESPOND);
    facile_core::util::define(it, session::SESSION);
    facile_core::util::define(it, session::BY_NAME);
    facile_core::util::define(it, request::BY_NAME);
    facile_core::util::define(it, request::BODIES);
    auth::install(it);
    facile_core::util::define(it, page::PAGE);
    facile_core::util::define(it, template::TEMPLATE);
    facile_core::util::namespace(it, "mw", mw::MW);
    facile_core::util::define(it, mw::FUNCTIONS);
    crate::orm::host::install(it);
    store::install(it);
    ws::install(it);
    stream::install(it);
}
