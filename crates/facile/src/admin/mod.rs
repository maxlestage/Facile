//! The admin panel: `admin_panel(app {models: [tasks projects]})` gives the
//! models a dashboard, lists with search, sorting, filters and pages, and
//! forms to create, change and delete rows, made from their fields.
//!
//! | Route | Page |
//! |---|---|
//! | `GET /admin` | every model, with its number of rows |
//! | `GET /admin/<table>?q=&sort=&dir=&page=` | the rows: search in the texts, sort, filter the booleans, pages |
//! | `GET/POST /admin/<table>/new` | creates a row |
//! | `GET/POST /admin/<table>/:id` | changes a row |
//! | `GET/POST /admin/<table>/:id/delete` | deletes a row, after a confirmation |
//!
//! **Who gets in.** With accounts, the administrators (visitors are sent
//! to the login page, the other users get `403`). Without accounts,
//! outside production only, the requests of this machine that no proxy
//! relayed. `allow: fn(req)` decides otherwise.
//!
//! Rows are written through the rules of the fields, as `db.insert` and
//! `db.update` do. The generated key and the timestamps are never changed;
//! a field whose name contains `password`, `secret` or `token` is never
//! shown, searched, sorted nor written.
//!
//! The application says what it wants in its field `admin`
//! ([`crate::host::admin`]); [`prepare`] reads it when the application is
//! loaded. An application without a panel runs nothing of this.

pub mod pages;

use std::cell::RefCell;
use std::rc::Rc;

use facile_core::util::{self, error, field, tr};
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::{Record, Value};

use crate::auth::flows::{self, encode_component};
use crate::host::{request, respond};
use crate::http::Response;
use crate::orm::host::{insert_checked, rule_errors, update_checked, Refused};
use crate::orm::model::{model_of, Field, Kind, Model};
use crate::orm::query::{cell_of, Cond, Filter, Op, Query};
use crate::orm::{self, Cell};
use pages::{Choice, FormView, Heading, Input, ListView, Shown, Viewer};

/// The name of the function, in messages.
const F: &str = "admin_panel";

/// The messages of a form, by field.
type Messages = Vec<(String, String)>;

/// A `belongs_to` is a list to choose from up to this many rows; an id to type beyond.
const MAX_CHOICES: usize = 200;

/// A model of the panel.
/// The field of the form of a new row that takes its id, for a model whose rows are given their id.
fn id_field() -> Field {
    Field { name: "id".into(), kind: Kind::Text, required: true, max: Some(255.0), ..Field::default() }
}

/// An id in a path of the panel: one segment, whatever the id holds.
fn id_path(id: &Cell) -> String {
    let text = id.as_text();
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub struct Managed {
    pub model: Rc<Model>,
    /// The table's name, as a title: `Blog posts` for `blog_posts`.
    pub label: String,
    /// The field of the form of a new row that takes its id, when the rows of the model are given theirs.
    pub id: Option<Field>,
}

/// What `admin_panel(app {...})` asked.
pub struct Panel {
    /// Where the panel is: `/admin`.
    pub path: String,
    pub title: String,
    pub per_page: i64,
    pub models: Vec<Managed>,
    /// The function of the application that says who gets in.
    pub allow: Option<Value>,
    /// The language of the pages.
    pub lang: String,
}

impl Panel {
    /// The address of the list of a model.
    pub fn base(&self, index: usize) -> String {
        format!("{}/{}", self.path, self.models[index].model.table)
    }
}

thread_local! {
    static PANEL: RefCell<Option<Rc<Panel>>> = const { RefCell::new(None) };
}

/// A name as a title: `Blog posts` for `blog_posts`.
pub fn label_of(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => name.to_string(),
    }
}

/// What a field is called in the pages: `Project` for `project_id` made by `project: belongs_to(...)`.
fn field_label(f: &Field) -> String {
    match &f.refers {
        Some((_, relation)) if !relation.is_empty() => label_of(relation),
        _ => label_of(&f.name),
    }
}

/// A column that must never be shown: its name says it holds a secret.
pub fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    ["password", "secret", "token"].iter().any(|word| name.contains(word))
}

/// Reads what the application asked (its field `admin`) when it is loaded,
/// on its thread.
pub fn prepare(app: &Value) -> Result<(), String> {
    PANEL.with(|p| *p.borrow_mut() = None);
    let Some(options) = field(app, "admin") else { return Ok(()) };
    let mut models = Vec::new();
    if let Some(Value::List(l)) = field(options, "models") {
        for v in l.iter() {
            let model = model_of(v)?;
            models.push(Managed { label: label_of(&model.table), id: (model.key == Kind::Text).then(id_field), model });
        }
    }
    let text = |k: &str| field(options, k).map(|v| v.display());
    let panel = Panel {
        path: text("path").unwrap_or_else(|| "/admin".into()),
        title: text("title").unwrap_or_else(|| "Admin".into()),
        per_page: match field(options, "per_page") {
            Some(Value::Int(n)) => (*n).clamp(1, 500),
            _ => 25,
        },
        models,
        allow: field(options, "allow").filter(|f| f.is_callable()).cloned(),
        lang: field(app, "settings").and_then(|s| field(s, "lang")).map(|l| l.display()).unwrap_or_else(crate::runtime::default_lang),
    };
    PANEL.with(|p| *p.borrow_mut() = Some(Rc::new(panel)));
    Ok(())
}

/// Called once when the server starts: says when the panel lets nobody in.
pub fn start(first: bool, production: bool) {
    let closed = PANEL.with(|p| p.borrow().as_ref().is_some_and(|p| p.allow.is_none())) && !crate::auth::enabled();
    if first && production && closed {
        rythme::io::err_line(&format!(
            "facile: {}",
            tr(
                "the admin panel answers 403 to everyone in production: add accounts (`auth.accounts(app)`: administrators get in), or say who gets in with `admin_panel(app {allow: fn(req) ...})`",
                "le panneau d'administration répond 403 à tout le monde en production : ajoutez des comptes (`auth.accounts(app)` : les administrateurs entrent), ou dites qui entre avec `admin_panel(app {allow: fn(req) ...})`",
            )
        ));
    }
}

fn panel(span: Span) -> Fallible<Rc<Panel>> {
    PANEL.with(|p| p.borrow().clone()).ok_or_else(|| {
        error(
            F,
            tr(
                "the admin panel belongs to the application that is served: call `admin_panel` on it, not on an application given to `mount`",
                "le panneau d'administration appartient à l'application servie : appelez `admin_panel` sur elle, pas sur une application donnée à `mount`",
            ),
            span,
        )
    })
}

// ----- the request ----------------------------------------------------------

/// What a handler reads of the request, once.
struct Seen {
    path: String,
    query: Vec<(String, String)>,
    form: Vec<(String, String)>,
    wants_html: bool,
    cross_site: bool,
    /// From this machine, not relayed by a proxy.
    local: bool,
}

fn seen(span: Span) -> Fallible<Seen> {
    request::current(F, span, |r| {
        let post = !matches!(r.method(), "GET" | "HEAD");
        Seen {
            path: r.path().to_string(),
            query: crate::http::parse_query(r.query()),
            form: if post { crate::http::parse_query(&String::from_utf8_lossy(&r.body)) } else { Vec::new() },
            wants_html: r.header("accept").is_some_and(|a| a.contains("text/html")),
            cross_site: post && crate::natives::cross_site(r),
            local: crate::ops::is_local(r),
        }
    })
}

fn value_of<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn page(status: u16, html: String) -> Response {
    let mut r = Response::html(status, html);
    r.set_header(crate::csp::POLICY, pages::policy());
    r.set_header("cache-control", "no-store");
    r
}

fn see_other(location: &str) -> Response {
    let mut r = Response::empty(303);
    r.set_header("location", location.to_string());
    r.set_header("cache-control", "no-store");
    r
}

fn done(r: Response) -> Fallible<Value> {
    Ok(respond::to_value(&r))
}

fn database(span: Span) -> impl Fn(String) -> Box<rythme::diagnostic::Diagnostic> {
    move |e| error(F, e, span)
}

// ----- who gets in ----------------------------------------------------------

fn forbidden(panel: &Panel, s: &Seen) -> Value {
    let texts = pages::texts(&panel.lang);
    let r = if s.wants_html {
        page(403, pages::message(panel, &Viewer::default(), texts.forbidden, texts.forbidden_text))
    } else {
        let mut r = respond::error_response(403, "administrators only", "réservé aux administrateurs");
        r.set_header("cache-control", "no-store");
        r
    };
    respond::to_value(&r)
}

fn viewer_of(user: Option<&crate::auth::users::User>) -> Viewer {
    match (user, crate::auth::state()) {
        (Some(user), Ok(state)) => Viewer { email: Some(user.email.clone()), account: Some(state.config.path("/account")) },
        _ => Viewer::default(),
    }
}

/// Who looks at the panel when the request may use it, the answer otherwise.
fn enter(it: &mut Interp, panel: &Panel, req: &Value, s: &Seen, span: Span) -> Fallible<Result<Viewer, Value>> {
    let accounts = crate::auth::enabled();
    match &panel.allow {
        Some(allow) => {
            let allowed = match it.call(allow.clone(), vec![req.clone()], span)? {
                Value::Bool(b) => b,
                other => {
                    return Err(error(
                        F,
                        tr(
                            &format!("`allow` says whether the request gets in: it must give true or false, not {}", util::short(&other)),
                            &format!("`allow` dit si la requête entre : elle doit donner true ou false, pas {}", util::short(&other)),
                        ),
                        span,
                    ))
                }
            };
            if !accounts {
                return Ok(if allowed { Ok(Viewer::default()) } else { Err(forbidden(panel, s)) });
            }
            if allowed {
                return Ok(Ok(viewer_of(crate::auth::current_user(F, span)?.as_ref())));
            }
            // A visitor may be someone the rule lets in: the login page first.
            Ok(Err(match flows::require_login(F, span)? {
                Ok(_) => forbidden(panel, s),
                Err(answer) => answer,
            }))
        }
        None if accounts => Ok(flows::require_admin(F, span)?.map(|user| viewer_of(Some(&user)))),
        // Without accounts: while developing, from this machine.
        None if !crate::runtime::production() && s.local => Ok(Ok(Viewer::default())),
        None => Ok(Err(forbidden(panel, s))),
    }
}

/// What every handler starts with.
struct Opened {
    panel: Rc<Panel>,
    s: Seen,
    viewer: Viewer,
}

fn open(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Result<Opened, Value>> {
    // Who gets in, and what the tables hold, change from one request to the next.
    util::mark_impure();
    let panel = panel(span)?;
    let s = seen(span)?;
    let texts = pages::texts(&panel.lang);
    // A form posted by a page of another site is refused, as `mw.csrf` does.
    if s.cross_site {
        return Ok(Err(respond::to_value(&page(403, pages::message(&panel, &Viewer::default(), "403", texts.other_site)))));
    }
    Ok(match enter(it, &panel, &a[0], &s, span)? {
        Ok(viewer) => Ok(Opened { panel, s, viewer }),
        Err(answer) => Err(answer),
    })
}

impl Opened {
    fn not_found(&self) -> Value {
        let texts = pages::texts(&self.panel.lang);
        respond::to_value(&page(404, pages::message(&self.panel, &self.viewer, texts.not_found, texts.no_row)))
    }

    /// The model the path names: `/admin/<table>/...`.
    fn model(&self) -> Option<usize> {
        let rest = self.s.path.strip_prefix(self.panel.path.as_str())?;
        let table = rest.split('/').find(|part| !part.is_empty())?;
        self.panel.models.iter().position(|m| m.model.table == table)
    }
}

/// The id the path names (`/admin/<table>/:id`), as the model has them.
fn id_of(m: &Model, a: &[Value]) -> Option<Cell> {
    let id = a.first().and_then(|req| field(req, "params")).and_then(|p| field(p, "id"))?;
    crate::orm::host::key_of_text(m, &id.display())
}

// ----- the columns ----------------------------------------------------------

/// A column the pages show: where it is in a row, its name and its kind.
struct Column<'a> {
    at: usize,
    name: &'a str,
    kind: Kind,
    field: Option<&'a Field>,
}

/// The columns shown, in the order of the model: the key, the fields that
/// hold no secret, the timestamps.
fn columns(m: &Model) -> Vec<Column<'_>> {
    m.column_names()
        .enumerate()
        .filter(|(_, name)| !is_secret(name))
        .map(|(at, name)| Column { at, name, kind: m.kind_of(name).unwrap_or(Kind::Text), field: m.field(name) })
        .collect()
}

/// The fields the forms change.
fn editable(m: &Model) -> impl Iterator<Item = &Field> {
    m.fields.iter().filter(|f| !is_secret(&f.name))
}

fn truth(c: &Cell) -> Option<bool> {
    match c {
        Cell::Bool(b) => Some(*b),
        Cell::Int(n) => Some(*n != 0),
        Cell::Text(t) => Some(matches!(t.as_str(), "true" | "t" | "1")),
        Cell::Float(f) => Some(*f != 0.0),
        Cell::Null => None,
    }
}

/// A cell as a form holds it.
fn form_text(c: &Cell, kind: Kind) -> String {
    match (kind, c) {
        (_, Cell::Null) => String::new(),
        (Kind::Bool, c) => truth(c).unwrap_or(false).to_string(),
        // JSON on several lines, to be read and changed.
        (Kind::Json, Cell::Text(t)) => match serde_json::from_str::<serde_json::Value>(t) {
            Ok(json) => serde_json::to_string_pretty(&json).unwrap_or_else(|_| t.clone()),
            Err(_) => t.clone(),
        },
        (_, c) => c.as_text(),
    }
}

/// A cell as a list shows it: on one line, cut when long.
fn list_text(c: &Cell, kind: Kind, texts: &pages::Texts) -> String {
    match (kind, c) {
        (_, Cell::Null) => String::new(),
        (Kind::Bool, c) => if truth(c).unwrap_or(false) { texts.yes } else { texts.no }.to_string(),
        (_, c) => shorten(&c.as_text()),
    }
}

fn shorten(text: &str) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line
    }
}

/// The row of an id.
fn find(m: &Model, id: &Cell) -> Result<Option<orm::Row>, String> {
    Ok(orm::select(m, &Query { limit: Some(1), ..Query::eq("id", id.clone()) })?.into_iter().next())
}

fn count(m: &Model, q: &Query) -> Result<i64, String> {
    Ok(match orm::aggregate(m, q, "count", "*")? {
        Cell::Int(n) => n,
        _ => 0,
    })
}

// ----- the dashboard --------------------------------------------------------

pub fn dashboard(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let mut counts = Vec::new();
    for m in &o.panel.models {
        counts.push(count(&m.model, &Query::default()).map_err(database(span))?);
    }
    done(page(200, pages::dashboard(&o.panel, &o.viewer, &counts)))
}

// ----- the list -------------------------------------------------------------

/// What the address of a list asks: `?q=milk&sort=title&dir=desc&done=true&page=2`.
struct Asked {
    q: String,
    sort: Option<String>,
    desc: bool,
    filters: Vec<(String, bool)>,
    page: i64,
}

impl Asked {
    fn read(query: &[(String, String)], columns: &[Column]) -> Asked {
        let sort = value_of(query, "sort").filter(|name| columns.iter().any(|c| c.name == *name)).map(str::to_string);
        let filters = columns
            .iter()
            .filter(|c| c.kind == Kind::Bool)
            .filter_map(|c| match value_of(query, c.name) {
                Some("true" | "1") => Some((c.name.to_string(), true)),
                Some("false" | "0") => Some((c.name.to_string(), false)),
                _ => None,
            })
            .collect();
        Asked {
            q: value_of(query, "q").unwrap_or_default().trim().to_string(),
            sort,
            desc: value_of(query, "dir") == Some("desc"),
            filters,
            page: value_of(query, "page").and_then(|p| p.parse().ok()).unwrap_or(1).max(1),
        }
    }

    /// What the address holds besides the page.
    fn kept(&self, with_search: bool) -> Vec<(String, String)> {
        let mut params = Vec::new();
        if with_search && !self.q.is_empty() {
            params.push(("q".to_string(), self.q.clone()));
        }
        if let Some(sort) = &self.sort {
            params.push(("sort".to_string(), sort.clone()));
            if self.desc {
                params.push(("dir".to_string(), "desc".to_string()));
            }
        }
        for (name, value) in &self.filters {
            params.push((name.clone(), value.to_string()));
        }
        params
    }

    /// The address of this list with some parameters changed (`None` takes one out).
    fn link(&self, base: &str, changes: &[(&str, Option<String>)]) -> String {
        let mut params = self.kept(true);
        if self.page > 1 {
            params.push(("page".to_string(), self.page.to_string()));
        }
        for (name, value) in changes {
            params.retain(|(n, _)| n != name);
            if let Some(value) = value {
                params.push((name.to_string(), value.clone()));
            }
        }
        if params.is_empty() {
            return base.to_string();
        }
        let query: Vec<String> = params.iter().map(|(n, v)| format!("{}={}", encode_component(n), encode_component(v))).collect();
        format!("{base}?{}", query.join("&"))
    }

    /// The query of the rows asked, without its page.
    fn query(&self, searched: &[&str]) -> Query {
        let mut q = Query::default();
        if !self.q.is_empty() && !searched.is_empty() {
            let any = searched.iter().map(|name| Filter::One(Cond::new(name, Op::Contains, Cell::Text(self.q.clone())))).collect();
            q.filters.push(Filter::Any(any));
        }
        for (name, value) in &self.filters {
            q.filters.push(Filter::One(Cond::new(name, Op::Eq, Cell::Bool(*value))));
        }
        match &self.sort {
            // Rows with the same value keep the order of their ids, on every database.
            Some(sort) if sort != "id" => q.order = vec![(sort.clone(), self.desc), ("id".to_string(), false)],
            _ => q.order = vec![("id".to_string(), self.desc)],
        }
        q
    }
}

pub fn list(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let (panel, m) = (&o.panel, &*o.panel.models[index].model);
    let texts = pages::texts(&panel.lang);
    let base = panel.base(index);
    let columns = columns(m);
    let asked = Asked::read(&o.s.query, &columns);
    // Every text of the model is searched, but those that hold a secret.
    let searched: Vec<&str> = columns.iter().filter(|c| c.kind == Kind::Text && c.field.is_some()).map(|c| c.name).collect();
    let mut q = asked.query(&searched);
    let total = count(m, &q).map_err(database(span))?;
    let pages = ((total + panel.per_page - 1) / panel.per_page).max(1);
    let page_number = asked.page.min(pages);
    q.limit = Some(panel.per_page);
    q.offset = Some((page_number - 1) * panel.per_page);
    let found = orm::select(m, &q).map_err(database(span))?;
    let tables = |table: &str| panel.models.iter().position(|x| x.model.table == table);
    let rows = found
        .iter()
        .map(|row| {
            let id = row.first().map(id_path).unwrap_or_default();
            columns
                .iter()
                .map(|c| {
                    let cell = row.get(c.at).unwrap_or(&Cell::Null);
                    let text = list_text(cell, c.kind, texts);
                    let href = match c.field.and_then(|f| f.refers.as_ref()) {
                        _ if c.name == "id" => Some(format!("{base}/{id}")),
                        // The row a `belongs_to` refers to, when the panel has its table.
                        Some((table, _)) if !text.is_empty() => tables(table).map(|i| format!("{}/{}", panel.base(i), id_path(cell))),
                        _ => None,
                    };
                    Shown { text, href }
                })
                .collect()
        })
        .collect();
    let headings = columns
        .iter()
        .map(|c| {
            let sorted = asked.sort.as_deref() == Some(c.name) || (asked.sort.is_none() && c.name == "id");
            let (dir, arrow) = match (sorted, asked.desc) {
                (true, false) => (Some("desc".to_string()), " ↑"),
                (true, true) => (None, " ↓"),
                (false, _) => (None, ""),
            };
            Heading {
                label: c.field.map(field_label).unwrap_or_else(|| label_of(c.name)),
                href: asked.link(&base, &[("sort", Some(c.name.to_string())), ("dir", dir), ("page", None)]),
                arrow,
            }
        })
        .collect();
    let filters = columns
        .iter()
        .filter(|c| c.kind == Kind::Bool)
        .map(|c| {
            let to = |value: Option<bool>| asked.link(&base, &[(c.name, value.map(|v| v.to_string())), ("page", None)]);
            Choice {
                label: c.field.map(field_label).unwrap_or_else(|| label_of(c.name)),
                current: asked.filters.iter().find(|(name, _)| name == c.name).map(|(_, v)| *v),
                links: [to(None), to(Some(true)), to(Some(false))],
            }
        })
        .collect();
    let to_page = |n: i64| asked.link(&base, &[("page", (n > 1).then(|| n.to_string()))]);
    let view = ListView {
        headings,
        rows,
        search: (!searched.is_empty()).then(|| asked.q.clone()),
        kept: asked.kept(false),
        filters,
        notice: match value_of(&o.s.query, "notice") {
            Some("created") => Some(texts.created),
            Some("saved") => Some(texts.saved),
            Some("deleted") => Some(texts.deleted),
            _ => None,
        },
        total,
        page: page_number,
        pages,
        previous: (page_number > 1).then(|| to_page(page_number - 1)),
        next: (page_number < pages).then(|| to_page(page_number + 1)),
    };
    done(page(200, pages::list(panel, &o.viewer, index, &view)))
}

// ----- the forms ------------------------------------------------------------

/// Whether the rows of this model are the users of the accounts.
fn is_accounts(m: &Model) -> bool {
    m.table == crate::auth::users::TABLE && crate::auth::enabled()
}

/// The rows a `belongs_to` may refer to, when the panel has their table
/// and they are few enough to choose from: their id, and their first text.
fn choices(panel: &Panel, f: &Field) -> Result<Option<Vec<(String, String)>>, String> {
    let Some((table, _)) = &f.refers else { return Ok(None) };
    let Some(other) = panel.models.iter().find(|m| m.model.table == *table) else { return Ok(None) };
    let other = &*other.model;
    let rows = orm::select(other, &Query { limit: Some(MAX_CHOICES as i64 + 1), ..Query::default() })?;
    if rows.len() > MAX_CHOICES {
        return Ok(None);
    }
    let named = columns(other).into_iter().find(|c| c.kind == Kind::Text && c.field.is_some()).map(|c| c.at);
    Ok(Some(
        rows.iter()
            .map(|row| {
                let id = row.first().map(|c| c.as_text()).unwrap_or_default();
                let name = named.and_then(|at| row.get(at)).map(|c| shorten(&c.as_text())).filter(|n| !n.is_empty());
                let shown = match name {
                    Some(name) => format!("{id} · {name}"),
                    None => id.clone(),
                };
                (id, shown)
            })
            .collect(),
    ))
}

/// What a form sent for a field, as the form shows it again.
fn sent(f: &Field, form: &[(String, String)]) -> String {
    let raw = value_of(form, &f.name);
    if f.kind == Kind::Bool && f.one_of.is_empty() {
        // A box that is not ticked sends nothing.
        return raw.is_some_and(|v| !matches!(v, "" | "false" | "0" | "off")).to_string();
    }
    raw.unwrap_or_default().to_string()
}

/// The record a form sent, for the rules of the fields, and what is wrong
/// before them (a text that is not JSON).
fn record_of(it: &Interp, panel: &Panel, m: &Model, form: &[(String, String)]) -> (Record, Vec<(String, String)>) {
    let texts = pages::texts(&panel.lang);
    let mut record = Record::new();
    let mut errors = Vec::new();
    for f in editable(m) {
        let text = sent(f, form);
        let value = match f.kind {
            Kind::Bool if f.one_of.is_empty() => Value::Bool(text == "true"),
            _ if text.trim().is_empty() => Value::Unit,
            Kind::Json => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(json) => facile_core::json::from_json(it, &json),
                Err(_) => {
                    errors.push((f.name.clone(), texts.json.to_string()));
                    continue;
                }
            },
            Kind::Text if is_accounts(m) && f.name == "email" => Value::text(&crate::auth::users::normalize_email(&text)),
            // A browser sends the lines of a text with `\r\n`.
            Kind::Text => Value::text(&text.replace("\r\n", "\n")),
            _ => Value::text(text.trim()),
        };
        record.set(Rc::from(f.name.as_str()), value);
    }
    (record, errors)
}

/// The form of a row (`target`: the row being changed, none for a new
/// one): `text` gives what each field holds.
fn form_page(
    o: &Opened,
    index: usize,
    target: Option<(&Cell, &orm::Row)>,
    text: &dyn Fn(&Field) -> String,
    errors: Messages,
    general: Option<String>,
    span: Span,
) -> Fallible<Value> {
    let (id, row) = (target.map(|(id, _)| id), target.map(|(_, row)| row));
    let (panel, managed) = (&o.panel, &o.panel.models[index]);
    let m = &*managed.model;
    let texts = pages::texts(&panel.lang);
    let mut inputs = Vec::new();
    // A new row of a model whose ids are texts is given its id.
    if let (None, Some(f)) = (id, &managed.id) {
        inputs.push(Input { locked: false, choices: None, label: field_label(f), text: text(f), field: f });
    }
    for f in editable(m) {
        let value = text(f);
        inputs.push(Input {
            // The two-factor codes of a user are turned on by the user, with a secret: here they are only turned off.
            locked: is_accounts(m) && f.name == "two_factor" && value != "true",
            choices: choices(panel, f).map_err(database(span))?,
            label: field_label(f),
            text: value,
            field: f,
        });
    }
    // What is wrong with a field the form does not show is said above it.
    let hidden: Vec<String> =
        errors.iter().filter(|(name, _)| !inputs.iter().any(|i| i.field.name == *name)).map(|(name, e)| format!("{name} {e}")).collect();
    let general = match (general, hidden.is_empty()) {
        (Some(g), _) => Some(g),
        (None, false) => Some(format!("{} {}", texts.invalid, hidden.join(", "))),
        (None, true) => None,
    };
    let status = if errors.is_empty() && general.is_none() { 200 } else { 422 };
    let fixed = columns(m)
        .iter()
        .filter(|c| c.field.is_none() && !inputs.iter().any(|i| i.field.name == c.name))
        .map(|c| {
            let shown = match row {
                Some(row) => row.get(c.at).map(|cell| cell.as_text()).unwrap_or_default(),
                None => texts.automatic.to_string(),
            };
            (label_of(c.name), shown)
        })
        .collect();
    let base = panel.base(index);
    let view = FormView {
        title: match id {
            Some(id) => format!("{} #{}", managed.label, id.as_text()),
            None => format!("{}: {}", managed.label, texts.new_row),
        },
        action: match id {
            Some(id) => format!("{base}/{}", id_path(id)),
            None => format!("{base}/new"),
        },
        id: id.map(Cell::as_text),
        inputs,
        fixed,
        errors,
        general,
    };
    done(page(status, pages::form(panel, &o.viewer, index, &view)))
}

/// What the database refused, as the form says it; an error for what is not the form's fault.
fn refusal(o: &Opened, refused: Refused, span: Span) -> Fallible<(Messages, Option<String>)> {
    let texts = pages::texts(&o.panel.lang);
    match refused {
        Refused::Invalid(errors) => Ok((errors, None)),
        // Two requests at once for the same unique value: the index of the database refused the second.
        Refused::Database(e) if e.to_lowercase().contains("unique") || e.to_lowercase().contains("duplicate") => {
            Ok((Vec::new(), Some(texts.taken.to_string())))
        }
        Refused::Database(e) => Err(error(F, e, span)),
        Refused::Missing => Ok((Vec::new(), Some(texts.no_row.to_string()))),
    }
}

/// Adds what the rules of the fields say to what the form already found
/// wrong, one message per field.
fn also(errors: &mut Vec<(String, String)>, more: Vec<(String, String)>) {
    for (name, message) in more {
        if !errors.iter().any(|(n, _)| *n == name) {
            errors.push((name, message));
        }
    }
}

pub fn new_page(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    // A new row starts with the defaults of its fields.
    let defaults = |f: &Field| match &f.default {
        Some(v) if f.kind == Kind::Json => facile_core::json::to_json_text(v),
        Some(v) => form_text(&cell_of(v), f.kind),
        None if f.kind == Kind::Bool => "false".to_string(),
        None => String::new(),
    };
    form_page(&o, index, None, &defaults, Vec::new(), None, span)
}

pub fn create(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let m = o.panel.models[index].model.clone();
    let (mut record, mut errors) = record_of(it, &o.panel, &m, &o.s.form);
    if let Some(f) = &o.panel.models[index].id {
        record.set(Rc::from("id"), Value::text(sent(f, &o.s.form).trim()));
    }
    if is_accounts(&m) && m.field("two_factor").is_some() {
        // Only the user turns the two-factor codes on, with a secret.
        record.set(Rc::from("two_factor"), Value::Bool(false));
    }
    let again = |f: &Field| sent(f, &o.s.form);
    if !errors.is_empty() {
        // Everything that is wrong is said at once.
        also(&mut errors, rule_errors(&m, &record, None));
    }
    if errors.is_empty() {
        match insert_checked(&m, &record) {
            Ok(_) => return done(see_other(&format!("{}?notice=created", o.panel.base(index)))),
            Err(refused) => {
                let (fields, general) = refusal(&o, refused, span)?;
                errors.extend(fields);
                if let Some(general) = general {
                    return form_page(&o, index, None, &again, errors, Some(general), span);
                }
            }
        }
    }
    form_page(&o, index, None, &again, errors, None, span)
}

/// The row the path names, or the page that says there is none.
fn row_of(o: &Opened, index: usize, a: &[Value], span: Span) -> Fallible<Result<(Cell, orm::Row), Value>> {
    let m = &o.panel.models[index].model;
    let Some(id) = id_of(m, a) else { return Ok(Err(o.not_found())) };
    Ok(match find(m, &id).map_err(database(span))? {
        Some(row) => Ok((id, row)),
        None => Err(o.not_found()),
    })
}

pub fn edit_page(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let (id, row) = match row_of(&o, index, a, span)? {
        Ok(found) => found,
        Err(answer) => return Ok(answer),
    };
    let m = o.panel.models[index].model.clone();
    let names: Vec<&str> = m.column_names().collect();
    let held = |f: &Field| {
        let at = names.iter().position(|n| *n == f.name);
        form_text(at.and_then(|at| row.get(at)).unwrap_or(&Cell::Null), f.kind)
    };
    form_page(&o, index, Some((&id, &row)), &held, Vec::new(), None, span)
}

pub fn save(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let (id, row) = match row_of(&o, index, a, span)? {
        Ok(found) => found,
        Err(answer) => return Ok(answer),
    };
    let m = o.panel.models[index].model.clone();
    let texts = pages::texts(&o.panel.lang);
    let (mut record, mut errors) = record_of(it, &o.panel, &m, &o.s.form);
    if is_accounts(&m) && m.field("two_factor").is_some() {
        let at = m.column_names().position(|n| n == "two_factor");
        let on = at.and_then(|at| row.get(at)).and_then(truth).unwrap_or(false);
        if !on {
            // The box cannot be ticked; a request that ticks it all the same is told why.
            if matches!(record.get("two_factor"), Some(Value::Bool(true))) {
                errors.push(("two_factor".to_string(), texts.only_off.to_string()));
            }
            record = record.without("two_factor");
        }
    }
    let again = |f: &Field| sent(f, &o.s.form);
    if !errors.is_empty() {
        also(&mut errors, rule_errors(&m, &record, Some(&id)));
    }
    if errors.is_empty() {
        match update_checked(&m, &id, &record) {
            Ok(()) => return done(see_other(&format!("{}?notice=saved", o.panel.base(index)))),
            Err(Refused::Missing) => return Ok(o.not_found()),
            Err(refused) => {
                let (fields, general) = refusal(&o, refused, span)?;
                errors.extend(fields);
                if let Some(general) = general {
                    return form_page(&o, index, Some((&id, &row)), &again, errors, Some(general), span);
                }
            }
        }
    }
    form_page(&o, index, Some((&id, &row)), &again, errors, None, span)
}

pub fn confirm(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let id = match row_of(&o, index, a, span)? {
        Ok((id, _)) => id,
        Err(answer) => return Ok(answer),
    };
    done(page(200, pages::confirm(&o.panel, &o.viewer, index, &id.as_text(), &id_path(&id))))
}

pub fn delete(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let o = match open(it, a, span)? {
        Ok(o) => o,
        Err(answer) => return Ok(answer),
    };
    let Some(index) = o.model() else { return Ok(o.not_found()) };
    let m = &o.panel.models[index].model;
    let Some(id) = id_of(m, a) else { return Ok(o.not_found()) };
    match orm::delete_checked(m, &Query::eq("id", id)) {
        Ok(0) => return Ok(o.not_found()),
        Ok(_) => {}
        // Rows of another model still belong to it: said, and nothing is deleted.
        Err(orm::Refusal::Restricted(why)) => {
            let texts = pages::texts(&o.panel.lang);
            return done(page(409, pages::message(&o.panel, &o.viewer, texts.kept, &why)));
        }
        Err(orm::Refusal::Database(e)) => return Err(database(span)(e)),
    }
    done(see_other(&format!("{}?notice=deleted", o.panel.base(index))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_recognized() {
        for name in ["password", "password_hash", "api_token", "two_factor_secret", "Client_Secret"] {
            assert!(is_secret(name), "{name}");
        }
        for name in ["title", "email", "two_factor", "pass", "tokyo"] {
            assert!(!is_secret(name), "{name}");
        }
    }

    #[test]
    fn names_become_titles() {
        assert_eq!(label_of("blog_posts"), "Blog posts");
        assert_eq!(label_of("users"), "Users");
        assert_eq!(label_of("été"), "Été");
        assert_eq!(label_of("_"), "_");
    }

    #[test]
    fn cells_are_shown_as_text() {
        let t = pages::texts("en");
        assert_eq!(list_text(&Cell::Null, Kind::Text, t), "");
        assert_eq!(list_text(&Cell::Bool(true), Kind::Bool, t), "yes");
        // SQLite keeps booleans as numbers.
        assert_eq!(list_text(&Cell::Int(0), Kind::Bool, t), "no");
        assert_eq!(list_text(&Cell::Int(7), Kind::Int, t), "7");
        assert_eq!(list_text(&Cell::Text("a\nb".into()), Kind::Text, t), "a b");
        let long = list_text(&Cell::Text("x".repeat(200)), Kind::Text, t);
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));
        assert_eq!(form_text(&Cell::Int(1), Kind::Bool), "true");
        assert_eq!(form_text(&Cell::Null, Kind::Bool), "");
        assert_eq!(form_text(&Cell::Float(2.5), Kind::Float), "2.5");
        assert_eq!(form_text(&Cell::Text("{\"a\":1}".into()), Kind::Json), "{\n  \"a\": 1\n}");
        assert_eq!(form_text(&Cell::Text("not json".into()), Kind::Json), "not json");
    }

    #[test]
    fn the_address_of_a_list() {
        let m = Model {
            table: "tasks".into(),
            fields: vec![
                Field {
                    name: "title".into(),
                    kind: Kind::Text,
                    required: true,
                    unique: false,
                    index: false,
                    default: None,
                    min: None,
                    max: None,
                    email: false,
                    one_of: vec![],
                    refers: None,
                    ..Default::default()
                },
                Field {
                    name: "done".into(),
                    kind: Kind::Bool,
                    required: false,
                    unique: false,
                    index: false,
                    default: None,
                    min: None,
                    max: None,
                    email: false,
                    one_of: vec![],
                    refers: None,
                    ..Default::default()
                },
                Field {
                    name: "api_token".into(),
                    kind: Kind::Text,
                    required: false,
                    unique: false,
                    index: false,
                    default: None,
                    min: None,
                    max: None,
                    email: false,
                    one_of: vec![],
                    refers: None,
                    ..Default::default()
                },
            ],
            has_many: vec![],
            timestamps: true,
            ..Default::default()
        };
        let columns = columns(&m);
        assert_eq!(columns.iter().map(|c| c.name).collect::<Vec<_>>(), ["id", "title", "done", "created_at", "updated_at"]);
        assert_eq!(columns.iter().map(|c| c.at).collect::<Vec<_>>(), [0, 1, 2, 4, 5]);
        let query = crate::http::parse_query("q=+milk+&sort=title&dir=desc&done=true&page=3&api_token=x&nope=1");
        let asked = Asked::read(&query, &columns);
        assert_eq!((asked.q.as_str(), asked.sort.as_deref(), asked.desc, asked.page), ("milk", Some("title"), true, 3));
        assert_eq!(asked.filters, [("done".to_string(), true)]);
        assert_eq!(asked.link("/admin/tasks", &[]), "/admin/tasks?q=milk&sort=title&dir=desc&done=true&page=3");
        assert_eq!(asked.link("/admin/tasks", &[("page", None), ("done", None)]), "/admin/tasks?q=milk&sort=title&dir=desc");
        assert_eq!(
            asked.link("/admin/tasks", &[("q", Some("a b&c".into()))]),
            "/admin/tasks?sort=title&dir=desc&done=true&page=3&q=a%20b%26c"
        );
        // A secret is neither sorted nor filtered; a page that is not a number is the first.
        let asked = Asked::read(&crate::http::parse_query("sort=api_token&page=x&done=maybe"), &columns);
        assert_eq!((asked.sort.as_deref(), asked.page, asked.filters.len()), (None, 1, 0));
        assert_eq!(asked.link("/admin/tasks", &[]), "/admin/tasks");
        let q = asked.query(&["title"]);
        assert!(q.filters.is_empty());
        assert_eq!(q.order, [("id".to_string(), false)]);
    }
}
