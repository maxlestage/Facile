//! Sessions in Rythme: `req.session()` reads the record kept in the
//! session cookie, `with_session(response record)` writes it,
//! `clear_session(response)` ends it. See [`crate::session`].

use std::rc::Rc;

use facile_core::host;
use facile_core::json::{parse_json, to_json_text};
use facile_core::util::{self, error, field, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Value};

use super::respond::{from_value, to_value};

thread_local! {
    static EMPTY: Value = Value::Record(Rc::new(Record::new()));
}

/// `req.session()`: the record of the session, or `{}`.
pub(super) fn session(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    // Reading the request marks the response as one that cannot be kept.
    let json = super::request::current("session", span, crate::session::read)?.map_err(|e| error("session", e, span))?;
    let record = json.and_then(|j| parse_json(it, j.as_bytes()).ok()).filter(|v| matches!(v, Value::Record(_)));
    Ok(record.unwrap_or_else(|| EMPTY.with(|e| e.clone())))
}

/// `req.user()`: the user who is logged in, or `None`.
pub(super) fn user(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let found = crate::auth::current_user("user", span)?;
    Ok(crate::auth::users::option(it, found.as_ref()))
}

/// A response made from a file keeps its file.
fn keep_file(from: &Value, to: Value) -> Value {
    match (field(from, "file"), &to) {
        (Some(f), Value::Record(r)) => util::with_field(r, "file", f.clone()),
        _ => to,
    }
}

fn with_cookie_line(response: &Value, line: String) -> Value {
    let mut r = from_value(response);
    r.add_header("set-cookie", line);
    keep_file(response, to_value(&r))
}

/// `with_session(res {cart: [1 2]})`.
fn with_session(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    // The cookie holds when it ends: never the same response twice.
    util::mark_impure();
    let Value::Record(_) = &a[1] else {
        return Err(error(
            "with_session",
            tr(
                &format!("the session is a record (`with_session(response {{cart: [1 2]}})`), not {}", util::short(&a[1])),
                &format!("la session est un enregistrement (`with_session(reponse {{panier: [1 2]}})`), pas {}", util::short(&a[1])),
            ),
            span,
        ));
    };
    let line = crate::session::write(&to_json_text(&a[1])).map_err(|e| error("with_session", e, span))?;
    Ok(with_cookie_line(&a[0], line))
}

fn clear_session(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    util::mark_impure();
    Ok(with_cookie_line(&a[0], crate::session::clear()))
}

/// `req.session()` and `req.user()` are fields of the request record. In
/// Rythme `value.name()` is also `name(value)`: these two functions make
/// that form true, and tell the checker of the language that the names
/// exist (it does not know the fields of the record a handler is given).
pub static BY_NAME: &[Builtin] = &[
    host!("session", "session(req)", 1, 1, session, "`req.session()`.", "`req.session()`."),
    host!("user", "user(req)", 1, 1, user, "`req.user()`.", "`req.user()`."),
];

pub static SESSION: &[Builtin] = &[
    host!("with_session", "with_session(response session)", 2, 2, with_session,
        "The response with the session written in its cookie: a record, read again by `req.session()` at the next requests. The cookie is signed with `APP_KEY` (the visitor can read it, not change it), `HttpOnly`, `SameSite=Lax`, `Secure` in production, and lasts 30 days (`settings(app {session_ttl: seconds})`).",
        "La réponse avec la session écrite dans son cookie : un enregistrement, relu par `req.session()` aux requêtes suivantes. Le cookie est signé avec `APP_KEY` (le visiteur peut le lire, pas le changer), `HttpOnly`, `SameSite=Lax`, `Secure` en production, et dure 30 jours (`settings(app {session_ttl: secondes})`)."),
    host!("clear_session", "clear_session(response)", 1, 1, clear_session,
        "The response that ends the session: its cookie is deleted.",
        "La réponse qui met fin à la session : son cookie est supprimé."),
];
