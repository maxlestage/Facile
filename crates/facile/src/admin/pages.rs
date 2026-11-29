//! The pages of the admin panel: views made here as an application would
//! write them, rendered by `page` with the built-in theme, in English or
//! in French.
//!
//! Each page is sent `noindex`, with a Content-Security-Policy of its own:
//! the theme, the few rules below (allowed by their hash) and forms that
//! post to the site. No script at all.

use std::rc::Rc;
use std::sync::OnceLock;

use facile_core::util;
use facile_core::view::element;
use rythme::value::Value;

use super::Panel;
use crate::orm::model::{Field, Kind};

/// What the pages need besides the theme.
const STYLE: &str = ".admin .toolbar{display:flex;flex-wrap:wrap;gap:1rem;align-items:center;margin:1rem 0}\
.admin .toolbar form{margin:0}.admin .filter{display:flex;gap:.4rem}.admin .scroll{overflow-x:auto}\
.admin td,.admin th{white-space:nowrap}.admin .pager,.admin .links{display:flex;gap:1rem;flex-wrap:wrap;align-items:center}\
.admin .error{color:#d33;margin:.3em 0 0;font-weight:400}.admin .notice{border-left:3px solid currentColor;padding-left:.75rem}\
.admin .danger{color:#fff;background:#c33;border-color:#c33}.admin nav .current{font-weight:700}\
.admin .check{display:flex;gap:.5rem;align-items:center}.admin form.card{max-width:44rem}";

/// The policy sent with every page of the panel.
pub fn policy() -> &'static str {
    static POLICY: OnceLock<String> = OnceLock::new();
    POLICY.get_or_init(|| {
        format!(
            "default-src 'none'; style-src 'self' {}; img-src 'self' data:; manifest-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            crate::csp::hash_source(STYLE)
        )
    })
}

/// The texts of the pages, in one language.
pub struct Texts {
    pub forbidden: &'static str,
    pub forbidden_text: &'static str,
    pub other_site: &'static str,
    pub not_found: &'static str,
    pub no_row: &'static str,
    pub kept: &'static str,
    /// `3 row(s)`.
    pub rows: &'static str,
    /// `table tasks`.
    pub table: &'static str,
    pub view: &'static str,
    pub add: &'static str,
    pub search: &'static str,
    pub all: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
    /// `page 2 of 5`.
    pub page: (&'static str, &'static str),
    pub previous: &'static str,
    pub next: &'static str,
    pub created: &'static str,
    pub saved: &'static str,
    pub deleted: &'static str,
    /// `Tasks: new row`.
    pub new_row: &'static str,
    pub create: &'static str,
    pub save: &'static str,
    pub delete_row: &'static str,
    pub delete: &'static str,
    pub cancel: &'static str,
    /// `Delete Tasks #3? This cannot be undone.`
    pub confirm: (&'static str, &'static str),
    pub automatic: &'static str,
    pub none: &'static str,
    pub invalid: &'static str,
    pub json: &'static str,
    pub taken: &'static str,
    pub only_off: &'static str,
    pub account: &'static str,
}

static EN: Texts = Texts {
    forbidden: "Administrators only",
    forbidden_text: "This page is for administrators.",
    other_site: "This form was sent from another site: go back and try again.",
    not_found: "Not found",
    no_row: "No row has this id.",
    kept: "Not deleted",
    rows: "row(s)",
    table: "table",
    view: "View",
    add: "Add",
    search: "Search",
    all: "all",
    yes: "yes",
    no: "no",
    page: ("page", "of"),
    previous: "← Previous",
    next: "Next →",
    created: "The row was created.",
    saved: "The changes were saved.",
    deleted: "The row was deleted.",
    new_row: "new row",
    create: "Create",
    save: "Save",
    delete_row: "Delete this row",
    delete: "Delete",
    cancel: "Cancel",
    confirm: ("Delete", "? This cannot be undone."),
    automatic: "(automatic)",
    none: "(none)",
    invalid: "Some fields are not right:",
    json: "must be JSON, like {\"a\": 1} or [1, 2]",
    taken: "A value that must be unique is already taken by another row.",
    only_off: "can only be turned off here: users turn their codes on from their account page",
    account: "My account",
};

static FR: Texts = Texts {
    forbidden: "Réservé aux administrateurs",
    forbidden_text: "Cette page est réservée aux administrateurs.",
    other_site: "Ce formulaire a été envoyé depuis un autre site : revenez en arrière et réessayez.",
    not_found: "Introuvable",
    no_row: "Aucune ligne n'a cet identifiant.",
    kept: "Non supprimée",
    rows: "ligne(s)",
    table: "table",
    view: "Voir",
    add: "Ajouter",
    search: "Rechercher",
    all: "tous",
    yes: "oui",
    no: "non",
    page: ("page", "sur"),
    previous: "← Précédente",
    next: "Suivante →",
    created: "La ligne a été créée.",
    saved: "Les modifications ont été enregistrées.",
    deleted: "La ligne a été supprimée.",
    new_row: "nouvelle ligne",
    create: "Créer",
    save: "Enregistrer",
    delete_row: "Supprimer cette ligne",
    delete: "Supprimer",
    cancel: "Annuler",
    confirm: ("Supprimer", " ? Cette action est définitive."),
    automatic: "(automatique)",
    none: "(aucun)",
    invalid: "Certains champs ne conviennent pas :",
    json: "doit être du JSON, comme {\"a\": 1} ou [1, 2]",
    taken: "Une valeur qui doit être unique est déjà prise par une autre ligne.",
    only_off: "ne peut qu'être désactivé ici : les utilisateurs activent leurs codes depuis leur page de compte",
    account: "Mon compte",
};

/// The texts in a language: French for `fr`, `fr-CA`..., English otherwise.
pub fn texts(lang: &str) -> &'static Texts {
    if lang == "fr" || lang.starts_with("fr-") || lang.starts_with("fr_") {
        &FR
    } else {
        &EN
    }
}

/// Who looks at the panel, when the application has accounts: shown at
/// the top of the pages, with the address of the account page.
#[derive(Default)]
pub struct Viewer {
    pub email: Option<String>,
    pub account: Option<String>,
}

fn el(tag: &str, attrs: Vec<(&str, Value)>, children: Vec<Value>) -> Value {
    element(tag, util::record(attrs), children)
}

fn t(text: &str) -> Value {
    Value::text(text)
}

fn link(href: &str, text: &str) -> Value {
    el("a", vec![("href", t(href))], vec![t(text)])
}

fn error(message: &str) -> Value {
    el("p", vec![("class", t("error")), ("role", t("alert"))], vec![t(message)])
}

fn notice(message: &str) -> Value {
    el("p", vec![("class", t("notice")), ("role", t("status"))], vec![t(message)])
}

fn hidden(name: &str, value: &str) -> Value {
    el("input", vec![("type", t("hidden")), ("name", t(name)), ("value", t(value))], vec![])
}

/// The whole document of a page: the menu of the panel, `title`, then `content`.
fn document(panel: &Panel, viewer: &Viewer, title: &str, current: Option<usize>, content: Vec<Value>) -> String {
    let texts = texts(&panel.lang);
    let style = Value::Record(Rc::new({
        let mut r = rythme::value::Record::new();
        r.set(Rc::from("raw"), Value::text(&format!("<style>{STYLE}</style>")));
        r
    }));
    let settings = util::record(vec![
        ("title", t(&if title == panel.title { title.to_string() } else { format!("{title} · {}", panel.title) })),
        ("lang", t(&panel.lang)),
        ("theme", Value::Bool(true)),
        ("noindex", Value::Bool(true)),
        ("body_class", t("admin")),
        // No script on these pages: not even the one that registers a service worker.
        ("pwa", Value::Bool(false)),
        // The address of a list holds what was searched: it is told to no other site.
        ("head", Value::list(vec![el("meta", vec![("name", t("referrer")), ("content", t("same-origin"))], vec![]), style])),
    ]);
    let mut menu = vec![el("strong", vec![], vec![link(&panel.path, &panel.title)])];
    for (i, m) in panel.models.iter().enumerate() {
        let mut attrs = vec![("href", t(&panel.base(i)))];
        if current == Some(i) {
            attrs.push(("class", t("current")));
            attrs.push(("aria-current", t("page")));
        }
        menu.push(el("a", attrs, vec![t(&m.label)]));
    }
    let mut top = vec![el("nav", vec![], menu)];
    if let (Some(email), Some(account)) = (&viewer.email, &viewer.account) {
        top.push(el("a", vec![("href", t(account)), ("title", t(texts.account))], vec![t(email)]));
    }
    let mut main = vec![el("h1", vec![], vec![t(title)])];
    main.extend(content);
    let body = vec![el("header", vec![], top), el("main", vec![], main)];
    crate::host::page::document(&settings, &Value::list(body))
}

/// A page that only says something: nobody gets in, no such row.
pub fn message(panel: &Panel, viewer: &Viewer, title: &str, text: &str) -> String {
    document(panel, viewer, title, None, vec![error(text)])
}

/// The dashboard: every model, with its number of rows.
pub fn dashboard(panel: &Panel, viewer: &Viewer, counts: &[i64]) -> String {
    let texts = texts(&panel.lang);
    let cards = panel
        .models
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let base = panel.base(i);
            let count = counts.get(i).copied().unwrap_or(0);
            el(
                "div",
                vec![("class", t("card"))],
                vec![
                    el("h2", vec![], vec![link(&base, &m.label)]),
                    el("p", vec![("class", t("muted"))], vec![t(&format!("{count} {} · {} {}", texts.rows, texts.table, m.model.table))]),
                    el("p", vec![("class", t("links"))], vec![link(&base, texts.view), link(&format!("{base}/new"), texts.add)]),
                ],
            )
        })
        .collect();
    document(panel, viewer, &panel.title, None, vec![el("div", vec![("class", t("grid"))], cards)])
}

/// A cell of a list: its text, and where it leads.
pub struct Shown {
    pub text: String,
    pub href: Option<String>,
}

/// A column of a list.
pub struct Heading {
    pub label: String,
    /// The list sorted by this column, the other way round when it already is.
    pub href: String,
    /// `" ↑"` or `" ↓"` on the column the list is sorted by.
    pub arrow: &'static str,
}

/// A filter shown above a list: the links to all the rows, to those where
/// the field is true, and to those where it is false.
pub struct Choice {
    pub label: String,
    pub current: Option<bool>,
    pub links: [String; 3],
}

/// What the page of a list shows.
pub struct ListView {
    pub headings: Vec<Heading>,
    pub rows: Vec<Vec<Shown>>,
    /// What is searched, when the model has texts to search.
    pub search: Option<String>,
    /// What the search form sends again: the sort and the filters.
    pub kept: Vec<(String, String)>,
    pub filters: Vec<Choice>,
    pub notice: Option<&'static str>,
    pub total: i64,
    pub page: i64,
    pub pages: i64,
    pub previous: Option<String>,
    pub next: Option<String>,
}

pub fn list(panel: &Panel, viewer: &Viewer, index: usize, view: &ListView) -> String {
    let texts = texts(&panel.lang);
    let base = panel.base(index);
    let mut content = Vec::new();
    content.extend(view.notice.map(notice));
    let mut toolbar = Vec::new();
    if let Some(q) = &view.search {
        let mut fields = vec![el(
            "input",
            vec![
                ("type", t("search")),
                ("name", t("q")),
                ("value", t(q)),
                ("placeholder", t(texts.search)),
                ("aria-label", t(texts.search)),
            ],
            vec![],
        )];
        fields.extend(view.kept.iter().map(|(k, v)| hidden(k, v)));
        fields.push(el("button", vec![("type", t("submit"))], vec![t(texts.search)]));
        toolbar.push(el("form", vec![("method", t("get")), ("action", t(&base)), ("class", t("row")), ("role", t("search"))], fields));
    }
    for f in &view.filters {
        let choice = |text: &str, value: Option<bool>, href: &str| {
            let a = link(href, text);
            if f.current == value {
                el("strong", vec![], vec![a])
            } else {
                el("span", vec![], vec![a])
            }
        };
        toolbar.push(el(
            "span",
            vec![("class", t("filter"))],
            vec![
                el("span", vec![("class", t("muted"))], vec![t(&format!("{}:", f.label))]),
                choice(texts.all, None, &f.links[0]),
                choice(texts.yes, Some(true), &f.links[1]),
                choice(texts.no, Some(false), &f.links[2]),
            ],
        ));
    }
    toolbar.push(el("a", vec![("class", t("button")), ("href", t(&format!("{base}/new")))], vec![t(texts.add)]));
    content.push(el("div", vec![("class", t("toolbar"))], toolbar));
    let headings = view
        .headings
        .iter()
        .map(|h| el("th", vec![("scope", t("col"))], vec![link(&h.href, &format!("{}{}", h.label, h.arrow))]))
        .collect();
    let rows = view
        .rows
        .iter()
        .map(|row| {
            let cells = row
                .iter()
                .map(|c| match &c.href {
                    Some(href) => el("td", vec![], vec![link(href, &c.text)]),
                    None => el("td", vec![], vec![t(&c.text)]),
                })
                .collect();
            el("tr", vec![], cells)
        })
        .collect();
    content.push(el(
        "div",
        vec![("class", t("scroll"))],
        vec![el("table", vec![], vec![el("thead", vec![], vec![el("tr", vec![], headings)]), el("tbody", vec![], rows)])],
    ));
    let mut pager = vec![el(
        "span",
        vec![("class", t("muted"))],
        vec![t(&format!("{} {} · {} {} {} {}", view.total, texts.rows, texts.page.0, view.page, texts.page.1, view.pages))],
    )];
    if let Some(href) = &view.previous {
        pager.push(el("a", vec![("href", t(href)), ("rel", t("prev"))], vec![t(texts.previous)]));
    }
    if let Some(href) = &view.next {
        pager.push(el("a", vec![("href", t(href)), ("rel", t("next"))], vec![t(texts.next)]));
    }
    content.push(el("p", vec![("class", t("pager"))], pager));
    document(panel, viewer, &panel.models[index].label, Some(index), content)
}

/// A field of a form.
pub struct Input<'a> {
    pub field: &'a Field,
    pub label: String,
    /// The value, as the form sends it (`true` or `false` for a checkbox).
    pub text: String,
    /// The rows a `belongs_to` may refer to: their id, and what is shown.
    pub choices: Option<Vec<(String, String)>>,
    /// A checkbox that cannot be ticked here.
    pub locked: bool,
}

/// What the page of a form shows.
pub struct FormView<'a> {
    pub title: String,
    pub action: String,
    /// The row being changed; `None` for a new row.
    pub id: Option<String>,
    pub inputs: Vec<Input<'a>>,
    /// What the form shows without changing it: the id, the timestamps.
    pub fixed: Vec<(String, String)>,
    /// The messages, by field.
    pub errors: Vec<(String, String)>,
    /// What is wrong that no field of the form shows.
    pub general: Option<String>,
}

/// A number of a rule (`max: 120`), as an attribute writes it.
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        t(&(n as i64).to_string())
    } else {
        t(&n.to_string())
    }
}

/// A text that fits on a line: with a `max` of 255 characters or less.
pub fn short_text(f: &Field) -> bool {
    f.max.is_some_and(|max| max <= 255.0)
}

fn select(name: &str, required: bool, current: &str, options: &[(String, String)]) -> Value {
    let mut items = Vec::new();
    if !required || current.is_empty() {
        items.push(el("option", vec![("value", t(""))], vec![t("")]));
    }
    // A value no option has (a row deleted since) is kept as it is.
    if !current.is_empty() && !options.iter().any(|(v, _)| v == current) {
        items.push(el("option", vec![("value", t(current)), ("selected", Value::Bool(true))], vec![t(current)]));
    }
    for (value, shown) in options {
        let mut attrs = vec![("value", t(value))];
        if value == current {
            attrs.push(("selected", Value::Bool(true)));
        }
        items.push(el("option", attrs, vec![t(shown)]));
    }
    el("select", vec![("name", t(name)), ("id", t(name)), ("required", Value::Bool(required))], items)
}

/// The control of a field, by its kind and its rules.
fn control(i: &Input) -> Value {
    let f = i.field;
    let name = f.name.as_str();
    let required = Value::Bool(f.required);
    if let Some(choices) = &i.choices {
        return select(name, f.required, &i.text, choices);
    }
    if !f.one_of.is_empty() {
        let options: Vec<(String, String)> = f.one_of.iter().map(|o| (o.display(), o.display())).collect();
        return select(name, f.required, &i.text, &options);
    }
    let base =
        |kind: &str| vec![("type", t(kind)), ("name", t(name)), ("id", t(name)), ("value", t(&i.text)), ("required", required.clone())];
    match f.kind {
        Kind::Bool => el(
            "input",
            vec![
                ("type", t("checkbox")),
                ("name", t(name)),
                ("id", t(name)),
                ("value", t("true")),
                ("checked", Value::Bool(i.text == "true")),
                ("disabled", Value::Bool(i.locked)),
            ],
            vec![],
        ),
        Kind::Int | Kind::Float => {
            let mut attrs = base("number");
            attrs.push(("step", t(if f.kind == Kind::Int { "1" } else { "any" })));
            attrs.extend(f.min.map(|n| ("min", number(n))));
            attrs.extend(f.max.map(|n| ("max", number(n))));
            el("input", attrs, vec![])
        }
        Kind::Date => el("input", base("date"), vec![]),
        Kind::Time => {
            let mut attrs = base("time");
            attrs.push(("step", t("1")));
            el("input", attrs, vec![])
        }
        Kind::Uuid => {
            let mut attrs = base("text");
            attrs.push(("placeholder", t("550e8400-e29b-41d4-a716-446655440000")));
            attrs.push(("pattern", t("[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")));
            attrs.push(("spellcheck", t("false")));
            el("input", attrs, vec![])
        }
        // Bytes, shown and typed as Base64.
        Kind::Binary => el(
            "textarea",
            vec![("name", t(name)), ("id", t(name)), ("rows", t("4")), ("spellcheck", t("false")), ("required", required)],
            vec![t(&i.text)],
        ),
        Kind::DateTime => {
            let mut attrs = base("text");
            attrs.push(("placeholder", t("2026-10-19T08:30:00Z")));
            el("input", attrs, vec![])
        }
        Kind::Json => el(
            "textarea",
            vec![("name", t(name)), ("id", t(name)), ("rows", t("6")), ("spellcheck", t("false")), ("required", required)],
            vec![t(&i.text)],
        ),
        // One line: an e-mail, a short text, the id of a row.
        Kind::Text if f.email || short_text(f) || f.refers.is_some() => {
            let mut attrs = base(if f.email { "email" } else { "text" });
            attrs.extend(f.min.map(|n| ("minlength", number(n))));
            attrs.extend(f.max.map(|n| ("maxlength", number(n))));
            el("input", attrs, vec![])
        }
        // A text without a `max`, or with a long one, may hold lines.
        Kind::Text => {
            let mut attrs = vec![("name", t(name)), ("id", t(name)), ("rows", t("4")), ("required", required)];
            attrs.extend(f.min.map(|n| ("minlength", number(n))));
            attrs.extend(f.max.map(|n| ("maxlength", number(n))));
            el("textarea", attrs, vec![t(&i.text)])
        }
    }
}

pub fn form(panel: &Panel, viewer: &Viewer, index: usize, view: &FormView) -> String {
    let texts = texts(&panel.lang);
    let mut content = Vec::new();
    content.extend(view.general.as_deref().map(error));
    let mut fields = Vec::new();
    for (label, text) in &view.fixed {
        fields.push(el(
            "p",
            vec![],
            vec![el("strong", vec![], vec![t(label)]), t(" "), el("span", vec![("class", t("muted"))], vec![t(text)])],
        ));
    }
    for i in &view.inputs {
        let name = i.field.name.as_str();
        let mut children = if i.field.kind == Kind::Bool && i.choices.is_none() && i.field.one_of.is_empty() {
            // A checkbox comes before what it says.
            vec![el("span", vec![("class", t("check"))], vec![control(i), t(&i.label)])]
        } else {
            vec![t(&i.label), control(i)]
        };
        if let Some((_, message)) = view.errors.iter().find(|(f, _)| f == name) {
            children.push(error(message));
        }
        fields.push(el("label", vec![("for", t(name))], children));
    }
    fields.push(el("button", vec![("type", t("submit"))], vec![t(if view.id.is_some() { texts.save } else { texts.create })]));
    content.push(el("form", vec![("method", t("post")), ("action", t(&view.action)), ("class", t("card"))], fields));
    if view.id.is_some() {
        content.push(el("p", vec![], vec![link(&format!("{}/delete", view.action), texts.delete_row)]));
    }
    document(panel, viewer, &view.title, Some(index), content)
}

/// The page that asks before a row is deleted.
/// The page that asks before a row is deleted: its id as it is shown, and as paths write it.
pub fn confirm(panel: &Panel, viewer: &Viewer, index: usize, id: &str, in_path: &str) -> String {
    let texts = texts(&panel.lang);
    let item = format!("{}/{in_path}", panel.base(index));
    let name = format!("{} #{id}", panel.models[index].label);
    let content = vec![el(
        "div",
        vec![("class", t("card"))],
        vec![
            el("p", vec![], vec![t(&format!("{} {name}{}", texts.confirm.0, texts.confirm.1))]),
            el(
                "form",
                vec![("method", t("post")), ("action", t(&format!("{item}/delete"))), ("class", t("row"))],
                vec![
                    el("button", vec![("type", t("submit")), ("class", t("danger"))], vec![t(texts.delete)]),
                    el("a", vec![("class", t("button ghost")), ("href", t(&item))], vec![t(texts.cancel)]),
                ],
            ),
        ],
    )];
    document(panel, viewer, &format!("{} {name}", texts.delete), Some(index), content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_allows_the_theme_and_the_style_of_the_pages_only() {
        let p = policy();
        assert!(p.starts_with("default-src 'none'; style-src 'self' 'sha256-"), "{p}");
        assert!(p.contains(&crate::csp::hash_source(STYLE)));
        assert!(p.contains("form-action 'self'") && p.contains("frame-ancestors 'none'"));
        assert!(!p.contains("script-src") && !p.contains("unsafe"));
    }

    #[test]
    fn the_texts_follow_the_language() {
        assert!(std::ptr::eq(texts("fr-CA"), texts("fr")) && std::ptr::eq(texts("de"), texts("en")));
        assert_eq!(texts("fr").add, "Ajouter");
        assert_eq!(texts("en").add, "Add");
    }

    #[test]
    fn numbers_of_rules_are_written_without_a_useless_fraction() {
        assert_eq!(number(120.0).display(), "120");
        assert_eq!(number(0.5).display(), "0.5");
        assert_eq!(number(-3.0).display(), "-3");
    }
}
