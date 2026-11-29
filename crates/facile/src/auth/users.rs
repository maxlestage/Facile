//! The users: rows of the table `users`.
//!
//! Two models read the same table. The one applications get, `auth.users`,
//! has the fields that can be shown: `email`, `name`, `admin`,
//! `two_factor`, and the timestamps. The one kept here has three more
//! columns, which no record, no JSON and no query of the application ever
//! holds: the hash of the password, the two-factor secret (encrypted) and
//! the version of the sessions.

use std::cell::RefCell;
use std::rc::Rc;

use facile_core::util;
use rythme::interp::Interp;
use rythme::value::{Record, Shape, Value};

use crate::orm::model::Model;
use crate::orm::query::{Cond, Filter, Op, Query};
use crate::orm::{self, Cell};

/// The table of the users.
pub const TABLE: &str = "users";

/// A user, as the table holds it.
#[derive(Clone)]
pub struct User {
    pub id: i64,
    /// Lowercase, unique: what the user logs in with.
    pub email: String,
    pub name: String,
    pub admin: bool,
    /// Whether a code is asked after the password.
    pub two_factor: bool,
    pub created_at: String,
    pub updated_at: String,
    /// The Argon2id hash of the password; empty for a row made without one.
    pub(crate) password_hash: String,
    /// The secret of the authenticator app, encrypted for this row.
    pub(crate) two_factor_secret: Option<String>,
    /// Changes with the password: older sessions and reset links stop working.
    pub(crate) session_version: i64,
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted = |present: bool| if present { "<redacted>" } else { "<none>" };
        f.debug_struct("User")
            .field("id", &self.id)
            .field("email", &self.email)
            .field("name", &self.name)
            .field("admin", &self.admin)
            .field("two_factor", &self.two_factor)
            .field("password_hash", &redacted(!self.password_hash.is_empty()))
            .field("two_factor_secret", &redacted(self.two_factor_secret.is_some()))
            .field("session_version", &self.session_version)
            .finish()
    }
}

impl User {
    /// What a session or a reset link says of its user: `id:version`.
    pub(crate) fn claim(&self) -> String {
        format!("{}:{}", self.id, self.session_version)
    }
}

/// `"42:3"` as `(42, 3)`.
pub(crate) fn parse_claim(claim: &str) -> Option<(i64, i64)> {
    let (id, version) = claim.split_once(':')?;
    Some((id.parse().ok()?, version.parse().ok()?))
}

/// An address as it is kept: without spaces around, in lowercase.
pub fn normalize_email(address: &str) -> String {
    address.trim().to_lowercase()
}

fn field_value(name: &str, kind: &str, more: Vec<(&str, Value)>) -> Value {
    let mut fields = vec![("name", Value::text(name)), ("kind", util::sym(kind))];
    fields.extend(more);
    util::record(fields)
}

/// A model value, as `model("users" {...})` makes it.
fn model_value(fields: Vec<Value>) -> Value {
    let mut all = vec![
        ("facile", util::sym("model")),
        ("table", Value::text(TABLE)),
        ("fields", Value::list(fields)),
        ("timestamps", Value::Bool(true)),
    ];
    for list in ["wheres", "order", "includes", "pick"] {
        all.push((list, Value::list(Vec::new())));
    }
    all.push(("limit", Value::Unit));
    all.push(("offset", Value::Unit));
    util::record(all)
}

fn shown_fields() -> Vec<Value> {
    let yes = || Value::Bool(true);
    vec![
        field_value("email", "text", vec![("required", yes()), ("unique", yes()), ("email", yes()), ("max", Value::Int(254))]),
        field_value("name", "text", vec![("required", yes()), ("max", Value::Int(120))]),
        field_value("admin", "bool", vec![("default", Value::Bool(false))]),
        field_value("two_factor", "bool", vec![("default", Value::Bool(false))]),
    ]
}

/// `auth.users`: the model applications query, list in an API or in the
/// admin panel. It does not know the columns of the password and of the
/// two-factor secret: nothing made from it can show them.
pub fn public_model() -> Value {
    model_value(shown_fields())
}

/// The model of the whole table, for this module only.
fn whole_model_value() -> Value {
    let mut fields = shown_fields();
    fields.push(field_value("password_hash", "text", vec![]));
    fields.push(field_value("two_factor_secret", "text", vec![]));
    fields.push(field_value("session_version", "int", vec![("default", Value::Int(0))]));
    model_value(fields)
}

/// The whole model, and where each column is in its rows.
struct Table {
    model: Model,
    at: [usize; 10],
}

const COLUMNS: [&str; 10] =
    ["id", "email", "name", "admin", "two_factor", "created_at", "updated_at", "password_hash", "two_factor_secret", "session_version"];

thread_local! {
    static TABLE_MODEL: Rc<Table> = {
        // Read straight from the value: the models known by their table
        // (those of the application) never hold this one.
        let model = Model::from_value(&whole_model_value()).expect("the model of the users");
        let columns = model.columns();
        let at = COLUMNS.map(|c| columns.iter().position(|x| x == c).expect("a column of the users"));
        Rc::new(Table { model, at })
    };
    /// The shape of the records given to the application.
    static SHAPE: Rc<Shape> = Rc::new(Shape::new(COLUMNS[..7].iter().map(|k| Rc::from(*k)).collect()));
    static PUBLIC: RefCell<Option<Value>> = const { RefCell::new(None) };
}

fn table() -> Rc<Table> {
    TABLE_MODEL.with(|t| t.clone())
}

/// Creates the table, or adds the columns it lacks. Called once when the
/// server starts, before the workers.
pub fn migrate() -> Result<(), String> {
    orm::migrate_model(&table().model)
}

/// Makes `auth.users` the model known for the table `users` on this
/// thread (relations find models by their table: `belongs_to("users")`),
/// unless the application has a model of its own there.
pub fn remember() {
    if orm::model::model_named(TABLE).is_none() {
        let _ = orm::model::model_of(&public_value());
    }
}

fn text(c: &Cell) -> String {
    match c {
        Cell::Null => String::new(),
        c => c.as_text(),
    }
}

fn flag(c: &Cell) -> bool {
    match c {
        Cell::Bool(b) => *b,
        Cell::Int(n) => *n != 0,
        Cell::Text(t) => matches!(t.as_str(), "true" | "t" | "1"),
        _ => false,
    }
}

fn int(c: &Cell) -> i64 {
    match c {
        Cell::Int(n) => *n,
        Cell::Float(f) => *f as i64,
        Cell::Bool(b) => *b as i64,
        Cell::Text(t) => t.parse().unwrap_or(0),
        Cell::Null => 0,
    }
}

fn user_of(t: &Table, row: &[Cell]) -> User {
    let cell = |i: usize| row.get(t.at[i]).unwrap_or(&Cell::Null);
    User {
        id: int(cell(0)),
        email: text(cell(1)),
        name: text(cell(2)),
        admin: flag(cell(3)),
        two_factor: flag(cell(4)),
        created_at: text(cell(5)),
        updated_at: text(cell(6)),
        password_hash: text(cell(7)),
        two_factor_secret: Some(text(cell(8))).filter(|s| !s.is_empty()),
        session_version: int(cell(9)),
    }
}

fn equals(column: &str, value: Cell) -> Query {
    Query { filters: vec![Filter::One(Cond::new(column, Op::Eq, value))], limit: Some(1), ..Query::default() }
}

/// The user of an id.
pub fn find(id: i64) -> Result<Option<User>, String> {
    let t = table();
    Ok(orm::select(&t.model, &equals("id", Cell::Int(id)))?.first().map(|row| user_of(&t, row)))
}

/// The user of an address (case and spaces around do not count).
pub fn find_by_email(address: &str) -> Result<Option<User>, String> {
    let t = table();
    Ok(orm::select(&t.model, &equals("email", Cell::Text(normalize_email(address))))?.first().map(|row| user_of(&t, row)))
}

/// Why a user could not be created.
#[derive(Debug, PartialEq, Eq)]
pub enum CreateError {
    /// The address already has an account.
    Taken,
    Database(String),
}

/// A new user. The address is unique: [`CreateError::Taken`] when it has an account.
pub fn create(email: &str, name: &str, password_hash: &str, admin: bool) -> Result<User, CreateError> {
    let t = table();
    let email = normalize_email(email);
    if find_by_email(&email).map_err(CreateError::Database)?.is_some() {
        return Err(CreateError::Taken);
    }
    let now = orm::now_iso();
    let columns =
        ["email", "name", "admin", "two_factor", "password_hash", "session_version", "created_at", "updated_at"].map(String::from);
    let cells = vec![
        Cell::Text(email),
        Cell::Text(name.trim().to_string()),
        Cell::Bool(admin),
        Cell::Bool(false),
        Cell::Text(password_hash.to_string()),
        Cell::Int(0),
        Cell::Text(now.clone()),
        Cell::Text(now),
    ];
    match orm::insert(&t.model, &columns, cells) {
        Ok(row) => Ok(user_of(&t, &row)),
        // Two requests at once for the same address: the database's unique index refused the second.
        Err(e) if e.to_lowercase().contains("unique") || e.to_lowercase().contains("duplicate") => Err(CreateError::Taken),
        Err(e) => Err(CreateError::Database(e)),
    }
}

fn update(id: i64, mut columns: Vec<String>, mut cells: Vec<Cell>) -> Result<(), String> {
    columns.push("updated_at".into());
    cells.push(Cell::Text(orm::now_iso()));
    let mut by_id = equals("id", Cell::Int(id));
    by_id.limit = None;
    orm::update(&table().model, &by_id, &columns, cells).map(|_| ())
}

/// A new password: every session and every reset link made before stops working.
pub fn set_password(user: &User, password_hash: &str) -> Result<(), String> {
    update(
        user.id,
        vec!["password_hash".into(), "session_version".into()],
        vec![Cell::Text(password_hash.to_string()), Cell::Int(user.session_version + 1)],
    )
}

/// Every session made before stops working, the password staying: logged out everywhere.
pub fn end_sessions(user: &User) -> Result<(), String> {
    update(user.id, vec!["session_version".into()], vec![Cell::Int(user.session_version + 1)])
}

/// Turns the two-factor codes on (with the encrypted secret) or off (`None`).
pub fn set_two_factor(id: i64, sealed_secret: Option<&str>) -> Result<(), String> {
    update(
        id,
        vec!["two_factor".into(), "two_factor_secret".into()],
        vec![Cell::Bool(sealed_secret.is_some()), sealed_secret.map_or(Cell::Null, |s| Cell::Text(s.to_string()))],
    )
}

pub fn set_admin(id: i64, admin: bool) -> Result<(), String> {
    update(id, vec!["admin".into()], vec![Cell::Bool(admin)])
}

/// A user as applications see it: `{id email name admin two_factor created_at updated_at}`.
pub fn value(user: &User) -> Value {
    let vals = vec![
        Value::Int(user.id),
        Value::text(&user.email),
        Value::text(&user.name),
        Value::Bool(user.admin),
        Value::Bool(user.two_factor),
        Value::text(&user.created_at),
        Value::text(&user.updated_at),
    ];
    Value::Record(Rc::new(Record::with_shape(SHAPE.with(|s| s.clone()), vals)))
}

/// `auth.users`, made once per thread.
pub fn public_value() -> Value {
    PUBLIC.with(|p| p.borrow_mut().get_or_insert_with(public_model).clone())
}

/// `Some(user)` or `None`, as Rythme writes them.
pub fn option(it: &Interp, user: Option<&User>) -> Value {
    it.option(user.map(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims() {
        assert_eq!(parse_claim("42:3"), Some((42, 3)));
        assert_eq!(parse_claim("42"), None);
        assert_eq!(parse_claim("x:1"), None);
        assert_eq!(parse_claim("1:"), None);
        assert_eq!(normalize_email("  Ada@Example.COM "), "ada@example.com");
    }

    #[test]
    fn the_model_of_applications_has_no_secret() {
        let public = Model::from_value(&public_model()).unwrap();
        assert_eq!(public.table, "users");
        assert_eq!(public.columns(), ["id", "email", "name", "admin", "two_factor", "created_at", "updated_at"]);
        let whole = Model::from_value(&whole_model_value()).unwrap();
        for secret in ["password_hash", "two_factor_secret", "session_version"] {
            assert!(public.kind_of(secret).is_none(), "{secret}");
            assert!(whole.kind_of(secret).is_some(), "{secret}");
        }
        assert!(public.field("email").is_some_and(|f| f.unique && f.required && f.email));
    }

    #[test]
    fn debug_shows_no_secret() {
        let user = User {
            id: 1,
            email: "ada@example.com".into(),
            name: "Ada".into(),
            admin: false,
            two_factor: true,
            created_at: String::new(),
            updated_at: String::new(),
            password_hash: "$argon2id$v=19$secret-hash".into(),
            two_factor_secret: Some("JBSWY3DPEHPK3PXP".into()),
            session_version: 0,
        };
        let debug = format!("{user:?}");
        assert!(debug.contains("ada@example.com") && debug.contains("<redacted>"), "{debug}");
        assert!(!debug.contains("argon2") && !debug.contains("JBSWY3DP"), "{debug}");
        // The record given to applications: seven fields, none of them secret.
        let shown = facile_core::json::to_json_text(&value(&user));
        assert!(
            shown.starts_with("{\"id\":1,\"email\":\"ada@example.com\",\"name\":\"Ada\",\"admin\":false,\"two_factor\":true,"),
            "{shown}"
        );
        assert!(!shown.contains("argon2") && !shown.contains("JBSWY3DP") && !shown.contains("session_version"), "{shown}");
    }
}
