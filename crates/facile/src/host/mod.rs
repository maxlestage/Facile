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
pub mod ws;

use std::sync::OnceLock;

use rythme::builtins::Builtin;
use rythme::interp::Interp;
use rythme::symbol::Sym;
use rythme::value::Value;

/// The signature Facile gives Rythme's `update(x key default f)`: any text
/// but Rythme's own, which is how the checker tells its functions from an
/// embedder's.
const UPDATE_SIGNATURE: &str = "update(record key default function)";

/// A component of the browser defines `fn update(state message)`: the name
/// is Facile's convention. Rythme has a function `update` of its own (on
/// records and dicts), and its checker warns when a file hides one of its
/// functions (W003): every component got that warning. The checker lets a
/// file define again, without a word, a function that comes from the
/// program embedding Rythme; so `update` is declared here as one of
/// Facile's, with the same behaviour. Calling it does what it did; the
/// checker only checks the number of its arguments, no longer their kinds.
fn let_components_define_update(it: &mut Interp) {
    static UPDATE: OnceLock<Option<Builtin>> = OnceLock::new();
    let declared = UPDATE.get_or_init(|| {
        rythme::builtins::lookup("update").map(|b| Builtin {
            name: b.name,
            sig: UPDATE_SIGNATURE,
            min: b.min,
            max: b.max,
            cat: b.cat,
            en: b.en,
            fr: b.fr,
            example: b.example,
            func: b.func,
        })
    });
    if let Some(b) = declared {
        it.globals.insert(Sym::new(b.name), Value::Builtin(b));
    }
}

/// Defines every function of Facile in an interpreter (and so for its checker).
pub fn install(it: &mut Interp) {
    pure::install(it);
    let_components_define_update(it);
    facile_core::view::define(it);
    facile_core::util::define(it, app::APP);
    facile_core::util::define(it, ops::OPS);
    facile_core::util::define(it, admin::ADMIN);
    facile_core::util::define(it, respond::RESPOND);
    facile_core::util::define(it, session::SESSION);
    facile_core::util::define(it, session::BY_NAME);
    facile_core::util::define(it, request::BY_NAME);
    auth::install(it);
    facile_core::util::define(it, page::PAGE);
    facile_core::util::namespace(it, "mw", mw::MW);
    crate::orm::host::install(it);
    store::install(it);
    ws::install(it);
}
