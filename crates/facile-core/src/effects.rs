//! What a component asks the browser to do, besides showing its view:
//! `with_effects(state [fetch_json("/api/taches" Chargees)])`.
//!
//! An effect is a value too; the browser runs it, then gives its result to
//! the component as a message. On the server (computing the first view),
//! effects are left out.

use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

use crate::host;
use crate::util::{self, error, field, func_arg, int_arg, name_of, text_arg, tr};

fn effect(kind: &str, mut fields: Vec<(&str, Value)>) -> Value {
    fields.insert(0, ("effect", util::sym(kind)));
    util::record(fields)
}

fn with_effects(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let effects = match &a[1] {
        Value::List(_) => a[1].clone(),
        v if field(v, "effect").is_some() => Value::list(vec![v.clone()]),
        _ => {
            return Err(error(
                "with_effects",
                tr("give a list of effects: `[after(500 :tic)]`", "donnez une liste d'effets : `[after(500 :tic)]`"),
                span,
            ))
        }
    };
    Ok(util::record(vec![("facile_effects", Value::Bool(true)), ("state", a[0].clone()), ("effects", effects)]))
}

/// The state and the effects of what `init` or `update` returned.
pub fn split(v: Value) -> (Value, Vec<Value>) {
    if matches!(field(&v, "facile_effects"), Some(Value::Bool(true))) {
        let state = field(&v, "state").cloned().unwrap_or(Value::Unit);
        let effects = match field(&v, "effects") {
            Some(Value::List(l)) => l.iter().cloned().collect(),
            _ => Vec::new(),
        };
        return (state, effects);
    }
    (v, Vec::new())
}

fn fetch_json(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let url = text_arg(a, 0, "fetch_json", span)?;
    let to_msg = func_arg(a, 1, "fetch_json", span)?;
    Ok(effect("fetch", vec![("method", Value::text("GET")), ("url", Value::text(url)), ("body", Value::Unit), ("to_msg", to_msg.clone())]))
}

fn send_json(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let method = util::name_arg(a, 0, "send_json", span)?.to_ascii_uppercase();
    let url = text_arg(a, 1, "send_json", span)?;
    let to_msg = func_arg(a, 3, "send_json", span)?;
    Ok(effect(
        "fetch",
        vec![("method", Value::text(&method)), ("url", Value::text(url)), ("body", a[2].clone()), ("to_msg", to_msg.clone())],
    ))
}

fn after(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let ms = int_arg(a, 0, "after", span)?;
    Ok(effect("after", vec![("ms", Value::Int(ms.clamp(0, 86_400_000))), ("msg", a[1].clone())]))
}

/// Where `save`, `load` and `watch` keep a value: `{storage: :session}`
/// is the tab's `sessionStorage`, gone when the tab closes; the browser's
/// `localStorage` otherwise.
fn storage(a: &[Value], i: usize, f: &str, span: Span) -> Fallible<Value> {
    match options(a, i, f, &["storage"], span)?.and_then(|o| field(o, "storage")) {
        None => Ok(Value::text("local")),
        Some(v) => match name_of(v).as_deref() {
            Some(s @ ("local" | "session")) => Ok(Value::text(s)),
            _ => Err(error(
                f,
                tr(
                    &format!("`storage` is :local (the default: kept until it is deleted) or :session (kept while the tab is open), not {}", util::short(v)),
                    &format!("`storage` vaut :local (par défaut : gardé jusqu'à ce qu'on l'efface) ou :session (gardé tant que l'onglet est ouvert), pas {}", util::short(v)),
                ),
                span,
            )),
        },
    }
}

fn save(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "save", span)?;
    let storage = storage(a, 2, "save", span)?;
    Ok(effect("save", vec![("key", Value::text(key)), ("value", a[1].clone()), ("storage", storage)]))
}

fn load(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "load", span)?;
    let to_msg = func_arg(a, 1, "load", span)?;
    let storage = storage(a, 2, "load", span)?;
    Ok(effect("load", vec![("key", Value::text(key)), ("to_msg", to_msg.clone()), ("storage", storage)]))
}

fn navigate(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let url = text_arg(a, 0, "navigate", span)?;
    let o = options(a, 1, "navigate", &["reload", "replace"], span)?;
    let flag = |k: &str, default: bool| -> Fallible<bool> {
        match o.and_then(|o| field(o, k)) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(v) => Err(error(
                "navigate",
                tr(
                    &format!("`{k}` is `true` or `false`, not {}", util::short(v)),
                    &format!("`{k}` vaut `true` ou `false`, pas {}", util::short(v)),
                ),
                span,
            )),
        }
    };
    let reload = flag("reload", true)?;
    let replace = flag("replace", false)?;
    Ok(effect("navigate", vec![("url", Value::text(url)), ("reload", Value::Bool(reload)), ("replace", Value::Bool(replace))]))
}

fn location(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let to_msg = func_arg(a, 0, "location", span)?;
    Ok(effect("location", vec![("to_msg", to_msg.clone())]))
}

fn focus(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let selector = text_arg(a, 0, "focus", span)?;
    Ok(effect("focus", vec![("selector", Value::text(selector))]))
}

fn ws_open(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let url = text_arg(a, 0, "ws_open", span)?;
    let to_msg = func_arg(a, 1, "ws_open", span)?;
    Ok(effect("ws_open", vec![("url", Value::text(url)), ("to_msg", to_msg.clone())]))
}

fn ws_send(_: &mut Interp, a: &[Value], _: Span) -> Fallible<Value> {
    // A text is sent as it is, any other value as JSON: like `ws.send` on the server.
    let text = match &a[0] {
        Value::Text(_) => a[0].clone(),
        other => Value::text(&crate::json::to_json_text(other)),
    };
    Ok(effect("ws_send", vec![("text", text)]))
}

fn ws_close(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(effect("ws_close", vec![]))
}

fn sse_open(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let url = text_arg(a, 0, "sse_open", span)?;
    let to_msg = func_arg(a, 1, "sse_open", span)?;
    let wrong = || {
        error(
            "sse_open",
            tr(
                "the options name the events to listen to, besides those without a name: `sse_open(\"/events\" Got {events: [\"paid\" \"shipped\"]})`",
                "les options nomment les événements à écouter, en plus de ceux sans nom : `sse_open(\"/events\" Recu {events: [\"paid\" \"shipped\"]})`",
            ),
            span,
        )
    };
    let mut names = vec![Value::text("message")];
    match a.get(2) {
        None | Some(Value::Unit) => {}
        Some(Value::Record(o)) if o.keys().iter().all(|k| &**k == "events") => match o.get("events") {
            Some(Value::List(l)) if l.iter().all(|n| matches!(n, Value::Text(t) if !t.is_empty())) => names.extend(l.iter().cloned()),
            None => {}
            _ => return Err(wrong()),
        },
        Some(_) => return Err(wrong()),
    }
    Ok(effect("sse_open", vec![("url", Value::text(url)), ("to_msg", to_msg.clone()), ("events", Value::list(names))]))
}

fn sse_close(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(effect("sse_close", vec![]))
}

/// A whole number or a decimal one.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(n) => Some(*n as f64),
        Value::Float(x) if x.is_finite() => Some(*x),
        _ => None,
    }
}

/// The options of an effect: a record whose fields are all among `known`.
fn options<'a>(a: &'a [Value], i: usize, f: &str, known: &[&str], span: Span) -> Fallible<Option<&'a Value>> {
    let Some(v) = a.get(i) else { return Ok(None) };
    let Value::Record(r) = v else {
        return Err(error(
            f,
            tr(
                &format!("its options are a record: `{{{}: ...}}`, not {}", known[0], util::short(v)),
                &format!("ses options sont un enregistrement : `{{{}: ...}}`, pas {}", known[0], util::short(v)),
            ),
            span,
        ));
    };
    if let Some((k, _)) = r.iter().find(|(k, _)| !known.contains(&&***k)) {
        let all = known.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
        return Err(error(
            f,
            tr(&format!("unknown option `{k}`; it takes {all}"), &format!("option inconnue `{k}` ; elle prend {all}")),
            span,
        ));
    }
    Ok(Some(v))
}

/// One key or a list of keys, as a list of texts.
fn keys(v: &Value, f: &str, what: &str, span: Span) -> Fallible<Value> {
    let bad = || {
        error(
            f,
            tr(
                &format!("{what} is a key or a list of keys: `\"tasks\"`, `[\"tasks\" \"stats\"]`"),
                &format!("{what} est une clé ou une liste de clés : `\"tasks\"`, `[\"tasks\" \"stats\"]`"),
            ),
            span,
        )
    };
    match v {
        Value::Text(_) => Ok(Value::list(vec![v.clone()])),
        Value::List(l) if l.iter().all(|k| matches!(k, Value::Text(_))) => Ok(v.clone()),
        _ => Err(bad()),
    }
}

fn query(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "query", span)?;
    let url = text_arg(a, 1, "query", span)?;
    let to_msg = func_arg(a, 2, "query", span)?;
    let stale = match options(a, 3, "query", &["stale"], span)?.and_then(|o| field(o, "stale")) {
        None => 0.0,
        Some(v) => number(v).filter(|n| *n >= 0.0).ok_or_else(|| {
            error(
                "query",
                tr(
                    &format!("`stale` is a number of seconds, like `{{stale: 30}}`, not {}", util::short(v)),
                    &format!("`stale` est un nombre de secondes, comme `{{stale: 30}}`, pas {}", util::short(v)),
                ),
                span,
            )
        })?,
    };
    Ok(effect(
        "query",
        vec![("key", Value::text(key)), ("url", Value::text(url)), ("stale", Value::Float(stale)), ("to_msg", to_msg.clone())],
    ))
}

fn mutate(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let method = util::name_arg(a, 0, "mutate", span)?.to_ascii_uppercase();
    let url = text_arg(a, 1, "mutate", span)?;
    let to_msg = func_arg(a, 3, "mutate", span)?;
    let invalidates = match options(a, 4, "mutate", &["invalidates"], span)?.and_then(|o| field(o, "invalidates")) {
        Some(v) => keys(v, "mutate", "`invalidates`", span)?,
        None => Value::list(vec![]),
    };
    Ok(effect(
        "mutate",
        vec![
            ("method", Value::text(&method)),
            ("url", Value::text(url)),
            ("body", a[2].clone()),
            ("to_msg", to_msg.clone()),
            ("invalidates", invalidates),
        ],
    ))
}

fn invalidate(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    Ok(effect("invalidate", vec![("keys", keys(&a[0], "invalidate", "its argument", span)?)]))
}

fn set_query(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "set_query", span)?;
    Ok(effect("set_query", vec![("key", Value::text(key)), ("value", a[1].clone())]))
}

fn drop_query(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "drop_query", span)?;
    Ok(effect("drop_query", vec![("key", Value::text(key))]))
}

fn watch(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let key = text_arg(a, 0, "watch", span)?;
    let to_msg = func_arg(a, 1, "watch", span)?;
    let storage = storage(a, 2, "watch", span)?;
    Ok(effect("watch", vec![("key", Value::text(key)), ("to_msg", to_msg.clone()), ("storage", storage)]))
}

fn push3d(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let id = text_arg(a, 0, "push3d", span)?;
    let impulse = match &a[1] {
        Value::List(l) if l.len() == 3 && l.iter().all(|n| number(n).is_some()) => a[1].clone(),
        other => {
            return Err(error(
                "push3d",
                tr(
                    &format!("a push is three numbers, `[x y z]` (in N·s), not {}", util::short(other)),
                    &format!("une poussée est trois nombres, `[x y z]` (en N·s), pas {}", util::short(other)),
                ),
                span,
            ))
        }
    };
    Ok(effect("push3d", vec![("id", Value::text(id)), ("impulse", impulse)]))
}

/// What `update` gets from the socket of an island, through the function
/// given to `ws_open`: `{type text code reason}`, where `type` is `:open`,
/// `:message` or `:close`. `fields` is what the page tells (`{"type":
/// "message", "text": "..."}`).
pub fn socket_event(fields: &Value) -> Value {
    let kind = field(fields, "type").map(|t| t.display()).unwrap_or_default();
    let text = |k: &str| match field(fields, k) {
        Some(Value::Text(t)) => Value::Text(t.clone()),
        _ => Value::text(""),
    };
    let code = match field(fields, "code") {
        Some(Value::Int(n)) => Value::Int(*n),
        _ => Value::Int(0),
    };
    util::record(vec![("type", util::sym(&kind)), ("text", text("text")), ("code", code), ("reason", text("reason"))])
}

/// What `update` gets from the events of an island (`sse_open`):
/// `{type event data id}`, where `type` is `:open`, `:message` or `:error`.
/// `fields` is what the page tells (`{"type": "message", "event": "paid",
/// "data": "...", "id": "42"}`).
pub fn stream_event(fields: &Value) -> Value {
    let kind = field(fields, "type").map(|t| t.display()).unwrap_or_default();
    let text = |k: &str| match field(fields, k) {
        Some(Value::Text(t)) => Value::Text(t.clone()),
        _ => Value::text(""),
    };
    util::record(vec![("type", util::sym(&kind)), ("event", text("event")), ("data", text("data")), ("id", text("id"))])
}

pub static EFFECTS: &[Builtin] = &[
    host!("with_effects", "with_effects(state effects)", 2, 2, with_effects,
        "What `init` or `update` returns to ask the browser for effects with the new state: `with_effects(s [after(1000 :tic)])`.",
        "Ce que renvoie `init` ou `update` pour demander des effets au navigateur avec le nouvel état : `with_effects(s [after(1000 :tic)])`."),
    host!("fetch_json", "fetch_json(url to_message)", 2, 2, fetch_json,
        "Fetches JSON; its result goes to `update` as `to_message(Ok(value))` or `to_message(Err(message))`.",
        "Va chercher du JSON ; son résultat arrive à `update` comme `to_message(Ok(valeur))` ou `to_message(Err(message))`."),
    host!("send_json", "send_json(method url body to_message)", 4, 4, send_json,
        "Sends JSON (`:post`, `:put`, `:patch`, `:delete`); the answer goes to `update` like for `fetch_json`.",
        "Envoie du JSON (`:post`, `:put`, `:patch`, `:delete`) ; la réponse arrive à `update` comme pour `fetch_json`."),
    host!("after", "after(milliseconds message)", 2, 2, after,
        "Gives the message to `update` after this many milliseconds.", "Donne le message à `update` après ce nombre de millisecondes."),
    host!("save", "save(key value options)", 2, 3, save,
        "Keeps a value in the browser (localStorage), as JSON. `{storage: :session}` keeps it in the tab's sessionStorage instead: gone when the tab closes, and not seen by the other tabs.",
        "Garde une valeur dans le navigateur (localStorage), en JSON. `{storage: :session}` la garde plutôt dans le sessionStorage de l'onglet : partie quand l'onglet se ferme, et pas vue des autres onglets."),
    host!("load", "load(key to_message options)", 2, 3, load,
        "Reads a value kept by `save`: `to_message(Some(value))` or `to_message(None)`. `{storage: :session}` reads the tab's sessionStorage.",
        "Lit une valeur gardée par `save` : `to_message(Some(valeur))` ou `to_message(None)`. `{storage: :session}` lit le sessionStorage de l'onglet."),
    host!("navigate", "navigate(url options)", 1, 2, navigate,
        "Goes to another page. `{reload: false}` changes the address without loading a page: the islands that follow `location` get the new one (a same-site address only; another site is always loaded). `{replace: true}` takes the place of the current address in the history instead of adding one.",
        "Va sur une autre page. `{reload: false}` change l'adresse sans charger de page : les îlots qui suivent `location` reçoivent la nouvelle (une adresse du site seulement ; un autre site est toujours chargé). `{replace: true}` prend la place de l'adresse actuelle dans l'historique au lieu d'en ajouter une."),
    host!("location", "location(to_message)", 1, 1, location,
        "Follows the address of the page: `to_message({path query hash url})` now, then at each change made without reloading: `navigate(url {reload: false})`, the back and forward buttons, and the links of the island to the same site, which then change the address without loading a page (but those with `target`, `download` or `rel: \"external\"`). `query` is a record of texts: `get(loc.query \"tab\")`.",
        "Suit l'adresse de la page : `to_message({path query hash url})` maintenant, puis à chaque changement fait sans recharger : `navigate(url {reload: false})`, les boutons précédent et suivant, et les liens de l'îlot vers le même site, qui changent alors l'adresse sans charger de page (sauf ceux qui ont `target`, `download` ou `rel: \"external\"`). `query` est un enregistrement de textes : `get(loc.query \"tab\")`."),
    host!("focus", "focus(selector)", 1, 1, focus, "Puts the focus on an element of the page (`\"#name\"`).", "Met le focus sur un élément de la page (`\"#nom\"`)."),
    host!("ws_open", "ws_open(url to_message)", 2, 2, ws_open,
        "Opens the island's WebSocket (`\"/chat/ada\"`, or a whole `wss://` address). Each event goes to `update` as `to_message({type text code reason})`, where `type` is `:open`, `:message` or `:close`. A connection that drops is opened again, waiting longer each time (1 s, 2 s, 4 s... up to 30 s). An island has one socket: opening another closes the first.",
        "Ouvre le WebSocket de l'îlot (`\"/chat/ada\"`, ou une adresse `wss://` entière). Chaque événement arrive à `update` comme `to_message({type text code reason})`, où `type` vaut `:open`, `:message` ou `:close`. Une connexion qui tombe est rouverte, en attendant plus longtemps à chaque fois (1 s, 2 s, 4 s... jusqu'à 30 s). Un îlot a un socket : en ouvrir un autre ferme le premier."),
    host!("ws_send", "ws_send(message)", 1, 1, ws_send,
        "Sends a message on the island's socket: a text as it is, any other value as JSON. What is sent before the socket is open leaves when it opens.",
        "Envoie un message sur le socket de l'îlot : un texte tel quel, toute autre valeur en JSON. Ce qui est envoyé avant l'ouverture du socket part à son ouverture."),
    host!("sse_open", "sse_open(url to_message options)", 2, 3, sse_open,
        "Listens to Server-Sent Events (a route of `on_sse`, or `sse.stream`): each event goes to `update` as `to_message({type event data id})`, where `type` is `:open`, `:message` or `:error` (the connection dropped; the browser connects again by itself, sending the `id` of the last event). Events without a name come; those with one, when named: `{events: [\"paid\"]}`. An island listens to one address: opening another closes the first.",
        "Écoute des Server-Sent Events (une route de `on_sse`, ou `sse.stream`) : chaque événement arrive à `update` comme `to_message({type event data id})`, où `type` vaut `:open`, `:message` ou `:error` (la connexion est tombée ; le navigateur se reconnecte de lui-même, en envoyant l'`id` du dernier événement). Les événements sans nom arrivent ; ceux qui en ont un, quand ils sont nommés : `{events: [\"paid\"]}`. Un îlot écoute une adresse : en ouvrir une autre ferme la première."),
    host!("sse_close", "sse_close()", 0, 0, sse_close,
        "Stops listening to the island's events, for good.",
        "Arrête d'écouter les événements de l'îlot, pour de bon."),
    host!("ws_close", "ws_close()", 0, 0, ws_close,
        "Closes the island's socket, for good: it is not opened again.",
        "Ferme le socket de l'îlot, pour de bon : il n'est pas rouvert."),
    host!("query", "query(key url to_message options)", 3, 4, query,
        "Shared data, kept in the page under a key: every island that asks for `\"tasks\"` shows the same data, fetched once. `to_message(Ok(value))` comes at once when the page already has the data, then again each time it changes (fetched again, `mutate`, `invalidate`, `set_query`); `to_message(Err(message))` when the request fails. Data already there is fetched again behind, unless it is younger than `{stale: seconds}`.",
        "Des données partagées, gardées dans la page sous une clé : tous les îlots qui demandent `\"tasks\"` montrent les mêmes données, cherchées une seule fois. `to_message(Ok(valeur))` arrive tout de suite quand la page a déjà les données, puis à chaque fois qu'elles changent (cherchées à nouveau, `mutate`, `invalidate`, `set_query`) ; `to_message(Err(message))` quand la requête échoue. Des données déjà là sont cherchées à nouveau derrière, sauf si elles ont moins de `{stale: secondes}`."),
    host!("mutate", "mutate(method url body to_message options)", 4, 5, mutate,
        "Sends a change as JSON, like `send_json`; once it succeeded, the queries whose key starts with one of `{invalidates: [\"tasks\"]}` are fetched again, and every island that shows them gets the fresh data.",
        "Envoie un changement en JSON, comme `send_json` ; une fois réussi, les requêtes dont la clé commence par l'une de `{invalidates: [\"tasks\"]}` sont cherchées à nouveau, et tous les îlots qui les montrent reçoivent les données fraîches."),
    host!("invalidate", "invalidate(keys)", 1, 1, invalidate,
        "Fetches again the queries whose key starts with this key (or one of a list): `invalidate(\"tasks\")` reloads `\"tasks\"`, `\"tasks/7\"`...",
        "Cherche à nouveau les requêtes dont la clé commence par cette clé (ou l'une d'une liste) : `invalidate(\"tasks\")` recharge `\"tasks\"`, `\"tasks/7\"`..."),
    host!("set_query", "set_query(key value)", 2, 2, set_query,
        "Replaces the data of a query at once, in every island that shows it, without a request: an optimistic update, before `mutate`.",
        "Remplace tout de suite les données d'une requête, dans tous les îlots qui les montrent, sans requête : une mise à jour optimiste, avant `mutate`."),
    host!("drop_query", "drop_query(key)", 1, 1, drop_query,
        "The island stops showing the data of a key: it is no longer told when it changes, and the key is not fetched again for it. For an island that goes from one key to another (a page of a list, a filter): `[drop_query(\"tasks?page=1\") query(\"tasks?page=2\" url Loaded)]`.",
        "L'îlot cesse de montrer les données d'une clé : il n'est plus prévenu quand elles changent, et la clé n'est plus cherchée à nouveau pour lui. Pour un îlot qui passe d'une clé à une autre (une page d'une liste, un filtre) : `[drop_query(\"tasks?page=1\") query(\"tasks?page=2\" url Loaded)]`."),
    host!("watch", "watch(key to_message options)", 2, 3, watch,
        "Follows a value kept by `save`: `to_message(Some(value))` or `to_message(None)` now, then again each time an island of the page, or another tab, saves that key. A state shared by several islands (a cart and its badge). `{storage: :session}` follows the tab's sessionStorage (the other tabs do not share it).",
        "Suit une valeur gardée par `save` : `to_message(Some(valeur))` ou `to_message(None)` maintenant, puis à chaque fois qu'un îlot de la page, ou un autre onglet, enregistre cette clé. Un état partagé par plusieurs îlots (un panier et son compteur). `{storage: :session}` suit le sessionStorage de l'onglet (les autres onglets ne le partagent pas)."),
    host!("push3d", "push3d(id impulse)", 2, 2, push3d,
        "Gives a push to a body of the island's `scene3d`: `push3d(\"ball\" [0 5 0])` (an impulse, in N·s: a mass of 1 kg leaves at 5 m/s).",
        "Donne une poussée à un corps du `scene3d` de l'îlot : `push3d(\"ball\" [0 5 0])` (une impulsion, en N·s : une masse de 1 kg part à 5 m/s)."),
];

pub fn define(it: &mut Interp) {
    util::define(it, EFFECTS);
    util::namespace(it, "browser", crate::browser::BROWSER);
}
