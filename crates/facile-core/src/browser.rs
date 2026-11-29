//! Records kept in the browser, in IndexedDB: `browser.save("notes" note
//! Saved)`, `browser.all("notes" Loaded {where: {done: false}})`...
//!
//! A collection is a name; a record of it has an `id`, given by the browser
//! (1, 2, 3... in each collection) when the record has none. Each function
//! is an effect, like `fetch_json`: the browser does the work, and its
//! result comes back to `update` as a message. The data stays in the
//! visitor's browser, works without the network, and is never sent to the
//! server unless an island sends it.

use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

use crate::host;
use crate::util::{self, error, func_arg, name_of, tr};

/// The longest name of a collection.
const MAX_NAME: usize = 128;

fn effect(kind: &str, mut fields: Vec<(&str, Value)>) -> Value {
    fields.insert(0, ("effect", util::sym(kind)));
    util::record(fields)
}

fn collection(a: &[Value], f: &str, span: Span) -> Fallible<Value> {
    match a.first() {
        Some(Value::Text(t)) if !t.is_empty() && t.len() <= MAX_NAME => Ok(Value::Text(t.clone())),
        Some(Value::Symbol(s)) => Ok(Value::text(&s.name())),
        other => Err(error(
            f,
            tr(
                &format!(
                    "the first argument is the name of a collection, a text of 1 to {MAX_NAME} bytes: `{f}(\"notes\" ...)`, not {}",
                    other.map(util::short).unwrap_or_default()
                ),
                &format!(
                    "le premier argument est le nom d'une collection, un texte de 1 à {MAX_NAME} octets : `{f}(\"notes\" ...)`, pas {}",
                    other.map(util::short).unwrap_or_default()
                ),
            ),
            span,
        )),
    }
}

/// An id: a whole number or a text.
fn id(v: &Value, f: &str, span: Span) -> Fallible<Value> {
    match v {
        Value::Int(_) => Ok(v.clone()),
        Value::Text(t) if !t.is_empty() => Ok(v.clone()),
        other => Err(error(
            f,
            tr(
                &format!("an id is a whole number or a text, not {}", util::short(other)),
                &format!("un id est un nombre entier ou un texte, pas {}", util::short(other)),
            ),
            span,
        )),
    }
}

/// The function that gets the result, when one is given.
fn to_message(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<Value> {
    match a.get(i) {
        None | Some(Value::Unit) => Ok(Value::Unit),
        Some(_) => func_arg(a, i, f, span).cloned(),
    }
}

fn save(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let f = "browser.save";
    let c = collection(a, f, span)?;
    let Value::Record(r) = &a[1] else {
        return Err(error(
            f,
            tr(
                &format!("what is kept is a record: `browser.save(\"notes\" {{text: \"Milk\"}})`, not {}", util::short(&a[1])),
                &format!(
                    "ce qui est gardé est un enregistrement : `browser.save(\"notes\" {{text: \"Lait\"}})`, pas {}",
                    util::short(&a[1])
                ),
            ),
            span,
        ));
    };
    if let Some(v) = r.get("id").filter(|v| !matches!(v, Value::Unit)) {
        id(v, f, span)?;
    }
    Ok(effect("browser_save", vec![("collection", c), ("record", a[1].clone()), ("to_msg", to_message(a, 2, f, span)?)]))
}

fn find(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let f = "browser.find";
    let c = collection(a, f, span)?;
    let id = id(&a[1], f, span)?;
    Ok(effect("browser_find", vec![("collection", c), ("id", id), ("to_msg", func_arg(a, 2, f, span)?.clone())]))
}

fn delete(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let f = "browser.delete";
    let c = collection(a, f, span)?;
    let id = id(&a[1], f, span)?;
    Ok(effect("browser_delete", vec![("collection", c), ("id", id), ("to_msg", to_message(a, 2, f, span)?)]))
}

fn clear(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let f = "browser.clear";
    let c = collection(a, f, span)?;
    Ok(effect("browser_clear", vec![("collection", c), ("to_msg", to_message(a, 1, f, span)?)]))
}

/// What `browser.all` and `browser.watch` keep, sort and cut: `{where
/// order_by limit offset}`, read into fields of the effect.
fn selection(a: &[Value], f: &str, span: Span, fields: &mut Vec<(&str, Value)>) -> Fallible<()> {
    let Some(o) = a.get(2) else { return Ok(()) };
    let known = ["where", "order_by", "limit", "offset"];
    let wrong = |en: String, fr: String| error(f, tr(&en, &fr), span);
    let Value::Record(r) = o else {
        return Err(wrong(
            format!("its options are a record: `{{where: {{done: false}} order_by: :title limit: 20}}`, not {}", util::short(o)),
            format!("ses options sont un enregistrement : `{{where: {{done: false}} order_by: :title limit: 20}}`, pas {}", util::short(o)),
        ));
    };
    for (k, v) in r.iter() {
        match (&**k, v) {
            ("where", Value::Record(_)) => fields.push(("where", v.clone())),
            ("where", _) => {
                return Err(wrong(
                    format!("`where` is a record of the values the records must have: `{{where: {{done: false}}}}`, not {}", util::short(v)),
                    format!("`where` est un enregistrement des valeurs que les enregistrements doivent avoir : `{{where: {{done: false}}}}`, pas {}", util::short(v)),
                ))
            }
            ("order_by", _) => {
                let (name, desc) = match v {
                    Value::List(l) if l.len() == 2 => (l.get(0).and_then(name_of), l.get(1).and_then(name_of)),
                    one => (name_of(one), Some("asc".to_string())),
                };
                match (name, desc.as_deref()) {
                    (Some(n), Some(d @ ("asc" | "desc"))) => {
                        fields.push(("order_by", Value::text(&n)));
                        fields.push(("desc", Value::Bool(d == "desc")));
                    }
                    _ => {
                        return Err(wrong(
                            format!("`order_by` is a field, `:title`, or a field and its direction, `[:due :desc]`, not {}", util::short(v)),
                            format!("`order_by` est un champ, `:title`, ou un champ et son sens, `[:due :desc]`, pas {}", util::short(v)),
                        ))
                    }
                }
            }
            ("limit" | "offset", Value::Int(n)) if *n >= 0 => fields.push((if &**k == "limit" { "limit" } else { "offset" }, v.clone())),
            ("limit" | "offset", _) => {
                return Err(wrong(
                    format!("`{k}` is a whole number, 0 or more: `{{{k}: 20}}`, not {}", util::short(v)),
                    format!("`{k}` est un nombre entier, 0 ou plus : `{{{k}: 20}}`, pas {}", util::short(v)),
                ))
            }
            (other, _) => {
                let all = known.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                return Err(wrong(format!("unknown option `{other}`; it takes {all}"), format!("option inconnue `{other}` ; elle prend {all}")));
            }
        }
    }
    Ok(())
}

fn listing(kind: &str, f: &str, a: &[Value], span: Span) -> Fallible<Value> {
    let c = collection(a, f, span)?;
    let mut fields = vec![("collection", c), ("to_msg", func_arg(a, 1, f, span)?.clone())];
    selection(a, f, span, &mut fields)?;
    Ok(effect(kind, fields))
}

fn all(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    listing("browser_all", "browser.all", a, span)
}

fn watch(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    listing("browser_watch", "browser.watch", a, span)
}

pub static BROWSER: &[Builtin] = &[
    host!("save", "browser.save(collection record to_message)", 2, 3, save,
        "An effect: keeps a record in a collection of the browser (IndexedDB), with an `id` given by the browser when it has none (1, 2, 3... in each collection); a record with an `id` replaces the one that has it. Optional: `to_message(Ok(record with its id))` or `to_message(Err(message))`.",
        "Un effet : garde un enregistrement dans une collection du navigateur (IndexedDB), avec un `id` donné par le navigateur quand il n'en a pas (1, 2, 3... dans chaque collection) ; un enregistrement avec un `id` remplace celui qui l'a. En option : `to_message(Ok(enregistrement avec son id))` ou `to_message(Err(message))`."),
    host!("find", "browser.find(collection id to_message)", 3, 3, find,
        "An effect: the record of a collection of the browser that has this id: `to_message(Some(record))` or `to_message(None)`.",
        "Un effet : l'enregistrement d'une collection du navigateur qui a cet id : `to_message(Some(enregistrement))` ou `to_message(None)`."),
    host!("all", "browser.all(collection to_message options)", 2, 3, all,
        "An effect: the records of a collection of the browser, `to_message(Ok(list))` or `to_message(Err(message))`. Options: `{where: {done: false}}` (the records that have these values), `order_by: :title` or `order_by: [:due :desc]`, `limit: 20`, `offset: 40`.",
        "Un effet : les enregistrements d'une collection du navigateur, `to_message(Ok(liste))` ou `to_message(Err(message))`. Options : `{where: {done: false}}` (les enregistrements qui ont ces valeurs), `order_by: :title` ou `order_by: [:due :desc]`, `limit: 20`, `offset: 40`."),
    host!("watch", "browser.watch(collection to_message options)", 2, 3, watch,
        "An effect: like `browser.all`, then again each time the collection changes, in this page or in another tab of the site. One per collection and island: asking again replaces the options.",
        "Un effet : comme `browser.all`, puis à nouveau chaque fois que la collection change, dans cette page ou dans un autre onglet du site. Un par collection et par îlot : redemander remplace les options."),
    host!("delete", "browser.delete(collection id to_message)", 2, 3, delete,
        "An effect: deletes the record of this id from a collection of the browser. Optional: `to_message(Ok(true))` when it was there, `Ok(false)` when it was not.",
        "Un effet : supprime l'enregistrement de cet id d'une collection du navigateur. En option : `to_message(Ok(true))` s'il était là, `Ok(false)` sinon."),
    host!("clear", "browser.clear(collection to_message)", 1, 2, clear,
        "An effect: deletes every record of a collection of the browser. Optional: `to_message(Ok(how many there were))`.",
        "Un effet : supprime tous les enregistrements d'une collection du navigateur. En option : `to_message(Ok(combien il y en avait))`."),
];
