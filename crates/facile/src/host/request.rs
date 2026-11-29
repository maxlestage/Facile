//! The request a handler receives: `{method path params query}`, and
//! functions to read the rest of it: `req.header("accept")`,
//! `req.cookie("theme")`, `req.body()`, `req.json()`, `req.form()`, `req.ip()`.
//!
//! The record holds only what its path and query decide; reading anything
//! else marks the response as one that cannot be given again from the cache.

use std::cell::Cell;
use std::rc::Rc;

use facile_core::host;
use facile_core::json::parse_json;
use facile_core::util::{self, error, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::symbol::Sym;
use rythme::value::{Record, Shape, Value};

use crate::http::{decode, IpSource, Request};

thread_local! {
    /// The request being answered, while its handler runs.
    static CURRENT: Cell<*const Request> = const { Cell::new(std::ptr::null()) };
    /// Where the application of this request reads the client's address.
    static IP_SOURCE: Cell<IpSource> = const { Cell::new(IpSource::Direct) };
    /// How many requests this thread started to answer: what was found for
    /// one request (its user) is never given to another.
    static SERIAL: Cell<u64> = const { Cell::new(0) };
    static SHAPE: Rc<Shape> = Rc::new(Shape::new(
        ["method", "path", "params", "query", "header", "cookie", "body", "json", "form", "ip", "session", "user"]
            .iter()
            .map(|k| Rc::from(*k))
            .collect(),
    ));
    static EMPTY: Value = Value::Record(Rc::new(Record::new()));
    static METHODS: Vec<(String, Value)> = ["get", "post", "put", "patch", "delete", "head", "options"]
        .iter()
        .map(|m| (m.to_ascii_uppercase(), Value::Symbol(Sym::new(m))))
        .collect();
}

/// Runs `f` with `req` as the current request, its client's address read from `ip`.
pub fn with_request<R>(req: &Request, ip: IpSource, f: impl FnOnce() -> R) -> R {
    let prev = CURRENT.with(|c| c.replace(req as *const Request));
    let prev_ip = IP_SOURCE.with(|c| c.replace(ip));
    SERIAL.with(|c| c.set(c.get().wrapping_add(1)));
    let out = f();
    CURRENT.with(|c| c.set(prev));
    IP_SOURCE.with(|c| c.set(prev_ip));
    out
}

/// Gives `g` the request being answered, and marks the response as one
/// that depends on more than its path and query.
pub(crate) fn current<R>(f: &str, span: Span, g: impl FnOnce(&Request) -> R) -> Fallible<R> {
    util::mark_impure();
    let p = CURRENT.with(|c| c.get());
    if p.is_null() {
        return Err(error(
            f,
            tr(
                "there is no request here: this works while a request is answered",
                "il n'y a pas de requête ici : cela marche pendant qu'une requête est traitée",
            ),
            span,
        ));
    }
    // SAFETY: `with_request` set the pointer to a request that lives until it returns,
    // and resets it before; handlers only run inside it, on this thread.
    Ok(g(unsafe { &*p }))
}

/// The number of the request being answered, on this thread.
pub(crate) fn serial() -> u64 {
    SERIAL.with(|c| c.get())
}

/// The address of the client of the request being answered, read where
/// the application says (`settings(app {client_ip: ...})`).
pub(crate) fn client_ip(f: &str, span: Span) -> Fallible<String> {
    let source = IP_SOURCE.with(|c| c.get());
    current(f, span, |r| r.client_ip(source))
}

/// The fields of `a=1&b=deux`, as `parse_query` reads them, each name and
/// value decoded straight into its own memory.
fn query_record(q: &str) -> Value {
    let mut r = Record::new();
    for p in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        let k = decode(k);
        if !k.is_empty() {
            r.set(Rc::from(&*k), Value::text(&decode(v)));
        }
    }
    Value::Record(Rc::new(r))
}

/// The request record given to the handler.
pub fn request_value(req: &Request, path: &str, params: Value) -> Value {
    let method = METHODS.with(|ms| {
        ms.iter()
            .find(|(m, _)| m == req.method())
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| Value::Symbol(Sym::new(&req.method().to_ascii_lowercase())))
    });
    let shape = SHAPE.with(|s| s.clone());
    let q = req.query();
    let query = if q.is_empty() { EMPTY.with(|e| e.clone()) } else { query_record(q) };
    let vals = vec![
        method,
        Value::text(path),
        params,
        query,
        Value::Builtin(&ACCESSORS[0]),
        Value::Builtin(&ACCESSORS[1]),
        Value::Builtin(&ACCESSORS[2]),
        Value::Builtin(&ACCESSORS[3]),
        Value::Builtin(&ACCESSORS[4]),
        Value::Builtin(&ACCESSORS[5]),
        Value::Builtin(&ACCESSORS[6]),
        Value::Builtin(&ACCESSORS[7]),
    ];
    Value::Record(Rc::new(Record::with_shape(shape, vals)))
}

fn header(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 0, "header", span)?;
    let v = current("header", span, |r| r.header(name).map(Value::text))?;
    Ok(it.option(v))
}

fn cookie(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 0, "cookie", span)?;
    let v = current("cookie", span, |r| r.cookie_text(name).map(|c| Value::text(&c)))?;
    Ok(it.option(v))
}

fn body(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    current("body", span, |r| Value::text(&String::from_utf8_lossy(&r.body)))
}

fn json(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let parsed = {
        let it: &Interp = it;
        current("json", span, |r| parse_json(it, &r.body))?
    };
    Ok(match parsed {
        Ok(v) => it.ok(v),
        Err(e) => it.err(Value::text(&tr(&format!("the body is not JSON: {e}"), &format!("le corps n'est pas du JSON : {e}")))),
    })
}

fn form(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    current("form", span, |r| query_record(&String::from_utf8_lossy(&r.body)))
}

fn ip(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let source = IP_SOURCE.with(|c| c.get());
    current("ip", span, |r| r.with_client_ip(source, Value::text))
}

fn ip_of(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    ip(it, &[], span)
}

fn body_of(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    body(it, &[], span)
}

fn cookie_of(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    cookie(it, &a[1..], span)
}

/// `req.ip()`, `req.body()` and `req.cookie(name)` are fields of the request
/// record. In Rythme `value.name()` is also `name(value)`: these functions
/// make that form true, and tell the checker of the language that the names
/// exist (it does not know the fields of the record a handler is given, and
/// warned of an unknown function, W005, at each `req.ip()`). The other
/// functions of the record have a function of their name already (`header`,
/// `form` and `json` make HTML and JSON; `session` and `user` are in
/// [`super::session::BY_NAME`]). Like the fields, they read the request
/// being answered, and mark its response as one that cannot be kept.
pub static BY_NAME: &[Builtin] = &[
    host!("ip", "ip(req)", 1, 1, ip_of, "`req.ip()`.", "`req.ip()`."),
    host!("body", "body(req)", 1, 1, body_of, "`req.body()`.", "`req.body()`."),
    host!("cookie", "cookie(req name)", 2, 2, cookie_of, "`req.cookie(name)`.", "`req.cookie(name)`."),
];

/// The functions in the request record, in the order of its shape.
pub static ACCESSORS: [Builtin; 8] = [
    host!(
        "header",
        "req.header(name)",
        1,
        1,
        header,
        "A header of the request: `Some(value)` or `None`. Names have no case.",
        "Un en-tête de la requête : `Some(valeur)` ou `None`. Les noms n'ont pas de casse."
    ),
    host!(
        "cookie",
        "req.cookie(name)",
        1,
        1,
        cookie,
        "A cookie of the request: `Some(value)` or `None`.",
        "Un cookie de la requête : `Some(valeur)` ou `None`."
    ),
    host!("body", "req.body()", 0, 0, body, "The body of the request, as text.", "Le corps de la requête, en texte."),
    host!(
        "json",
        "req.json()",
        0,
        0,
        json,
        "The body read as JSON: `Ok(value)` or `Err(message)`.",
        "Le corps lu comme du JSON : `Ok(valeur)` ou `Err(message)`."
    ),
    host!(
        "form",
        "req.form()",
        0,
        0,
        form,
        "The fields of a form sent by the browser, as a record.",
        "Les champs d'un formulaire envoyé par le navigateur, en enregistrement."
    ),
    host!(
        "ip",
        "req.ip()",
        0,
        0,
        ip,
        "The client's address: the connection's, or the one a proxy gives when `settings(app {client_ip: :heroku})` names it.",
        "L'adresse du client : celle de la connexion, ou celle que donne un proxy quand `settings(app {client_ip: :heroku})` le nomme."
    ),
    host!(
        "session",
        "req.session()",
        0,
        0,
        super::session::session,
        "The session of the visitor: the record written by `with_session`, or `{}`. Read from a signed cookie: a cookie that was changed, or has expired, is no session.",
        "La session du visiteur : l'enregistrement écrit par `with_session`, ou `{}`. Lue dans un cookie signé : un cookie modifié, ou expiré, n'est pas une session."
    ),
    host!(
        "user",
        "req.user()",
        0,
        0,
        super::session::user,
        "The user who is logged in: `Some({id email name admin two_factor created_at updated_at})`, or `None` for a visitor. Needs `auth.accounts(app)`.",
        "L'utilisateur connecté : `Some({id email name admin two_factor created_at updated_at})`, ou `None` pour un visiteur. Demande `auth.accounts(app)`."
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_records_as_before() {
        for q in ["", "a=1", "a=1&b=deux%20mots&c=x+y", "a=1&a=2&b", "&&=x&%3D=y&k=%e2%82%ac&=", "a&b=&c=%", "x=1&y=2&x=3&z"] {
            let mut before = Record::new();
            for (k, v) in crate::http::parse_query(q) {
                if !k.is_empty() {
                    before.set(Rc::from(k.as_str()), Value::text(&v));
                }
            }
            let Value::Record(now) = query_record(q) else { panic!() };
            let pairs = |r: &Record| r.iter().map(|(k, v)| (k.to_string(), v.display())).collect::<Vec<_>>();
            assert_eq!(pairs(&now), pairs(&before), "{q}");
        }
    }
}
