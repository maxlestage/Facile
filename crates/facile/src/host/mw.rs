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

/// The items of an option that takes a text or a list of texts (and
/// symbols, by their names): `None` when it is something else.
fn items(v: &Value) -> Option<Vec<String>> {
    let one = |x: &Value| match x {
        Value::Text(t) => Some(t.to_string()),
        Value::Symbol(s) => Some(s.name().to_string()),
        _ => None,
    };
    match v {
        Value::List(l) => l.iter().map(one).collect(),
        other => one(other).map(|t| vec![t]),
    }
}

/// `{per_second: 20 burst: 100}` or `{per_minute: 600}`: what is wrong with it, if anything.
fn check_rate(r: &rythme::value::Record) -> Result<(), (String, String)> {
    let example = "`{per_second: 20 burst: 100}`";
    for (k, v) in r.iter() {
        match (&**k, v) {
            ("per_second" | "per_minute" | "burst", Value::Int(n)) if *n > 0 && *n <= 1_000_000 => {}
            ("per_second" | "per_minute" | "burst", _) => {
                return Err((
                    format!("`{k}` is a number of requests, between 1 and 1,000,000: {example}"),
                    format!("`{k}` est un nombre de requêtes, entre 1 et 1 000 000 : {example}"),
                ))
            }
            (other, _) => {
                return Err((
                    format!("a rate limit has no `{other}`: it takes `per_second` or `per_minute`, and `burst` ({example})"),
                    format!("une limite de débit n'a pas de `{other}` : elle prend `per_second` ou `per_minute`, et `burst` ({example})"),
                ))
            }
        }
    }
    match (r.get("per_second").is_some(), r.get("per_minute").is_some()) {
        (true, true) => Err((
            format!("give `per_second` or `per_minute`, not both: {example}"),
            format!("donnez `per_second` ou `per_minute`, pas les deux : {example}"),
        )),
        (false, false) => Err((
            format!("a rate limit says how many requests: `per_second` or `per_minute` ({example})"),
            format!("une limite de débit dit combien de requêtes : `per_second` ou `per_minute` ({example})"),
        )),
        _ => Ok(()),
    }
}

fn rate_limit(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match &a[0] {
        Value::Int(n) if *n > 0 => {}
        Value::Record(r) => check_rate(r).map_err(|(en, fr)| error("mw.rate_limit", tr(&en, &fr), span))?,
        _ => {
            return Err(error(
                "mw.rate_limit",
                tr(
                    "the limit is a number of requests per minute, above 0 (`mw.rate_limit(120)`), or a rate with a burst (`mw.rate_limit({per_second: 20 burst: 100})`)",
                    "la limite est un nombre de requêtes par minute, au-dessus de 0 (`mw.rate_limit(120)`), ou un débit avec une rafale (`mw.rate_limit({per_second: 20 burst: 100})`)",
                ),
                span,
            ))
        }
    }
    Ok(native("rate_limit", vec![("limit", a[0].clone()), ("options", opts(a, 1))]))
}

fn logger(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("logger", vec![]))
}

fn compress(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("compress", vec![]))
}

fn timeout(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match &a[0] {
        Value::Int(n) if *n >= 1 => {}
        Value::Float(x) if x.is_finite() && *x > 0.0 => {}
        _ => {
            return Err(error(
                "mw.timeout",
                tr(
                    "the time a request may take is a number of seconds, more than 0: `mw.timeout(10)`, `mw.timeout(0.5)`",
                    "le temps que peut prendre une requête est un nombre de secondes, plus que 0 : `mw.timeout(10)`, `mw.timeout(0.5)`",
                ),
                span,
            ))
        }
    }
    Ok(native("timeout", vec![("seconds", a[0].clone())]))
}

fn concurrency(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match &a[0] {
        Value::Int(n) if *n >= 1 => Ok(native("concurrency", vec![("limit", a[0].clone())])),
        _ => Err(error(
            "mw.concurrency",
            tr(
                "the most requests in progress at once is a whole number, 1 or more: `mw.concurrency(4)`",
                "le plus de requêtes en cours à la fois est un nombre entier, 1 ou plus : `mw.concurrency(4)`",
            ),
            span,
        )),
    }
}

fn decompress(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match a.first() {
        None => {}
        Some(Value::Record(r)) if r.iter().all(|(k, v)| &**k == "max" && matches!(v, Value::Int(n) if *n > 0)) => {}
        Some(_) => {
            return Err(error(
                "mw.decompress",
                tr(
                    "the only option is `max`, the most a body may hold once decompressed, in bytes: `mw.decompress({max: 10000000})` (the body limit when not given)",
                    "la seule option est `max`, ce que peut contenir un corps une fois décompressé, en octets : `mw.decompress({max: 10000000})` (la limite de corps par défaut)",
                ),
                span,
            ))
        }
    }
    let max = a.first().and_then(|o| facile_core::util::field(o, "max")).cloned().unwrap_or(Value::Unit);
    Ok(native("decompress", vec![("options", util::record(vec![("max", max)]))]))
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

fn waf(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match a.first() {
        None => return Ok(native("waf", vec![])),
        Some(Value::Record(r)) if r.iter().all(|(k, v)| &**k == "headers" && matches!(v, Value::Bool(_))) => {}
        Some(_) => {
            return Err(error(
                "mw.waf",
                tr(
                    "the only option is `headers`: `mw.waf({headers: false})` reads the path and the query only",
                    "la seule option est `headers` : `mw.waf({headers: false})` ne lit que le chemin et la requête",
                ),
                span,
            ))
        }
    }
    Ok(native("waf", vec![("options", a[0].clone())]))
}

fn block_bots(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("block_bots", vec![]))
}

/// An origin as browsers write it: `https://app.example.com`, without a path.
fn is_origin(o: &str) -> bool {
    let rest = o.strip_prefix("https://").or_else(|| o.strip_prefix("http://")).unwrap_or("");
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    !rest.is_empty() && !rest.contains(['/', '?', '#', ' ', '*', '@']) && !crate::http::breaks_line(rest)
}

/// What is wrong with `{trusted_origins: [...] exempt: [...]}`, if anything.
fn check_csrf(r: &rythme::value::Record) -> Result<(), (String, String)> {
    for (k, v) in r.iter() {
        match (&**k, items(v)) {
            ("trusted_origins", Some(origins)) if origins.iter().all(|o| is_origin(o)) => {}
            ("trusted_origins", _) => {
                return Err((
                    "`trusted_origins` lists the other origins allowed to write, each with its scheme and without a path: `{trusted_origins: [\"https://app.example.com\"]}`".into(),
                    "`trusted_origins` liste les autres origines autorisées à écrire, chacune avec son schéma et sans chemin : `{trusted_origins: [\"https://app.example.com\"]}`".into(),
                ))
            }
            ("exempt", Some(paths)) if paths.iter().all(|p| p.starts_with('/')) => {}
            ("exempt", _) => {
                return Err((
                    "`exempt` lists the paths that are not checked (and what is below them), each starting with `/`: `{exempt: [\"/webhooks\"]}`".into(),
                    "`exempt` liste les chemins qui ne sont pas vérifiés (et ce qui est dessous), chacun commençant par `/` : `{exempt: [\"/webhooks\"]}`".into(),
                ))
            }
            (other, _) => {
                return Err((
                    format!("the cross-site check has no `{other}`: it takes `trusted_origins` and `exempt`"),
                    format!("la vérification inter-sites n'a pas de `{other}` : elle prend `trusted_origins` et `exempt`"),
                ))
            }
        }
    }
    Ok(())
}

fn csrf(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    match a.first() {
        None => Ok(native("csrf", vec![])),
        Some(Value::Record(r)) => {
            check_csrf(r).map_err(|(en, fr)| error("mw.csrf", tr(&en, &fr), span))?;
            Ok(native("csrf", vec![("options", a[0].clone())]))
        }
        Some(_) => Err(error(
            "mw.csrf",
            tr(
                "the options are a record: `mw.csrf({trusted_origins: [\"https://app.example.com\"] exempt: [\"/webhooks\"]})`",
                "les options sont un enregistrement : `mw.csrf({trusted_origins: [\"https://app.example.com\"] exempt: [\"/webhooks\"]})`",
            ),
            span,
        )),
    }
}

fn etag(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(native("etag", vec![]))
}

/// What is wrong with a list of addresses, if anything: the first that is
/// neither an address, a network nor `:private`.
fn wrong_address(v: &Value) -> Option<String> {
    match items(v) {
        Some(list) => crate::guards::IpSet::parse(&list).err(),
        None => Some(v.display()),
    }
}

const ADDRESSES: &str = "`[\"203.0.113.7\" \"10.0.0.0/8\" \"2001:db8::/32\" :private]`";

/// `mw.ip_filter({allow: [...] deny: [...]})`.
fn ip_filter(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: String, fr: String| Err(error("mw.ip_filter", tr(&en, &fr), span));
    let Some(Value::Record(r)) = a.first() else {
        return wrong(
            format!("give the addresses let in, kept out, or both: `mw.ip_filter({{allow: {ADDRESSES} deny: [\"198.51.100.0/24\"]}})`"),
            format!(
                "donnez les adresses admises, refusées, ou les deux : `mw.ip_filter({{allow: {ADDRESSES} deny: [\"198.51.100.0/24\"]}})`"
            ),
        );
    };
    for (k, v) in r.iter() {
        match &**k {
            "allow" | "deny" => {
                if let Some(bad) = wrong_address(v) {
                    return wrong(
                        format!("`{bad}` is neither an address nor a network: `{k}` takes {ADDRESSES}"),
                        format!("`{bad}` n'est ni une adresse ni un réseau : `{k}` prend {ADDRESSES}"),
                    );
                }
            }
            other => {
                return wrong(
                    format!("`{other}` is not an option of the filter: it takes `allow` and `deny`"),
                    format!("`{other}` n'est pas une option du filtre : il prend `allow` et `deny`"),
                )
            }
        }
    }
    if r.is_empty() {
        return wrong(
            "an empty filter lets everyone in: give `allow`, `deny`, or both".into(),
            "un filtre vide laisse entrer tout le monde : donnez `allow`, `deny`, ou les deux".into(),
        );
    }
    Ok(native("ip_filter", vec![("options", a[0].clone())]))
}

/// `mw.host_filter(["example.com" "*.example.com"])`.
fn host_filter(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: String, fr: String| Err(error("mw.host_filter", tr(&en, &fr), span));
    let example = "`mw.host_filter([\"example.com\" \"*.example.com\" :localhost])`";
    let Some(names) = items(&a[0]).filter(|n| !n.is_empty()) else {
        return wrong(
            format!("give the names the site answers to: {example}"),
            format!("donnez les noms auxquels le site répond : {example}"),
        );
    };
    if let Err(bad) = crate::guards::Hosts::parse(&names, false) {
        return wrong(
            format!("`{bad}` is not the name of a host: write it without scheme nor path, `*.example.com` for the names below one ({example})"),
            format!("`{bad}` n'est pas un nom d'hôte : écrivez-le sans schéma ni chemin, `*.example.com` pour les noms sous un autre ({example})"),
        );
    }
    Ok(native("host_filter", vec![("hosts", a[0].clone())]))
}

/// A name of header, or of a field of a query: letters, digits, `-` and `_`.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `mw.api_key(keys {header: "x-api-key"})`.
fn api_key(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: &str, fr: &str| Err(error("mw.api_key", tr(en, fr), span));
    match items(&a[0]) {
        Some(keys) if !keys.is_empty() && keys.iter().all(|k| k.len() >= 16 && !crate::http::breaks_line(k)) => {}
        _ => {
            return wrong(
                "give the keys, each of at least 16 characters: `mw.api_key([key_of_ada key_of_grace])`, or one alone",
                "donnez les clés, chacune d'au moins 16 caractères : `mw.api_key([cle_d_ada cle_de_grace])`, ou une seule",
            )
        }
    }
    match a.get(1) {
        None => {}
        Some(Value::Record(r)) => {
            for (k, v) in r.iter() {
                match (&**k, v) {
                    ("header" | "query", Value::Text(name)) if plain_name(name) => {}
                    ("header", _) => {
                        return wrong(
                            "`header` is the name of the header that carries the key: `{header: \"x-api-key\"}`",
                            "`header` est le nom de l'en-tête qui porte la clé : `{header: \"x-api-key\"}`",
                        )
                    }
                    ("query", _) => {
                        return wrong(
                            "`query` is the name of the field of the address that may carry the key: `{query: \"api_key\"}`",
                            "`query` est le nom du champ de l'adresse qui peut porter la clé : `{query: \"api_key\"}`",
                        )
                    }
                    _ => {
                        return wrong(
                            "the options are `header` (the header that carries the key, `x-api-key` when not given) and `query` (a field of the address that may carry it too)",
                            "les options sont `header` (l'en-tête qui porte la clé, `x-api-key` par défaut) et `query` (un champ de l'adresse qui peut la porter aussi)",
                        )
                    }
                }
            }
        }
        Some(_) => {
            return wrong(
                "the options are a record: `mw.api_key(keys {header: \"x-api-key\"})`",
                "les options sont un enregistrement : `mw.api_key(cles {header: \"x-api-key\"})`",
            )
        }
    }
    Ok(native("api_key", vec![("keys", a[0].clone()), ("options", opts(a, 1))]))
}

/// Whether the environment asks for the maintenance: `MAINTENANCE` set to
/// something else than nothing, `0`, `false`, `off` or `no`.
fn maintenance_asked() -> bool {
    std::env::var("MAINTENANCE").is_ok_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no"))
}

/// `mw.maintenance({retry_after: 600 allow: [...] exempt: ["/health"]})`.
fn maintenance(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: String, fr: String| Err(error("mw.maintenance", tr(&en, &fr), span));
    let mut on = None;
    match a.first() {
        None => {}
        Some(Value::Record(r)) => {
            for (k, v) in r.iter() {
                match (&**k, v) {
                    ("on", Value::Bool(b)) => on = Some(*b),
                    ("on", _) => {
                        return wrong(
                            "`on` is `true` or `false`; without it, the `MAINTENANCE` variable of the environment decides".into(),
                            "`on` vaut `true` ou `false` ; sans lui, la variable d'environnement `MAINTENANCE` décide".into(),
                        )
                    }
                    ("retry_after", Value::Int(n)) if *n > 0 => {}
                    ("retry_after", _) => {
                        return wrong(
                            "`retry_after` is the number of seconds clients are told to wait, above 0: `{retry_after: 600}`".into(),
                            "`retry_after` est le nombre de secondes d'attente annoncé aux clients, au-dessus de 0 : `{retry_after: 600}`".into(),
                        )
                    }
                    ("message", Value::Text(_)) => {}
                    ("message", _) => {
                        return wrong(
                            "`message` is a text: `{message: \"Back at 6 pm.\"}`".into(),
                            "`message` est un texte : `{message: \"De retour à 18 h.\"}`".into(),
                        )
                    }
                    ("allow", v) => {
                        if let Some(bad) = wrong_address(v) {
                            return wrong(
                                format!("`{bad}` is neither an address nor a network: `allow` takes the addresses still let in, {ADDRESSES}"),
                                format!("`{bad}` n'est ni une adresse ni un réseau : `allow` prend les adresses encore admises, {ADDRESSES}"),
                            );
                        }
                    }
                    ("exempt", v) if items(v).is_some_and(|paths| paths.iter().all(|p| p.starts_with('/'))) => {}
                    ("exempt", _) => {
                        return wrong(
                            "`exempt` lists the paths still served (and what is below them), each starting with `/`: `{exempt: [\"/health\"]}`".into(),
                            "`exempt` liste les chemins encore servis (et ce qui est dessous), chacun commençant par `/` : `{exempt: [\"/health\"]}`".into(),
                        )
                    }
                    (other, _) => {
                        return wrong(
                            format!("`{other}` is not an option of the maintenance: it takes `on`, `retry_after`, `message`, `allow` and `exempt`"),
                            format!("`{other}` n'est pas une option de la maintenance : elle prend `on`, `retry_after`, `message`, `allow` et `exempt`"),
                        )
                    }
                }
            }
        }
        Some(_) => {
            return wrong(
                "the options are a record: `mw.maintenance({retry_after: 600 exempt: [\"/health\"]})`".into(),
                "les options sont un enregistrement : `mw.maintenance({retry_after: 600 exempt: [\"/health\"]})`".into(),
            )
        }
    }
    // Read once, when the application is loaded: the server starts in maintenance or not.
    let on = on.unwrap_or_else(maintenance_asked);
    Ok(native("maintenance", vec![("on", Value::Bool(on)), ("options", opts(a, 0))]))
}

/// The providers whose signatures are known by name.
const PROVIDERS: [&str; 4] = ["github", "stripe", "slack", "shopify"];

/// `mw.signature(secret {provider: :github})`.
fn signature(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let wrong = |en: String, fr: String| Err(error("mw.signature", tr(&en, &fr), span));
    let example = "`mw.signature(secret {provider: :github})`, `mw.signature(secret {header: \"x-signature\"})`";
    match a.first() {
        Some(Value::Text(secret)) if !secret.is_empty() => {}
        _ => {
            return wrong(
                format!("the first argument is the secret shared with the sender, a text that is not empty: {example}"),
                format!("le premier argument est le secret partagé avec l'expéditeur, un texte non vide : {example}"),
            )
        }
    }
    let Some(Value::Record(r)) = a.get(1) else {
        return wrong(
            format!("say whose signature it is, or which header carries it: {example}"),
            format!("dites de qui est la signature, ou quel en-tête la porte : {example}"),
        );
    };
    for (k, v) in r.iter() {
        match (&**k, v) {
            ("provider", Value::Symbol(p)) if PROVIDERS.contains(&&*p.name()) => {}
            ("provider", _) => {
                return wrong(
                    "`provider` is :github, :stripe, :slack or :shopify; for another sender, give `header` instead".into(),
                    "`provider` vaut :github, :stripe, :slack ou :shopify ; pour un autre expéditeur, donnez `header` à la place".into(),
                )
            }
            ("header" | "timestamp", Value::Text(name)) if plain_name(name) => {}
            ("header", _) => {
                return wrong(
                    "`header` is the name of the header that carries the signature: `{header: \"x-signature\"}`".into(),
                    "`header` est le nom de l'en-tête qui porte la signature : `{header: \"x-signature\"}`".into(),
                )
            }
            ("timestamp", _) => {
                return wrong(
                    "`timestamp` is the name of the header that carries the time of the signature, in seconds: `{timestamp: \"x-timestamp\"}` (then `<time>.<body>` is what is signed)".into(),
                    "`timestamp` est le nom de l'en-tête qui porte l'heure de la signature, en secondes : `{timestamp: \"x-timestamp\"}` (c'est alors `<heure>.<corps>` qui est signé)".into(),
                )
            }
            ("prefix", Value::Text(_)) => {}
            ("prefix", _) => {
                return wrong(
                    "`prefix` is what precedes the signature in its header: `{prefix: \"sha256=\"}`".into(),
                    "`prefix` est ce qui précède la signature dans son en-tête : `{prefix: \"sha256=\"}`".into(),
                )
            }
            ("encoding", Value::Symbol(e)) if ["hex", "base64"].contains(&&*e.name()) => {}
            ("encoding", _) => {
                return wrong(
                    "`encoding` is :hex (the default) or :base64".into(),
                    "`encoding` vaut :hex (par défaut) ou :base64".into(),
                )
            }
            ("tolerance", Value::Int(n)) if *n > 0 => {}
            ("tolerance", _) => {
                return wrong(
                    "`tolerance` is how old a signed time may be, in seconds, above 0: `{tolerance: 300}`".into(),
                    "`tolerance` est l'âge maximal d'une heure signée, en secondes, au-dessus de 0 : `{tolerance: 300}`".into(),
                )
            }
            (other, _) => {
                return wrong(
                    format!("`{other}` is not an option of the signature: it takes `provider`, or `header` with `prefix`, `encoding`, `timestamp` and `tolerance`"),
                    format!("`{other}` n'est pas une option de la signature : elle prend `provider`, ou `header` avec `prefix`, `encoding`, `timestamp` et `tolerance`"),
                )
            }
        }
    }
    match (r.get("provider").is_some(), r.get("header").is_some()) {
        (true, false) | (false, true) => {}
        _ => {
            return wrong(
                format!("give `provider` or `header`, one of the two: {example}"),
                format!("donnez `provider` ou `header`, l'un des deux : {example}"),
            )
        }
    }
    Ok(native("signature", vec![("secret", a[0].clone()), ("options", a[1].clone())]))
}

/// `hmac_sha256(secret text)`: what `mw.signature` compares, to sign what one sends.
fn hmac_sha256(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let secret = text_arg(a, 0, "hmac_sha256", span)?;
    let text = text_arg(a, 1, "hmac_sha256", span)?;
    Ok(Value::text(&crate::guards::hex(&crate::guards::hmac_sha256(secret.as_bytes(), &[text.as_bytes()]))))
}

fn cache_control(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let v = text_arg(a, 0, "mw.cache_control", span)?;
    Ok(native("headers", vec![("headers", util::record(vec![("cache-control", Value::text(v))]))]))
}

/// How a shield may answer what it refuses (`{error_format: :problem}`).
const FORMATS: [&str; 4] = ["json", "problem", "text", "empty"];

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
            ("rate_limit", Value::Record(rate)) => {
                if let Err((en, fr)) = check_rate(rate) {
                    return wrong(en, fr);
                }
            }
            ("rate_limit", _) => {
                return wrong(
                    "`rate_limit` is a number of requests per minute and per address, above 0, or a rate with a burst: `{rate_limit: {per_second: 20 burst: 100}}`".into(),
                    "`rate_limit` est un nombre de requêtes par minute et par adresse, au-dessus de 0, ou un débit avec une rafale : `{rate_limit: {per_second: 20 burst: 100}}`".into(),
                )
            }
            ("csrf", Value::Record(rules)) => {
                if let Err((en, fr)) = check_csrf(rules) {
                    return wrong(en, fr);
                }
            }
            ("csrf", _) => {
                return wrong(
                    "`csrf` says what the cross-site check lets through: `{csrf: {trusted_origins: [\"https://app.example.com\"] exempt: [\"/webhooks\"]}}`".into(),
                    "`csrf` dit ce que la vérification inter-sites laisse passer : `{csrf: {trusted_origins: [\"https://app.example.com\"] exempt: [\"/webhooks\"]}}`".into(),
                )
            }
            ("error_format", Value::Symbol(f)) if FORMATS.contains(&&*f.name()) => {}
            ("error_format", _) => {
                return wrong(
                    "`error_format` is how refusals are answered: :json (the default, `{\"error\": ...}`), :problem (application/problem+json, with `code` and `request_id`), :text or :empty".into(),
                    "`error_format` dit comment répondre aux refus : :json (par défaut, `{\"error\": ...}`), :problem (application/problem+json, avec `code` et `request_id`), :text ou :empty".into(),
                )
            }
            ("on_event", f) if f.is_callable() => {}
            ("on_event", _) => {
                return wrong(
                    "`on_event` is a function called with each refusal: `{on_event: fn(event) = print(event.guard)}`".into(),
                    "`on_event` est une fonction appelée avec chaque refus : `{on_event: fn(event) = print(event.guard)}`".into(),
                )
            }
            ("monitor", Value::Bool(_)) => {}
            ("monitor", Value::List(l)) => {
                for g in l.iter() {
                    let name = util::name_of(g).unwrap_or_else(|| g.display());
                    if !crate::natives::MONITORED.contains(&name.as_str()) {
                        let all = crate::natives::MONITORED.map(|g| format!(":{g}")).join(" ");
                        return wrong(
                            format!("`{name}` cannot only watch: `monitor` takes `true` (all of them) or a list of {all}"),
                            format!("`{name}` ne peut pas seulement observer : `monitor` prend `true` (toutes) ou une liste de {all}"),
                        );
                    }
                }
            }
            ("monitor", _) => {
                return wrong(
                    "`monitor` is `true` (nothing is refused: what would be is counted and told) or the protections that only watch: `{monitor: [:waf]}`".into(),
                    "`monitor` vaut `true` (rien n'est refusé : ce qui le serait est compté et signalé) ou les protections qui observent seulement : `{monitor: [:waf]}`".into(),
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
                    "`{other}` is not an option of the shield: it takes `preset`, `without`, `rate_limit`, `body_limit`, `csp`, `csrf`, `error_format`, `log`, `on_event` and `monitor`"
                ),
                    format!(
                    "`{other}` n'est pas une option du bouclier : il prend `preset`, `without`, `rate_limit`, `body_limit`, `csp`, `csrf`, `error_format`, `log`, `on_event` et `monitor`"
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
                    ("store", Value::Symbol(s)) if ["memory", "kv"].contains(&&*s.name()) => {}
                    ("store", _) => {
                        return wrong(
                            "`store` is where the answers are kept: :memory (the default: this server) or :kv (the key-value store of the application, shared by the servers that share its database)",
                            "`store` dit où garder les réponses : :memory (par défaut : ce serveur) ou :kv (le stockage clé-valeur de l'application, partagé par les serveurs qui partagent sa base)",
                        )
                    }
                    _ => {
                        return wrong(
                            "the options are `ttl` and `store`: `mw.idempotency({ttl: 3600 store: :kv})`",
                            "les options sont `ttl` et `store` : `mw.idempotency({ttl: 3600 store: :kv})`",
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
    host!("rate_limit", "mw.rate_limit(limit)", 1, 2, rate_limit,
        "At most this many requests per minute and per address; then 429 with Retry-After. Or a rate with a burst: `mw.rate_limit({per_second: 20 burst: 100})` lets an address send 100 requests at once, then 20 a second (`per_minute` too; `burst` is the rate when not given).",
        "Au plus ce nombre de requêtes par minute et par adresse ; ensuite 429 avec Retry-After. Ou un débit avec une rafale : `mw.rate_limit({per_second: 20 burst: 100})` laisse une adresse envoyer 100 requêtes d'un coup, puis 20 par seconde (`per_minute` aussi ; `burst` vaut le débit quand il n'est pas donné)."),
    host!("logger", "mw.logger()", 0, 0, logger,
        "A line per request on the standard output: method, path, status, duration.",
        "Une ligne par requête sur la sortie standard : méthode, chemin, statut, durée."),
    host!("compress", "mw.compress()", 0, 0, compress,
        "Brotli or gzip for texts, JSON, SVG and WebAssembly of 1 kB or more, as the browser prefers them (`Accept-Encoding` and its qualities; Brotli when they are equal); computed once for cached responses. Images, archives and bodies made over time pass as they are.",
        "Brotli ou gzip pour les textes, le JSON, le SVG et le WebAssembly de 1 ko ou plus, comme le navigateur les préfère (`Accept-Encoding` et ses qualités ; Brotli à égalité) ; calculé une fois pour les réponses en cache. Les images, les archives et les corps faits au fil du temps passent tels quels."),
    host!("timeout", "mw.timeout(seconds)", 1, 1, timeout,
        "A request that takes longer than this many seconds gets 503: its handler is stopped at its next call to the database, to the key-value store or to the request, and a computation without such calls is stopped by a budget of calls (within a few times the limit); an answer that comes late is replaced by the 503. Not interrupted: a function of Rythme that waits (`sleep`, `http_get`), and tasks on other cores. For one route, a group (`mount`) or the whole application; the shortest applies.",
        "Une requête qui prend plus que ce nombre de secondes reçoit 503 : son handler est arrêté à son prochain appel à la base, au stockage clé-valeur ou à la requête, et un calcul sans tels appels est arrêté par un budget d'appels (en quelques fois la limite) ; une réponse qui arrive en retard est remplacée par le 503. Pas interrompu : une fonction de Rythme qui attend (`sleep`, `http_get`), et les tâches sur d'autres cœurs. Pour une route, un groupe (`mount`) ou toute l'application ; la plus courte s'applique."),
    host!("concurrency", "mw.concurrency(limit)", 1, 1, concurrency,
        "At most this many requests in progress at once, counted by every worker: the others get 503 with `Retry-After: 1` at once. For an expensive route (`on_get(app \"/report\" report [mw.concurrency(2)])`), so that the workers stay free for the others; a group or the whole application too.",
        "Au plus ce nombre de requêtes en cours à la fois, comptées par tous les workers : les autres reçoivent 503 avec `Retry-After: 1` tout de suite. Pour une route coûteuse (`on_get(app \"/rapport\" rapport [mw.concurrency(2)])`), pour que les workers restent libres pour les autres ; un groupe ou toute l'application aussi."),
    host!("decompress", "mw.decompress(options)", 0, 1, decompress,
        "Reads the bodies sent compressed (`Content-Encoding: gzip`, `deflate` or `br`) decompressed, for every request of the application, before the other middlewares: `req.body()` and `req.json()` see what was sent. Never more than the body limit once decompressed (`{max: 10000000}` for another): past it, 413, without decompressing the rest; 400 when the body is not what its coding says, 415 for another coding.",
        "Lit décompressés les corps envoyés compressés (`Content-Encoding: gzip`, `deflate` ou `br`), pour toutes les requêtes de l'application, avant les autres middlewares : `req.body()` et `req.json()` voient ce qui a été envoyé. Jamais plus que la limite de corps une fois décompressé (`{max: 10000000}` pour une autre) : au-delà, 413, sans décompresser le reste ; 400 quand le corps n'est pas ce que dit son codage, 415 pour un autre codage."),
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
    host!("waf", "mw.waf(options)", 0, 1, waf,
        "A web application firewall: refuses SQL injections, XSS, path traversal, Log4Shell and command injections in paths, queries and headers (403). `{headers: false}` reads the path and the query only.",
        "Un pare-feu applicatif : refuse les injections SQL, le XSS, la remontée de dossiers, Log4Shell et les injections de commandes dans les chemins, les requêtes et les en-têtes (403). `{headers: false}` ne lit que le chemin et la requête."),
    host!("block_bots", "mw.block_bots()", 0, 0, block_bots,
        "Refuses attack robots and the paths they probe (`/.env`, `/wp-admin`...).", "Refuse les robots d'attaque et les chemins qu'ils sondent (`/.env`, `/wp-admin`...)."),
    host!("csrf", "mw.csrf(options)", 0, 1, csrf,
        "Refuses POST, PUT, PATCH and DELETE requests sent by another site (Origin and Sec-Fetch-Site checked). Options: `{trusted_origins: [\"https://app.example.com\"]}` (other origins allowed to write: a front end served elsewhere; allowing it in `mw.cors` does not trust it here), `{exempt: [\"/auth/callback\"]}` (paths that are not checked, with what is below them).",
        "Refuse les requêtes POST, PUT, PATCH et DELETE envoyées par un autre site (Origin et Sec-Fetch-Site vérifiés). Options : `{trusted_origins: [\"https://app.example.com\"]}` (d'autres origines autorisées à écrire : une interface servie ailleurs ; la permettre dans `mw.cors` ne la rend pas fiable ici), `{exempt: [\"/auth/callback\"]}` (des chemins qui ne sont pas vérifiés, avec ce qui est dessous)."),
    host!("idempotency", "mw.idempotency(options)", 0, 1, idempotency,
        "A POST or PATCH carrying an `Idempotency-Key` header runs once: sent again, it gets the first answer, marked `Idempotent-Replayed: true`. Kept 24 hours (`{ttl: seconds}`), shared by the workers; with `{store: :kv}`, kept in the key-value store of the application and shared by every server that shares its database. The same key with another request: 422; while the first one runs: 409.",
        "Un POST ou PATCH portant un en-tête `Idempotency-Key` ne s'exécute qu'une fois : renvoyé, il reçoit la première réponse, marquée `Idempotent-Replayed: true`. Gardée 24 heures (`{ttl: secondes}`), partagée par les workers ; avec `{store: :kv}`, gardée dans le stockage clé-valeur de l'application et partagée par tous les serveurs qui partagent sa base. La même clé avec une autre requête : 422 ; pendant que la première s'exécute : 409."),
    host!("ip_filter", "mw.ip_filter(options)", 1, 1, ip_filter,
        "Lets addresses in or keeps them out: `mw.ip_filter({allow: [\"203.0.113.7\" \"10.0.0.0/8\" :private] deny: [\"198.51.100.0/24\"]})`. Addresses and networks (CIDR), IPv4 and IPv6; `:private` is the private networks and this machine. `deny` always wins; with `allow`, only its addresses get in; the others get 403. The address is the one `settings(app {client_ip})` reads. For part of a site: a route, or a group under `mount`.",
        "Admet des adresses ou les refuse : `mw.ip_filter({allow: [\"203.0.113.7\" \"10.0.0.0/8\" :private] deny: [\"198.51.100.0/24\"]})`. Des adresses et des réseaux (CIDR), IPv4 et IPv6 ; `:private` désigne les réseaux privés et cette machine. `deny` l'emporte toujours ; avec `allow`, seules ses adresses entrent ; les autres reçoivent 403. L'adresse est celle que lit `settings(app {client_ip})`. Pour une partie du site : une route, ou un groupe sous `mount`."),
    host!("host_filter", "mw.host_filter(hosts)", 1, 1, host_filter,
        "Only answers the requests addressed to these names: `mw.host_filter([\"example.com\" \"*.example.com\" :localhost])` (`*.example.com` is every name below `example.com`, not `example.com` itself; `:localhost` is `localhost`, `127.0.0.1` and `[::1]`; ports are ignored). Another `Host` gets 421, none gets 400: a forged `Host` never reaches the links the application writes.",
        "Ne répond qu'aux requêtes adressées à ces noms : `mw.host_filter([\"example.com\" \"*.example.com\" :localhost])` (`*.example.com` désigne tous les noms sous `example.com`, pas `example.com` lui-même ; `:localhost` désigne `localhost`, `127.0.0.1` et `[::1]` ; les ports sont ignorés). Un autre `Host` reçoit 421, son absence 400 : un `Host` forgé n'atteint jamais les liens que l'application écrit."),
    host!("api_key", "mw.api_key(keys options)", 1, 2, api_key,
        "Requires one of these keys in the `X-Api-Key` header (compared in constant time; 401 otherwise): `mw.api_key([key_of_ada key_of_grace])`. Options: `{header: \"x-partner-key\"}` (another header), `{query: \"api_key\"}` (the key may also come in the address, `?api_key=...`). For part of a site: a route, or a group under `mount`.",
        "Exige l'une de ces clés dans l'en-tête `X-Api-Key` (comparée en temps constant ; 401 sinon) : `mw.api_key([cle_d_ada cle_de_grace])`. Options : `{header: \"x-partner-key\"}` (un autre en-tête), `{query: \"api_key\"}` (la clé peut aussi venir dans l'adresse, `?api_key=...`). Pour une partie du site : une route, ou un groupe sous `mount`."),
    host!("maintenance", "mw.maintenance(options)", 0, 1, maintenance,
        "Answers 503 with `Retry-After` to every request while the site is in maintenance: when the `MAINTENANCE` variable of the environment is set (to something else than `0`, `false`, `off` or `no`) at startup, or with `{on: true}`. Options: `{retry_after: 600}` (seconds; 300 when not given), `{message: \"Back at 6 pm.\"}`, `{allow: [\"203.0.113.7\" :private]}` (addresses still let in), `{exempt: [\"/health\"]}` (paths still served). Browsers get a page, programs get JSON.",
        "Répond 503 avec `Retry-After` à chaque requête pendant la maintenance du site : quand la variable d'environnement `MAINTENANCE` est définie (à autre chose que `0`, `false`, `off` ou `no`) au démarrage, ou avec `{on: true}`. Options : `{retry_after: 600}` (secondes ; 300 par défaut), `{message: \"De retour à 18 h.\"}`, `{allow: [\"203.0.113.7\" :private]}` (des adresses encore admises), `{exempt: [\"/health\"]}` (des chemins encore servis). Les navigateurs reçoivent une page, les programmes du JSON."),
    host!("etag", "mw.etag()", 0, 0, etag,
        "An `ETag` on the `GET` and `HEAD` responses of the handlers (200, up to 4 MiB), and `304` without the body when the browser already has that version (`If-None-Match`). Computed once for cached responses. Static files have theirs already.",
        "Un `ETag` sur les réponses `GET` et `HEAD` des handlers (200, jusqu'à 4 Mio), et `304` sans le corps quand le navigateur a déjà cette version (`If-None-Match`). Calculé une fois pour les réponses en cache. Les fichiers statiques ont déjà le leur."),
    host!("signature", "mw.signature(secret options)", 2, 2, signature,
        "Checks that the body of a request was signed by who shares the secret (webhooks): an HMAC-SHA256 compared in constant time, 401 otherwise. `{provider: :github}`, `:stripe`, `:slack` or `:shopify` read the signature as each sends it, with its time when it has one (5 minutes at most, `{tolerance: seconds}`). For another sender: `{header: \"x-signature\"}`, with `prefix: \"sha256=\"`, `encoding: :base64` (:hex when not given) and `timestamp: \"x-timestamp\"` (a header holding the time in seconds; `<time>.<body>` is then what is signed). Give it to the route that receives the webhook.",
        "Vérifie que le corps d'une requête a été signé par qui partage le secret (webhooks) : un HMAC-SHA256 comparé en temps constant, 401 sinon. `{provider: :github}`, `:stripe`, `:slack` ou `:shopify` lisent la signature comme chacun l'envoie, avec son heure quand elle en a une (5 minutes au plus, `{tolerance: secondes}`). Pour un autre expéditeur : `{header: \"x-signature\"}`, avec `prefix: \"sha256=\"`, `encoding: :base64` (:hex par défaut) et `timestamp: \"x-timestamp\"` (un en-tête portant l'heure en secondes ; c'est alors `<heure>.<corps>` qui est signé). Donnez-le à la route qui reçoit le webhook."),
    host!("shield", "mw.shield(options)", 0, 1, shield,
        "All the protections at once: WAF, robots, security headers, CSRF, 300 requests a minute, compression, request ids. Options: `{preset: :strict}` (HTTPS, automatic bans, tighter limits and headers) or `{preset: :api}` (JSON only, no CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}` or `{rate_limit: {per_second: 20 burst: 100}}`, `{body_limit: 1000000}`, `{csp: \"...\"}`, `{csrf: {trusted_origins: [\"https://app.example.com\"] exempt: [\"/auth/callback\"]}}`, `{error_format: :problem}` (refusals as application/problem+json with `code` and `request_id`; :json when not given, :text, :empty), `{log: true}` (a line per refused request), `{on_event: fn(event)}` (called with each refusal: `{guard code status enforced ip method path request_id}`), `{monitor: true}` or `{monitor: [:waf]}` (these only watch: what they would refuse is counted and told, and goes on).",
        "Toutes les protections d'un coup : WAF, robots, en-têtes de sécurité, CSRF, 300 requêtes par minute, compression, identifiants de requête. Options : `{preset: :strict}` (HTTPS, bannissements automatiques, limites et en-têtes plus stricts) ou `{preset: :api}` (JSON seulement, sans CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}` ou `{rate_limit: {per_second: 20 burst: 100}}`, `{body_limit: 1000000}`, `{csp: \"...\"}`, `{csrf: {trusted_origins: [\"https://app.example.com\"] exempt: [\"/auth/callback\"]}}`, `{error_format: :problem}` (les refus en application/problem+json avec `code` et `request_id` ; :json par défaut, :text, :empty), `{log: true}` (une ligne par requête refusée), `{on_event: fn(event)}` (appelée à chaque refus : `{guard code status enforced ip method path request_id}`), `{monitor: true}` ou `{monitor: [:waf]}` (celles-ci observent seulement : ce qu'elles refuseraient est compté et signalé, et passe)."),
];

/// What `mw` gives besides middlewares: defined as a plain function.
pub static FUNCTIONS: &[Builtin] = &[host!(
    "hmac_sha256",
    "hmac_sha256(secret text)",
    2,
    2,
    hmac_sha256,
    "The HMAC-SHA256 of a text with a secret, in 64 hexadecimal digits: the signature `mw.signature` checks, to sign what you send to another server.",
    "Le HMAC-SHA256 d'un texte avec un secret, en 64 chiffres hexadécimaux : la signature que vérifie `mw.signature`, pour signer ce que vous envoyez à un autre serveur."
)];
