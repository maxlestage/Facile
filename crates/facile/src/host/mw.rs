//! `mw`: the middlewares written in Rust, as fast as the engine.
//!
//! `middleware(app mw.cors(["*"]))`. They wrap the middlewares written in
//! Rythme: those that can refuse a request (limits, authentication, WAF) run
//! before the cache and the handlers, those that add headers run on every
//! response, cached ones included.

use facile_core::host;
use facile_core::util::{self, error, int_arg, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

fn native(kind: &str, mut fields: Vec<(&str, Value)>) -> Value {
    fields.insert(0, ("native", util::sym(kind)));
    fields.push(("scope", Value::text("")));
    util::record(fields)
}

fn opts(a: &[Value], i: usize) -> Value {
    match a.get(i) {
        Some(v @ Value::Record(_)) => v.clone(),
        _ => util::record(vec![]),
    }
}

fn security_headers(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("security_headers", vec![("options", opts(a, 0))]))
}

fn cors(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let origins = match a.first() {
        None => Value::list(vec![Value::text("*")]),
        Some(Value::Text(t)) => Value::list(vec![Value::text(t)]),
        Some(l @ Value::List(_)) => l.clone(),
        Some(_) => {
            return Err(error(
                "mw.cors",
                tr(
                    "give the allowed origins: `[\"https://a.fr\"]` or `\"*\"`",
                    "donnez les origines permises : `[\"https://a.fr\"]` ou `\"*\"`",
                ),
                span,
            ))
        }
    };
    Ok(native("cors", vec![("origins", origins), ("options", opts(a, 1))]))
}

fn rate_limit(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let n = int_arg(a, 0, "mw.rate_limit", span)?;
    if n <= 0 {
        return Err(error(
            "mw.rate_limit",
            tr("the limit is a number of requests per minute, above 0", "la limite est un nombre de requêtes par minute, au-dessus de 0"),
            span,
        ));
    }
    Ok(native("rate_limit", vec![("per_minute", Value::Int(n)), ("options", opts(a, 1))]))
}

fn logger(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("logger", vec![]))
}

fn compress(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("compress", vec![]))
}

fn request_id(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("request_id", vec![]))
}

fn timing(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("timing", vec![]))
}

fn basic_auth(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let user = text_arg(a, 0, "mw.basic_auth", span)?;
    let pass = text_arg(a, 1, "mw.basic_auth", span)?;
    Ok(native("basic_auth", vec![("user", Value::text(user)), ("password", Value::text(pass)), ("realm", Value::text("Facile"))]))
}

fn bearer(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let token = text_arg(a, 0, "mw.bearer", span)?;
    if token.len() < 16 {
        return Err(error(
            "mw.bearer",
            tr("a token of at least 16 characters, please", "un jeton d'au moins 16 caractères, s'il vous plaît"),
            span,
        ));
    }
    Ok(native("bearer", vec![("token", Value::text(token))]))
}

fn body_limit(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let n = int_arg(a, 0, "mw.body_limit", span)?;
    Ok(native("body_limit", vec![("bytes", Value::Int(n.max(0)))]))
}

fn headers(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let r = util::record_arg(a, 0, "mw.headers", span)?;
    Ok(native("headers", vec![("headers", Value::Record(std::rc::Rc::new(r.clone())))]))
}

fn https(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("https", vec![]))
}

fn waf(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("waf", vec![]))
}

fn block_bots(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("block_bots", vec![]))
}

fn csrf(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("csrf", vec![]))
}

fn cache_control(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let v = text_arg(a, 0, "mw.cache_control", span)?;
    Ok(native("headers", vec![("headers", util::record(vec![("cache-control", Value::text(v))]))]))
}

/// The protections of `mw.shield`, by the names `without` takes.
pub const GUARDS: [&str; 12] = [
    "waf",
    "block_bots",
    "security_headers",
    "csrf",
    "rate_limit",
    "compress",
    "request_id",
    "https",
    "body_limit",
    "content_type",
    "auto_ban",
    "cookies",
];

/// Everything a production site wants, in one: WAF, attack robots blocked,
/// security headers, cross-site form checks, a rate limit, compression and
/// request ids. `{preset: :strict}` and `{preset: :api}` change the set.
fn shield(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: String, fr: String| Err(error("mw.shield", tr(&en, &fr), span));
    let options = match a.first() {
        None => return Ok(native("shield", vec![])),
        Some(Value::Record(r)) => r,
        Some(_) => {
            return wrong(
                "the options are a record: `mw.shield({preset: :strict rate_limit: 600})`".into(),
                "les options sont un enregistrement : `mw.shield({preset: :strict rate_limit: 600})`".into(),
            )
        }
    };
    for (k, v) in options.iter() {
        match (&**k, v) {
            ("preset", Value::Symbol(s)) if ["recommended", "strict", "api"].contains(&&*s.name()) => {}
            ("preset", _) => {
                return wrong(
                    "`preset` is :recommended (the default), :strict or :api".into(),
                    "`preset` vaut :recommended (par défaut), :strict ou :api".into(),
                )
            }
            ("without", Value::List(l)) => {
                for g in l.iter() {
                    let name = util::name_of(g).unwrap_or_else(|| g.display());
                    if !GUARDS.contains(&name.as_str()) {
                        let all = GUARDS.map(|g| format!(":{g}")).join(" ");
                        return wrong(
                            format!("`{name}` is not a protection of the shield: `without` takes {all}"),
                            format!("`{name}` n'est pas une protection du bouclier : `without` prend {all}"),
                        );
                    }
                }
            }
            ("without", _) => {
                return wrong(
                    "`without` is a list of protections to leave out: `{without: [:block_bots :csrf]}`".into(),
                    "`without` est une liste de protections à retirer : `{without: [:block_bots :csrf]}`".into(),
                )
            }
            ("rate_limit" | "body_limit", Value::Int(n)) if *n > 0 => {}
            ("rate_limit", _) => {
                return wrong(
                    "`rate_limit` is a number of requests per minute and per address, above 0".into(),
                    "`rate_limit` est un nombre de requêtes par minute et par adresse, au-dessus de 0".into(),
                )
            }
            ("body_limit", _) => {
                return wrong(
                    "`body_limit` is a number of bytes, above 0: `{body_limit: 1000000}`".into(),
                    "`body_limit` est un nombre d'octets, au-dessus de 0 : `{body_limit: 1000000}`".into(),
                )
            }
            ("csp", Value::Text(t)) if !crate::http::breaks_line(t) => {}
            ("csp", _) => {
                return wrong(
                    "`csp` is the Content-Security-Policy, as a text on one line".into(),
                    "`csp` est la Content-Security-Policy, en texte sur une ligne".into(),
                )
            }
            ("log", Value::Bool(_)) => {}
            ("log", _) => return wrong("`log` is `true` or `false`".into(), "`log` vaut `true` ou `false`".into()),
            (other, _) => {
                return wrong(
                    format!(
                    "`{other}` is not an option of the shield: it takes `preset`, `without`, `rate_limit`, `body_limit`, `csp` and `log`"
                ),
                    format!(
                    "`{other}` n'est pas une option du bouclier : il prend `preset`, `without`, `rate_limit`, `body_limit`, `csp` et `log`"
                ),
                )
            }
        }
    }
    Ok(native("shield", vec![("options", a[0].clone())]))
}

/// `mw.idempotency({ttl: 3600})`: a POST or PATCH sent again with the same
/// `Idempotency-Key` gets the first answer again.
fn idempotency(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: &str, fr: &str| Err(error("mw.idempotency", tr(en, fr), span));
    match a.first() {
        None => {}
        Some(Value::Record(r)) => {
            for (k, v) in r.iter() {
                match (&**k, v) {
                    ("ttl", Value::Int(n)) if *n > 0 => {}
                    ("ttl", _) => {
                        return wrong(
                            "`ttl` is how long an answer is kept, in seconds, above 0: `{ttl: 3600}`",
                            "`ttl` est la durée de garde d'une réponse, en secondes, au-dessus de 0 : `{ttl: 3600}`",
                        )
                    }
                    _ => {
                        return wrong(
                            "the only option is `ttl`: `mw.idempotency({ttl: 3600})`",
                            "la seule option est `ttl` : `mw.idempotency({ttl: 3600})`",
                        )
                    }
                }
            }
        }
        Some(_) => {
            return wrong(
                "the options are a record: `mw.idempotency({ttl: 3600})`",
                "les options sont un enregistrement : `mw.idempotency({ttl: 3600})`",
            )
        }
    }
    Ok(native("idempotency", vec![("options", opts(a, 0))]))
}

pub static MW: &[Builtin] = &[
    host!("security_headers", "mw.security_headers(options)", 0, 1, security_headers,
        "Security headers: Content-Security-Policy (WebAssembly allowed), HSTS, X-Content-Type-Options, X-Frame-Options, Referrer-Policy, Permissions-Policy, Cross-Origin-Opener-Policy. Options: `{csp: \"...\"}`.",
        "Les en-têtes de sécurité : Content-Security-Policy (WebAssembly permis), HSTS, X-Content-Type-Options, X-Frame-Options, Referrer-Policy, Permissions-Policy, Cross-Origin-Opener-Policy. Options : `{csp: \"...\"}`."),
    host!("cors", "mw.cors(origins options)", 0, 2, cors,
        "CORS: the origins allowed to call the API (`\"*\"` for all), and the answers to preflight requests.",
        "CORS : les origines autorisées à appeler l'API (`\"*\"` pour toutes), et les réponses aux requêtes préalables."),
    host!("rate_limit", "mw.rate_limit(per_minute)", 1, 2, rate_limit,
        "At most this many requests per minute and per address; then 429 with Retry-After.",
        "Au plus ce nombre de requêtes par minute et par adresse ; ensuite 429 avec Retry-After."),
    host!("logger", "mw.logger()", 0, 0, logger,
        "A line per request on the standard output: method, path, status, duration.",
        "Une ligne par requête sur la sortie standard : méthode, chemin, statut, durée."),
    host!("compress", "mw.compress()", 0, 0, compress,
        "Gzip for texts, JSON, SVG and WebAssembly when the browser accepts it (computed once for cached responses).",
        "Gzip pour les textes, le JSON, le SVG et le WebAssembly quand le navigateur l'accepte (calculé une fois pour les réponses en cache)."),
    host!("request_id", "mw.request_id()", 0, 0, request_id,
        "An `X-Request-Id` on every response (the one received, or a new one).",
        "Un `X-Request-Id` sur chaque réponse (celui reçu, ou un nouveau)."),
    host!("timing", "mw.timing()", 0, 0, timing,
        "A `Server-Timing` header: the time spent on the request, shown by the browsers' tools.",
        "Un en-tête `Server-Timing` : le temps passé sur la requête, affiché par les outils des navigateurs."),
    host!("basic_auth", "mw.basic_auth(user password)", 2, 2, basic_auth,
        "HTTP Basic authentication (compared in constant time). For part of a site: give it to a route, or to an application put under a prefix by `mount`.",
        "L'authentification HTTP Basic (comparée en temps constant). Pour une partie du site : donnez-la à une route, ou à une application placée sous un préfixe par `mount`."),
    host!("bearer", "mw.bearer(token)", 1, 1, bearer,
        "Requires `Authorization: Bearer <token>` (compared in constant time). For part of a site: give it to a route, or to an application put under a prefix by `mount`.",
        "Exige `Authorization: Bearer <jeton>` (comparé en temps constant). Pour une partie du site : donnez-le à une route, ou à une application placée sous un préfixe par `mount`."),
    host!("body_limit", "mw.body_limit(bytes)", 1, 1, body_limit,
        "Refuses bodies larger than this (413).", "Refuse les corps plus grands que cela (413)."),
    host!("headers", "mw.headers(headers)", 1, 1, headers,
        "Headers added to every response: `mw.headers({\"x-powered-by\": \"Facile\"})`.", "Des en-têtes ajoutés à chaque réponse : `mw.headers({\"x-powered-by\": \"Facile\"})`."),
    host!("cache_control", "mw.cache_control(value)", 1, 1, cache_control,
        "A `Cache-Control` header on every response.", "Un en-tête `Cache-Control` sur chaque réponse."),
    host!("https", "mw.https()", 0, 0, https,
        "Behind a proxy (Heroku), redirects `http://` to `https://` in production. A server that speaks HTTPS itself (`settings(app {tls: ...})`) redirects from its plain port: `{tls: {... redirect: 80}}`.", "Derrière un proxy (Heroku), redirige `http://` vers `https://` en production. Un serveur qui parle HTTPS lui-même (`settings(app {tls: ...})`) redirige depuis son port en clair : `{tls: {... redirect: 80}}`."),
    host!("waf", "mw.waf()", 0, 0, waf,
        "A web application firewall: refuses SQL injections, XSS, path traversal, Log4Shell and command injections in paths and queries (403).",
        "Un pare-feu applicatif : refuse les injections SQL, le XSS, la remontée de dossiers, Log4Shell et les injections de commandes dans les chemins et les requêtes (403)."),
    host!("block_bots", "mw.block_bots()", 0, 0, block_bots,
        "Refuses attack robots and the paths they probe (`/.env`, `/wp-admin`...).", "Refuse les robots d'attaque et les chemins qu'ils sondent (`/.env`, `/wp-admin`...)."),
    host!("csrf", "mw.csrf()", 0, 0, csrf,
        "Refuses POST, PUT, PATCH and DELETE requests sent by another site (Origin and Sec-Fetch-Site checked).",
        "Refuse les requêtes POST, PUT, PATCH et DELETE envoyées par un autre site (Origin et Sec-Fetch-Site vérifiés)."),
    host!("idempotency", "mw.idempotency(options)", 0, 1, idempotency,
        "A POST or PATCH carrying an `Idempotency-Key` header runs once: sent again, it gets the first answer, marked `Idempotent-Replayed: true`. Kept 24 hours (`{ttl: seconds}`), shared by the workers. The same key with another request: 422; while the first one runs: 409.",
        "Un POST ou PATCH portant un en-tête `Idempotency-Key` ne s'exécute qu'une fois : renvoyé, il reçoit la première réponse, marquée `Idempotent-Replayed: true`. Gardée 24 heures (`{ttl: secondes}`), partagée par les workers. La même clé avec une autre requête : 422 ; pendant que la première s'exécute : 409."),
    host!("shield", "mw.shield(options)", 0, 1, shield,
        "All the protections at once: WAF, robots, security headers, CSRF, 300 requests a minute, compression, request ids. Options: `{preset: :strict}` (HTTPS, automatic bans, tighter limits and headers) or `{preset: :api}` (JSON only, no CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}`, `{body_limit: 1000000}`, `{csp: \"...\"}`, `{log: true}` (a line per refused request).",
        "Toutes les protections d'un coup : WAF, robots, en-têtes de sécurité, CSRF, 300 requêtes par minute, compression, identifiants de requête. Options : `{preset: :strict}` (HTTPS, bannissements automatiques, limites et en-têtes plus stricts) ou `{preset: :api}` (JSON seulement, sans CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}`, `{body_limit: 1000000}`, `{csp: \"...\"}`, `{log: true}` (une ligne par requête refusée)."),
];
