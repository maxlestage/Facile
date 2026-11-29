//! Building an application, as a value: `app("Tâches") |> route(:get "/" accueil)`.
//!
//! Every function returns a new application (values never change); the
//! server reads the last one, the value the file ends with.

use std::rc::Rc;

use facile_core::host;
use facile_core::util::{self, error, field, func_arg, name_arg, record_arg, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{List, Record, Value};

pub const LISTS: [&str; 7] = ["routes", "middlewares", "natives", "assets", "models", "on_start", "components"];

fn new_app(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let name = text_arg(a, 0, "app", span)?;
    let mut fields = vec![("facile", util::sym("app")), ("name", Value::text(name))];
    for l in LISTS {
        fields.push((l, Value::list(Vec::new())));
    }
    fields.push(("settings", util::record(vec![])));
    fields.push(("not_found", Value::Unit));
    fields.push(("on_error", Value::Unit));
    Ok(util::record(fields))
}

/// The application given as first argument.
pub fn app_arg<'a>(a: &'a [Value], f: &str, span: Span) -> Fallible<&'a Record> {
    let r = record_arg(a, 0, f, span)?;
    if r.get("facile").and_then(util::name_of).as_deref() != Some("app") {
        return Err(error(
            f,
            tr(
                "the first argument must be an application made by `app(\"name\")`",
                "le premier argument doit être une application faite par `app(\"nom\")`",
            ),
            span,
        ));
    }
    Ok(r)
}

fn list_of<'a>(r: &'a Record, key: &str) -> &'a [Value] {
    match r.get(key) {
        Some(Value::List(l)) => l.as_slice(),
        _ => &[],
    }
}

/// The application with `item` added at the end of its list `key`.
pub(super) fn push(r: &Record, key: &str, item: Value) -> Value {
    let list = match r.get(key) {
        Some(Value::List(l)) => l.push(item),
        _ => List::new(vec![item]),
    };
    util::with_field(r, key, Value::List(list))
}

const METHODS: [&str; 8] = ["get", "post", "put", "patch", "delete", "head", "options", "any"];

/// The middlewares of `mw` that are switches of the whole application:
/// they cannot be given to one route.
const WHOLE_APP: [&str; 7] = ["logger", "compress", "request_id", "timing", "shield", "etag", "decompress"];

/// The middlewares given to one route (`on_get(app "/admin" page [only_admins])`):
/// the functions written in Rythme, and those of `mw`.
pub(super) fn route_middlewares(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<(Vec<Value>, Vec<Value>)> {
    let items: Vec<Value> = match a.get(i) {
        None => Vec::new(),
        Some(Value::List(l)) => l.iter().cloned().collect(),
        Some(one) => vec![one.clone()],
    };
    let (mut functions, mut natives) = (Vec::new(), Vec::new());
    for m in items {
        match &m {
            Value::Record(r) if r.get("native").is_some() => {
                let kind = r.get("native").and_then(util::name_of).unwrap_or_default();
                if WHOLE_APP.contains(&kind.as_str()) {
                    return Err(error(
                        f,
                        tr(
                            &format!("`mw.{kind}()` works for the whole application: give it to `middleware(app mw.{kind}())`, not to one route"),
                            &format!("`mw.{kind}()` vaut pour toute l'application : donnez-le à `middleware(app mw.{kind}())`, pas à une seule route"),
                        ),
                        span,
                    ));
                }
                natives.push(m);
            }
            m if m.is_callable() => functions.push(m.clone()),
            _ => {
                return Err(error(
                    f,
                    tr(
                        "the last argument is a list of middlewares: functions `fn(req next)` or those of `mw` (`[only_admins mw.bearer(token)]`)",
                        "le dernier argument est une liste de middlewares : des fonctions `fn(req next)` ou ceux de `mw` (`[admins_seulement mw.bearer(jeton)]`)",
                    ),
                    span,
                ))
            }
        }
    }
    Ok((functions, natives))
}

fn route(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    route_named("route", a, span)
}

fn route_named(f: &str, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, f, span)?;
    let method = name_arg(a, 1, f, span)?.to_ascii_lowercase();
    if !METHODS.contains(&method.as_str()) {
        return Err(error(
            f,
            tr(
                &format!("`{method}` is not an HTTP method: use :get, :post, :put, :patch, :delete, :head, :options or :any"),
                &format!("`{method}` n'est pas une méthode HTTP : utilisez :get, :post, :put, :patch, :delete, :head, :options ou :any"),
            ),
            span,
        ));
    }
    let path = text_arg(a, 2, f, span)?;
    crate::router::Pattern::parse(path).map_err(|e| error(f, e, span))?;
    let handler = func_arg(a, 3, f, span)?;
    let (functions, natives) = route_middlewares(a, 4, f, span)?;
    let r = util::record(vec![
        ("method", util::sym(&method)),
        ("path", Value::text(path)),
        ("handler", handler.clone()),
        ("middlewares", Value::list(functions)),
        ("natives", Value::list(natives)),
        ("at", place(span)),
    ]);
    Ok(push(app, "routes", r))
}

/// Where a route was written (`app.ry:12`): said when two routes answer
/// the same method and path.
pub(crate) fn place(span: Span) -> Value {
    // In a chain of `|>`, the span of a call starts with the chain: its end is the call's.
    let last = Span { start: span.end.saturating_sub(1).max(span.start), ..span };
    let at = rythme::source::location(last);
    // The line is enough: the column would be the end of the call.
    Value::text(at.rsplit_once(':').map_or(at.as_str(), |(file_line, _)| file_line))
}

/// `on_get(app path handler)` is `route(app :get path handler)`: one function per method.
macro_rules! method_fns {
    ($( $f:ident => $m:literal ),*) => {
        $(
            fn $f(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
                let name = concat!("on_", $m);
                if a.len() < 3 {
                    return Err(error(name, tr("give the application, a path and a function", "donnez l'application, un chemin et une fonction"), span));
                }
                let mut args = vec![a[0].clone(), util::sym($m), a[1].clone(), a[2].clone()];
                args.extend(a.get(3).cloned());
                route_named(name, &args, span)
            }
        )*
    };
}

method_fns!(
    on_get => "get",
    on_post => "post",
    on_put => "put",
    on_patch => "patch",
    on_delete => "delete",
    on_head => "head",
    on_options => "options",
    on_any => "any"
);

fn middleware(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "middleware", span)?;
    match &a[1] {
        Value::Record(r) if r.get("native").is_some() => Ok(push(app, "natives", a[1].clone())),
        f if f.is_callable() => Ok(push(app, "middlewares", f.clone())),
        _ => Err(error(
            "middleware",
            tr(
                "a middleware is a function `fn(req next)` or one of `mw` (`mw.cors([\"*\"])`)",
                "un middleware est une fonction `fn(req next)` ou l'un de `mw` (`mw.cors([\"*\"])`)",
            ),
            span,
        )),
    }
}

/// `mount(app "/admin" admin)`: the routes of `admin` under `/admin`, with its middlewares.
fn mount(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "mount", span)?;
    let prefix = text_arg(a, 1, "mount", span)?.trim_end_matches('/').to_string();
    if !prefix.starts_with('/') {
        return Err(error("mount", tr("the prefix starts with `/`", "le préfixe commence par `/`"), span));
    }
    let sub = app_arg(&a[2..], "mount", span)?;
    let mut out = Value::Record(Rc::new(app.clone()));
    let sub_mws = list_of(sub, "middlewares");
    for r in list_of(sub, "routes") {
        let Value::Record(rr) = r else { continue };
        let path = field(r, "path").map(|p| p.display()).unwrap_or_default();
        let full = if path == "/" { prefix.clone() } else { format!("{prefix}{path}") };
        let mut mws: Vec<Value> = sub_mws.to_vec();
        mws.extend_from_slice(list_of(rr, "middlewares"));
        let mut nr = (**rr).clone();
        nr.set(Rc::from("path"), Value::text(&full));
        nr.set(Rc::from("middlewares"), Value::list(mws));
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "routes", Value::Record(Rc::new(nr)));
    }
    // Its middlewares written in Rythme also guard what is below the prefix
    // and is not a route: static files, paths without a route.
    let below = |scope: &str| Value::text(&format!("{prefix}{scope}"));
    let guards = sub_mws.iter().map(|m| util::record(vec![("scope", below("")), ("middleware", m.clone())]));
    let nested = list_of(sub, "scoped").iter().filter_map(|g| match g {
        Value::Record(gr) => Some(util::with_field(gr, "scope", below(&field(g, "scope").map(|s| s.display()).unwrap_or_default()))),
        _ => None,
    });
    for g in guards.chain(nested).collect::<Vec<_>>() {
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "scoped", g);
    }
    for n in list_of(sub, "natives") {
        let Value::Record(nr) = n else { continue };
        let scope = field(n, "scope").map(|s| s.display()).unwrap_or_default();
        let scoped = util::with_field(nr, "scope", Value::text(&format!("{prefix}{scope}")));
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "natives", scoped);
    }
    for key in ["assets", "models", "on_start", "components", "migrations", "seeds"] {
        for x in list_of(sub, key) {
            let x = match (key, x) {
                ("assets", Value::Record(ar)) => {
                    let p = field(x, "prefix").map(|s| s.display()).unwrap_or_default();
                    util::with_field(ar, "prefix", Value::text(&format!("{prefix}{p}")))
                }
                _ => x.clone(),
            };
            let Value::Record(cur) = &out else { unreachable!() };
            out = push(cur, key, x);
        }
    }
    Ok(out)
}

fn assets(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "assets", span)?;
    let prefix = text_arg(a, 1, "assets", span)?;
    let folder = text_arg(a, 2, "assets", span)?;
    if !prefix.starts_with('/') {
        return Err(error("assets", tr("the prefix starts with `/`", "le préfixe commence par `/`"), span));
    }
    Ok(push(app, "assets", util::record(vec![("prefix", Value::text(prefix)), ("folder", Value::text(folder))])))
}

fn models(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "models", span)?;
    let mut out = Value::Record(Rc::new(app.clone()));
    let items: Vec<Value> = match &a[1] {
        Value::List(l) => l.iter().cloned().collect(),
        other => vec![other.clone()],
    };
    for m in items {
        if field(&m, "facile").and_then(util::name_of).as_deref() != Some("model") {
            return Err(error("models", tr("give models made by `model(...)`", "donnez des modèles faits par `model(...)`"), span));
        }
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "models", m);
    }
    Ok(out)
}

/// `resource(app "/api/taches" taches)`: a REST API for a model.
fn resource(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "resource", span)?;
    let path = text_arg(a, 1, "resource", span)?.trim_end_matches('/').to_string();
    let model = &a[2];
    if field(model, "facile").and_then(util::name_of).as_deref() != Some("model") {
        return Err(error(
            "resource",
            tr("the third argument is a model made by `model(...)`", "le troisième argument est un modèle fait par `model(...)`"),
            span,
        ));
    }
    let only: Option<Vec<String>> = match a.get(3) {
        Some(Value::List(l)) => Some(l.iter().filter_map(util::name_of).collect()),
        _ => None,
    };
    let actions = [
        ("list", "get", path.clone()),
        ("create", "post", path.clone()),
        ("show", "get", format!("{path}/:id")),
        ("replace", "put", format!("{path}/:id")),
        ("update", "patch", format!("{path}/:id")),
        ("delete", "delete", format!("{path}/:id")),
    ];
    let mut out = Value::Record(Rc::new(app.clone()));
    for (action, method, p) in actions {
        if only.as_ref().is_some_and(|o| !o.iter().any(|x| x == action)) {
            continue;
        }
        let handler = util::record(vec![("resource", model.clone()), ("action", util::sym(action))]);
        let r = util::record(vec![
            ("method", util::sym(method)),
            ("path", Value::text(&p)),
            ("handler", handler),
            ("middlewares", Value::list(Vec::new())),
            ("natives", Value::list(Vec::new())),
            ("at", place(span)),
        ]);
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "routes", r);
    }
    let Value::Record(cur) = &out else { unreachable!() };
    Ok(push(cur, "models", model.clone()))
}

fn hook(key: &'static str, f: &'static str, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, f, span)?;
    let h = func_arg(a, 1, f, span)?;
    if key == "on_start" {
        Ok(push(app, key, h.clone()))
    } else {
        Ok(util::with_field(app, key, h.clone()))
    }
}

fn not_found(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    hook("not_found", "not_found", a, span)
}

/// How many arguments a function written in Rythme takes (`None` for the others).
pub fn arity(f: &Value) -> Option<usize> {
    match f {
        Value::Func(c) => Some(c.def.arity),
        _ => None,
    }
}

fn on_error(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let h = func_arg(a, 1, "on_error", span)?;
    if arity(h).is_some_and(|n| n != 2 && n != 3) {
        return Err(error(
            "on_error",
            tr(
                "the handler of errors is `fn(req status message)` (every error response: 404, 405, 413, `Err(...)`, `problem(...)`, a handler that fails) or `fn(req message)` (a handler that fails)",
                "le handler des erreurs est `fn(req status message)` (toutes les réponses d'erreur : 404, 405, 413, `Err(...)`, `problem(...)`, un handler qui échoue) ou `fn(req message)` (un handler qui échoue)",
            ),
            span,
        ));
    }
    hook("on_error", "on_error", a, span)
}

fn on_start(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    hook("on_start", "on_start", a, span)
}

/// Where `client_ip` may read the client's address.
pub const CLIENT_IP: [&str; 5] = ["direct", "forwarded", "heroku", "cloudflare", "fly"];

/// A header name: letters, digits and `-`.
fn header_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What the settings Facile reads must look like; the others are the application's own.
fn check_setting(key: &str, v: &Value, span: Span) -> Fallible<()> {
    let wrong = |en: &str, fr: &str| Err(error("settings", tr(en, fr), span));
    match (key, v) {
        ("port", Value::Int(n)) if (1..=65535).contains(n) => Ok(()),
        ("port", _) => wrong("`port` is a number between 1 and 65535: `{port: 8080}`", "`port` est un nombre entre 1 et 65535 : `{port: 8080}`"),
        ("quiet", Value::Bool(_)) => Ok(()),
        ("quiet", _) => wrong("`quiet` is `true` or `false`: `{quiet: true}`", "`quiet` vaut `true` ou `false` : `{quiet: true}`"),
        ("client_ip", Value::Symbol(s)) if CLIENT_IP.contains(&&*s.name()) => Ok(()),
        ("client_ip", Value::Text(t)) if header_name(t) => Ok(()),
        ("client_ip", _) => wrong(
            "`client_ip` says where the client's address is read: :direct (the connection), :forwarded or :heroku (the last address of X-Forwarded-For), :cloudflare, :fly, or the name of a header holding one address (\"x-real-ip\")",
            "`client_ip` dit où lire l'adresse du client : :direct (la connexion), :forwarded ou :heroku (la dernière adresse de X-Forwarded-For), :cloudflare, :fly, ou le nom d'un en-tête qui porte une adresse (\"x-real-ip\")",
        ),
        ("theme", Value::Bool(_) | Value::Symbol(_) | Value::Text(_)) => Ok(()),
        ("theme", _) => wrong(
            "`theme` is `true` (the built-in theme on every page), :light, :dark or `false`: `{theme: true}`",
            "`theme` vaut `true` (le thème intégré sur chaque page), :light, :dark ou `false` : `{theme: true}`",
        ),
        ("secret", Value::Text(k)) if k.len() >= crate::secure::signing::MIN_KEY_BYTES => Ok(()),
        ("secret", _) => Err(error("settings", crate::session::too_short("`secret`"), span)),
        ("previous_secret", Value::Text(k)) if k.len() >= crate::secure::signing::MIN_KEY_BYTES => Ok(()),
        ("previous_secret", Value::List(l)) if l.iter().all(|k| matches!(k, Value::Text(k) if k.len() >= crate::secure::signing::MIN_KEY_BYTES)) => Ok(()),
        ("previous_secret", _) => Err(error(
            "settings",
            crate::session::too_short(&tr("each key of `previous_secret` (a text, or a list of texts)", "chaque clé de `previous_secret` (un texte, ou une liste de textes)")),
            span,
        )),
        ("tls", Value::Record(r)) => check_tls(r, span),
        ("tls", _) => wrong(
            "`tls` gives the certificate and its private key, two PEM files: `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
            "`tls` donne le certificat et sa clé privée, deux fichiers PEM : `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
        ),
        ("session", Value::Record(r)) => check_session(r, span),
        ("session", _) => wrong(
            "`session` says where sessions are kept and how long they last: `{session: {store: :kv ttl: 86400}}`",
            "`session` dit où les sessions sont gardées et combien de temps elles durent : `{session: {store: :kv ttl: 86400}}`",
        ),
        ("title_template", Value::Text(t)) if t.contains("%s") => Ok(()),
        ("title_template", _) => wrong(
            "`title_template` is the title of every page, where `%s` is the page's: `{title_template: \"%s · Shop\"}`",
            "`title_template` est le titre de chaque page, où `%s` est celui de la page : `{title_template: \"%s · Boutique\"}`",
        ),
        ("base_url", Value::Text(t)) if t.starts_with("https://") || t.starts_with("http://") => Ok(()),
        ("base_url", _) => wrong(
            "`base_url` is the address of the site, which makes the canonical URLs and the images of the pages absolute: `{base_url: \"https://shop.example.com\"}`",
            "`base_url` est l'adresse du site, qui rend absolues les URL canoniques et les images des pages : `{base_url: \"https://boutique.example.com\"}`",
        ),
        ("locale" | "twitter" | "site_name", Value::Text(t)) if !t.is_empty() => Ok(()),
        ("locale" | "twitter" | "site_name", _) => wrong(
            "`locale`, `twitter` and `site_name` are texts, for every page: `{locale: \"en_US\" twitter: \"@shop\" site_name: \"Shop\"}`",
            "`locale`, `twitter` et `site_name` sont des textes, pour chaque page : `{locale: \"fr_FR\" twitter: \"@boutique\" site_name: \"Boutique\"}`",
        ),
        ("session_ttl", Value::Int(n)) if *n > 0 => Ok(()),
        ("session_ttl", _) => wrong(
            "`session_ttl` is how long a session lasts, in seconds, above 0: `{session_ttl: 86400}` for a day",
            "`session_ttl` est la durée d'une session, en secondes, au-dessus de 0 : `{session_ttl: 86400}` pour un jour",
        ),
        _ => Ok(()),
    }
}

/// What `{session: {...}}` may hold: where sessions are kept, how long they last.
fn check_session(session: &Record, span: Span) -> Fallible<()> {
    let wrong = |en: String, fr: String| Err(error("settings", tr(&en, &fr), span));
    for (k, v) in session.iter() {
        match (&**k, v) {
            ("store", Value::Symbol(s)) if matches!(&*s.name(), "cookie" | "kv") => {}
            ("store", _) => {
                return wrong(
                    format!("`store` is :cookie (the default: the session in its cookie, signed) or :kv (kept on the server, in the key-value store; the cookie holds an id), not {}", util::short(v)),
                    format!("`store` vaut :cookie (par défaut : la session dans son cookie, signée) ou :kv (gardée sur le serveur, dans le stockage clé-valeur ; le cookie contient un id), pas {}", util::short(v)),
                )
            }
            ("ttl", Value::Int(n)) if *n > 0 => {}
            ("ttl", _) => {
                return wrong(
                    "`ttl` is how long a session lasts, in seconds, above 0: `{session: {ttl: 86400}}` for a day".into(),
                    "`ttl` est la durée d'une session, en secondes, au-dessus de 0 : `{session: {ttl: 86400}}` pour un jour".into(),
                )
            }
            (other, _) => {
                return wrong(
                    format!("`session` has no `{other}`: it takes `store` and `ttl`"),
                    format!("`session` n'a pas de `{other}` : il prend `store` et `ttl`"),
                )
            }
        }
    }
    Ok(())
}

/// What `{tls: {...}}` may hold: the two files, and how the server uses them.
fn check_tls(tls: &Record, span: Span) -> Fallible<()> {
    let wrong = |en: &str, fr: &str| Err(error("settings", tr(en, fr), span));
    for (k, v) in tls.iter() {
        match (&**k, v) {
            ("cert" | "key" | "challenges", Value::Text(t)) if !t.is_empty() => {}
            ("cert" | "key", _) => {
                return wrong(
                    "`tls` names two PEM files, as texts: `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
                    "`tls` nomme deux fichiers PEM, en textes : `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
                )
            }
            ("challenges", _) => {
                return wrong(
                    "`challenges` is the folder a certificate tool writes in (certbot's `--webroot -w`): `{challenges: \"/var/www/acme\"}`",
                    "`challenges` est le dossier où un outil de certificats écrit (le `--webroot -w` de certbot) : `{challenges: \"/var/www/acme\"}`",
                )
            }
            ("http2" | "http3", Value::Bool(_)) => {}
            ("http3", _) => {
                return wrong(
                    "`http3` is `true` to serve HTTP/3 too, on the UDP port of the same number, or `false` (the default)",
                    "`http3` vaut `true` pour servir aussi HTTP/3, sur le port UDP du même numéro, ou `false` (par défaut)",
                )
            }
            ("http2", _) => {
                return wrong(
                    "`http2` is `true` (the default: HTTP/2 for the clients that ask) or `false`",
                    "`http2` vaut `true` (par défaut : HTTP/2 pour les clients qui le demandent) ou `false`",
                )
            }
            ("redirect", Value::Int(n)) if (1..=65535).contains(n) => {}
            ("redirect", _) => {
                return wrong(
                    "`redirect` is the port that answers plain HTTP by sending to HTTPS: `{redirect: 80}`",
                    "`redirect` est le port qui répond au HTTP en clair en renvoyant vers HTTPS : `{redirect: 80}`",
                )
            }
            (other, _) => {
                return Err(error(
                    "settings",
                    tr(
                        &format!("`tls` has no `{other}`: it takes `cert`, `key`, `http2`, `http3`, `redirect` and `challenges`"),
                        &format!("`tls` n'a pas de `{other}` : il prend `cert`, `key`, `http2`, `http3`, `redirect` et `challenges`"),
                    ),
                    span,
                ))
            }
        }
    }
    if tls.get("cert").is_none() || tls.get("key").is_none() {
        return wrong(
            "`tls` needs both the certificate and its private key: `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
            "`tls` a besoin du certificat et de sa clé privée : `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}`",
        );
    }
    Ok(())
}

/// `settings(app {cache: false body_limit: 1_000_000})`.
fn settings(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "settings", span)?;
    let new = record_arg(a, 1, "settings", span)?;
    let mut cur = match app.get("settings") {
        Some(Value::Record(r)) => (**r).clone(),
        _ => Record::new(),
    };
    for (k, v) in new.iter() {
        check_setting(k, v, span)?;
        cur.set(k.clone(), v.clone());
    }
    Ok(util::with_field(app, "settings", Value::Record(Rc::new(cur))))
}

fn database(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "database", span)?;
    let url = text_arg(a, 1, "database", span)?;
    let mut cur = match app.get("settings") {
        Some(Value::Record(r)) => (**r).clone(),
        _ => Record::new(),
    };
    cur.set(Rc::from("database"), Value::text(url));
    Ok(util::with_field(app, "settings", Value::Record(Rc::new(cur))))
}

pub static APP: &[Builtin] = &[
    host!("app", "app(name)", 1, 1, new_app,
        "A new web application, without routes yet. The file ends with the application to serve.",
        "Une nouvelle application web, encore sans routes. Le fichier se termine par l'application à servir."),
    host!("route", "route(app method path handler middlewares)", 4, 5, route,
        "The application with one more route: `route(app :get \"/tasks/:id\" detail)`. The handler gets the request. Optional: middlewares for this route only (`[only_admins mw.bearer(token)]`).",
        "L'application avec une route de plus : `route(app :get \"/taches/:id\" detail)`. Le handler reçoit la requête. En option : des middlewares pour cette route seulement (`[admins_seulement mw.bearer(jeton)]`)."),
    host!("on_get", "on_get(app path handler middlewares)", 3, 4, on_get,
        "`route(app :get path handler)`. Optional: middlewares for this route only.", "`route(app :get chemin handler)`. En option : des middlewares pour cette route seulement."),
    host!("on_post", "on_post(app path handler middlewares)", 3, 4, on_post,
        "`route(app :post path handler)`.", "`route(app :post chemin handler)`."),
    host!("on_put", "on_put(app path handler middlewares)", 3, 4, on_put,
        "`route(app :put path handler)`.", "`route(app :put chemin handler)`."),
    host!("on_patch", "on_patch(app path handler middlewares)", 3, 4, on_patch,
        "`route(app :patch path handler)`.", "`route(app :patch chemin handler)`."),
    host!("on_delete", "on_delete(app path handler middlewares)", 3, 4, on_delete,
        "`route(app :delete path handler)`.", "`route(app :delete chemin handler)`."),
    host!("on_head", "on_head(app path handler middlewares)", 3, 4, on_head,
        "`route(app :head path handler)`: its own answer to `HEAD` (without one, `HEAD` uses the `GET` route).",
        "`route(app :head chemin handler)` : sa propre réponse à `HEAD` (sans elle, `HEAD` prend la route `GET`)."),
    host!("on_options", "on_options(app path handler middlewares)", 3, 4, on_options,
        "`route(app :options path handler)`.", "`route(app :options chemin handler)`."),
    host!("on_any", "on_any(app path handler middlewares)", 3, 4, on_any,
        "`route(app :any path handler)`: every method.", "`route(app :any chemin handler)` : toutes les méthodes."),
    host!("middleware", "middleware(app middleware)", 2, 2, middleware,
        "The application with a middleware around every request: a function `fn(req next)`, or one of `mw`. It sees the routes, the static files of `assets`, and the paths without a route (404, 405). For one route, give it to the route; for a group, to an application put under a prefix by `mount`.",
        "L'application avec un middleware autour de chaque requête : une fonction `fn(req next)`, ou l'un de `mw`. Il voit les routes, les fichiers statiques d'`assets`, et les chemins sans route (404, 405). Pour une seule route, donnez-le à la route ; pour un groupe, à une application placée sous un préfixe par `mount`."),
    host!("mount", "mount(app prefix other_app)", 3, 3, mount,
        "The routes of another application under a prefix, with its middlewares: `mount(app \"/admin\" admin)`.",
        "Les routes d'une autre application sous un préfixe, avec ses middlewares : `mount(app \"/admin\" admin)`."),
    host!("assets", "assets(app prefix folder)", 3, 3, assets,
        "Serves the files of a folder: `assets(app \"/static\" \"public\")`, with Brotli or gzip (a `.br` or `.gz` file beside it is sent in its place), ETag, Last-Modified and cache headers, and parts of a file (`Range`: 206); a large file is read from the disk in pieces as the client takes it, never held in memory. Hidden files and folders (a name that starts with a dot: `.env`, `.git/`) are never served, but `.well-known/`; an HTML file gets a Content-Security-Policy that allows the scripts it writes itself.",
        "Sert les fichiers d'un dossier : `assets(app \"/static\" \"public\")`, avec Brotli ou gzip (un fichier `.br` ou `.gz` à côté est envoyé à sa place), ETag, Last-Modified et en-têtes de cache, et des parties d'un fichier (`Range` : 206) ; un gros fichier est lu sur le disque par morceaux à mesure que le client les prend, jamais gardé en mémoire. Les fichiers et dossiers cachés (un nom qui commence par un point : `.env`, `.git/`) ne sont jamais servis, sauf `.well-known/` ; un fichier HTML reçoit une Content-Security-Policy qui permet les scripts qu'il écrit lui-même."),
    host!("models", "models(app models)", 2, 2, models,
        "The models whose tables the server creates or completes when it starts.",
        "Les modèles dont le serveur crée ou complète les tables au démarrage."),
    host!("resource", "resource(app path model actions)", 3, 4, resource,
        "A REST API for a model: GET and POST on the path, GET, PUT, PATCH and DELETE on `path/:id`. Optional: the actions to keep (`[:list :show]`).",
        "Une API REST pour un modèle : GET et POST sur le chemin, GET, PUT, PATCH et DELETE sur `chemin/:id`. En option : les actions à garder (`[:list :show]`)."),
    host!("not_found", "not_found(app handler)", 2, 2, not_found,
        "The handler for paths without a route (a 404 page).", "Le handler des chemins sans route (une page 404)."),
    host!("on_error", "on_error(app handler)", 2, 2, on_error,
        "One place for every error response: `on_error(app fn(req status message))` is called for the 404s and 405s of Facile, the 413 of a body too large, `None`, `Err(...)` and `problem(...)` (the 400 of `req.json()?` too), and a handler that fails (500), with the request, the status and the message; what it returns is sent (with that status when it says none), with the headers of the error (`Allow`...). Not for the refusals of `mw` (the shield has `error_format`) nor for the responses built by hand (`json(x 404)`). `fn(req message)` is only called when a handler fails, as before.",
        "Un seul endroit pour toutes les réponses d'erreur : `on_error(app fn(req status message))` est appelé pour les 404 et 405 de Facile, le 413 d'un corps trop gros, `None`, `Err(...)` et `problem(...)` (le 400 de `req.json()?` aussi), et un handler qui échoue (500), avec la requête, le statut et le message ; ce qu'il renvoie est envoyé (avec ce statut quand il n'en dit pas), avec les en-têtes de l'erreur (`Allow`...). Pas pour les refus de `mw` (le bouclier a `error_format`) ni pour les réponses construites à la main (`json(x 404)`). `fn(req message)` n'est appelé que quand un handler échoue, comme avant."),
    host!("on_start", "on_start(app function)", 2, 2, on_start,
        "A function called once when the server starts (to fill a database, say). When it returns `Err(...)`, or fails, the server does not start, and says why.",
        "Une fonction appelée une fois au démarrage du serveur (pour remplir une base, par exemple). Quand elle renvoie `Err(...)`, ou échoue, le serveur ne démarre pas, et dit pourquoi."),
    host!("settings", "settings(app settings)", 2, 2, settings,
        "Settings: `{port: 8080}` (`PORT` and `--port` win), `{workers: 4}`, `{quiet: true}` (no startup line, no request log), `{client_ip: :heroku}` (where the client's address is read: :direct, :forwarded, :heroku, :cloudflare, :fly or a header's name), `{cache: false}`, `{body_limit: 1000000}`, `{lang: \"fr\"}`, `{theme: true}` (the built-in theme on every page), `{title_template: \"%s · Shop\" base_url: \"https://shop.example.com\" locale: \"en_US\" twitter: \"@shop\" site_name: \"Shop\"}` (the SEO of every page, see `page`), `{secret: \"...\"}` (the key that signs sessions, in place of `APP_KEY`; `{previous_secret: [...]}` for the keys it replaces), `{session_ttl: 86400}` (how long a session lasts, in seconds), `{session: {store: :kv ttl: 86400}}` (sessions, and the logins of `auth.accounts`, kept on the server in the key-value store: the cookie holds only a random id; `:cookie`, the default, keeps them in their signed cookie), `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}` (HTTPS and HTTP/2 served by the server itself, from two PEM files; `TLS_CERT` and `TLS_KEY` win; optional `http2: false`, `http3: true` (HTTP/3 too, on the UDP port of the same number, with a `facile` built with `--features http3`), `redirect: 80` for a port that sends plain HTTP to HTTPS, `challenges: \"/var/www/acme\"` for the files of a certificate tool).",
        "Des réglages : `{port: 8080}` (`PORT` et `--port` l'emportent), `{workers: 4}`, `{quiet: true}` (ni ligne de démarrage, ni journal des requêtes), `{client_ip: :heroku}` (où lire l'adresse du client : :direct, :forwarded, :heroku, :cloudflare, :fly ou le nom d'un en-tête), `{cache: false}`, `{body_limit: 1000000}`, `{lang: \"fr\"}`, `{theme: true}` (le thème intégré sur chaque page), `{title_template: \"%s · Boutique\" base_url: \"https://boutique.example.com\" locale: \"fr_FR\" twitter: \"@boutique\" site_name: \"Boutique\"}` (le SEO de chaque page, voir `page`), `{secret: \"...\"}` (la clé qui signe les sessions, à la place d'`APP_KEY` ; `{previous_secret: [...]}` pour les clés qu'elle remplace), `{session_ttl: 86400}` (la durée d'une session, en secondes), `{session: {store: :kv ttl: 86400}}` (les sessions, et les connexions d'`auth.accounts`, gardées sur le serveur dans le stockage clé-valeur : le cookie ne contient qu'un id tiré au hasard ; `:cookie`, par défaut, les garde dans leur cookie signé), `{tls: {cert: \"cert.pem\" key: \"key.pem\"}}` (HTTPS et HTTP/2 servis par le serveur lui-même, à partir de deux fichiers PEM ; `TLS_CERT` et `TLS_KEY` l'emportent ; en option `http2: false`, `http3: true` (HTTP/3 aussi, sur le port UDP du même numéro, avec un `facile` compilé avec `--features http3`), `redirect: 80` pour un port qui renvoie le HTTP en clair vers HTTPS, `challenges: \"/var/www/acme\"` pour les fichiers d'un outil de certificats)."),
    host!("database", "database(app url)", 2, 2, database,
        "The database: `memory://`, `memory://app.facile` (kept in a file), `sqlite://app.db`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (Nuage DB: `nuage(app \"data\")`). `DATABASE_URL` wins when it is set.",
        "La base de données : `memory://`, `memory://app.facile` (gardée dans un fichier), `sqlite://app.db`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (Nuage DB : `nuage(app \"data\")`). `DATABASE_URL` l'emporte s'il est défini."),
];
