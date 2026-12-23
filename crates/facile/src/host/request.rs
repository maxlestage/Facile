//! The request a handler receives: `{method path params query}`, and
//! functions to read the rest of it: `req.header("accept")`,
//! `req.cookie("theme")`, `req.body()`, `req.json()`, `req.form()`, `req.ip()`,
//! `req.bytes()` (the body as it is) and `req.multipart()` (a form with files).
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
use crate::multipart::{self, Limits, Problem};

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
    if crate::runtime::over_time() {
        return Err(error(f, crate::runtime::over_time_message(), span));
    }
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
    current("form", span, |r| match r.header("content-type").and_then(multipart::boundary) {
        // A form with files: its fields that are not files.
        Some(boundary) => {
            let mut fields = Record::new();
            for p in multipart::parse(&r.body, boundary, &Limits::default()).unwrap_or_default() {
                if p.filename.is_none() {
                    fields.set(Rc::from(p.name.as_str()), Value::text(&String::from_utf8_lossy(&r.body[p.start..p.end])));
                }
            }
            Value::Record(Rc::new(fields))
        }
        None => query_record(&String::from_utf8_lossy(&r.body)),
    })
}

/// Bytes as Rythme holds them: a list of whole numbers from 0 to 255.
pub fn byte_list(bytes: &[u8]) -> Value {
    Value::list(bytes.iter().map(|b| Value::Int(i64::from(*b))).collect())
}

/// The bytes of a list of whole numbers from 0 to 255.
pub fn bytes_of(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::List(l) => l
            .iter()
            .map(|x| match x {
                Value::Int(n) if (0..=255).contains(n) => Some(*n as u8),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// Whether a record is a request: the one a handler was given, or the one
/// a middleware made from it (`{..req user: u}`).
fn is_request(r: &Record) -> bool {
    SHAPE.with(|s| Rc::ptr_eq(s, r.shape()))
        || (r.get("method").is_some() && r.get("path").is_some() && r.get("params").is_some() && r.get("query").is_some())
}

// ----- forms with files -----------------------------------------------------

thread_local! {
    /// The files of the form read for the request being answered: the
    /// number of that request, and where each file is in its body.
    static UPLOADS: std::cell::RefCell<(u64, Vec<(usize, usize)>)> = const { std::cell::RefCell::new((0, Vec::new())) };
    static UPLOAD: Rc<Shape> = Rc::new(Shape::new(
        ["name", "filename", "content_type", "size", "upload"].iter().map(|k| Rc::from(*k)).collect(),
    ));
}

/// The largest number of files one request tells apart.
const UPLOADS_PER_REQUEST: u64 = 1 << 16;

/// Whether a record is a file of `req.multipart()`.
pub(crate) fn is_upload(r: &Record) -> bool {
    UPLOAD.with(|s| Rc::ptr_eq(s, r.shape())) || (r.get("upload").is_some() && r.get("filename").is_some())
}

/// Gives `g` the content of a file of `req.multipart()`: it is read in the
/// body of its request, while that request is answered.
fn upload_content<R>(file: &Record, f: &str, span: Span, g: impl FnOnce(&[u8]) -> R) -> Fallible<R> {
    let gone = || {
        error(
            f,
            tr(
                "this file came with a request that is over: read it or save it (`file.save(\"uploads/photo.png\")`) in the handler that got it",
                "ce fichier est venu avec une requête qui est terminée : lisez-le ou enregistrez-le (`file.save(\"uploads/photo.png\")`) dans le handler qui l'a reçu",
            ),
            span,
        )
    };
    let Some(Value::Int(id)) = file.get("upload") else { return Err(gone()) };
    let (serial, index) = ((*id as u64) / UPLOADS_PER_REQUEST, ((*id as u64) % UPLOADS_PER_REQUEST) as usize);
    let place = UPLOADS.with(|u| {
        let u = u.borrow();
        (u.0 == serial && serial == SERIAL.with(|c| c.get())).then(|| u.1.get(index).copied()).flatten()
    });
    let Some((start, end)) = place else { return Err(gone()) };
    current(f, span, |r| r.body.get(start..end).map(g))?.ok_or_else(gone)
}

/// The bytes of a file of `req.multipart()`, while its request is answered
/// (a `:binary` field takes the file itself).
pub(crate) fn upload_bytes(file: &Record) -> Option<Vec<u8>> {
    upload_content(file, "multipart", Span::default(), <[u8]>::to_vec).ok()
}

const MULTIPART_OPTIONS: [&str; 4] = ["max_file", "max_files", "max_parts", "max_field"];

fn multipart_limits(a: &[Value], i: usize, span: Span) -> Fallible<Limits> {
    let mut limits = Limits::default();
    let wrong = |en: String, fr: String| error("multipart", tr(&en, &fr), span);
    match a.get(i) {
        None | Some(Value::Unit) => {}
        Some(Value::Record(o)) => {
            for (k, v) in o.iter() {
                let n = match v {
                    Value::Int(n) if *n >= 0 => *n as usize,
                    _ if MULTIPART_OPTIONS.contains(&&**k) => {
                        return Err(wrong(
                            format!("`{k}` is a whole number, 0 or more: `req.multipart({{{k}: 3}})`"),
                            format!("`{k}` est un nombre entier, 0 ou plus : `req.multipart({{{k}: 3}})`"),
                        ))
                    }
                    _ => 0,
                };
                match &**k {
                    "max_file" => limits.max_file = n,
                    "max_files" => limits.max_files = n,
                    "max_parts" => limits.max_parts = n,
                    "max_field" => limits.max_field = n,
                    other => {
                        return Err(wrong(
                            format!("`{other}` is not an option of `req.multipart`: its options are `max_file` (the largest file, in bytes), `max_files`, `max_parts` and `max_field` (the largest field that is not a file, in bytes)"),
                            format!("`{other}` n'est pas une option de `req.multipart` : ses options sont `max_file` (le plus gros fichier, en octets), `max_files`, `max_parts` et `max_field` (le plus gros champ qui n'est pas un fichier, en octets)"),
                        ))
                    }
                }
            }
        }
        Some(other) => {
            return Err(wrong(
                format!("the options are a record (`req.multipart({{max_file: 5000000 max_files: 3}})`), not {}", util::short(other)),
                format!(
                    "les options sont un enregistrement (`req.multipart({{max_file: 5000000 max_files: 3}})`), pas {}",
                    util::short(other)
                ),
            ))
        }
    }
    Ok(limits)
}

/// What a form that is not read answers: `Err({status error})`.
fn refused(it: &mut Interp, status: i64, en: &str, fr: &str) -> Value {
    it.err(util::record(vec![("status", Value::Int(status)), ("error", Value::text(&tr(en, fr)))]))
}

/// `req.multipart(options)`: the fields and the files of a form sent with
/// `enctype="multipart/form-data"`.
fn multipart_of(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let limits = multipart_limits(a, 1, span)?;
    let serial = SERIAL.with(|c| c.get());
    let read = current("multipart", span, |r| {
        let boundary = r.header("content-type").and_then(multipart::boundary).ok_or(Problem::NotMultipart)?;
        let parts = multipart::parse(&r.body, boundary, &limits)?;
        let mut fields = Record::new();
        let mut files = Vec::new();
        let mut places = Vec::new();
        for p in parts {
            match p.filename {
                None => fields.set(Rc::from(p.name.as_str()), Value::text(&String::from_utf8_lossy(&r.body[p.start..p.end]))),
                // A file input left empty sends a part without a name of file nor content.
                Some(filename) if filename.is_empty() && p.start == p.end => {}
                Some(filename) => {
                    let id = (serial % (i64::MAX as u64 / UPLOADS_PER_REQUEST)) * UPLOADS_PER_REQUEST + places.len() as u64;
                    let kind = p.content_type.unwrap_or_else(|| crate::http::content_type(&filename).to_string());
                    let vals = [
                        Value::text(&p.name),
                        Value::text(&filename),
                        Value::text(&kind),
                        Value::Int((p.end - p.start) as i64),
                        Value::Int(id as i64),
                    ];
                    files.push(Value::Record(Rc::new(util::shaped(UPLOAD.with(|s| s.clone()), vals))));
                    places.push((p.start, p.end));
                }
            }
        }
        Ok((fields, files, places))
    })?;
    let bytes = |n: usize| if n >= 1 << 20 { format!("{} MiB", n >> 20) } else { format!("{n} B") };
    Ok(match read {
        Ok((fields, files, places)) => {
            UPLOADS.with(|u| *u.borrow_mut() = (serial % (i64::MAX as u64 / UPLOADS_PER_REQUEST), places));
            it.ok(util::record(vec![("fields", Value::Record(Rc::new(fields))), ("files", Value::list(files))]))
        }
        Err(Problem::NotMultipart) => refused(
            it,
            415,
            "this is not a form with files: send it with `enctype=\"multipart/form-data\"`",
            "ce n'est pas un formulaire avec des fichiers : envoyez-le avec `enctype=\"multipart/form-data\"`",
        ),
        Err(Problem::Malformed(why)) => {
            refused(it, 400, &format!("the form cannot be read: {why}"), &format!("le formulaire est illisible : {why}"))
        }
        Err(Problem::TooManyParts(n)) => {
            refused(it, 413, &format!("the form has more than {n} parts"), &format!("le formulaire a plus de {n} parties"))
        }
        Err(Problem::TooManyFiles(n)) => {
            refused(it, 413, &format!("the form has more than {n} files"), &format!("le formulaire a plus de {n} fichiers"))
        }
        Err(Problem::FileTooLarge(name, n)) => refused(
            it,
            413,
            &format!("the file `{name}` is larger than {}", bytes(n)),
            &format!("le fichier `{name}` dépasse {}", bytes(n)),
        ),
        Err(Problem::FieldTooLarge(name, n)) => {
            refused(it, 413, &format!("the field `{name}` is larger than {}", bytes(n)), &format!("le champ `{name}` dépasse {}", bytes(n)))
        }
    })
}

/// `file.save(path)`: writes a file of `req.multipart()` in the application's folder.
fn save_upload(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let file = match a.first() {
        Some(Value::Record(r)) if is_upload(r) => r,
        // `save(key value)`, the effect of an island.
        _ => return (SAVE_EFFECT.with(|f| *f))(it, a, span),
    };
    let path = text_arg(a, 1, "save", span)?;
    if a.len() > 2 || path.is_empty() || path.split(['/', '\\']).any(|p| p == "..") || path.contains('\0') {
        return Err(error(
            "save",
            tr(
                "a file is saved under a path of the application's folder, without `..`: `file.save(\"uploads/{uuid()}.png\")`",
                "un fichier s'enregistre sous un chemin du dossier de l'application, sans `..` : `file.save(\"uploads/{uuid()}.png\")`",
            ),
            span,
        ));
    }
    let to = crate::runtime::resolve(path);
    let written = upload_content(file, "save", span, |content| {
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&to, content)
    })?;
    Ok(match written {
        Ok(()) => it.ok(Value::text(path)),
        Err(e) => it.err(Value::text(&tr(
            &format!("the file could not be saved as `{path}`: {e}"),
            &format!("le fichier n'a pas pu être enregistré sous `{path}` : {e}"),
        ))),
    })
}

thread_local! {
    /// `save(key value)` as facile-core defines it (an effect of islands).
    static SAVE_EFFECT: rythme::builtins::BuiltinFn =
        facile_core::effects::EFFECTS.iter().find(|b| b.name == "save").map(|b| b.func).expect("the effect `save`");
}

/// `req.bytes()`, `file.bytes()`: the bytes of a body or of a file, as they
/// came; `bytes("text")` stays the function of Rythme.
fn bytes(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match a.first() {
        Some(Value::Record(r)) if is_request(r) => current("bytes", span, |req| byte_list(&req.body)),
        Some(Value::Record(r)) if is_upload(r) => upload_content(r, "bytes", span, byte_list),
        Some(v @ Value::Record(_)) if crate::host::client::is_answer(v) => crate::host::client::bytes_of_answer(v, span),
        _ => {
            static ORIGINAL: std::sync::OnceLock<&'static Builtin> = std::sync::OnceLock::new();
            (ORIGINAL.get_or_init(|| rythme::builtins::lookup("bytes").expect("bytes")).func)(it, a, span)
        }
    }
}

fn ip(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let source = IP_SOURCE.with(|c| c.get());
    current("ip", span, |r| r.with_client_ip(source, Value::text))
}

fn ip_of(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    ip(it, &[], span)
}

fn body_of(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match a.first() {
        // `file.body()`: the content of a file of `req.multipart()`, as text.
        Some(Value::Record(r)) if is_upload(r) => upload_content(r, "body", span, |c| Value::text(&String::from_utf8_lossy(c))),
        _ => body(it, &[], span),
    }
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

/// What reads the body as it came: bytes, and the forms that carry files.
/// These are functions of their own, reached as `req.bytes()` and
/// `req.multipart()` (in Rythme `value.name()` is `name(value)`): the
/// record of a request that reads neither stays as small as it was.
pub static BODIES: &[Builtin] = &[
    host!(
        "bytes",
        "req.bytes()",
        1,
        1,
        bytes,
        "The body of the request as it came, whatever it holds: a list of bytes, whole numbers from 0 to 255 (`req.body()` is the same body read as text). Also `file.bytes()` for a file of `req.multipart()`, and `res.bytes()` for a response in a test. `bytes(\"text\")` stays Rythme's: the bytes of a text.",
        "Le corps de la requête tel qu'il est arrivé, quoi qu'il contienne : une liste d'octets, des nombres entiers de 0 à 255 (`req.body()` est le même corps lu comme du texte). Aussi `file.bytes()` pour un fichier de `req.multipart()`, et `res.bytes()` pour une réponse dans un test. `bytes(\"texte\")` reste celui de Rythme : les octets d'un texte."
    ),
    host!(
        "multipart",
        "req.multipart(options)",
        1,
        2,
        multipart_of,
        "A form sent with `enctype=\"multipart/form-data\"`: `Ok({fields files})`, where `fields` is a record of the fields that are not files and `files` the list of the files, each `{name filename content_type size}` (`name` is the field of the form, `filename` the name the browser gave, without any folder: never trust it as a path). `file.save(\"uploads/photo.png\")` writes a file, `file.bytes()` gives its bytes, `file.body()` its content as text; a `:binary` field of a model takes the file itself, and `binary(file file.content_type)` sends it back. `Err({status error})` otherwise, which `?` answers: 415 when the request is not such a form, 400 when it cannot be read, 413 past a limit. Options, under the body limit: `{max_file: 5000000}` (the largest file, in bytes), `{max_files: 20}`, `{max_parts: 100}`, `{max_field: 1048576}` (the largest field that is not a file).",
        "Un formulaire envoyé avec `enctype=\"multipart/form-data\"` : `Ok({fields files})`, où `fields` est un enregistrement des champs qui ne sont pas des fichiers et `files` la liste des fichiers, chacun `{name filename content_type size}` (`name` est le champ du formulaire, `filename` le nom donné par le navigateur, sans aucun dossier : ne vous y fiez jamais comme chemin). `file.save(\"uploads/photo.png\")` écrit un fichier, `file.bytes()` donne ses octets, `file.body()` son contenu en texte ; un champ `:binary` d'un modèle prend le fichier lui-même, et `binary(file file.content_type)` le renvoie. `Err({status error})` sinon, que `?` répond : 415 quand la requête n'est pas un tel formulaire, 400 quand il est illisible, 413 au-delà d'une limite. Options, sous la limite de corps : `{max_file: 5000000}` (le plus gros fichier, en octets), `{max_files: 20}`, `{max_parts: 100}`, `{max_field: 1048576}` (le plus gros champ qui n'est pas un fichier)."
    ),
    host!(
        "save",
        "file.save(path)",
        2,
        3,
        save_upload,
        "Writes a file of `req.multipart()` under a path of the application's folder (its folders are made): `Ok(path)` or `Err(message)`. Choose the name yourself (`\"uploads/{uuid()}.png\"`): the one the browser gave is the visitor's. (`save(key value options)` stays the effect of islands.)",
        "Écrit un fichier de `req.multipart()` sous un chemin du dossier de l'application (ses dossiers sont créés) : `Ok(chemin)` ou `Err(message)`. Choisissez le nom vous-même (`\"uploads/{uuid()}.png\"`) : celui donné par le navigateur est celui du visiteur. (`save(clé valeur options)` reste l'effet des îlots.)"
    ),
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
        "The client's address: the connection's, or the one a proxy gives when `settings(app {client_ip: :forwarded})` names it.",
        "L'adresse du client : celle de la connexion, ou celle que donne un proxy quand `settings(app {client_ip: :forwarded})` le nomme."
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
