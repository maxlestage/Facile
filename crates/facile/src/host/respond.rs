//! Responses: what a handler returns becomes an HTTP response.
//!
//! - a text: `text/plain`;
//! - a view (`div(...)`) or a page (`page(...)`): HTML;
//! - a response made by `html`, `json`, `redirect`, `status`...: as it is;
//! - `Ok(x)` and `Some(x)`: `x`; `None`: 404; `Err(e)`: an error (see [`error_status`]);
//! - `()`: 204; any other value (records, lists, numbers): JSON.

use std::rc::Rc;

use facile_core::host;
use facile_core::json::to_json_text;
use facile_core::util::{self, error, field, int_arg, name_of, record_arg, text_arg, tr, variant_name};
use facile_core::view;
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Shape, Value};

use crate::http::{Body, HeaderText, Response};

thread_local! {
    static RESPONSE: Rc<Shape> = Rc::new(Shape::new(vec![Rc::from("status"), Rc::from("headers"), Rc::from("body")]));
    /// A response record, to recognize the others by their shape.
    static PROBE: Value = Value::Record(Rc::new(Record::with_shape(RESPONSE.with(|s| s.clone()), vec![Value::Unit, Value::Unit, Value::Unit])));
    /// `[["content-type", ...]]` for JSON, HTML and text: made once, shared by the responses.
    static TYPED: [Value; 3] = [JSON, HTML, TEXT].map(|t| Value::list(vec![Value::list(vec![Value::text("content-type"), Value::text(t)])]));
}

thread_local! {
    /// Whether cookies are `SameSite=Strict` unless they say otherwise
    /// (the strict shield), while a handler of such an application runs.
    static STRICT_COOKIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Set around the handlers of an application whose shield is strict.
pub fn strict_cookies(on: bool) {
    STRICT_COOKIES.with(|c| c.set(on));
}

/// Whether cookies are `SameSite=Strict` for the handler that runs.
pub fn cookies_are_strict() -> bool {
    STRICT_COOKIES.with(|c| c.get())
}

thread_local! {
    /// Whether the responses made from errors say so (the application has
    /// an `on_error` that sees every error): set for each request.
    static MARK_ERRORS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The header in which a response made from an error carries its message,
/// for `on_error(app fn(req status message))`. The server never sends it.
pub const ERROR_MARK: &str = "x-facile-error";

/// Says whether the responses made from errors are marked, for the
/// application whose request is answered on this thread.
pub fn mark_errors(on: bool) {
    MARK_ERRORS.with(|m| m.set(on));
}

fn marking() -> bool {
    MARK_ERRORS.with(|m| m.get())
}

/// `r` marked as made from an error with this message (on one line), when
/// the application asks for it.
pub fn mark(mut r: Response, message: &str) -> Response {
    if marking() && r.status >= 400 {
        let line: String = message.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        r.headers.push((HeaderText::Borrowed(ERROR_MARK), HeaderText::Owned(line)));
    }
    r
}

/// The message of an error value, as `on_error` gets it: a text as it is,
/// the name of a symbol, the `error` (or `message`) of a record.
pub fn error_message(e: &Value, status: u16) -> String {
    match e {
        Value::Text(t) => t.to_string(),
        Value::Symbol(s) => s.name().to_string(),
        Value::Record(r) => match r.get("error").or_else(|| r.get("message")) {
            Some(m) => m.display(),
            None => crate::http::reason(status).to_string(),
        },
        other => other.display(),
    }
}

/// A JSON error response record (`{"error": ...}` or the record given),
/// marked for `on_error`: what Facile answers by itself (a resource that
/// does not exist, a body that cannot be read).
pub fn error_value(status: u16, detail: &Value) -> Value {
    let body = match detail {
        Value::Record(_) => detail.clone(),
        other => util::record(vec![("error", Value::text(&other.display()))]),
    };
    let r = mark(Response::new(status, JSON, to_json_text(&body)), &error_message(&body, status));
    to_value(&r)
}

/// The error a response carries for `on_error`, taken out of it: its message.
pub fn take_mark(r: &mut Response) -> Option<String> {
    let i = r.headers.iter().position(|(k, _)| k == ERROR_MARK)?;
    Some(r.headers.remove(i).1.to_string())
}

pub fn is_response(r: &Record) -> bool {
    r.get("status").is_some() && r.get("headers").is_some() && r.get("body").is_some()
}

fn same_shape(r: &Record) -> bool {
    PROBE.with(|p| match p {
        Value::Record(pr) => std::ptr::eq(pr.keys().as_ptr(), r.keys().as_ptr()),
        _ => false,
    })
}

fn record_of(status: u16, headers: Value, body: Value) -> Value {
    let shape = RESPONSE.with(|s| s.clone());
    // Three fields stay inside the record: no list to make and free on the way.
    Value::Record(Rc::new(Record::taking(shape, &mut [Value::Int(status as i64), headers, body])))
}

/// A response record of its three fields.
pub fn response_record(status: u16, headers: Value, body: Value) -> Value {
    record_of(status, headers, body)
}

/// A response record.
pub fn response_value(status: u16, headers: Vec<(String, String)>, body: &str) -> Value {
    let hs = headers.into_iter().map(|(k, v)| Value::list(vec![Value::text(&k), Value::text(&v)])).collect();
    record_of(status, Value::list(hs), Value::text(body))
}

/// A JSON response (200) with one more header whose value is a number:
/// the rows of a REST list and their `X-Total-Count`.
pub fn json_with_header(v: &Value, name: &str, n: i64) -> Value {
    let headers = Value::list(vec![
        Value::list(vec![Value::text("content-type"), Value::text(JSON)]),
        Value::list(vec![Value::text(name), Value::text(&n.to_string())]),
    ]);
    record_of(200, headers, Value::Text(to_json_text(v).into()))
}

/// A response record of one of the three common types (0 JSON, 1 HTML, 2 text).
fn typed(status: u16, kind: usize, body: Value) -> Value {
    record_of(status, TYPED.with(|t| t[kind].clone()), body)
}

thread_local! {
    /// The static file being served through the middlewares of the application.
    static SERVED: std::cell::RefCell<Option<Rc<crate::statics::Asset>>> = const { std::cell::RefCell::new(None) };
    /// The answer of Facile itself (404, 405) being given through them.
    static GIVEN: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

/// The `file` of the response that stands for the static file being
/// served: no path of a real file holds a NUL.
const SERVED_FILE: &str = "\0facile-asset";

/// Says which static file the middlewares of the application are looking
/// at (`None` once they are done).
pub fn serving(asset: Option<Rc<crate::statics::Asset>>) {
    SERVED.with(|s| *s.borrow_mut() = asset);
}

/// Whether what the middlewares returned is still the static file they were given.
pub fn is_served_file(v: &Value) -> bool {
    matches!(field(v, "file"), Some(Value::Text(f)) if &**f == SERVED_FILE)
}

/// What ends the chain of middlewares around a static file: its response,
/// with its headers and without a copy of its content.
fn serve_asset(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    let Some(asset) = SERVED.with(|s| s.borrow().clone()) else { return Ok(Value::Unit) };
    let mut headers = vec![
        ("content-type".to_string(), asset.content_type.to_string()),
        ("etag".to_string(), asset.etag.clone()),
        ("cache-control".to_string(), asset.cache_control.to_string()),
        ("accept-ranges".to_string(), "bytes".to_string()),
    ];
    if let Some(date) = &asset.last_modified {
        headers.push(("last-modified".to_string(), date.to_string()));
    }
    if let Some(policy) = &asset.policy {
        headers.push((crate::csp::ADD.to_string(), policy.to_string()));
    }
    let r = response_value(200, headers, "");
    Ok(match &r {
        Value::Record(rec) => util::with_field(rec, "file", Value::text(SERVED_FILE)),
        _ => r,
    })
}

pub static SERVE_ASSET: Builtin = host!("serve_asset", "serve_asset(req)", 1, 1, serve_asset, "", "");

/// Says what Facile answers by itself to the request the middlewares of
/// the application are looking at (`None` once they are done).
pub fn giving(response: Option<Value>) {
    GIVEN.with(|g| *g.borrow_mut() = response);
}

/// What ends the chain of middlewares around a path without a route.
fn give(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(GIVEN.with(|g| g.borrow().clone()).unwrap_or(Value::Unit))
}

pub static GIVE: Builtin = host!("give", "give(req)", 1, 1, give, "", "");

/// What `next(req)` gives a middleware: the response of the rest of the
/// chain as a record `{status headers body}`. A response made from a file
/// (`send_file`, a static file) keeps its file: its content is sent as it
/// is, bytes that are not text included.
pub fn as_seen(v: &Value) -> Value {
    keep_file(v, to_value(&from_value(v)))
}

/// A response as the record middlewares see (`next(req)` returns it).
pub fn to_value(r: &Response) -> Value {
    // A text made by Rythme code is given back as it is, without a copy.
    let body = match &r.body {
        Body::Text(t) => Value::Text(t.clone()),
        // The content of a static file stays where it is.
        Body::Shared(_) => Value::text(""),
        b => Value::text(&String::from_utf8_lossy(b.as_slice())),
    };
    // Only the content type of JSON, HTML or text: the list made once.
    let common = match r.headers.as_slice() {
        [(k, v)] if k == "content-type" => [JSON, HTML, TEXT].iter().position(|t| v == t),
        _ => None,
    };
    let headers = match common {
        Some(i) => TYPED.with(|t| t[i].clone()),
        None => Value::list(r.headers.iter().map(|(k, v)| Value::list(vec![Value::text(k), Value::text(v)])).collect()),
    };
    record_of(r.status, headers, body)
}

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";
const TEXT: &str = "text/plain; charset=utf-8";

/// The status of an error value: `Err(:not_found)` is 404, `Err({status: 422 ...})`
/// is 422, `Err("message")` is 400.
pub fn error_status(e: &Value) -> u16 {
    match e {
        Value::Symbol(s) => symbol_status(&s.name()).unwrap_or(400),
        Value::Record(r) => match r.get("status") {
            Some(Value::Int(n)) if (100..600).contains(n) => *n as u16,
            _ => 400,
        },
        Value::Int(n) if (400..600).contains(n) => *n as u16,
        _ => 400,
    }
}

fn symbol_status(s: &str) -> Option<u16> {
    Some(match s {
        "bad_request" | "invalid" => 400,
        "unauthorized" => 401,
        "forbidden" => 403,
        "not_found" => 404,
        "method_not_allowed" => 405,
        "conflict" => 409,
        "gone" => 410,
        "unprocessable" | "validation" => 422,
        "too_many_requests" => 429,
        "error" | "internal" => 500,
        "unavailable" => 503,
        _ => return None,
    })
}

/// What a handler returned, as an HTTP response.
pub fn from_value(v: &Value) -> Response {
    match v {
        Value::Text(s) => Response {
            status: 200,
            headers: vec![(HeaderText::Borrowed("content-type"), HeaderText::Borrowed(TEXT))],
            body: Body::Text(s.clone()),
        },
        Value::Unit => Response::empty(204),
        Value::Record(r) if same_shape(r) || is_response(r) => {
            let (st, hs, b) = if same_shape(r) {
                let mut it = r.iter().map(|(_, v)| v);
                (it.next(), it.next(), it.next())
            } else {
                (r.get("status"), r.get("headers"), r.get("body"))
            };
            let status = match st {
                Some(Value::Int(n)) if (100..600).contains(n) => *n as u16,
                _ => 200,
            };
            let mut headers: Vec<(HeaderText, HeaderText)> = Vec::new();
            if let Some(Value::List(hs)) = hs {
                let common = TYPED.with(|t| {
                    t.iter().position(|x| matches!(x, Value::List(l) if std::ptr::eq(l.as_slice().as_ptr(), hs.as_slice().as_ptr()) && l.len() == hs.len()))
                });
                match common {
                    Some(i) => headers.push((HeaderText::Borrowed("content-type"), HeaderText::Borrowed([JSON, HTML, TEXT][i]))),
                    None => {
                        for h in hs.iter() {
                            if let Value::List(kv) = h {
                                if let (Some(k), Some(v)) = (kv.get(0), kv.get(1)) {
                                    let k = match k {
                                        Value::Text(t) => t.to_ascii_lowercase(),
                                        k => k.display().to_ascii_lowercase(),
                                    };
                                    let v = v.display();
                                    // A line break would start another header (response splitting).
                                    if k.is_empty() || crate::http::bad_in_name(&k) || crate::http::breaks_line(&v) {
                                        continue;
                                    }
                                    headers.push((HeaderText::Owned(k), HeaderText::Owned(v)));
                                }
                            }
                        }
                    }
                }
            }
            if !same_shape(r) {
                if let Some(Value::Text(path)) = r.get("file") {
                    return file_response(status, headers, path);
                }
                // A body made over time (`stream`, `sse.stream`).
                if let Some(spec @ Value::Record(_)) = r.get("stream") {
                    return Response { status, headers, body: Body::Stream(spec.clone()) };
                }
                // Bytes (`binary`), kept as Base64.
                if let Some(Value::Text(encoded)) = r.get("binary") {
                    let body = crate::orm::model::base64_bytes(encoded).map_or(Body::Empty, Body::Bytes);
                    return Response { status, headers, body };
                }
            }
            let body = match b {
                Some(Value::Text(s)) => Body::Text(s.clone()),
                // Bytes (`binary`), sent as they are.
                Some(Value::List(l)) => match super::request::bytes_of(&Value::List(l.clone())) {
                    Some(bytes) => Body::Bytes(bytes),
                    None => Body::Bytes(Value::List(l.clone()).display().into_bytes()),
                },
                Some(other) if !matches!(other, Value::Unit) => Body::Bytes(other.display().into_bytes()),
                _ => Body::Empty,
            };
            Response { status, headers, body }
        }
        Value::Record(r) if view::is_element(r) || (r.len() == 1 && r.get("raw").is_some()) => Response::new(200, HTML, view::render(v)),
        Value::List(l) if !l.is_empty() && l.iter().all(|x| matches!(x, Value::Record(r) if view::is_element(r))) => {
            Response::new(200, HTML, view::render(v))
        }
        Value::Variant(var) => match variant_name(v).as_deref() {
            Some("Ok") | Some("Some") => from_value(&var.fields[0]),
            Some("None") => error_response(404, "not found", "introuvable"),
            Some("Err") => {
                let e = &var.fields[0];
                let status = error_status(e);
                let body = match e {
                    Value::Record(_) => to_json_text(e),
                    Value::Symbol(s) => to_json_text(&util::record(vec![("error", Value::text(&s.name()))])),
                    other => to_json_text(&util::record(vec![("error", Value::text(&other.display()))])),
                };
                let r = Response::new(status, JSON, body);
                if marking() {
                    return mark(r, &error_message(e, status));
                }
                r
            }
            _ => Response::new(200, JSON, to_json_text(v)),
        },
        other => Response::new(200, JSON, to_json_text(other)),
    }
}

pub fn error_response(status: u16, en: &str, fr: &str) -> Response {
    let msg = tr(en, fr);
    let r = Response::new(status, JSON, to_json_text(&util::record(vec![("error", Value::text(&msg))])));
    mark(r, &msg)
}

fn file_response(status: u16, mut headers: Vec<(HeaderText, HeaderText)>, path: &str) -> Response {
    if path == SERVED_FILE {
        if let Some(asset) = SERVED.with(|s| s.borrow().clone()) {
            let body = match &asset.file {
                Some(file) => Body::File(file.clone()),
                None => Body::Shared(asset.body.clone()),
            };
            return Response { status, headers, body };
        }
    }
    // Read when the response is written: in pieces, for a large file.
    let Some(file) = crate::http::FileBody::of(&crate::runtime::resolve(path)) else {
        return error_response(404, "file not found", "fichier introuvable");
    };
    let mut add = |name: &'static str, value: String| {
        if !headers.iter().any(|(k, _)| k == name) {
            headers.push((HeaderText::Borrowed(name), HeaderText::Owned(value)));
        }
    };
    add("content-type", crate::http::content_type(path).to_string());
    add("etag", file.etag());
    if let Some(modified) = file.modified {
        add("last-modified", crate::http::http_date(modified));
    }
    add("accept-ranges", "bytes".to_string());
    Response { status, headers, body: Body::File(Rc::new(file)) }
}

fn html(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    let body = match &a[0] {
        Value::Text(s) => s.to_string(),
        v => view::render(v),
    };
    let status = match a.get(1) {
        Some(Value::Int(n)) => *n as u16,
        _ => 200,
    };
    Ok(typed(status, 1, Value::text(&body)))
}

fn json(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    let status = match a.get(1) {
        Some(Value::Int(n)) => *n as u16,
        _ => 200,
    };
    Ok(typed(status, 0, Value::Text(to_json_text(&a[0]).into())))
}

fn status(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let code = int_arg(a, 1, "status", span)?;
    if !(100..600).contains(&code) {
        return Err(error("status", tr("an HTTP status is between 100 and 599", "un statut HTTP est entre 100 et 599"), span));
    }
    let r = from_value(&a[0]);
    let mut v = keep_file(&a[0], to_value(&r));
    if let Value::Record(rec) = &v {
        v = util::with_field(rec, "status", Value::Int(code));
    }
    Ok(v)
}

fn redirect(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let url = text_arg(a, 0, "redirect", span)?;
    let code = match a.get(1) {
        Some(Value::Int(n)) if [301, 302, 303, 307, 308].contains(n) => *n as u16,
        Some(_) => {
            return Err(error(
                "redirect",
                tr("a redirection is 301, 302, 303, 307 or 308", "une redirection est 301, 302, 303, 307 ou 308"),
                span,
            ))
        }
        None => 303,
    };
    Ok(response_value(code, vec![("location".into(), url.to_string())], ""))
}

fn with_header(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 1, "with_header", span)?.to_ascii_lowercase();
    let value = a[2].display();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(error(
            "with_header",
            tr("a header name is letters, digits and `-`", "un nom d'en-tête s'écrit avec des lettres, des chiffres et `-`"),
            span,
        ));
    }
    if crate::http::breaks_line(&value) {
        return Err(error(
            "with_header",
            tr("a header value cannot hold a line break", "une valeur d'en-tête ne peut pas contenir de retour à la ligne"),
            span,
        ));
    }
    let mut r = from_value(&a[0]);
    if name == "set-cookie" {
        r.add_header(&name, value);
    } else {
        r.set_header(&name, value);
    }
    Ok(keep_file(&a[0], to_value(&r)))
}

/// A response record made from a file keeps its file, and one whose body
/// is bytes (`binary`) keeps them: neither is a text.
pub(crate) fn keep_file(from: &Value, to: Value) -> Value {
    let mut to = to;
    if let Some(inner) = inner_response(from) {
        for key in ["file", "binary", "stream", "body"] {
            let kept = match (key, inner.get(key)) {
                ("body", Some(b @ Value::List(_))) => Some(b),
                ("body", _) => None,
                (_, kept) => kept,
            };
            if let (Some(kept), Value::Record(r)) = (kept, &to) {
                to = util::with_field(r, key, kept.clone());
            }
        }
    }
    to
}

/// The response record inside what a handler returned (`Ok(response)`, `Some(response)`).
fn inner_response(v: &Value) -> Option<&Record> {
    match v {
        Value::Record(r) if is_response(r) => Some(r),
        Value::Variant(var) if matches!(variant_name(v).as_deref(), Some("Ok" | "Some")) => inner_response(var.fields.first()?),
        _ => None,
    }
}

/// `with_cookie(res "theme" "sombre" {max_age: 86400})`.
fn with_cookie(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 1, "with_cookie", span)?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(error(
            "with_cookie",
            tr("a cookie name is letters, digits, `_` and `-`", "un nom de cookie s'écrit avec des lettres, des chiffres, `_` et `-`"),
            span,
        ));
    }
    let value = a[2].display();
    let mut c = format!("{name}={}", cookie_encode(&value));
    let opts = match a.get(3) {
        Some(Value::Record(r)) => Some(r.clone()),
        _ => None,
    };
    let get = |k: &str| opts.as_ref().and_then(|o| o.get(k).cloned());
    let path = get("path").map(|p| p.display()).unwrap_or_else(|| "/".into());
    c.push_str(&format!("; Path={path}"));
    if let Some(Value::Int(age)) = get("max_age") {
        c.push_str(&format!("; Max-Age={age}"));
    }
    if !matches!(get("http_only"), Some(Value::Bool(false))) {
        c.push_str("; HttpOnly");
    }
    let same =
        get("same_site").map(|s| s.display()).unwrap_or_else(|| if STRICT_COOKIES.with(|c| c.get()) { "Strict" } else { "Lax" }.into());
    c.push_str(&format!("; SameSite={}", capitalize(&same)));
    let secure = match get("secure") {
        Some(Value::Bool(b)) => b,
        _ => crate::runtime::secure_cookies(),
    };
    if secure {
        c.push_str("; Secure");
    }
    let mut r = from_value(&a[0]);
    r.add_header("set-cookie", c);
    Ok(keep_file(&a[0], to_value(&r)))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn cookie_encode(v: &str) -> String {
    let mut out = String::new();
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()/:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn send_file(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let path = text_arg(a, 0, "send_file", span)?;
    // In a folder (`{root: ...}`), the path may come from the request: what
    // it must not reach is not an error of the application, but a file that is not there.
    let rooted = matches!(a.get(1), Some(Value::Record(o)) if o.get("root").is_some());
    if !rooted && path.split(['/', '\\']).any(|p| p == "..") {
        return Err(error("send_file", tr("a path with `..` is refused", "un chemin avec `..` est refusé"), span));
    }
    let mut headers = vec![("content-type".to_string(), crate::http::content_type(path).to_string())];
    let mut root = None;
    match a.get(1) {
        None => {}
        Some(Value::Record(o)) => {
            for (k, v) in o.iter() {
                match (&**k, v) {
                    ("root", Value::Text(folder)) if !folder.is_empty() => root = Some(folder.to_string()),
                    ("root", _) => {
                        return Err(error(
                            "send_file",
                            tr(
                                "`root` is the folder the path is looked for in, for a path that comes from the request: `send_file(req.params.path {root: \"uploads\"})`",
                                "`root` est le dossier où le chemin est cherché, pour un chemin qui vient de la requête : `send_file(req.params.path {root: \"uploads\"})`",
                            ),
                            span,
                        ))
                    }
                    ("download", Value::Text(name)) if file_name(name) => headers.push(("content-disposition".into(), attachment(name))),
                    ("download", Value::Bool(true)) => headers.push(("content-disposition".into(), "attachment".into())),
                    ("download", Value::Bool(false)) => {}
                    ("download", _) => {
                        return Err(error(
                            "send_file",
                            tr(
                                "`download` is the name the browser saves the file under, without `/` nor quotes: `{download: \"invoice.pdf\"}`",
                                "`download` est le nom sous lequel le navigateur enregistre le fichier, sans `/` ni guillemets : `{download: \"facture.pdf\"}`",
                            ),
                            span,
                        ))
                    }
                    _ => {
                        return Err(error(
                            "send_file",
                            tr(
                                "the options are `download` (`send_file(path {download: \"invoice.pdf\"})`) and `root` (`send_file(req.params.path {root: \"uploads\"})`)",
                                "les options sont `download` (`send_file(chemin {download: \"facture.pdf\"})`) et `root` (`send_file(req.params.path {root: \"uploads\"})`)",
                            ),
                            span,
                        ))
                    }
                }
            }
        }
        Some(_) => {
            return Err(error(
                "send_file",
                tr(
                    "the options are a record: `send_file(path {download: \"invoice.pdf\"})`",
                    "les options sont un enregistrement : `send_file(chemin {download: \"facture.pdf\"})`",
                ),
                span,
            ))
        }
    }
    let file = match root {
        None => path.to_string(),
        // As a served folder does: no way out of it, no hidden file.
        Some(folder) => match crate::statics::inside(&crate::runtime::resolve(&folder), path) {
            Some(file) => file.to_string_lossy().into_owned(),
            None => return Ok(to_value(&error_response(404, "file not found", "fichier introuvable"))),
        },
    };
    let mut r = response_value(200, headers, "");
    if let Value::Record(rec) = &r {
        r = util::with_field(rec, "file", Value::text(&file));
    }
    Ok(r)
}

/// Whether a name can be given to the browser for a download: no path, no
/// quote, nothing that would end the header.
fn file_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '"'))
}

/// `Content-Disposition` for a download: the name in ASCII for every
/// browser, and as UTF-8 (RFC 5987) when it has other letters.
fn attachment(name: &str) -> String {
    let ascii: String = name.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
    if name.is_ascii() {
        return format!("attachment; filename=\"{ascii}\"");
    }
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// `binary(bytes "image/png")`: a response whose body is bytes. They are
/// kept in its record as Base64 (the field `binary`), the way a `:binary`
/// field of a model keeps them: a middleware passes them on as they are.
fn binary(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let not_bytes = || {
        error(
            "binary",
            tr(
                "the body is bytes: a list of whole numbers from 0 to 255 (`binary(req.bytes())`, `binary([137 80 78 71] \"image/png\")`), a file of `req.multipart()`, or a Base64 text, as a `:binary` field holds them",
                "le corps est des octets : une liste de nombres entiers de 0 à 255 (`binary(req.bytes())`, `binary([137 80 78 71] \"image/png\")`), un fichier de `req.multipart()`, ou un texte en Base64, comme les garde un champ `:binary`",
            ),
            span,
        )
    };
    let encoded = match &a[0] {
        // A file of `req.multipart()`: its bytes, without a list of numbers on the way.
        Value::Record(r) if super::request::is_upload(r) => match super::request::upload_bytes(r) {
            Some(bytes) => Value::text(&crate::orm::model::base64(&bytes)),
            None => {
                return Err(error(
                    "binary",
                    tr(
                        "this file came with a request that is over: send it back in the handler that got it",
                        "ce fichier est venu avec une requête terminée : renvoyez-le dans le handler qui l'a reçu",
                    ),
                    span,
                ))
            }
        },
        v @ Value::List(_) => match super::request::bytes_of(v) {
            Some(bytes) => Value::text(&crate::orm::model::base64(&bytes)),
            None => return Err(not_bytes()),
        },
        Value::Text(t) if crate::orm::model::base64_bytes(t).is_some() => a[0].clone(),
        _ => return Err(not_bytes()),
    };
    let kind = match a.get(1) {
        None => "application/octet-stream",
        Some(Value::Text(t)) if !t.is_empty() && !crate::http::breaks_line(t) => t,
        Some(_) => {
            return Err(error(
                "binary",
                tr(
                    "the media type is a text: `binary(bytes \"image/png\")`",
                    "le type de média est un texte : `binary(octets \"image/png\")`",
                ),
                span,
            ))
        }
    };
    let headers = Value::list(vec![Value::list(vec![Value::text("content-type"), Value::text(kind)])]);
    Ok(match record_of(200, headers, Value::text("")) {
        Value::Record(r) => util::with_field(&r, "binary", encoded),
        r => r,
    })
}

fn no_content(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(response_value(204, Vec::new(), ""))
}

/// `problem(422 "le titre manque")`: a JSON error with a status.
fn problem(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let code = int_arg(a, 0, "problem", span)?;
    let detail = match a.get(1) {
        Some(Value::Record(r)) => Value::Record(r.clone()),
        Some(v) => util::record(vec![("error", Value::text(&v.display()))]),
        None => util::record(vec![("error", Value::text(crate::http::reason(code as u16)))]),
    };
    let status = code.clamp(100, 599) as u16;
    if marking() {
        return Ok(error_value(status, &detail));
    }
    Ok(response_value(status, vec![("content-type".into(), JSON.into())], &to_json_text(&detail)))
}

/// The record of headers of a response, for tests (`res.headers`).
pub fn header_of(v: &Value, name: &str) -> Option<String> {
    let Value::List(hs) = field(v, "headers")? else { return None };
    hs.iter().find_map(|h| match h {
        Value::List(kv) if kv.get(0).and_then(name_of).is_some_and(|k| k.eq_ignore_ascii_case(name)) => kv.get(1).map(|v| v.display()),
        _ => None,
    })
}

#[allow(dead_code)]
fn unused(a: &[Value], span: Span) -> Fallible<()> {
    record_arg(a, 0, "", span).map(|_| ())
}

pub static RESPOND: &[Builtin] =
    &[
        host!(
            "html",
            "html(content status)",
            1,
            2,
            html,
            "An HTML response, from a text or a view.",
            "Une réponse HTML, à partir d'un texte ou d'une vue."
        ),
        host!(
            "json",
            "json(value status)",
            1,
            2,
            json,
            "A JSON response: records are objects, lists arrays.",
            "Une réponse JSON : les enregistrements sont des objets, les listes des tableaux."
        ),
        host!(
            "status",
            "status(response code)",
            2,
            2,
            status,
            "The response with another status: `\"Not found\" |> status(404)`.",
            "La réponse avec un autre statut : `\"Introuvable\" |> status(404)`."
        ),
        host!(
            "redirect",
            "redirect(url code)",
            1,
            2,
            redirect,
            "A redirection: 303 See Other (after a form) unless given: 301 (moved for good), 302, 307 and 308 (the method and the body are kept).",
            "Une redirection : 303 See Other (après un formulaire) sauf si donné : 301 (déplacé pour de bon), 302, 307 et 308 (la méthode et le corps sont gardés)."
        ),
        host!(
            "with_header",
            "with_header(response name value)",
            3,
            3,
            with_header,
            "The response with a header.",
            "La réponse avec un en-tête."
        ),
        host!("with_cookie", "with_cookie(response name value options)", 3, 4, with_cookie,
        "The response with a cookie (HttpOnly, SameSite=Lax, Secure in production and over the server's own HTTPS). Options: `{max_age path same_site http_only secure}`; `{max_age: 0}` deletes it.",
        "La réponse avec un cookie (HttpOnly, SameSite=Lax, Secure en production et sur le HTTPS du serveur). Options : `{max_age path same_site http_only secure}` ; `{max_age: 0}` le supprime."),
        host!(
            "send_file",
            "send_file(path options)",
            1,
            2,
            send_file,
            "The content of a file, with its media type, its `ETag` and its `Last-Modified`: a large one is read from the disk in pieces as the client takes it, `Range` gets a part (206), `If-Modified-Since` a 304. `{download: \"invoice.pdf\"}` asks the browser to save it under that name. For a path that comes from the request, name the folder it must stay in: `send_file(req.params.path {root: \"uploads\"})` answers 404 to `..` and to hidden files (`.env`), as `assets` does.",
            "Le contenu d'un fichier, avec son type, son `ETag` et son `Last-Modified` : un gros fichier est lu sur le disque par morceaux à mesure que le client les prend, `Range` reçoit une partie (206), `If-Modified-Since` un 304. `{download: \"facture.pdf\"}` demande au navigateur de l'enregistrer sous ce nom. Pour un chemin qui vient de la requête, nommez le dossier où il doit rester : `send_file(req.params.path {root: \"uploads\"})` répond 404 à `..` et aux fichiers cachés (`.env`), comme `assets`."
        ),
        host!(
            "binary",
            "binary(bytes content_type)",
            1,
            2,
            binary,
            "A response whose body is bytes, sent as they are: a list of whole numbers from 0 to 255 (`binary(req.bytes() \"image/png\")`), a file of `req.multipart()` (`binary(file file.content_type)`), or the Base64 text a `:binary` field of a model holds (`binary(photo.image \"image/png\")`). `application/octet-stream` when the type is not given. For a file on the disk, `send_file` reads it in pieces.",
            "Une réponse dont le corps est des octets, envoyés tels quels : une liste de nombres entiers de 0 à 255 (`binary(req.bytes() \"image/png\")`), un fichier de `req.multipart()` (`binary(file file.content_type)`), ou le texte en Base64 que garde un champ `:binary` d'un modèle (`binary(photo.image \"image/png\")`). `application/octet-stream` quand le type n'est pas donné. Pour un fichier du disque, `send_file` le lit par morceaux."
        ),
        host!("no_content", "no_content()", 0, 0, no_content, "An empty response (204).", "Une réponse vide (204)."),
        host!(
            "problem",
            "problem(status detail)",
            1,
            2,
            problem,
            "A JSON error: `problem(422 \"the title is missing\")` gives `{\"error\": \"the title is missing\"}`.",
            "Une erreur JSON : `problem(422 \"le titre manque\")` donne `{\"error\": \"le titre manque\"}`."
        ),
    ];

#[cfg(test)]
mod tests {
    use super::*;

    /// What `to_value` made before it shared the body and the common headers.
    fn to_value_before(r: &Response) -> Value {
        let body = String::from_utf8_lossy(r.body.as_slice());
        let hs = r.headers.iter().map(|(k, v)| Value::list(vec![Value::text(k), Value::text(v)])).collect();
        record_of(r.status, Value::list(hs), Value::text(&body))
    }

    #[test]
    fn responses_seen_by_middlewares_as_before() {
        let text = |s: &str| Body::Text(s.into());
        let ct = |t: &'static str| (HeaderText::Borrowed("content-type"), HeaderText::Borrowed(t));
        let cases = [
            Response { status: 200, headers: vec![ct(JSON)], body: text("{\"a\":1}") },
            Response { status: 404, headers: vec![ct(HTML)], body: text("<p>é</p>") },
            Response { status: 201, headers: vec![ct(TEXT)], body: Body::Bytes(b"ok \xff".to_vec()) },
            Response { status: 200, headers: vec![ct("text/css")], body: Body::Static(b"a{}") },
            Response { status: 303, headers: vec![(HeaderText::Borrowed("location"), HeaderText::Borrowed("/"))], body: Body::Empty },
            Response {
                status: 200,
                headers: vec![ct(JSON), (HeaderText::Owned("set-cookie".into()), HeaderText::Owned("a=b; Path=/".into()))],
                body: text(""),
            },
            Response::empty(204),
        ];
        for r in &cases {
            let (now, before) = (to_value(r), to_value_before(r));
            assert!(now.equals(&before), "{} / {}", now.repr(), before.repr());
            let (a, b) = (from_value(&now), from_value(&before));
            assert_eq!((a.status, a.body.as_slice()), (b.status, b.body.as_slice()));
            assert_eq!(a.headers, b.headers);
        }
    }
}
