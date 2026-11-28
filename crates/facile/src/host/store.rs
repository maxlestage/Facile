//! Where the data lives, asked on the application: `nuage(app "data")`,
//! `migrations(app [...])`, `seed(app function)`; and the key-value store,
//! `kv.get`, `kv.set`...
//!
//! ```rythme
//! app("Blog")
//!   |> nuage("data")
//!   |> migrations([
//!     migration(1 "create_posts" posts)
//!     migration(2 "index_titles" "CREATE INDEX posts_title ON posts (title)")
//!   ])
//!   |> seed(fn() = db.insert(posts {title: "Hello"}))
//! ```

use std::rc::Rc;

use facile_core::host;
use facile_core::json::{parse_json, to_json_text};
use facile_core::util::{self, error, field, func_arg, int_arg, mark_impure, name_of, short, text_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{List, Record, Value};

use super::app::app_arg;
use crate::kv;

/// The application with `item` added at the end of its list `key`.
fn push(r: &Record, key: &str, item: Value) -> Value {
    let list = match r.get(key) {
        Some(Value::List(l)) => l.push(item),
        _ => List::new(vec![item]),
    };
    util::with_field(r, key, Value::List(list))
}

/// `nuage(app "data")`: Nuage DB, in a folder of the project.
fn nuage(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "nuage", span)?;
    let folder = match a.get(1) {
        None => "data",
        Some(_) => text_arg(a, 1, "nuage", span)?,
    };
    if folder.trim().is_empty() || folder.contains("://") {
        return Err(error(
            "nuage",
            tr(
                "give the folder that keeps the database while you develop (`nuage(app \"data\")`); a Nuage DB server is named by NUAGE_URL and NUAGE_TOKEN, not here",
                "donnez le dossier qui garde la base pendant le développement (`nuage(app \"data\")`) ; un serveur Nuage DB se nomme par NUAGE_URL et NUAGE_TOKEN, pas ici",
            ),
            span,
        ));
    }
    let mut cur = match app.get("settings") {
        Some(Value::Record(r)) => (**r).clone(),
        _ => Record::new(),
    };
    cur.set(Rc::from("database"), Value::text(&format!("nuage://{}", folder.trim())));
    Ok(util::with_field(app, "settings", Value::Record(Rc::new(cur))))
}

fn is(v: &Value, what: &str) -> bool {
    field(v, "facile").and_then(name_of).as_deref() == Some(what)
}

/// What a step of a migration may be; said when the migration is written.
fn check_step(v: &Value, inside_choice: bool, span: Span) -> Fallible<()> {
    match v {
        Value::Text(t) if !t.trim().is_empty() => Ok(()),
        v if v.is_callable() => Ok(()),
        Value::Record(_) if is(v, "model") => Ok(()),
        Value::List(l) => l.iter().try_for_each(|s| check_step(s, inside_choice, span)),
        // One step per database: `{sqlite: "..." postgres: "..." default: fn() = ...}`.
        Value::Record(r) if !inside_choice && !r.is_empty() && r.get("facile").is_none() => {
            for (k, step) in r.iter() {
                if !crate::migrations::DATABASES.contains(&&**k) && &**k != "default" {
                    return Err(error(
                        "migration",
                        tr(
                            &format!("`{k}` is not a database: a step for each database is written `{{sqlite: \"...\" postgres: \"...\" default: \"...\"}}`, with {} or default", crate::migrations::DATABASES.join(", ")),
                            &format!("`{k}` n'est pas une base : une étape par base s'écrit `{{sqlite: \"...\" postgres: \"...\" default: \"...\"}}`, avec {} ou default", crate::migrations::DATABASES.join(", ")),
                        ),
                        span,
                    ));
                }
                check_step(step, true, span)?;
            }
            Ok(())
        }
        other => Err(error(
            "migration",
            tr(
                &format!("a step is SQL in a text, a model (its table is made or completed), a function that uses `db`, a record with a step for each database, or a list of steps; not {}", short(other)),
                &format!("une étape est du SQL dans un texte, un modèle (sa table est créée ou complétée), une fonction qui utilise `db`, un enregistrement avec une étape par base, ou une liste d'étapes ; pas {}", short(other)),
            ),
            span,
        )),
    }
}

/// `migration(2 "index_titles" "CREATE INDEX posts_title ON posts (title)")`.
fn migration(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let version = int_arg(a, 0, "migration", span)?;
    if version < 1 {
        return Err(error(
            "migration",
            tr(
                "the version is a number from 1: `migration(1 \"create_posts\" ...)`",
                "la version est un nombre à partir de 1 : `migration(1 \"create_posts\" ...)`",
            ),
            span,
        ));
    }
    let name = text_arg(a, 1, "migration", span)?;
    if name.trim().is_empty() {
        return Err(error(
            "migration",
            tr("give the migration a name: `\"add_slug\"`", "donnez un nom à la migration : `\"add_slug\"`"),
            span,
        ));
    }
    check_step(&a[2], false, span)?;
    Ok(util::record(vec![
        ("facile", util::sym("migration")),
        ("version", Value::Int(version)),
        ("name", Value::text(name.trim())),
        ("steps", a[2].clone()),
    ]))
}

/// `migrations(app [migration(...) ...])`, or `migrations(app "migrations")` for a folder of them.
fn migrations(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "migrations", span)?;
    let items: Vec<Value> = match &a[1] {
        Value::List(l) => l.iter().cloned().collect(),
        // A folder: each `.ry` file in it ends with its `migration(...)`; read when the application loads.
        Value::Text(folder) if !folder.trim().is_empty() => {
            vec![util::record(vec![("facile", util::sym("migrations_folder")), ("folder", Value::text(folder.trim()))])]
        }
        one => vec![one.clone()],
    };
    let mut out = Value::Record(Rc::new(app.clone()));
    for m in items {
        if !is(&m, "migration") && !is(&m, "migrations_folder") {
            return Err(error(
                "migrations",
                tr(
                    &format!("give migrations made by `migration(version name steps)`, or the folder that holds one per file (`migrations(app \"migrations\")`); not {}", short(&m)),
                    &format!("donnez des migrations faites par `migration(version nom étapes)`, ou le dossier qui en contient une par fichier (`migrations(app \"migrations\")`) ; pas {}", short(&m)),
                ),
                span,
            ));
        }
        let Value::Record(cur) = &out else { unreachable!() };
        out = push(cur, "migrations", m);
    }
    Ok(out)
}

/// `seed(app function)`: run by `facile db:seed`, never when the server starts.
fn seed(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "seed", span)?;
    let f = func_arg(a, 1, "seed", span)?;
    Ok(push(app, "seeds", f.clone()))
}

pub static STORE: &[Builtin] = &[
    host!("nuage", "nuage(app folder)", 1, 2, nuage,
        "Nuage DB as the database: in a folder of the project while you develop (`nuage(app \"data\")`; `data` when no folder is given), on a Nuage DB server when `NUAGE_URL` and `NUAGE_TOKEN` are set, with the same code. `NUAGE_URL` wins over `DATABASE_URL`, which wins over the folder.",
        "Nuage DB comme base de données : dans un dossier du projet pendant le développement (`nuage(app \"data\")` ; `data` sans dossier), sur un serveur Nuage DB quand `NUAGE_URL` et `NUAGE_TOKEN` sont définis, avec le même code. `NUAGE_URL` l'emporte sur `DATABASE_URL`, qui l'emporte sur le dossier."),
    host!("migrations", "migrations(app migrations)", 2, 2, migrations,
        "Versioned migrations: a list of `migration(...)`, or the folder that holds one per file (`migrations(app \"migrations\")`). Each runs once, in the order of its version, in a transaction, when the server starts (before the tables of `models` are made or completed) and with `facile db:migrate`; the table `facile_migrations` remembers which ones ran.",
        "Des migrations versionnées : une liste de `migration(...)`, ou le dossier qui en contient une par fichier (`migrations(app \"migrations\")`). Chacune s'exécute une fois, dans l'ordre de sa version, dans une transaction, au démarrage du serveur (avant que les tables de `models` soient créées ou complétées) et avec `facile db:migrate` ; la table `facile_migrations` retient celles qui sont passées."),
    host!("migration", "migration(version name steps)", 3, 3, migration,
        "A migration: `migration(2 \"index_titles\" \"CREATE INDEX posts_title ON posts (title)\")`. A step is SQL in a text, a model (its table is made or completed), a function that uses `db` (it fails by returning `Err(...)`), a record with a step for each database (`{sqlite: \"...\" postgres: \"...\" default: \"...\"}`; a database without a step skips it), or a list of steps.",
        "Une migration : `migration(2 \"index_titres\" \"CREATE INDEX articles_titre ON articles (titre)\")`. Une étape est du SQL dans un texte, un modèle (sa table est créée ou complétée), une fonction qui utilise `db` (elle échoue en renvoyant `Err(...)`), un enregistrement avec une étape par base (`{sqlite: \"...\" postgres: \"...\" default: \"...\"}` ; une base sans étape la saute), ou une liste d'étapes."),
    host!("seed", "seed(app function)", 2, 2, seed,
        "A function that fills the database with its first rows: run by `facile db:seed` only, never when the server starts (that is `on_start`).",
        "Une fonction qui remplit la base de ses premières lignes : exécutée par `facile db:seed` seulement, jamais au démarrage du serveur (c'est `on_start`)."),
];

// ----- kv ---------------------------------------------------------------

fn failed(f: &str, e: String, span: Span) -> Box<rythme::diagnostic::Diagnostic> {
    error(f, e, span)
}

/// A number of seconds (`60`, `0.5`) as milliseconds; `None` for `None`.
fn seconds(v: &Value, f: &str, span: Span) -> Fallible<Option<u64>> {
    let s = match v {
        Value::Int(n) => *n as f64,
        Value::Float(x) => *x,
        Value::Unit => return Ok(None),
        v if util::variant_name(v).as_deref() == Some("None") => return Ok(None),
        other => {
            return Err(error(
                f,
                tr(
                    &format!("an expiry is a number of seconds (`60`, `0.5`), not {}", short(other)),
                    &format!("une expiration est un nombre de secondes (`60`, `0.5`), pas {}", short(other)),
                ),
                span,
            ))
        }
    };
    if !(s.is_finite() && s > 0.0 && s < 1e10) {
        return Err(error(
            f,
            tr("an expiry is a number of seconds above 0", "une expiration est un nombre de secondes au-dessus de 0"),
            span,
        ));
    }
    Ok(Some(((s * 1000.0) as u64).max(1)))
}

fn flag(r: &Record, key: &str) -> bool {
    matches!(r.get(key), Some(Value::Bool(true)))
}

/// The options of `kv.set`: `{ttl: 60 if_absent: true}`.
fn set_options(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<kv::Set> {
    let Some(v) = a.get(i) else { return Ok(kv::Set::default()) };
    let Value::Record(r) = v else {
        return Err(error(
            f,
            tr(
                &format!("the options are a record (`{{ttl: 60}}`, `{{if_absent: true}}`), not {}", short(v)),
                &format!("les options sont un enregistrement (`{{ttl: 60}}`, `{{if_absent: true}}`), pas {}", short(v)),
            ),
            span,
        ));
    };
    for (k, _) in r.iter() {
        if !["ttl", "if_absent", "if_present", "keep_ttl"].contains(&&**k) {
            return Err(error(
                f,
                tr(
                    &format!("unknown option `{k}`: use ttl (seconds), if_absent, if_present or keep_ttl"),
                    &format!("option inconnue `{k}` : utilisez ttl (secondes), if_absent, if_present ou keep_ttl"),
                ),
                span,
            ));
        }
    }
    Ok(kv::Set {
        ttl_ms: match r.get("ttl") {
            Some(t) => seconds(t, f, span)?,
            None => None,
        },
        if_absent: flag(r, "if_absent"),
        if_present: flag(r, "if_present"),
        keep_ttl: flag(r, "keep_ttl"),
    })
}

/// A value as the store keeps it: JSON, so that what is read is what was written.
fn stored(v: &Value) -> String {
    to_json_text(v)
}

/// What a stored text stands for; a text another program wrote as it is stays a text.
fn read(it: &Interp, text: &str) -> Value {
    parse_json(it, text.as_bytes()).unwrap_or_else(|_| Value::text(text))
}

fn kv_get(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.get", span)?;
    Ok(match kv::get(key).map_err(|e| failed("kv.get", e, span))? {
        Some(text) => {
            let v = read(it, &text);
            it.some(v)
        }
        None => it.none(),
    })
}

fn kv_set(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.set", span)?;
    let how = set_options(a, 2, "kv.set", span)?;
    kv::set_with(key, &stored(&a[1]), &how).map(Value::Bool).map_err(|e| failed("kv.set", e, span))
}

fn kv_delete(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.delete", span)?;
    kv::delete(key).map(Value::Bool).map_err(|e| failed("kv.delete", e, span))
}

fn kv_exists(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.exists", span)?;
    kv::exists(key).map(Value::Bool).map_err(|e| failed("kv.exists", e, span))
}

/// `kv.incr("hits")`, `kv.incr("hits" 5)`, `kv.incr("hits:minute" 1 {ttl: 60})`.
fn kv_incr(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.incr", span)?;
    let (by, options) = match (a.get(1), a.get(2)) {
        (Some(Value::Record(_)), None) => (1, Some(1)),
        (Some(_), o) => (int_arg(a, 1, "kv.incr", span)?, o.map(|_| 2)),
        (None, _) => (1, None),
    };
    let ttl = match options.map(|i| &a[i]) {
        Some(Value::Record(r)) => match r.get("ttl") {
            Some(t) if r.len() == 1 => seconds(t, "kv.incr", span)?,
            _ => {
                return Err(error(
                    "kv.incr",
                    tr(
                        "the option is the expiry of a counter this call creates: `kv.incr(\"hits\" 1 {ttl: 60})`",
                        "l'option est l'expiration d'un compteur que cet appel crée : `kv.incr(\"visites\" 1 {ttl: 60})`",
                    ),
                    span,
                ))
            }
        },
        Some(other) => {
            return Err(error(
                "kv.incr",
                tr(
                    &format!("the options are a record (`{{ttl: 60}}`), not {}", short(other)),
                    &format!("les options sont un enregistrement (`{{ttl: 60}}`), pas {}", short(other)),
                ),
                span,
            ))
        }
        None => None,
    };
    kv::incr(key, by, ttl).map(Value::Int).map_err(|e| failed("kv.incr", e, span))
}

fn kv_expire(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.expire", span)?;
    let Some(ttl) = seconds(&a[1], "kv.expire", span)? else {
        return Err(error(
            "kv.expire",
            tr(
                "give a number of seconds; `kv.persist(key)` removes the expiry",
                "donnez un nombre de secondes ; `kv.persist(clé)` retire l'expiration",
            ),
            span,
        ));
    };
    kv::expire(key, Some(ttl)).map(Value::Bool).map_err(|e| failed("kv.expire", e, span))
}

fn kv_persist(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.persist", span)?;
    kv::expire(key, None).map(Value::Bool).map_err(|e| failed("kv.persist", e, span))
}

/// `kv.ttl(key)`: the seconds the key still lives, `None` without an expiry (or without the key).
fn kv_ttl(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.ttl", span)?;
    Ok(match kv::ttl(key).map_err(|e| failed("kv.ttl", e, span))? {
        Some(ms) => it.some(Value::Float(ms as f64 / 1000.0)),
        None => it.none(),
    })
}

fn kv_keys(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let prefix = match a.first() {
        Some(_) => text_arg(a, 0, "kv.keys", span)?,
        None => "",
    };
    let keys = kv::keys(prefix).map_err(|e| failed("kv.keys", e, span))?;
    Ok(Value::list(keys.iter().map(|k| Value::text(k)).collect()))
}

fn kv_clear(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    kv::clear().map(Value::Int).map_err(|e| failed("kv.clear", e, span))
}

/// `kv.remember("orders:total" 300 fn() = db.count(orders))`: read, or computed and kept.
fn kv_remember(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let key = text_arg(a, 0, "kv.remember", span)?;
    let ttl = seconds(&a[1], "kv.remember", span)?;
    let f = func_arg(a, 2, "kv.remember", span)?.clone();
    if let Some(text) = kv::get(key).map_err(|e| failed("kv.remember", e, span))? {
        return Ok(read(it, &text));
    }
    let value = it.call(f, vec![], span)?;
    kv::set_with(key, &stored(&value), &kv::Set { ttl_ms: ttl, ..kv::Set::default() }).map_err(|e| failed("kv.remember", e, span))?;
    Ok(value)
}

pub static KV: &[Builtin] = &[
    host!("get", "kv.get(key)", 1, 1, kv_get,
        "The value kept under a key: `Some(value)`, or `None` when there is none or it expired.",
        "La valeur gardée sous une clé : `Some(valeur)`, ou `None` s'il n'y en a pas ou qu'elle a expiré."),
    host!("set", "kv.set(key value options)", 2, 3, kv_set,
        "Keeps a value (a text, a number, a list, a record...) under a key. Options: `{ttl: 60}` (it expires after that many seconds), `{if_absent: true}` (only when the key has no value: a lock), `{if_present: true}`, `{keep_ttl: true}`. `true` when the value was written.",
        "Garde une valeur (un texte, un nombre, une liste, un enregistrement...) sous une clé. Options : `{ttl: 60}` (elle expire après ce nombre de secondes), `{if_absent: true}` (seulement si la clé n'a pas de valeur : un verrou), `{if_present: true}`, `{keep_ttl: true}`. `true` quand la valeur a été écrite."),
    host!("delete", "kv.delete(key)", 1, 1, kv_delete,
        "Deletes a key; `true` if it existed.", "Supprime une clé ; `true` si elle existait."),
    host!("exists", "kv.exists(key)", 1, 1, kv_exists,
        "Whether a key has a value.", "Si une clé a une valeur."),
    host!("incr", "kv.incr(key by options)", 1, 3, kv_incr,
        "Adds to a counter (1, or `by`) in one step, and gives its new value. `{ttl: 60}` is the expiry of a counter this call creates: `kv.incr(\"hits:{ip}\" 1 {ttl: 60})` counts per minute.",
        "Ajoute à un compteur (1, ou `by`) en une étape, et donne sa nouvelle valeur. `{ttl: 60}` est l'expiration d'un compteur que cet appel crée : `kv.incr(\"visites:{ip}\" 1 {ttl: 60})` compte par minute."),
    host!("expire", "kv.expire(key seconds)", 2, 2, kv_expire,
        "Makes a key expire after that many seconds; `true` if the key exists.",
        "Fait expirer une clé après ce nombre de secondes ; `true` si la clé existe."),
    host!("persist", "kv.persist(key)", 1, 1, kv_persist,
        "Removes the expiry of a key; `true` if the key exists.", "Retire l'expiration d'une clé ; `true` si la clé existe."),
    host!("ttl", "kv.ttl(key)", 1, 1, kv_ttl,
        "The seconds a key still lives: `Some(seconds)`, or `None` without an expiry (or without the key).",
        "Les secondes qu'il reste à une clé : `Some(secondes)`, ou `None` sans expiration (ou sans la clé)."),
    host!("keys", "kv.keys(prefix)", 0, 1, kv_keys,
        "The keys that start with a prefix (all of them without one), sorted.",
        "Les clés qui commencent par un préfixe (toutes, sans préfixe), triées."),
    host!("clear", "kv.clear()", 0, 0, kv_clear,
        "Deletes every key; how many there were.", "Supprime toutes les clés ; combien il y en avait."),
    host!("remember", "kv.remember(key seconds function)", 3, 3, kv_remember,
        "A cache in one call: the value kept under the key, or the result of the function, kept for that many seconds (`None`: for good).",
        "Un cache en un appel : la valeur gardée sous la clé, ou le résultat de la fonction, gardé ce nombre de secondes (`None` : pour de bon)."),
];

pub fn install(it: &mut Interp) {
    util::define(it, STORE);
    util::namespace(it, "kv", KV);
}
