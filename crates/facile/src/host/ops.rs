//! Operations, asked on the application: `app("Tasks") |> health() |>
//! metrics() |> api_docs("Tasks API") |> pwa({name: "Tasks"})`.
//!
//! Each function writes what it was asked in the application's field
//! `ops`; the server reads it when it loads the application
//! ([`crate::ops::prepare`]) and serves the routes with the handlers below.
//! They belong to the application that is served: an application mounted
//! in another one with `mount` does not bring them.

use std::rc::Rc;

use facile_core::host;
use facile_core::util::{self, error, field, name_arg, name_of, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Value};

use super::app::app_arg;
use super::respond::response_value;

/// The application with `value` asked under `key`.
fn ask(app: &Record, key: &str, value: Value) -> Value {
    let mut asked = match app.get("ops") {
        Some(Value::Record(r)) => (**r).clone(),
        _ => Record::new(),
    };
    asked.set(Rc::from(key), value);
    util::with_field(app, "ops", Value::Record(Rc::new(asked)))
}

/// A path where Facile serves something itself: `/health`, without parameters.
fn path_of(v: &Value, f: &str, span: Span) -> Fallible<String> {
    let fixed = match v {
        Value::Text(p) => crate::router::Pattern::parse(p).is_ok_and(|p| p.is_static()),
        _ => false,
    };
    if !fixed {
        return Err(error(
            f,
            tr(
                &format!("the path is a text that starts with `/`, without parameters (`\"/health\"`), not {}", util::short(v)),
                &format!("le chemin est un texte qui commence par `/`, sans paramètres (`\"/health\"`), pas {}", util::short(v)),
            ),
            span,
        ));
    }
    Ok(v.display())
}

/// What an option may be.
#[derive(Clone, Copy, PartialEq)]
enum Is {
    /// A text or a symbol.
    Name,
    Flag,
    List,
    Record,
    /// A path, or `false`.
    PathOrNot,
    Any,
}

/// Checks the options given to `f`: each one is known, and of its type.
fn check(options: &Record, f: &str, known: &[(&str, Is)], span: Span) -> Fallible<()> {
    for (k, v) in options.iter() {
        let Some((_, is)) = known.iter().find(|(name, _)| **name == **k) else {
            let names: Vec<&str> = known.iter().map(|(n, _)| *n).collect();
            return Err(error(
                f,
                tr(
                    &format!("`{k}` is not one of its options: {}", names.join(", ")),
                    &format!("`{k}` n'est pas l'une de ses options : {}", names.join(", ")),
                ),
                span,
            ));
        };
        // `Some(x)` is `x`, `None` and `()` are an option left out (`env("X")` gives them).
        let v = match v {
            Value::Variant(var) if util::variant_name(v).as_deref() == Some("Some") => &var.fields[0],
            Value::Variant(_) if util::variant_name(v).as_deref() == Some("None") => continue,
            Value::Unit => continue,
            v => v,
        };
        let (ok, en, fr) = match is {
            Is::Name => (matches!(v, Value::Text(_) | Value::Symbol(_)), "a text", "un texte"),
            Is::Flag => (matches!(v, Value::Bool(_)), "true or false", "true ou false"),
            Is::List => (matches!(v, Value::List(_)), "a list", "une liste"),
            Is::Record => (matches!(v, Value::Record(_)), "a record", "un enregistrement"),
            Is::PathOrNot => (
                matches!(v, Value::Bool(false)) || matches!(v, Value::Text(p) if p.starts_with('/')),
                "a path or false",
                "un chemin ou false",
            ),
            Is::Any => (true, "", ""),
        };
        if !ok {
            return Err(error(
                f,
                tr(&format!("`{k}` must be {en}, not {}", util::short(v)), &format!("`{k}` doit être {fr}, pas {}", util::short(v))),
                span,
            ));
        }
    }
    Ok(())
}

/// The options: the record at `i`, or none.
fn options_arg(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<Record> {
    match a.get(i) {
        None | Some(Value::Unit) => Ok(Record::new()),
        Some(Value::Record(r)) => Ok((**r).clone()),
        Some(v) => Err(error(
            f,
            tr(
                &format!("the options are a record (`{{...}}`), not {}", util::short(v)),
                &format!("les options sont un enregistrement (`{{...}}`), pas {}", util::short(v)),
            ),
            span,
        )),
    }
}

/// `health(app)` or `health(app "/healthz")`.
fn health(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "health", span)?;
    let path = match a.get(1) {
        Some(p) => path_of(p, "health", span)?,
        None => "/health".into(),
    };
    Ok(ask(app, "health", Value::text(&path)))
}

/// `metrics(app)`, `metrics(app "/metrics")`, `metrics(app "/metrics" {token: "..."})`.
fn metrics(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "metrics", span)?;
    let (path, options) = match a.get(1) {
        Some(Value::Record(_)) if a.len() == 2 => ("/metrics".to_string(), options_arg(a, 1, "metrics", span)?),
        Some(p) => (path_of(p, "metrics", span)?, options_arg(a, 2, "metrics", span)?),
        None => ("/metrics".to_string(), Record::new()),
    };
    check(&options, "metrics", &[("token", Is::Name)], span)?;
    let token = super::page::opt_text(&Value::Record(Rc::new(options)), "token").unwrap_or_default();
    Ok(ask(app, "metrics", util::record(vec![("path", Value::text(&path)), ("token", Value::text(&token))])))
}

/// `api_docs(app "Tasks API")`, `api_docs(app "Tasks API" {version: "2.0.0"})`.
fn api_docs(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "api_docs", span)?;
    let (title, mut options) = match a.get(1) {
        Some(Value::Record(_)) if a.len() == 2 => (None, options_arg(a, 1, "api_docs", span)?),
        Some(_) => (Some(text_arg(a, 1, "api_docs", span)?), options_arg(a, 2, "api_docs", span)?),
        None => (None, Record::new()),
    };
    check(
        &options,
        "api_docs",
        &[("path", Is::Name), ("docs", Is::PathOrNot), ("version", Is::Name), ("description", Is::Name), ("title", Is::Name)],
        span,
    )?;
    if let Some(p) = options.get("path") {
        path_of(p, "api_docs", span)?;
    }
    if let Some(p @ Value::Text(_)) = options.get("docs") {
        path_of(p, "api_docs", span)?;
    }
    if let Some(t) = title {
        options.set(Rc::from("title"), Value::text(t));
    }
    Ok(ask(app, "api_docs", Value::Record(Rc::new(options))))
}

const DESCRIBE: &[(&str, Is)] = &[
    ("summary", Is::Name),
    ("description", Is::Name),
    ("tags", Is::Any),
    ("query", Is::Record),
    ("body", Is::Any),
    ("returns", Is::Any),
    ("responses", Is::Record),
    ("deprecated", Is::Flag),
    ("hidden", Is::Flag),
    ("operation_id", Is::Name),
];

/// `describe(app :get "/stats" {summary: "Statistics" tags: ["stats"]})`.
fn describe(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "describe", span)?;
    let method = name_arg(a, 1, "describe", span)?.to_ascii_lowercase();
    let path = text_arg(a, 2, "describe", span)?;
    let said = match &a[3] {
        Value::Record(r) => (**r).clone(),
        // A text alone is the summary.
        Value::Text(t) => {
            let mut r = Record::new();
            r.set(Rc::from("summary"), Value::text(t));
            r
        }
        v => {
            return Err(error(
                "describe",
                tr(
                    &format!("the description is a record (`{{summary: \"Statistics\" tags: [\"stats\"]}}`), not {}", util::short(v)),
                    &format!(
                        "la description est un enregistrement (`{{summary: \"Statistiques\" tags: [\"stats\"]}}`), pas {}",
                        util::short(v)
                    ),
                ),
                span,
            ))
        }
    };
    check(&said, "describe", DESCRIBE, span)?;
    let same_path = |p: &str| p == path || (p.len() > 1 && p.trim_end_matches('/') == path.trim_end_matches('/'));
    let mut found = false;
    let routes: Vec<Value> = match app.get("routes") {
        Some(Value::List(l)) => l
            .iter()
            .map(|r| {
                let here = field(r, "method").and_then(name_of).is_some_and(|m| m == method)
                    && field(r, "path").is_some_and(|p| same_path(&p.display()));
                match r {
                    Value::Record(route) if here => {
                        found = true;
                        // What was said before stays, unless it is said again.
                        let mut doc = match route.get("doc") {
                            Some(Value::Record(d)) => (**d).clone(),
                            _ => Record::new(),
                        };
                        for (k, v) in said.iter() {
                            doc.set(k.clone(), v.clone());
                        }
                        util::with_field(route, "doc", Value::Record(Rc::new(doc)))
                    }
                    r => r.clone(),
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    if !found {
        let m = method.to_ascii_uppercase();
        return Err(error(
            "describe",
            tr(
                &format!("the application has no route `{m} {path}` yet: add the route first, then describe it (`on_get(app \"/stats\" stats) |> describe(:get \"/stats\" {{...}})`)"),
                &format!("l'application n'a pas encore de route `{m} {path}` : ajoutez d'abord la route, puis décrivez-la (`on_get(app \"/stats\" stats) |> describe(:get \"/stats\" {{...}})`)"),
            ),
            span,
        ));
    }
    Ok(util::with_field(app, "routes", Value::list(routes)))
}

const PWA: &[(&str, Is)] = &[
    ("name", Is::Name),
    ("short_name", Is::Name),
    ("description", Is::Name),
    ("theme_color", Is::Name),
    ("background_color", Is::Name),
    ("icons", Is::List),
    ("start_url", Is::Name),
    ("display", Is::Name),
    ("scope", Is::Name),
    ("id", Is::Name),
    ("orientation", Is::Name),
    ("lang", Is::Name),
    ("dir", Is::Name),
    ("categories", Is::List),
    ("shortcuts", Is::List),
    ("screenshots", Is::List),
    ("offline", Is::Name),
    ("precache", Is::List),
    ("network_only", Is::List),
];

/// `pwa(app {name: "Tasks" theme_color: "#6d4aff"})`.
fn pwa(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "pwa", span)?;
    let options = options_arg(a, 1, "pwa", span)?;
    check(&options, "pwa", PWA, span)?;
    const ICON: &[(&str, Is)] = &[("src", Is::Name), ("sizes", Is::Name), ("type", Is::Name), ("purpose", Is::Name)];
    const SHORTCUT: &[(&str, Is)] =
        &[("name", Is::Name), ("url", Is::Name), ("short_name", Is::Name), ("description", Is::Name), ("icons", Is::List)];
    const SCREENSHOT: &[(&str, Is)] =
        &[("src", Is::Name), ("sizes", Is::Name), ("type", Is::Name), ("form_factor", Is::Name), ("label", Is::Name)];
    let records = |list: &Record, key: &str, fields: &[(&str, Is)], needed: &[&str], en: &str, fr: &str| -> Fallible<()> {
        let Some(Value::List(entries)) = list.get(key) else { return Ok(()) };
        for entry in entries.iter() {
            let ok = match entry {
                Value::Record(r) => {
                    check(r, "pwa", fields, span)?;
                    needed.iter().all(|k| r.get(k).is_some())
                }
                _ => false,
            };
            if !ok {
                let said = util::short(entry);
                return Err(error("pwa", tr(&format!("{en}, not {said}"), &format!("{fr}, pas {said}")), span));
            }
        }
        Ok(())
    };
    let icon_en = "an icon is a record with its address (`{src: \"/icon-192.png\" sizes: \"192x192\"}`)";
    let icon_fr = "une icône est un enregistrement avec son adresse (`{src: \"/icon-192.png\" sizes: \"192x192\"}`)";
    records(&options, "icons", ICON, &["src"], icon_en, icon_fr)?;
    records(
        &options,
        "shortcuts",
        SHORTCUT,
        &["name", "url"],
        "a shortcut is a record with its name and its page (`{name: \"New task\" url: \"/tasks/new\"}`)",
        "un raccourci est un enregistrement avec son nom et sa page (`{name: \"Nouvelle tâche\" url: \"/taches/nouvelle\"}`)",
    )?;
    if let Some(Value::List(shortcuts)) = options.get("shortcuts") {
        for shortcut in shortcuts.iter() {
            if let Value::Record(r) = shortcut {
                records(r, "icons", ICON, &["src"], icon_en, icon_fr)?;
            }
        }
    }
    records(
        &options,
        "screenshots",
        SCREENSHOT,
        &["src", "sizes"],
        "a screenshot is a record with its address and its size (`{src: \"/phone.png\" sizes: \"780x1688\" form_factor: :narrow}`)",
        "une capture est un enregistrement avec son adresse et sa taille (`{src: \"/telephone.png\" sizes: \"780x1688\" form_factor: :narrow}`)",
    )?;
    Ok(ask(app, "pwa", Value::Record(Rc::new(options))))
}

pub static OPS: &[Builtin] = &[
    host!("health", "health(app path)", 1, 2, health,
        "A health check: `GET /health` (or the path given) answers 200 with `{\"status\": \"ok\", \"database\": {\"kind\": \"postgres\", \"ok\": true}, \"uptime_seconds\": 42, \"facile\": \"...\"}`, and 503 when the database does not answer.",
        "Un bilan de santé : `GET /health` (ou le chemin donné) répond 200 avec `{\"status\": \"ok\", \"database\": {\"kind\": \"postgres\", \"ok\": true}, \"uptime_seconds\": 42, \"facile\": \"...\"}`, et 503 quand la base ne répond pas."),
    host!("metrics", "metrics(app path options)", 1, 3, metrics,
        "Counts every request (by status class, with a duration histogram) and serves the counts in Prometheus' text format at `GET /metrics` (or the path given), to this machine only, or with `Authorization: Bearer <token>` when `METRICS_TOKEN` (or the option `{token: \"...\"}`) is set.",
        "Compte chaque requête (par classe de statut, avec un histogramme des durées) et sert les compteurs au format texte de Prometheus sur `GET /metrics` (ou le chemin donné), à cette machine seulement, ou avec `Authorization: Bearer <jeton>` quand `METRICS_TOKEN` (ou l'option `{token: \"...\"}`) est défini."),
    host!("api_docs", "api_docs(app title options)", 1, 3, api_docs,
        "Documents the API: `GET /openapi.json` is an OpenAPI 3.1 document built from the routes (those of each `resource` with the schema of its model), `GET /docs` shows it with Swagger UI. Options: `{path: \"/openapi.json\" docs: \"/docs\" version: \"1.0.0\" description: \"...\"}`.",
        "Documente l'API : `GET /openapi.json` est un document OpenAPI 3.1 construit à partir des routes (celles de chaque `resource` avec le schéma de son modèle), `GET /docs` le montre avec Swagger UI. Options : `{path: \"/openapi.json\" docs: \"/docs\" version: \"1.0.0\" description: \"...\"}`."),
    host!("describe", "describe(app method path description)", 4, 4, describe,
        "Describes a route for the API documentation: `describe(app :get \"/stats\" {summary: \"Statistics\" tags: [\"stats\"]})`. Also `description`, `query: {q: \"...\"}`, `body: model`, `returns: model`, `responses: {\"404\": \"...\"}`, `deprecated: true`, `hidden: true`.",
        "Décrit une route pour la documentation de l'API : `describe(app :get \"/stats\" {summary: \"Statistiques\" tags: [\"stats\"]})`. Aussi `description`, `query: {q: \"...\"}`, `body: modèle`, `returns: modèle`, `responses: {\"404\": \"...\"}`, `deprecated: true`, `hidden: true`."),
    host!("pwa", "pwa(app options)", 1, 2, pwa,
        "An installable application that works offline: serves the web app manifest (`/manifest.webmanifest`) and a service worker (`/sw.js`), and every `page` links them. Options: `{name short_name description theme_color background_color icons: [{src sizes type purpose}] start_url display scope id orientation lang dir categories shortcuts: [{name url short_name description icons}] screenshots: [{src sizes type form_factor label}] offline precache: [...] network_only: [...]}`.",
        "Une application installable qui marche hors ligne : sert le manifeste (`/manifest.webmanifest`) et un service worker (`/sw.js`), et chaque `page` les relie. Options : `{name short_name description theme_color background_color icons: [{src sizes type purpose}] start_url display scope id orientation lang dir categories shortcuts: [{name url short_name description icons}] screenshots: [{src sizes type form_factor label}] offline precache: [...] network_only: [...]}`."),
];

// ----- the handlers of the routes Facile serves itself ---------------------

const JSON: &str = "application/json";

fn headers(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn missing() -> Value {
    response_value(404, headers(&[("content-type", JSON)]), "{\"error\":\"not found\"}")
}

fn health_handler(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    // It asks the database and reads the clock: never kept.
    util::mark_impure();
    let (status, body) = crate::ops::health(crate::orm::kind(), crate::ops::database_ok(), crate::ops::uptime_seconds());
    Ok(response_value(status, headers(&[("content-type", JSON), ("cache-control", "no-store")]), &body))
}

fn metrics_handler(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let served = crate::ops::served();
    // Reading the request marks the response as one that is never kept.
    let allowed = super::request::current("metrics", span, |r| crate::ops::metrics_allowed(r, served.metrics_token.as_deref()))?;
    if !allowed {
        let message = tr(
            "the metrics answer this machine, or `Authorization: Bearer <token>` when METRICS_TOKEN is set",
            "les métriques répondent à cette machine, ou à `Authorization: Bearer <jeton>` quand METRICS_TOKEN est défini",
        );
        let body = serde_json::json!({ "error": message }).to_string();
        return Ok(response_value(403, headers(&[("content-type", JSON), ("cache-control", "no-store")]), &body));
    }
    Ok(response_value(
        200,
        headers(&[("content-type", "text/plain; version=0.0.4"), ("cache-control", "no-store")]),
        &crate::ops::prometheus(),
    ))
}

fn openapi_handler(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(match &crate::ops::served().docs {
        Some(d) => response_value(200, headers(&[("content-type", JSON)]), &d.json),
        None => missing(),
    })
}

fn docs_handler(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(match &crate::ops::served().docs {
        Some(d) => response_value(200, headers(&[("content-type", "text/html; charset=utf-8"), (crate::csp::POLICY, &d.policy)]), &d.page),
        None => missing(),
    })
}

fn manifest_handler(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    let served = crate::ops::served();
    let Some(pwa) = &served.pwa else { return Ok(missing()) };
    // `/fr/manifest.webmanifest`: the application starts on the French page.
    let lang = match a.first().and_then(|req| field(req, "params")).and_then(|p| field(p, "lang")) {
        Some(l) => l.display(),
        None => pwa.lang.clone(),
    };
    if !crate::pwa::valid_lang(&lang) {
        return Ok(missing());
    }
    Ok(response_value(
        200,
        headers(&[("content-type", "application/manifest+json"), ("cache-control", "no-cache")]),
        &pwa.manifest_for(&lang),
    ))
}

fn worker_handler(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(match &crate::ops::served().pwa {
        Some(p) => {
            response_value(200, headers(&[("content-type", "text/javascript; charset=utf-8"), ("cache-control", "no-cache")]), &p.worker)
        }
        None => missing(),
    })
}

macro_rules! handler {
    ($name:ident, $f:path, $en:literal) => {
        pub static $name: Builtin = host!("facile", "facile(req)", 1, 1, $f, $en, $en);
    };
}

handler!(HEALTH, health_handler, "The handler of the health check.");
handler!(METRICS, metrics_handler, "The handler of the metrics.");
handler!(OPENAPI, openapi_handler, "The handler of the OpenAPI document.");
handler!(DOCS, docs_handler, "The handler of the API documentation page.");
handler!(MANIFEST, manifest_handler, "The handler of the web app manifest.");
handler!(WORKER, worker_handler, "The handler of the service worker.");
