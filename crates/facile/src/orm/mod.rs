//! The ORM: models, queries and their execution, on the database an URL
//! names:
//!
//! | URL | Database |
//! |---|---|
//! | `memory://` | in memory, shared by the workers (development, tests) |
//! | `memory://app.facile` | the same, kept in a file |
//! | `sqlite://app.db` | SQLite, compiled in |
//! | `postgres://...` | PostgreSQL (TLS) |
//! | `mysql://...`, `mariadb://...` | MySQL and MariaDB (TLS) |
//! | `redis://...`, `rediss://...` | Redis |
//! | `mongodb://...` | MongoDB (feature `mongodb`) |
//! | `nuage://data` | Nuage DB in a folder of the project (feature `nuage`) |
//! | `https://...`, `http://...` | a Nuage DB server (its token in `NUAGE_TOKEN`) |
//!
//! Each worker has its own connection; values are bound as parameters,
//! names (checked when the model is made) are quoted: no SQL injection.
//!
//! A database is a [`Backend`]: to add one, implement the trait in a
//! module of its own and give it an address in [`connect`].

pub mod file;
pub mod host;
pub mod memory;
pub mod model;
pub mod mongo;
pub mod nuage;
pub mod query;
pub mod redis;
pub mod resource;
pub mod sealed;
pub mod sql;
#[cfg(feature = "tls")]
pub mod tls;
pub mod words;

use std::cell::RefCell;

use facile_core::util::tr;
use model::{Kind, Model};
use query::Query;

/// A value in the database.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Bool(bool),
}

impl Cell {
    pub fn as_text(&self) -> String {
        match self {
            Cell::Null => String::new(),
            Cell::Int(n) => n.to_string(),
            Cell::Float(f) => f.to_string(),
            Cell::Text(s) => s.clone(),
            Cell::Bool(b) => b.to_string(),
        }
    }

    /// The cell as a column of this kind stores it; `None` when it cannot be one.
    pub fn coerce(self, kind: Kind) -> Option<Cell> {
        Some(match (kind, self) {
            (_, Cell::Null) => Cell::Null,
            (Kind::Int, Cell::Int(n)) => Cell::Int(n),
            (Kind::Int, Cell::Float(f)) if f.fract() == 0.0 => Cell::Int(f as i64),
            (Kind::Int, Cell::Text(s)) => Cell::Int(s.trim().parse().ok()?),
            (Kind::Int, Cell::Bool(b)) => Cell::Int(b as i64),
            (Kind::Float, Cell::Int(n)) => Cell::Float(n as f64),
            (Kind::Float, Cell::Float(f)) => Cell::Float(f),
            (Kind::Float, Cell::Text(s)) => Cell::Float(s.trim().replace(',', ".").parse().ok()?),
            (Kind::Bool, Cell::Bool(b)) => Cell::Bool(b),
            (Kind::Bool, Cell::Int(n)) => Cell::Bool(n != 0),
            (Kind::Bool, Cell::Text(s)) => match s.as_str() {
                "true" | "on" | "1" | "yes" | "oui" => Cell::Bool(true),
                "false" | "off" | "0" | "no" | "non" | "" => Cell::Bool(false),
                _ => return None,
            },
            // Compared as they are kept: a UUID in lowercase, a time with its seconds.
            (Kind::Uuid, c) => Cell::Text(c.as_text().to_ascii_lowercase()),
            (Kind::Time, c) => {
                let t = c.as_text();
                Cell::Text(model::time_text(&t).unwrap_or(t))
            }
            (Kind::Text | Kind::Date | Kind::DateTime | Kind::Json | Kind::Binary, c) => Cell::Text(c.as_text()),
            _ => return None,
        })
    }
}

/// A row, in the order of `Model::columns`.
pub type Row = Vec<Cell>;

/// What SQL written by hand did.
#[derive(Clone, Debug, PartialEq)]
pub enum Ran {
    /// A statement that reads: the names of its columns, then its rows.
    Rows(Vec<String>, Vec<Row>),
    /// A statement that writes: how many rows it added, changed or removed.
    Changed(i64),
}

/// A number added to another, as a column does it: an empty cell counts as 0.
pub fn added(held: &Cell, by: &Cell) -> Cell {
    match (held, by) {
        (Cell::Null, by) => by.clone(),
        (Cell::Int(a), Cell::Int(b)) => Cell::Int(a.wrapping_add(*b)),
        (Cell::Int(a), Cell::Float(b)) => Cell::Float(*a as f64 + b),
        (Cell::Float(a), Cell::Int(b)) => Cell::Float(a + *b as f64),
        (Cell::Float(a), Cell::Float(b)) => Cell::Float(a + b),
        (held, _) => held.clone(),
    }
}

/// What a database does for the ORM. Each worker thread has its own.
pub trait Backend {
    /// The name of the database, for messages and for `health`: `sqlite`, `postgres`...
    fn kind(&self) -> &'static str;

    /// Creates the table of the model, or adds the columns and indexes it lacks.
    fn migrate(&mut self, m: &Model) -> Result<(), String>;

    /// The rows of the query, each in the order of `Model::columns`.
    fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String>;

    /// `count`, `sum`, `avg`, `min` or `max` of a column (`*` for count).
    fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String>;

    /// Adds a row; gives it back with its id.
    fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String>;

    /// Changes the rows of the query; how many.
    fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String>;

    /// Removes the rows of the query; how many.
    fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String>;

    /// Changes the rows of the query: `cols` get `cells`, and each column of
    /// `adds` gets its number added to what it holds (an empty one counts
    /// as 0), in one step that no other write can come between. How many rows.
    fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String>;

    /// SQL written by hand, whatever it does: the rows of a statement that
    /// reads, the number of rows a statement that writes changed.
    fn run(&mut self, text: &str, params: Vec<Cell>) -> Result<Ran, String> {
        self.raw(text, params).map(|(names, rows)| Ran::Rows(names, rows))
    }

    /// SQL written by hand: the names of the columns, then the rows.
    fn raw(&mut self, _text: &str, _params: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
        Err(tr(
            &format!("`db.sql` needs an SQL database (sqlite://, postgres://, mysql:// or Nuage DB), not {}", self.kind()),
            &format!("`db.sql` a besoin d'une base SQL (sqlite://, postgres://, mysql:// ou Nuage DB), pas de {}", self.kind()),
        ))
    }

    /// Starts a transaction (`depth` 0), or a savepoint inside the one that is open.
    fn begin(&mut self, depth: usize) -> Result<(), String>;

    /// Ends the transaction or the savepoint of this depth: kept with `commit`, undone otherwise.
    fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String>;

    /// The fields of the model whose column the table does not have yet,
    /// when the table has rows: columns that would be added empty to rows
    /// that exist. Nothing for a table that does not exist or has no row,
    /// and for the databases that keep no list of columns (see `documents`).
    fn lacking(&mut self, _m: &Model) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// Whether rows are documents, each with the fields it was written
    /// with: the table has no list of columns of its own.
    fn documents(&self) -> bool {
        false
    }

    /// Resets a branch of the database to its parent (what was written on
    /// it is forgotten), or deletes it: whether there was such a branch.
    /// Branches are a Nuage DB server's.
    fn branch(&mut self, _name: &str, _delete: bool) -> Result<bool, String> {
        Err(tr(
            &format!("{} has no branches: they are those of a Nuage DB server (NUAGE_URL=https://...)", self.kind()),
            &format!("{} n'a pas de branches : ce sont celles d'un serveur Nuage DB (NUAGE_URL=https://...)", self.kind()),
        ))
    }

    /// Whether the database tells whole words itself when a condition is
    /// `:matches` (the ones that run conditions on rows here do); the
    /// others are helped by [`words`].
    fn matches_words(&self) -> bool {
        false
    }

    /// Whether the database answers (for `health`).
    fn ping(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// The key-value store the database has of its own (see [`crate::kv`]);
    /// without one, the keys go in a table.
    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        None
    }
}

/// This thread's database.
pub type Db = Box<dyn Backend>;

thread_local! {
    static DB: RefCell<Option<Db>> = const { RefCell::new(None) };
    /// How many transactions are open: the ones inside are savepoints.
    static OPEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The database said a transaction lost against another one (see [`transaction`]).
    static CONFLICT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The table of the key-value store was made, or found, by this thread (see [`crate::kv`]).
    static KV_TABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread has made sure its database has the table of the key-value store.
pub(crate) fn kv_table_ready() -> bool {
    KV_TABLE.with(|k| k.get())
}

pub(crate) fn set_kv_table_ready() {
    KV_TABLE.with(|k| k.set(true));
}

/// Whether a transaction is open on this thread.
pub fn in_transaction() -> bool {
    OPEN.with(|o| o.get()) > 0
}

/// The address of the database the server opened first: the threads of
/// Rythme's tasks (`async fn`) open the same one.
static OPENED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// See [`OPENED`].
pub fn opened_url() -> Option<&'static str> {
    OPENED.get().map(String::as_str)
}

/// What to say when the address is of a database this build does not have
/// (never said by a build that has them all).
#[allow(dead_code)]
fn not_compiled(name: &str, feature: &str) -> String {
    tr(
        &format!(
            "this build of facile has no {name}: install it with `cargo install --git https://github.com/maxlestage/Facile facile --features {feature}`"
        ),
        &format!(
            "cette version de facile n'a pas {name} : installez-la avec `cargo install --git https://github.com/maxlestage/Facile facile --features {feature}`"
        ),
    )
}

/// The database of an address.
pub fn connect(url: &str) -> Result<Db, String> {
    let scheme = url.split_once(':').map(|(s, _)| s).unwrap_or(url);
    Ok(match scheme {
        "" | "memory" => {
            // `memory://` alone is in memory only; anything after it is the file that keeps it.
            let path = url.strip_prefix("memory://").or_else(|| url.strip_prefix("memory:")).unwrap_or("");
            let path = (!path.is_empty()).then(|| crate::runtime::resolve(path));
            Box::new(memory::Memory::open(path.as_deref())?)
        }
        "sqlite" => {
            #[cfg(feature = "sqlite")]
            {
                let path = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:")).unwrap_or("");
                if path == crate::testing::SQLITE_IN_MEMORY && crate::testing::active() {
                    // A database of its own for each test of `facile test --sqlite`, gone with it.
                    Box::new(sql::Sqlite::open(std::path::Path::new(path))?)
                } else {
                    Box::new(sql::Sqlite::open(&crate::runtime::resolve(path))?)
                }
            }
            #[cfg(not(feature = "sqlite"))]
            return Err(not_compiled("SQLite", "sqlite"));
        }
        "postgres" | "postgresql" => {
            #[cfg(feature = "postgres")]
            {
                Box::new(sql::Postgres::open(url)?)
            }
            #[cfg(not(feature = "postgres"))]
            return Err(not_compiled("PostgreSQL", "postgres"));
        }
        "mysql" | "mariadb" => {
            #[cfg(feature = "mysql")]
            {
                Box::new(sql::Mysql::open(url)?)
            }
            #[cfg(not(feature = "mysql"))]
            return Err(not_compiled("MySQL", "mysql"));
        }
        "redis" | "rediss" => Box::new(redis::Redis::open(url)?),
        "nuage" | "http" | "https" => Box::new(nuage::open(url)?),
        "mongodb" | "mongodb+srv" => {
            #[cfg(feature = "mongodb")]
            {
                Box::new(mongo::Mongo::open(url)?)
            }
            #[cfg(not(feature = "mongodb"))]
            return Err(not_compiled("MongoDB", "mongodb"));
        }
        _ => {
            return Err(tr(
                &format!(
                    "unknown database `{url}`: use memory://, memory://file.facile, sqlite://file.db, postgres://..., mysql://..., redis://..., mongodb://..., nuage://folder or the https:// address of a Nuage DB server"
                ),
                &format!(
                    "base de données inconnue `{url}` : utilisez memory://, memory://fichier.facile, sqlite://fichier.db, postgres://..., mysql://..., redis://..., mongodb://..., nuage://dossier ou l'adresse https:// d'un serveur Nuage DB"
                ),
            ))
        }
    })
}

thread_local! {
    /// The other databases this thread opened (`db.open`), by what names them.
    static OTHERS: RefCell<std::collections::HashMap<String, Db>> = RefCell::default();
}

/// Opens another database on this thread, besides the application's own:
/// what names it from now on. A Nuage DB server takes the token of
/// `NUAGE_TOKEN` unless one is given, and its main database unless a
/// branch is named.
pub fn open_other(url: &str, token: Option<String>, branch: Option<String>) -> Result<String, String> {
    let key = format!("{url}#{}", branch.as_deref().unwrap_or_default());
    if OTHERS.with(|o| o.borrow().contains_key(&key)) {
        return Ok(key);
    }
    let db: Db = if url.starts_with("http://") || url.starts_with("https://") {
        let token = token.or_else(|| std::env::var("NUAGE_TOKEN").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()));
        Box::new(nuage::Nuage::over(Box::new(nuage::server::Server::open(url, token, branch)?)))
    } else if token.is_some() || branch.is_some() {
        return Err(tr(
            "`token` and `branch` are for a Nuage DB server (an address that starts with https://)",
            "`token` et `branch` sont pour un serveur Nuage DB (une adresse qui commence par https://)",
        ));
    } else {
        connect(url)?
    };
    OTHERS.with(|o| o.borrow_mut().insert(key.clone(), db));
    Ok(key)
}

/// Runs `f` with another database (see [`open_other`]) in the place of the
/// application's: everything `f` reads and writes is there. A transaction
/// open on the application's database stays open, untouched; one `f` left
/// open on the other is undone.
pub fn on_other<R>(key: &str, f: impl FnOnce() -> R) -> Result<R, String> {
    let Some(other) = OTHERS.with(|o| o.borrow_mut().remove(key)) else {
        return Err(tr(
            "this database is already in use here: `db.on` cannot be called for it inside itself",
            "cette base est déjà utilisée ici : `db.on` ne peut pas être appelé pour elle à l'intérieur de lui-même",
        ));
    };
    let own = DB.with(|d| d.borrow_mut().replace(other));
    let (open, kv) = (OPEN.with(|o| o.replace(0)), KV_TABLE.with(|k| k.replace(false)));
    let out = f();
    while in_transaction() {
        let _ = finish(false);
    }
    let other = DB.with(|d| std::mem::replace(&mut *d.borrow_mut(), own));
    OPEN.with(|o| o.set(open));
    KV_TABLE.with(|k| k.set(kv));
    if let Some(other) = other {
        OTHERS.with(|o| o.borrow_mut().insert(key.to_string(), other));
    }
    Ok(out)
}

/// Creates the table of a model, or adds the columns it lacks, on the
/// database in use, without making the model one of the application's (for
/// another database: see [`on_other`]).
pub fn migrate_there(m: &Model) -> Result<(), String> {
    with_db(|db| db.migrate(stored(m)))
}

/// Resets a branch of the database to its parent, or deletes it; whether there was one.
pub fn branch(name: &str, delete: bool) -> Result<bool, String> {
    with_db(|db| db.branch(name, delete))
}

/// Opens this thread's database.
pub fn open(url: &str) -> Result<(), String> {
    let _ = OPENED.set(url.to_string());
    let db = connect(url)?;
    DB.with(|d| *d.borrow_mut() = Some(db));
    OPEN.with(|o| o.set(0));
    KV_TABLE.with(|k| k.set(false));
    Ok(())
}

/// Runs `f` on this thread's database.
pub(crate) fn with_backend<R>(f: impl FnOnce(&mut dyn Backend) -> Result<R, String>) -> Result<R, String> {
    with_db(f)
}

fn with_db<R>(f: impl FnOnce(&mut dyn Backend) -> Result<R, String>) -> Result<R, String> {
    // A request past its time limit asks nothing more of the database.
    if crate::runtime::over_time() {
        return Err(crate::runtime::over_time_message());
    }
    DB.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Some(Box::new(memory::Memory::open(None)?));
        }
        f(d.as_mut().expect("database").as_mut())
    })
}

/// Creates the tables of the models, and adds the columns they lack. A
/// model that asks for a new field its rows could not fill stops
/// everything, before any table changes.
pub fn migrate(models: &[rythme::value::Value]) -> Result<(), String> {
    let models = models.iter().map(model::model_of).collect::<Result<Vec<_>, _>>()?;
    for m in &models {
        refuse_unfillable(m)?;
    }
    for m in &models {
        migrate_model(m)?;
    }
    Ok(())
}

/// Creates the table of one model, or adds the columns it lacks.
pub fn migrate_model(m: &Model) -> Result<(), String> {
    model::add_live(&m.table);
    with_db(|db| db.migrate(stored(m)))?;
    if m.table != COLUMNS && with_db(|db| Ok(db.documents()))? {
        note_columns(stored(m))?;
    }
    Ok(())
}

/// Where the columns each table was given are remembered, on the databases
/// whose rows are documents (Redis, MongoDB): a table there has no list of
/// columns to ask.
const COLUMNS: &str = "facile_columns";

fn columns_model() -> Model {
    let text = |name: &str| model::Field { name: name.into(), index: name == "of", ..model::Field::default() };
    Model { table: COLUMNS.into(), fields: vec![text("of"), text("name")], ..Model::default() }
}

/// The columns a table was given so far, on a database of documents.
fn noted_columns(table: &str) -> Result<Vec<String>, String> {
    let known = columns_model();
    with_db(|db| {
        db.migrate(&known)?;
        Ok(db
            .select(&known, &Query::eq("of", Cell::Text(table.to_string())))?
            .into_iter()
            .filter_map(|r| r.get(2).map(Cell::as_text))
            .collect())
    })
}

/// Remembers the columns of a model (as the database holds it) that were not known yet.
fn note_columns(m: &Model) -> Result<(), String> {
    let noted = noted_columns(&m.table)?;
    let known = columns_model();
    let cols = ["of".to_string(), "name".to_string()];
    for f in m.fields.iter().filter(|f| !noted.contains(&f.name)) {
        with_db(|db| db.insert(&known, &cols, vec![Cell::Text(m.table.clone()), Cell::Text(f.name.clone())]))?;
    }
    Ok(())
}

/// A new field that is `required` and has no `default`, on a table that
/// has rows: they would have no value for it. Said before anything changes.
fn refuse_unfillable(m: &Model) -> Result<(), String> {
    if !m.fields.iter().any(|f| f.required && f.default.is_none()) {
        return Ok(());
    }
    let s = stored(m);
    let lacking = if with_db(|db| Ok(db.documents()))? {
        let noted = noted_columns(&m.table)?;
        // Nothing noted: a table made before columns were remembered, or a new one.
        let has_rows = || matches!(with_db(|db| db.aggregate(s, &Query::default(), "count", "*")), Ok(Cell::Int(n)) if n > 0);
        if noted.is_empty() || !has_rows() {
            Vec::new()
        } else {
            s.fields.iter().filter(|f| !noted.contains(&f.name)).map(|f| f.name.clone()).collect()
        }
    } else {
        with_db(|db| db.lacking(s))?
    };
    match m.fields.iter().find(|f| f.required && f.default.is_none() && lacking.iter().any(|c| c == m.column_of(&f.name))) {
        None => Ok(()),
        Some(f) => Err(tr(
            &format!(
                "cannot add the field `{t}.{c}`: existing rows would have no value for it: give it a `default`, leave it optional (without `required: true`), or fill it in a migration that has the model as a step (`migration(1 \"fill_{c}\" [{t} fn() = db.update_where({t} |> where(:{c} None) {{{c}: ...}})])`)",
                t = m.table,
                c = f.name
            ),
            &format!(
                "impossible d'ajouter le champ `{t}.{c}` : les lignes existantes n'auraient pas de valeur pour lui : donnez-lui un `default`, laissez-le facultatif (sans `required: true`), ou remplissez-le dans une migration qui a le modèle pour étape (`migration(1 \"remplir_{c}\" [{t} fn() = db.update_where({t} |> where(:{c} None) {{{c}: ...}})])`)",
                t = m.table,
                c = f.name
            ),
        )),
    }
}

/// The model as the database holds it: itself, unless a field is kept
/// under another column name.
fn stored(m: &Model) -> &Model {
    m.stored.as_deref().unwrap_or(m)
}

/// The columns of fields, as the database names them.
fn columns_of(m: &Model, cols: &[String]) -> Vec<String> {
    cols.iter().map(|c| m.column_of(c).to_string()).collect()
}

/// Runs `plain` on the database, with the model and the query as it holds
/// them; a query that has a `:matches` goes to `helped` on the databases
/// that cannot tell whole words themselves.
fn on<R>(
    m: &Model,
    q: &Query,
    plain: impl FnOnce(&mut dyn Backend, &Model, &Query) -> Result<R, String>,
    helped: impl FnOnce(&mut dyn Backend, &Model, &Query) -> Result<R, String>,
) -> Result<R, String> {
    let run = |db: &mut dyn Backend, m: &Model, q: &Query| {
        if q.matches && !db.matches_words() {
            helped(db, m, q)
        } else {
            plain(db, m, q)
        }
    };
    match &m.stored {
        None => with_db(|db| run(db, m, q)),
        Some(s) => {
            let q = q.renamed(m);
            with_db(|db| run(db, s, &q))
        }
    }
}

pub fn select(m: &Model, q: &Query) -> Result<Vec<Row>, String> {
    on(m, q, |db, m, q| db.select(m, q), words::select)
}

/// `count`, `sum`, `avg`, `min` or `max` of a column (`*` for count).
pub fn aggregate(m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
    let column = m.column_of(column);
    on(m, q, |db, m, q| db.aggregate(m, q, func, column), |db, m, q| words::aggregate(db, m, q, func, column))
}

pub fn insert(m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
    match &m.stored {
        None => with_db(|db| db.insert(m, cols, cells)),
        Some(s) => {
            let cols = columns_of(m, cols);
            with_db(|db| db.insert(s, &cols, cells))
        }
    }
}

/// Changes the rows of the query; returns how many.
pub fn update(m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
    // The usual case, as it is: the model's own columns, conditions the database runs whole.
    if m.stored.is_none() && !q.matches {
        return with_db(|db| db.update(m, q, cols, cells));
    }
    adjust(m, q, cols, cells, &[])
}

/// Changes the rows of the query, adding numbers to some of their columns
/// in one step (see [`Backend::adjust`]); how many rows.
pub fn adjust(m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
    if m.stored.is_none() && !q.matches {
        return with_db(|db| if adds.is_empty() { db.update(m, q, cols, cells) } else { db.adjust(m, q, cols, cells, adds) });
    }
    let cols = columns_of(m, cols);
    let adds: Vec<(String, Cell)> = adds.iter().map(|(c, by)| (m.column_of(c).to_string(), by.clone())).collect();
    let write = |db: &mut dyn Backend, m: &Model, q: &Query, cells: Vec<Cell>| {
        if adds.is_empty() {
            db.update(m, q, &cols, cells)
        } else {
            db.adjust(m, q, &cols, cells, &adds)
        }
    };
    on(
        m,
        q,
        |db, m, q| write(db, m, q, cells.clone()),
        |db, m, q| words::by_ids(db, m, q)?.iter().try_fold(0, |n, some| Ok(n + write(db, m, some, cells.clone())?)),
    )
}

/// Removes the rows of the query, whatever refers to them.
fn delete_rows(m: &Model, q: &Query) -> Result<i64, String> {
    on(m, q, |db, m, q| db.delete(m, q), |db, m, q| words::by_ids(db, m, q)?.iter().try_fold(0, |n, some| Ok(n + db.delete(m, some)?)))
}

/// Why rows were not deleted.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// Rows of another table still belong to them (`on_delete: :restrict`): what to say.
    Restricted(String),
    /// What the database said.
    Database(String),
}

impl Refusal {
    pub fn message(self) -> String {
        match self {
            Refusal::Restricted(m) | Refusal::Database(m) => m,
        }
    }
}

/// Removes the rows of the query; how many. The rows of the application's
/// other models that refer to them are dealt with first, as their
/// `on_delete` says, in the same transaction: a row others still belong to
/// is not deleted (`:restrict`), or they are deleted with it (`:cascade`),
/// or they lose their reference (`:set_null`).
pub fn delete(m: &Model, q: &Query) -> Result<i64, String> {
    delete_checked(m, q).map_err(Refusal::message)
}

/// [`delete`], telling a row that others still belong to from an error of the database.
pub fn delete_checked(m: &Model, q: &Query) -> Result<i64, Refusal> {
    let kids = model::children(&m.table);
    if kids.is_empty() {
        return delete_rows(m, q).map_err(Refusal::Database);
    }
    transaction(|| {
        let done = delete_with(m, q, &kids, 0);
        let keep = done.is_ok();
        (done, keep)
    })
    .map_err(Refusal::Database)?
}

/// How many values a condition `IN (...)` is given at most: more go in several statements.
pub(crate) const MANY: usize = 500;

fn among(column: &str, values: &[Cell]) -> Query {
    Query { filters: vec![query::Filter::One(query::Cond::among(column, query::Op::In, values.to_vec()))], ..Query::default() }
}

/// Deletes the rows of the query and deals with the rows that refer to
/// them (see [`delete`]); inside a transaction.
fn delete_with(m: &Model, q: &Query, kids: &[model::Child], depth: usize) -> Result<i64, Refusal> {
    let db = Refusal::Database;
    if depth > 64 {
        return Err(db(tr("the references between the tables go round in circles", "les références entre les tables tournent en rond")));
    }
    let keys: Vec<Cell> = select(m, q).map_err(db)?.into_iter().filter_map(|r| r.into_iter().next()).collect();
    if keys.is_empty() {
        return Ok(0);
    }
    for kid in kids.iter().filter(|k| k.on_delete == model::OnDelete::Restrict) {
        for chunk in keys.chunks(MANY) {
            let mut held = among(&kid.field, chunk);
            if kid.model.table == m.table {
                // Rows of the same table that are deleted too do not hold anything back.
                held.filters.push(query::Filter::One(query::Cond::among("id", query::Op::NotIn, keys.clone())));
            }
            if matches!(aggregate(&kid.model, &held, "count", "*").map_err(db)?, Cell::Int(n) if n > 0) {
                return Err(Refusal::Restricted(tr(
                    &format!(
                        "rows of `{}` still belong to this row of `{}` (their `{}`): delete them first, or give the reference `on_delete: :cascade` or `on_delete: :set_null`",
                        kid.model.table, m.table, kid.field
                    ),
                    &format!(
                        "des lignes de `{}` appartiennent encore à cette ligne de `{}` (leur `{}`) : supprimez-les d'abord, ou donnez à la référence `on_delete: :cascade` ou `on_delete: :set_null`",
                        kid.model.table, m.table, kid.field
                    ),
                )));
            }
        }
    }
    let mut deleted = 0;
    for chunk in keys.chunks(MANY) {
        deleted += delete_rows(m, &among("id", chunk)).map_err(db)?;
    }
    for kid in kids {
        for chunk in keys.chunks(MANY) {
            let theirs = among(&kid.field, chunk);
            match kid.on_delete {
                model::OnDelete::SetNull => {
                    update(&kid.model, &theirs, std::slice::from_ref(&kid.field), vec![Cell::Null]).map_err(db)?;
                }
                model::OnDelete::Cascade => {
                    let below = model::children(&kid.model.table);
                    if below.is_empty() {
                        delete_rows(&kid.model, &theirs).map_err(db)?;
                    } else {
                        delete_with(&kid.model, &theirs, &below, depth + 1)?;
                    }
                }
                model::OnDelete::Restrict | model::OnDelete::Ignore => {}
            }
        }
    }
    Ok(deleted)
}

/// SQL written by hand: the names of the columns, then the rows.
pub fn raw(text: &str, params: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
    with_db(|db| db.raw(text, params))
}

/// The SQL that reads the rows of a query, and its parameters, as a
/// database writes it: the one in use (`None`), or another.
pub fn to_sql(m: &Model, q: &Query, dialect: Option<query::Dialect>) -> Result<(String, Vec<Cell>), String> {
    let dialect = match dialect {
        Some(d) => d,
        None => match kind() {
            "sqlite" => query::Dialect::Sqlite,
            "postgres" => query::Dialect::Postgres,
            "mysql" => query::Dialect::Mysql,
            "nuage" => query::Dialect::Nuage,
            other => {
                return Err(tr(
                    &format!("{other} does not read SQL: name the database whose SQL you want, `db.to_sql(query :postgres)` (:sqlite, :postgres, :mysql or :nuage)"),
                    &format!("{other} ne lit pas de SQL : nommez la base dont vous voulez le SQL, `db.to_sql(requête :postgres)` (:sqlite, :postgres, :mysql ou :nuage)"),
                ))
            }
        },
    };
    let renamed;
    let (m, q) = match &m.stored {
        Some(s) => {
            renamed = q.renamed(m);
            (&**s, &renamed)
        }
        None => (m, q),
    };
    // A `:matches` is sent as the search of its words: the whole words are told from the rows.
    let wider;
    let q = if q.matches {
        wider = words::wider(q).0;
        &wider
    } else {
        q
    };
    let sql = sql::select_sql(m, q, dialect);
    Ok((sql.text, sql.params))
}

/// SQL written by hand, whatever it does: rows, or how many rows it changed.
pub fn run(text: &str, params: Vec<Cell>) -> Result<Ran, String> {
    with_db(|db| db.run(text, params))
}

/// Starts a transaction, or a savepoint inside the one that is open.
pub fn begin() -> Result<(), String> {
    let depth = OPEN.with(|o| o.get());
    with_db(|db| db.begin(depth))?;
    OPEN.with(|o| o.set(depth + 1));
    Ok(())
}

/// Ends the innermost transaction: kept with `commit`, undone otherwise.
pub fn finish(commit: bool) -> Result<(), String> {
    let depth = OPEN.with(|o| o.get());
    if depth == 0 {
        return Ok(());
    }
    OPEN.with(|o| o.set(depth - 1));
    with_db(|db| db.finish(depth - 1, commit))
}

/// A database says the statement lost against another transaction (a
/// serialization failure, a deadlock, a database that stayed busy): the
/// transaction it was in can be run again.
pub fn note_conflict() {
    CONFLICT.with(|c| c.set(true));
}

/// How many times a transaction is run, in all, when it keeps conflicting.
pub const ATTEMPTS: u32 = 5;

/// Runs `f` in a transaction: `f` gives its result, and whether to keep
/// what it wrote. Inside another transaction, it is a savepoint.
///
/// When the database reports that the transaction conflicted with another
/// one, everything is undone and `f` runs again, [`ATTEMPTS`] times in all.
pub fn transaction<R>(mut f: impl FnMut() -> (R, bool)) -> Result<R, String> {
    if OPEN.with(|o| o.get()) > 0 {
        // A savepoint: the transaction around it is the one that is run again.
        begin()?;
        let (out, commit) = f();
        finish(commit)?;
        return Ok(out);
    }
    let mut attempt = 1;
    loop {
        CONFLICT.with(|c| c.set(false));
        let started = begin();
        let conflicted = || CONFLICT.with(|c| c.get());
        if let Err(e) = started {
            if conflicted() && attempt < ATTEMPTS {
                wait_before(attempt);
                attempt += 1;
                continue;
            }
            return Err(e);
        }
        let (out, commit) = f();
        // After a conflict the database has undone the transaction, or will
        // refuse what follows: nothing of this attempt is kept.
        let ended = finish(commit && !conflicted());
        if !conflicted() {
            ended?;
            return Ok(out);
        }
        if attempt >= ATTEMPTS {
            return if commit {
                Err(tr(
                    &format!("the transaction conflicted with another one {ATTEMPTS} times in a row: nothing was written"),
                    &format!("la transaction est entrée en conflit avec une autre {ATTEMPTS} fois de suite : rien n'a été écrit"),
                ))
            } else {
                Ok(out)
            };
        }
        wait_before(attempt);
        attempt += 1;
    }
}

/// A short wait before running a transaction again, longer each time, and
/// not the same for two workers that conflicted with each other.
fn wait_before(attempt: u32) {
    let base = 1u64 << (2 * attempt.min(4));
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    std::thread::sleep(std::time::Duration::from_millis(base + nanos % (base + 1)));
}

/// The name of the database in use, for messages.
pub fn kind() -> &'static str {
    with_db(|db| Ok(db.kind())).unwrap_or("memory")
}

/// Whether the database answers.
pub fn ping() -> Result<(), String> {
    with_db(|db| db.ping())
}

/// Now, as the timestamps of rows write it: `2026-10-19T08:30:00Z`.
pub fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if mo <= 2 { 1 } else { 0 };
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transaction_that_conflicts_runs_again() {
        // Twice in conflict, then not: the third result is the one given.
        let mut runs = 0;
        let out = transaction(|| {
            runs += 1;
            if runs < 3 {
                note_conflict();
            }
            (runs, true)
        });
        assert_eq!((out, runs), (Ok(3), 3));

        // Always in conflict: an error after the last attempt, nothing kept.
        let mut runs = 0;
        let out = transaction(|| {
            runs += 1;
            note_conflict();
            ((), true)
        });
        assert!(out.as_ref().is_err_and(|e| e.contains("5 times")), "{out:?}");
        assert_eq!(runs, ATTEMPTS);

        // The function gives up by itself (it returned `Err`): run again all
        // the same, and what it said is what is given in the end.
        let mut runs = 0;
        let out = transaction(|| {
            runs += 1;
            note_conflict();
            ("gave up", false)
        });
        assert_eq!((out, runs), (Ok("gave up"), ATTEMPTS));

        // No conflict: once.
        let mut runs = 0;
        let out = transaction(|| {
            runs += 1;
            (runs, false)
        });
        assert_eq!((out, runs), (Ok(1), 1));
    }

    #[test]
    fn a_transaction_inside_another_does_not_run_again() {
        let (mut outer, mut inner) = (0, 0);
        let out = transaction(|| {
            outer += 1;
            let first = outer == 1;
            // The savepoint conflicts the first time: the whole transaction is what runs again.
            let r = transaction(|| {
                inner += 1;
                if first {
                    note_conflict();
                }
                ((), true)
            });
            (r.is_ok(), true)
        });
        assert_eq!((out, outer, inner), (Ok(true), 2, 2));
    }
}
