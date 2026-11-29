//! Versioned migrations and seeds.
//!
//! `migrations(app [migration(1 "create_posts" posts) ...])` gives the
//! application its migrations; each runs once, in the order of its version,
//! in a transaction, and the table `facile_migrations` remembers it. They
//! run when the server starts and with `facile db:migrate`, on whichever
//! database the application uses: the table is read and written through
//! the ORM.

use facile_core::util::{field, name_of, tr, variant_name};
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

use crate::orm::model::{Field, Kind, Model};
use crate::orm::query::Query;
use crate::orm::{self, Cell};

/// The names a step for one database goes by: what `health` calls each of them.
pub const DATABASES: [&str; 7] = ["memory", "sqlite", "postgres", "mysql", "redis", "mongodb", "nuage"];

/// The table that remembers the migrations that ran.
pub const TABLE: &str = "facile_migrations";

/// A migration, read from the value `migration(...)` made.
#[derive(Clone)]
pub struct Migration {
    pub version: i64,
    pub name: String,
    pub steps: Value,
}

/// What a migration is to a database.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub version: i64,
    pub name: String,
    /// When it ran (`2026-11-28T08:30:00Z`); `None`: it has not yet.
    pub applied_at: Option<String>,
}

fn model() -> Model {
    let field = |name: &str, kind: Kind, unique: bool| Field {
        name: name.to_string(),
        kind,
        required: false,
        unique,
        index: false,
        default: None,
        min: None,
        max: None,
        email: false,
        one_of: Vec::new(),
        refers: None,
        ..Default::default()
    };
    Model {
        table: TABLE.to_string(),
        fields: vec![field("version", Kind::Int, true), field("name", Kind::Text, false), field("applied_at", Kind::DateTime, false)],
        has_many: Vec::new(),
        timestamps: false,
        ..Default::default()
    }
}

/// The migrations of an application, in the order of their versions. Two
/// with the same version are refused: which one ran could not be told.
pub fn read(values: &[Value]) -> Result<Vec<Migration>, String> {
    let mut list: Vec<Migration> = Vec::with_capacity(values.len());
    for v in values {
        if field(v, "facile").and_then(name_of).as_deref() != Some("migration") {
            return Err(tr(
                "a migration is made by `migration(version name steps)`",
                "une migration se fait avec `migration(version nom étapes)`",
            ));
        }
        let version = match field(v, "version") {
            Some(Value::Int(n)) => *n,
            _ => 0,
        };
        let name = field(v, "name").map(|n| n.display()).unwrap_or_default();
        if let Some(other) = list.iter().find(|m| m.version == version) {
            return Err(tr(
                &format!("two migrations have the version {version} (`{}` and `{name}`): give each its own number", other.name),
                &format!("deux migrations ont la version {version} (`{}` et `{name}`) : donnez à chacune son numéro", other.name),
            ));
        }
        list.push(Migration { version, name, steps: field(v, "steps").cloned().unwrap_or(Value::Unit) });
    }
    list.sort_by_key(|m| m.version);
    Ok(list)
}

/// The versions that ran on this thread's database, with their names and dates.
fn applied(m: &Model) -> Result<Vec<Status>, String> {
    let mut q = Query::default();
    q.order.push(("version".to_string(), false));
    Ok(orm::select(m, &q)?
        .into_iter()
        .map(|row| {
            let mut cells = row.into_iter().skip(1);
            let version = match cells.next() {
                Some(Cell::Int(n)) => n,
                Some(Cell::Float(f)) => f as i64,
                _ => 0,
            };
            let name = cells.next().map(|c| c.as_text()).unwrap_or_default();
            let at = cells.next().map(|c| c.as_text()).filter(|t| !t.is_empty());
            Status { version, name, applied_at: at }
        })
        .collect())
}

/// Each migration of the application and whether it ran, then the ones the
/// database remembers that the application no longer has.
pub fn status(list: &[Migration]) -> Result<Vec<Status>, String> {
    let m = model();
    orm::with_backend(|db| db.migrate(&m))?;
    let done = applied(&m)?;
    let mut out: Vec<Status> = list
        .iter()
        .map(|mig| Status {
            version: mig.version,
            name: mig.name.clone(),
            applied_at: done.iter().find(|d| d.version == mig.version).and_then(|d| d.applied_at.clone()),
        })
        .collect();
    out.extend(done.into_iter().filter(|d| !list.iter().any(|mig| mig.version == d.version)));
    out.sort_by_key(|s| s.version);
    Ok(out)
}

/// Runs one step (see `migration` in [`crate::host::store`]).
fn step(it: &mut Interp, v: &Value) -> Result<(), String> {
    match v {
        Value::Text(sql) => orm::raw(sql, Vec::new()).map(|_| ()),
        Value::List(l) => l.iter().try_for_each(|s| step(it, s)),
        Value::Record(_) if field(v, "facile").and_then(name_of).as_deref() == Some("model") => {
            let m = orm::model::model_of(v)?;
            orm::with_backend(|db| db.migrate(&m))
        }
        // A step for each database: this one's, or `default`; none means nothing to do here.
        Value::Record(r) => match r.get(orm::kind()).or_else(|| r.get("default")) {
            Some(s) => step(it, s),
            None => Ok(()),
        },
        f if f.is_callable() => match it.call(f.clone(), vec![], Span::default()) {
            Ok(out) if variant_name(&out).as_deref() == Some("Err") => Err(facile_core::util::payload(&out).display()),
            Ok(_) => Ok(()),
            Err(d) => Err(d.render(false)),
        },
        _ => Err(tr("a step that is neither SQL, a model nor a function", "une étape qui n'est ni du SQL, ni un modèle, ni une fonction")),
    }
}

/// Runs the migrations that have not run yet on this thread's database, in
/// order, each in a transaction with the line that remembers it. Gives the
/// ones it ran. The first that fails stops the rest, and nothing of it is kept
/// (on MySQL, a statement that changes a table is kept at once: its rule).
pub fn run(it: &mut Interp, list: &[Migration]) -> Result<Vec<Status>, String> {
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let m = model();
    orm::with_backend(|db| db.migrate(&m))?;
    let done = applied(&m)?;
    let mut ran = Vec::new();
    for mig in list.iter().filter(|mig| !done.iter().any(|d| d.version == mig.version)) {
        let failed = |e: String| {
            tr(
                &format!("migration {} (`{}`) failed, nothing of it was kept: {e}", mig.version, mig.name),
                &format!("la migration {} (`{}`) a échoué, rien n'en a été gardé : {e}", mig.version, mig.name),
            )
        };
        let at = orm::now_iso();
        let cols = ["version".to_string(), "name".to_string(), "applied_at".to_string()];
        let outcome = orm::transaction(|| {
            let done = step(it, &mig.steps).and_then(|()| {
                orm::insert(&m, &cols, vec![Cell::Int(mig.version), Cell::Text(mig.name.clone()), Cell::Text(at.clone())]).map(|_| ())
            });
            let keep = done.is_ok();
            (done, keep)
        });
        match outcome {
            Ok(Ok(())) => ran.push(Status { version: mig.version, name: mig.name.clone(), applied_at: Some(at) }),
            Ok(Err(e)) | Err(e) => {
                // Another instance of the application, started at the same time, may have run it.
                if applied(&m).is_ok_and(|now| now.iter().any(|d| d.version == mig.version)) {
                    continue;
                }
                return Err(failed(e));
            }
        }
    }
    Ok(ran)
}

/// Runs the functions given to `seed(app ...)`, in order; how many ran.
/// One that returns `Err(...)`, or stops on an error, stops the rest.
pub fn seed(it: &mut Interp, seeds: &[Value]) -> Result<usize, String> {
    for (i, f) in seeds.iter().enumerate() {
        let said = |e: String| tr(&format!("seed {} failed: {e}", i + 1), &format!("la fonction `seed` n° {} a échoué : {e}", i + 1));
        match it.call(f.clone(), vec![], Span::default()) {
            Ok(out) if variant_name(&out).as_deref() == Some("Err") => return Err(said(facile_core::util::payload(&out).display())),
            Ok(_) => {}
            Err(d) => return Err(said(d.render(false))),
        }
    }
    Ok(seeds.len())
}
