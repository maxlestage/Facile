//! The admin panel in Rythme: `app("Shop") |> admin_panel({models: [products orders]})`.
//!
//! The function checks its options, adds the routes of the panel to the
//! application and its models to those whose tables the server creates,
//! and writes what was asked in the application's field `admin`. The pages
//! are in [`crate::admin`].

use std::rc::Rc;

use facile_core::host;
use facile_core::util::{self, error, field, name_of, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{List, Record, Value};

use super::app::app_arg;
use crate::auth::given;

const F: &str = "admin_panel";

const OPTIONS: [&str; 5] = ["models", "path", "title", "per_page", "allow"];

/// A model made by `model(...)`, as it is: not a query of some of its rows.
fn whole_model(v: &Value) -> bool {
    let empty = |k: &str| !matches!(field(v, k), Some(Value::List(l)) if !l.is_empty());
    field(v, "facile").and_then(name_of).as_deref() == Some("model")
        && ["wheres", "order", "includes", "pick"].iter().all(|k| empty(k))
        && ["limit", "offset"].iter().all(|k| matches!(field(v, k), None | Some(Value::Unit)))
}

/// `admin_panel(app {models: [tasks projects]})`.
fn admin_panel(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, F, span)?;
    let wrong = |en: String, fr: String| Err(error(F, tr(&en, &fr), span));
    let options = match a.get(1) {
        None | Some(Value::Unit) => Record::new(),
        Some(Value::Record(r)) => (**r).clone(),
        Some(v) => {
            let short = util::short(v);
            return wrong(
                format!("the options are a record (`admin_panel(app {{models: [tasks projects]}})`), not {short}"),
                format!("les options sont un enregistrement (`admin_panel(app {{models: [taches projets]}})`), pas {short}"),
            );
        }
    };
    if app.get("admin").is_some() {
        return wrong(
            "this application has an admin panel already: call `admin_panel` once, with all its models".into(),
            "cette application a déjà un panneau d'administration : appelez `admin_panel` une seule fois, avec tous ses modèles".into(),
        );
    }
    if let Some((k, _)) = options.iter().find(|(k, _)| !OPTIONS.contains(&&***k)) {
        let all = OPTIONS.join(", ");
        return wrong(format!("`{k}` is not one of its options: {all}"), format!("`{k}` n'est pas l'une de ses options : {all}"));
    }
    let whole = Value::Record(Rc::new(options));
    // `None` and `()` are an option left out.
    let models: Vec<Value> = match given(&whole, "models") {
        Some(Value::List(l)) => l.iter().cloned().collect(),
        Some(one) => vec![one.clone()],
        None => Vec::new(),
    };
    if models.is_empty() {
        return wrong(
            "give the models the panel manages: `admin_panel(app {models: [tasks projects]})`".into(),
            "donnez les modèles que le panneau gère : `admin_panel(app {models: [taches projets]})`".into(),
        );
    }
    let mut tables: Vec<String> = Vec::new();
    for m in &models {
        if !whole_model(m) {
            let short = util::short(m);
            return wrong(
                format!("`models` is a list of models made by `model(...)` (`{{models: [tasks auth.users]}}`), each one whole, without `where` nor `limit`, not {short}"),
                format!("`models` est une liste de modèles faits par `model(...)` (`{{models: [taches auth.users]}}`), chacun entier, sans `where` ni `limit`, pas {short}"),
            );
        }
        let table = field(m, "table").map(|t| t.display()).unwrap_or_default();
        if tables.contains(&table) {
            return wrong(
                format!("the model of the table `{table}` is given twice in `models`"),
                format!("le modèle de la table `{table}` est donné deux fois dans `models`"),
            );
        }
        tables.push(table);
    }
    let path = match given(&whole, "path") {
        None => "/admin".to_string(),
        Some(v) => {
            let fixed = matches!(v, Value::Text(p) if p.trim_end_matches('/').len() > 1
                && !p.starts_with("//")
                && !p.contains(|c: char| c == '\\' || c == '?' || c == '#' || c.is_whitespace() || c.is_control())
                && crate::router::Pattern::parse(p).is_ok_and(|p| p.is_static()));
            if !fixed {
                let short = util::short(v);
                return wrong(
                    format!("`path` is where the panel goes, a path that starts with `/`, without parameters (`{{path: \"/backoffice\"}}`), not {short}"),
                    format!("`path` dit où va le panneau, un chemin qui commence par `/`, sans paramètres (`{{path: \"/backoffice\"}}`), pas {short}"),
                );
            }
            v.display().trim_end_matches('/').to_string()
        }
    };
    let title = match given(&whole, "title") {
        None => "Admin".to_string(),
        Some(Value::Text(t)) if !t.trim().is_empty() => t.trim().to_string(),
        Some(v) => {
            let short = util::short(v);
            return wrong(
                format!("`title` is the title of the pages, a text (`{{title: \"Back office\"}}`), not {short}"),
                format!("`title` est le titre des pages, un texte (`{{title: \"Arrière-boutique\"}}`), pas {short}"),
            );
        }
    };
    let per_page = match given(&whole, "per_page") {
        None => 25,
        Some(Value::Int(n)) if (1..=500).contains(n) => *n,
        Some(v) => {
            let short = util::short(v);
            return wrong(
                format!("`per_page` is how many rows a page of a list shows, between 1 and 500 (`{{per_page: 50}}`), not {short}"),
                format!("`per_page` est le nombre de lignes d'une page de liste, entre 1 et 500 (`{{per_page: 50}}`), pas {short}"),
            );
        }
    };
    let allow = match given(&whole, "allow") {
        None => None,
        Some(f) if f.is_callable() => Some(f.clone()),
        Some(v) => {
            let short = util::short(v);
            return wrong(
                format!("`allow` is a function that says who gets in, `fn(req)` giving true or false (`{{allow: staff}}` with `fn staff(req) = ...`), not {short}"),
                format!("`allow` est une fonction qui dit qui entre, `fn(req)` donnant true ou false (`{{allow: equipe}}` avec `fn equipe(req) = ...`), pas {short}"),
            );
        }
    };
    let mut pages: Vec<(&str, String, &'static Builtin, String)> = vec![("get", path.clone(), &DASHBOARD, "Admin: every model".into())];
    for table in &tables {
        let base = format!("{path}/{table}");
        let item = format!("{base}/:id");
        pages.extend([
            ("get", base.clone(), &LIST, format!("Admin: the rows of {table}")),
            ("get", format!("{base}/new"), &NEW_PAGE, format!("Admin: the form of a new row of {table}")),
            ("post", format!("{base}/new"), &CREATE, format!("Admin: create a row of {table}")),
            ("get", item.clone(), &EDIT_PAGE, format!("Admin: the form of a row of {table}")),
            ("post", item.clone(), &SAVE, format!("Admin: change a row of {table}")),
            ("get", format!("{item}/delete"), &CONFIRM, format!("Admin: confirm the deletion of a row of {table}")),
            ("post", format!("{item}/delete"), &DELETE, format!("Admin: delete a row of {table}")),
        ]);
    }
    let mut routes = match app.get("routes") {
        Some(Value::List(l)) => l.clone(),
        _ => List::new(Vec::new()),
    };
    for (method, path, handler, summary) in pages {
        // Pages for people: left out of the API documentation.
        let doc = util::record(vec![
            ("summary", Value::text(&summary)),
            ("tags", Value::list(vec![Value::text("admin")])),
            ("hidden", Value::Bool(true)),
        ]);
        routes = routes.push(util::record(vec![
            ("method", util::sym(method)),
            ("path", Value::text(&path)),
            ("handler", Value::Builtin(handler)),
            ("middlewares", Value::list(Vec::new())),
            ("natives", Value::list(Vec::new())),
            ("doc", doc),
            ("at", crate::host::app::place(span)),
        ]));
    }
    // The tables of the models are created at startup, as with `models`.
    let mut known = match app.get("models") {
        Some(Value::List(l)) => l.clone(),
        _ => List::new(Vec::new()),
    };
    for m in &models {
        known = known.push(m.clone());
    }
    let mut asked = vec![
        ("models", Value::list(models)),
        ("path", Value::text(&path)),
        ("title", Value::text(&title)),
        ("per_page", Value::Int(per_page)),
    ];
    asked.extend(allow.map(|f| ("allow", f)));
    let mut out = app.clone();
    out.set(Rc::from("routes"), Value::List(routes));
    out.set(Rc::from("models"), Value::List(known));
    out.set(Rc::from("admin"), util::record(asked));
    Ok(Value::Record(Rc::new(out)))
}

pub static ADMIN: &[Builtin] = &[host!(
    "admin_panel",
    "admin_panel(app options)",
    1,
    2,
    admin_panel,
    "An admin panel for the models, made from their fields: `GET /admin` (every model with its number of rows), `/admin/<table>` (the rows, with `?q=` searching the texts, `?sort=<field>&dir=desc`, `?<bool field>=true`, `?page=`), `/admin/<table>/new`, `/admin/<table>/:id` and `/admin/<table>/:id/delete`. Forms follow the kinds and the rules of the fields, and are checked as `db.insert` does; fields named `password`, `secret` or `token` are never shown. Who gets in: with `auth.accounts`, the administrators; without, only this machine outside production; or `allow`. Options: `{models: [tasks projects auth.users] path: \"/admin\" title: \"Admin\" per_page: 25 allow: fn(req) = ...}`.",
    "Un panneau d'administration pour les modèles, fait à partir de leurs champs : `GET /admin` (chaque modèle avec son nombre de lignes), `/admin/<table>` (les lignes, avec `?q=` qui cherche dans les textes, `?sort=<champ>&dir=desc`, `?<champ booléen>=true`, `?page=`), `/admin/<table>/new`, `/admin/<table>/:id` et `/admin/<table>/:id/delete`. Les formulaires suivent les sortes et les règles des champs, et sont vérifiés comme le fait `db.insert` ; les champs nommés `password`, `secret` ou `token` ne sont jamais montrés. Qui entre : avec `auth.accounts`, les administrateurs ; sans, seulement cette machine hors production ; ou `allow`. Options : `{models: [taches projets auth.users] path: \"/admin\" title: \"Admin\" per_page: 25 allow: fn(req) = ...}`."
)];

macro_rules! handler {
    ($name:ident, $f:path, $en:literal) => {
        pub static $name: Builtin = host!("admin_panel", "admin_panel(req)", 1, 1, $f, $en, $en);
    };
}

handler!(DASHBOARD, crate::admin::dashboard, "The dashboard of the admin panel.");
handler!(LIST, crate::admin::list, "The rows of a model.");
handler!(NEW_PAGE, crate::admin::new_page, "The form of a new row.");
handler!(CREATE, crate::admin::create, "Creates a row.");
handler!(EDIT_PAGE, crate::admin::edit_page, "The form of a row.");
handler!(SAVE, crate::admin::save, "Changes a row.");
handler!(CONFIRM, crate::admin::confirm, "Asks before a row is deleted.");
handler!(DELETE, crate::admin::delete, "Deletes a row.");
