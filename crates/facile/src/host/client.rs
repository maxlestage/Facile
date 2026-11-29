//! Requests sent by the tests written in Rythme, under the name `client`:
//!
//! ```rythme
//! test "a task is created, then listed"
//!   created = client.post("/api/tasks" {json: {title: "Milk"}})
//!   assert_eq(created.status 201)
//!   assert_eq(len(client.get("/api/tasks").json) 1)
//! end
//! ```
//!
//! They exist under `facile test` only (see [`crate::testing`]): a request
//! goes straight to the application, through its middlewares and its
//! handlers, without a port; the cookies a response sets are sent back with
//! the next requests of the test.

use std::rc::Rc;

use facile_core::host;
use facile_core::json::{parse_json, to_json_text};
use facile_core::util::{self, error, field, name_of, record_arg, short, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Shape, Value};

use crate::auth::{users, PENDING_COOKIE, USER_COOKIE};
use crate::http::{bad_in_name, breaks_line};
use crate::testing::{parse_response_bytes, request_bytes, with_session, Session};

/// The options of a request.
const OPTIONS: [&str; 6] = ["json", "form", "body", "multipart", "headers", "query"];

/// The application a call names first, and where its other arguments start.
fn app_first(a: &[Value]) -> (Option<&Value>, usize) {
    match a.first() {
        Some(v @ Value::Record(r)) if r.get("facile").and_then(name_of).as_deref() == Some("app") => (Some(v), 1),
        _ => (None, 0),
    }
}

/// Runs `f` with the session of the test being run.
fn in_test<T>(name: &str, span: Span, f: impl FnOnce(&mut Session) -> Result<T, String>) -> Fallible<T> {
    match with_session(|session| session.running.then(|| f(session))) {
        Some(Some(Ok(v))) => Ok(v),
        Some(Some(Err(e))) => Err(error(name, e, span)),
        // No test is running, or a request of the test is being answered.
        Some(None) | None => Err(error(
            name,
            tr(
                "the functions of `client` send requests from a test (`test \"name\" ... end`, run by `facile test`): not from a handler, nor when a file is read",
                "les fonctions de `client` envoient des requêtes depuis un test (`test \"nom\" ... end`, lancé par `facile test`) : pas depuis un handler, ni à la lecture d'un fichier",
            ),
            span,
        )),
    }
}

/// Percent-encodes a name or a value of a query or of a form.
fn encode(value: &str, out: &mut String) {
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
}

/// `{q: "café" page: 2}` as `q=caf%C3%A9&page=2`; a list gives its name several times.
fn pairs(record: &Record) -> String {
    let mut out = String::new();
    let mut add = |k: &str, v: &Value| {
        if !out.is_empty() {
            out.push('&');
        }
        encode(k, &mut out);
        out.push('=');
        encode(&v.display(), &mut out);
    };
    for (k, v) in record.iter() {
        match v {
            Value::List(l) => l.iter().for_each(|x| add(k, x)),
            v => add(k, v),
        }
    }
    out
}

/// What a request of a test is made of.
struct Call {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// Reads `path` and `options` (`{json form body headers query}`) at `a[i]` and `a[i + 1]`.
fn call(name: &str, method: &str, a: &[Value], i: usize, span: Span) -> Fallible<Call> {
    let wrong = |en: String, fr: String| Err(error(name, tr(&en, &fr), span));
    let path = text_arg(a, i, name, span)?;
    if !path.starts_with('/') || path.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return wrong(
            format!("the path starts with `/` and has no space (`{name}(\"/tasks?done=true\")`; `{{query: {{q: \"two words\"}}}}` encodes a query), not `{path}`"),
            format!("le chemin commence par `/` et n'a pas d'espace (`{name}(\"/taches?fait=true\")` ; `{{query: {{q: \"deux mots\"}}}}` encode une requête), pas `{path}`"),
        );
    }
    let options = match a.get(i + 1) {
        None | Some(Value::Unit) => Record::new(),
        Some(_) => record_arg(a, i + 1, name, span)?.clone(),
    };
    if let Some((k, _)) = options.iter().find(|(k, _)| !OPTIONS.contains(&&***k)) {
        return wrong(
            format!("`{k}` is not one of its options: {{json: value}}, {{form: {{name: \"Ada\"}}}}, {{body: \"text\"}}, {{multipart: {{photo: {{filename: \"me.png\" body: bytes}}}}}}, {{headers: {{accept: \"text/html\"}}}}, {{query: {{page: 2}}}}"),
            format!("`{k}` n'est pas l'une de ses options : {{json: valeur}}, {{form: {{nom: \"Ada\"}}}}, {{body: \"texte\"}}, {{multipart: {{photo: {{filename: \"moi.png\" body: octets}}}}}}, {{headers: {{accept: \"text/html\"}}}}, {{query: {{page: 2}}}}"),
        );
    }
    if [options.get("json"), options.get("form"), options.get("body"), options.get("multipart")].iter().flatten().count() > 1 {
        return wrong(
            "a request has one body: `json`, `form`, `body` or `multipart`, not several".into(),
            "une requête a un seul corps : `json`, `form`, `body` ou `multipart`, pas plusieurs".into(),
        );
    }
    let mut target = path.to_string();
    match options.get("query") {
        None => {}
        Some(Value::Record(q)) => {
            if !q.is_empty() {
                target.push(if target.contains('?') { '&' } else { '?' });
                target.push_str(&pairs(q));
            }
        }
        Some(other) => {
            return wrong(
                format!("`query` is a record (`{{query: {{q: \"milk\" page: 2}}}}`), not {}", short(other)),
                format!("`query` est un enregistrement (`{{query: {{q: \"lait\" page: 2}}}}`), pas {}", short(other)),
            )
        }
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body = Vec::new();
    if let Some(v) = options.get("json") {
        body = to_json_text(v).into_bytes();
        headers.push(("content-type".into(), "application/json".into()));
    } else if let Some(v) = options.get("form") {
        let Value::Record(f) = v else {
            return wrong(
                format!("`form` is a record, the fields of the form (`{{form: {{email: \"ada@example.com\"}}}}`), not {}", short(v)),
                format!(
                    "`form` est un enregistrement, les champs du formulaire (`{{form: {{email: \"ada@example.com\"}}}}`), pas {}",
                    short(v)
                ),
            );
        };
        body = pairs(f).into_bytes();
        headers.push(("content-type".into(), "application/x-www-form-urlencoded".into()));
    } else if let Some(v) = options.get("multipart") {
        let (boundary, form) = multipart_body(name, v, span)?;
        body = form;
        headers.push(("content-type".into(), format!("multipart/form-data; boundary={boundary}")));
    } else if let Some(v) = options.get("body") {
        // Bytes (`[137 80 78 71]`, `file_bytes`) are sent as they are.
        body = crate::host::request::bytes_of(v).unwrap_or_else(|| v.display().into_bytes());
    }
    match options.get("headers") {
        None => {}
        Some(Value::Record(h)) => {
            for (k, v) in h.iter() {
                let value = v.display();
                if k.is_empty() || bad_in_name(k) || breaks_line(&value) {
                    return wrong(
                        format!("the header `{k}` cannot be sent: a name has no space nor `:`, a value stays on one line"),
                        format!("l'en-tête `{k}` ne peut pas être envoyé : un nom n'a ni espace ni `:`, une valeur tient sur une ligne"),
                    );
                }
                // The header written by hand replaces the one of `json` or `form`.
                headers.retain(|(name, _)| !name.eq_ignore_ascii_case(k));
                headers.push((k.to_string(), value));
            }
        }
        Some(other) => {
            return wrong(
                format!("`headers` is a record (`{{headers: {{accept: \"text/html\"}}}}`), not {}", short(other)),
                format!("`headers` est un enregistrement (`{{headers: {{accept: \"text/html\"}}}}`), pas {}", short(other)),
            )
        }
    }
    Ok(Call { method: method.to_string(), target, headers, body })
}

/// `{multipart: {title: "Hello" photo: {filename: "me.png" content_type: "image/png" body: bytes}}}`:
/// the body a browser sends for a form with files, and its boundary. A
/// field whose value is a record with a `filename` is a file; its `body` is
/// a text or bytes.
fn multipart_body(name: &str, v: &Value, span: Span) -> Fallible<(String, Vec<u8>)> {
    let wrong = |en: String, fr: String| Err(error(name, tr(&en, &fr), span));
    let Value::Record(form) = v else {
        return wrong(
            format!("`multipart` is a record of fields, files among them (`{{multipart: {{title: \"Hello\" photo: {{filename: \"me.png\" content_type: \"image/png\" body: bytes}}}}}}`), not {}", short(v)),
            format!("`multipart` est un enregistrement de champs, dont des fichiers (`{{multipart: {{titre: \"Bonjour\" photo: {{filename: \"moi.png\" content_type: \"image/png\" body: octets}}}}}}`), pas {}", short(v)),
        );
    };
    let content = |v: Option<&Value>| match v {
        None | Some(Value::Unit) => Vec::new(),
        Some(v) => crate::host::request::bytes_of(v).unwrap_or_else(|| v.display().into_bytes()),
    };
    // Each part: its name, its file name and media type when it is a file, its content.
    type Part = (String, Option<(String, String)>, Vec<u8>);
    let mut parts: Vec<Part> = Vec::new();
    for (k, v) in form.iter() {
        let one = |v: &Value| match v {
            Value::Record(file) if file.get("filename").is_some() => {
                let filename = file.get("filename").map(|f| f.display()).unwrap_or_default();
                let kind = match file.get("content_type") {
                    Some(t) => t.display(),
                    None => crate::http::content_type(&filename).to_string(),
                };
                (k.to_string(), Some((filename, kind)), content(file.get("body")))
            }
            v => (k.to_string(), None, content(Some(v))),
        };
        match v {
            // A list: the field several times (`<input type="file" multiple>`).
            Value::List(l) if crate::host::request::bytes_of(v).is_none() => l.iter().for_each(|x| parts.push(one(x))),
            v => parts.push(one(v)),
        }
    }
    // A boundary that no content holds.
    let mut n = 0u32;
    let boundary = loop {
        let b = format!("facile-test-boundary-{n:08x}");
        let needle = format!("--{b}");
        if !parts.iter().any(|(_, _, c)| c.windows(needle.len()).any(|w| w == needle.as_bytes())) {
            break b;
        }
        n += 1;
    };
    let borrowed: Vec<crate::multipart::Written<'_>> =
        parts.iter().map(|(k, f, c)| (k.as_str(), f.as_ref().map(|(a, b)| (a.as_str(), b.as_str())), c.as_slice())).collect();
    Ok((boundary.clone(), crate::multipart::write(&boundary, &borrowed)))
}

/// A cookie a response sets: its name, and its value, or `None` when the
/// response removes it (`Max-Age=0`, or a date of the past).
fn set_cookie(line: &str) -> Option<(String, Option<String>)> {
    let mut parts = line.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let (name, value) = (name.trim(), value.trim());
    if name.is_empty() {
        return None;
    }
    let removed = parts.any(|p| {
        let p = p.trim().to_ascii_lowercase();
        p == "max-age=0" || p.strip_prefix("max-age=").is_some_and(|n| n.starts_with('-')) || p.starts_with("expires=thu, 01 jan 1970")
    });
    Some((name.to_string(), (!removed).then(|| value.to_string())))
}

/// Sends a request, keeps the cookies of its response, and gives the
/// response as a record: `{status headers body json}`.
fn send(it: &mut Interp, name: &str, app: Option<&Value>, call: Call, span: Span) -> Fallible<Value> {
    let (status, headers, body) = in_test(name, span, |session| {
        let mut headers: Vec<(&str, &str)> = call.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let cookies = session.jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        if !cookies.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cookie")) {
            headers.push(("cookie", &cookies));
        }
        let mut req = request_bytes(&call.method, &call.target, &headers, &call.body);
        // As a browser on the machine of the server.
        req.peer = Some(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        let out = session.send(it, app, &req)?;
        let (status, headers, body) = parse_response_bytes(&out);
        let answer = (status, headers, body.to_vec());
        for (k, v) in &answer.1 {
            if k == "set-cookie" {
                if let Some((name, value)) = set_cookie(v) {
                    session.jar.retain(|(n, _)| *n != name);
                    if let Some(value) = value {
                        session.jar.push((name, value));
                    }
                }
            }
        }
        Ok(answer)
    })?;
    let json = match headers.iter().find(|(k, _)| k == "content-type") {
        Some((_, kind)) if kind.contains("json") => parse_json(it, &body).unwrap_or_else(|_| it.none()),
        _ => it.none(),
    };
    // The body as text; bytes that are not UTF-8 are kept for `res.bytes()`.
    let text = match std::str::from_utf8(&body) {
        Ok(t) => Value::text(t),
        Err(_) => {
            let t = Value::text(&String::from_utf8_lossy(&body));
            if let Value::Text(shown) = &t {
                RAW.with(|r| {
                    let mut r = r.borrow_mut();
                    if r.len() >= KEPT_ANSWERS {
                        r.remove(0);
                    }
                    r.push((shown.clone(), body));
                });
            }
            t
        }
    };
    // A header sent several times: its values, separated by commas.
    let mut all = Record::new();
    for (k, v) in &headers {
        let value = match all.get(k) {
            Some(Value::Text(before)) => format!("{before}, {v}"),
            _ => v.clone(),
        };
        all.set(Rc::from(k.as_str()), Value::text(&value));
    }
    let vals = [Value::Int(i64::from(status)), Value::Record(Rc::new(all)), text, json];
    Ok(Value::Record(Rc::new(util::shaped(ANSWER.with(|s| s.clone()), vals))))
}

thread_local! {
    /// The shape of the responses `client` gives: `res.bytes()` knows them by it.
    static ANSWER: Rc<Shape> = Rc::new(Shape::new(["status", "headers", "body", "json"].iter().map(|k| Rc::from(*k)).collect()));
    /// The bodies that are not text, of the last responses: their text, and their bytes.
    static RAW: std::cell::RefCell<Vec<(rythme::value::Text, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// How many bodies that are not text are kept for `res.bytes()`.
const KEPT_ANSWERS: usize = 32;

/// Whether a value is a response that `client` gave.
pub fn is_answer(v: &Value) -> bool {
    matches!(v, Value::Record(r) if ANSWER.with(|s| Rc::ptr_eq(s, r.shape())))
}

/// `res.bytes()`: the body of a response of `client`, as it came.
pub fn bytes_of_answer(v: &Value, _span: Span) -> Fallible<Value> {
    let Some(Value::Text(body)) = field(v, "body") else { return Ok(Value::list(Vec::new())) };
    let raw = RAW.with(|r| r.borrow().iter().find(|(t, _)| t.as_ptr() == body.as_ptr()).map(|(_, b)| crate::host::request::byte_list(b)));
    Ok(raw.unwrap_or_else(|| crate::host::request::byte_list(body.as_bytes())))
}

fn with_method(it: &mut Interp, name: &str, method: &str, a: &[Value], span: Span) -> Fallible<Value> {
    let (app, i) = app_first(a);
    let call = call(name, method, a, i, span)?;
    send(it, name, app, call, span)
}

fn get(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    with_method(it, "client.get", "GET", a, span)
}

fn post(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    with_method(it, "client.post", "POST", a, span)
}

fn put(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    with_method(it, "client.put", "PUT", a, span)
}

fn patch(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    with_method(it, "client.patch", "PATCH", a, span)
}

fn delete(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    with_method(it, "client.delete", "DELETE", a, span)
}

/// `client.request(:options "/tasks")`: any method.
fn any(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = "client.request";
    let (app, i) = app_first(a);
    let method = util::name_arg(a, i, name, span)?.to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(error(
            name,
            tr(
                "the method comes first: `client.request(:head \"/\")`, `client.request(:options \"/tasks\")`",
                "la méthode vient en premier : `client.request(:head \"/\")`, `client.request(:options \"/taches\")`",
            ),
            span,
        ));
    }
    let call = call(name, &method, a, i + 1, span)?;
    send(it, name, app, call, span)
}

/// `client.login({email: "ada@example.com"})`: the user is logged in for the
/// next requests of the test, without going through the login page.
fn login(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = "client.login";
    let (app, i) = app_first(a);
    let given = match a.get(i) {
        // An address alone.
        Some(Value::Text(email)) => util::record(vec![("email", Value::text(email))]),
        Some(Value::Record(_)) => a[i].clone(),
        _ => {
            return Err(error(
                name,
                tr(
                    "give the user to log in: `client.login({email: \"ada@example.com\"})` (made if it does not exist; `admin: true` for an administrator), or a user that `auth.create_user` made",
                    "donnez l'utilisateur à connecter : `client.login({email: \"ada@example.com\"})` (créé s'il n'existe pas ; `admin: true` pour un administrateur), ou un utilisateur fait par `auth.create_user`",
                ),
                span,
            ))
        }
    };
    let text = |k: &str| field(&given, k).map(|v| v.display()).filter(|v| !v.is_empty());
    let Some(email) = text("email") else {
        return Err(error(
            name,
            tr(
                "a user has an `email`: `client.login({email: \"ada@example.com\"})`",
                "un utilisateur a un `email` : `client.login({email: \"ada@example.com\"})`",
            ),
            span,
        ));
    };
    let admin = matches!(field(&given, "admin"), Some(Value::Bool(true)));
    let user = in_test(name, span, |session| {
        session.select(it, app)?;
        let state = crate::auth::state()?;
        let user = match users::find_by_email(&email)? {
            Some(user) => user,
            None => {
                let name = text("name").unwrap_or_else(|| email.split('@').next().unwrap_or("user").to_string());
                let password = text("password").unwrap_or_else(|| "a password of the tests".to_string());
                crate::auth::create_user(&email, &name, &password, admin)
                    .map_err(|errors| errors.into_iter().map(|(f, m)| format!("{f}: {m}")).collect::<Vec<_>>().join(", "))?
            }
        };
        if admin && !user.admin {
            users::set_admin(user.id, true)?;
        }
        let user = users::find(user.id)?.unwrap_or(user);
        session.jar.retain(|(n, _)| n != USER_COOKIE && n != PENDING_COOKIE);
        session.jar.push((USER_COOKIE.to_string(), state.session_token(&user)?));
        Ok(user)
    })?;
    Ok(users::value(&user))
}

/// `client.logout()`: the next requests come from a visitor, with the other
/// cookies kept. A login kept on the server (`{session: {store: :kv}}`) is
/// deleted from the store, as the page of logout does.
fn logout(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    in_test("client.logout", span, |session| {
        let token = session.jar.iter().find(|(n, _)| n == USER_COOKIE).map(|(_, v)| v.clone());
        if let Some(token) = token {
            // The project's application, when it has accounts: a login to another one is only forgotten.
            if session.select(it, None).is_ok() {
                if let Ok(state) = crate::auth::state() {
                    state.end_login(&token)?;
                }
            }
        }
        session.jar.retain(|(n, _)| n != USER_COOKIE && n != PENDING_COOKIE);
        Ok(Value::Unit)
    })
}

/// `client.forget()`: no cookie is left, as for a new visitor.
fn forget(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    in_test("client.forget", span, |session| {
        session.jar.clear();
        Ok(Value::Unit)
    })
}

/// `client.cookies()`: the cookies kept, by name.
fn cookies(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    in_test("client.cookies", span, |session| {
        let mut all = Record::new();
        for (k, v) in &session.jar {
            all.set(Rc::from(k.as_str()), Value::text(v));
        }
        Ok(Value::Record(Rc::new(all)))
    })
}

pub static CLIENT: &[Builtin] = &[
    host!("get", "client.get(path options)", 1, 3, get,
        "In a test (`facile test`): sends `GET path` to the application of the project, without a port, and gives the response, `{status headers body json}` (`json` is the body read as JSON, or `None`). Options: `{headers: {accept: \"text/html\"} query: {page: 2}}`. `client.get(app path options)` asks an application built in the test. The cookies a response sets are sent back by the next requests of the test; redirections are not followed.",
        "Dans un test (`facile test`) : envoie `GET chemin` à l'application du projet, sans port, et donne la réponse, `{status headers body json}` (`json` est le corps lu comme du JSON, ou `None`). Options : `{headers: {accept: \"text/html\"} query: {page: 2}}`. `client.get(app chemin options)` interroge une application construite dans le test. Les cookies qu'une réponse pose sont renvoyés par les requêtes suivantes du test ; les redirections ne sont pas suivies."),
    host!("post", "client.post(path options)", 1, 3, post,
        "Sends `POST path`, with one body: `{json: {title: \"Milk\"}}`, `{form: {email: \"ada@example.com\"}}`, `{body: \"text\"}` (or bytes, `{body: [137 80 78 71]}`) or a form with files, `{multipart: {title: \"Hello\" photo: {filename: \"me.png\" content_type: \"image/png\" body: bytes}}}`; also `headers` and `query`. Gives `{status headers body json}`; `res.bytes()` is its body as it came. With an application first, asks that one.",
        "Envoie `POST chemin`, avec un corps : `{json: {titre: \"Lait\"}}`, `{form: {email: \"ada@example.com\"}}`, `{body: \"texte\"}` (ou des octets, `{body: [137 80 78 71]}`) ou un formulaire avec des fichiers, `{multipart: {titre: \"Bonjour\" photo: {filename: \"moi.png\" content_type: \"image/png\" body: octets}}}` ; aussi `headers` et `query`. Donne `{status headers body json}` ; `res.bytes()` est son corps tel qu'il est arrivé. Avec une application en premier, interroge celle-là."),
    host!("put", "client.put(path options)", 1, 3, put,
        "Sends `PUT path`, like `client.post`.",
        "Envoie `PUT chemin`, comme `client.post`."),
    host!("patch", "client.patch(path options)", 1, 3, patch,
        "Sends `PATCH path`, like `client.post`.",
        "Envoie `PATCH chemin`, comme `client.post`."),
    host!("delete", "client.delete(path options)", 1, 3, delete,
        "Sends `DELETE path`, like `client.post`.",
        "Envoie `DELETE chemin`, comme `client.post`."),
    host!("request", "client.request(method path options)", 2, 4, any,
        "Sends a request of any method: `client.request(:head \"/\")`, `client.request(:options \"/api/tasks\")`.",
        "Envoie une requête de n'importe quelle méthode : `client.request(:head \"/\")`, `client.request(:options \"/api/taches\")`."),
    host!("login", "client.login(user)", 1, 2, login,
        "Logs a user in for the next requests of the test, without the login page: `client.login({email: \"ada@example.com\"})` makes the user when it does not exist (`name`, `password`, and `admin: true` for an administrator), and gives it. Needs `auth.accounts`. With an application first, logs in to that one.",
        "Connecte un utilisateur pour les requêtes suivantes du test, sans passer par la page de connexion : `client.login({email: \"ada@example.com\"})` crée l'utilisateur s'il n'existe pas (`name`, `password`, et `admin: true` pour un administrateur), et le donne. Demande `auth.accounts`. Avec une application en premier, connecte à celle-là."),
    host!("logout", "client.logout()", 0, 0, logout,
        "Logs out: the next requests of the test come from a visitor. The other cookies are kept. A login kept on the server (`settings(app {session: {store: :kv}})`) is deleted from the store, as the page of logout does.",
        "Déconnecte : les requêtes suivantes du test viennent d'un visiteur. Les autres cookies sont gardés. Une connexion gardée sur le serveur (`settings(app {session: {store: :kv}})`) est supprimée du stockage, comme le fait la page de déconnexion."),
    host!("forget", "client.forget()", 0, 0, forget,
        "Forgets every cookie: the next request comes from a new visitor.",
        "Oublie tous les cookies : la requête suivante vient d'un nouveau visiteur."),
    host!("cookies", "client.cookies()", 0, 0, cookies,
        "The cookies the responses of this test have set, by name: `client.cookies().facile_session`.",
        "Les cookies que les réponses de ce test ont posés, par nom : `client.cookies().facile_session`."),
];

/// Defines `client` in an interpreter that runs tests.
pub fn install(it: &mut Interp) {
    util::namespace(it, "client", CLIENT);
}
