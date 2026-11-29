//! Nuage DB: in a folder of the project (its engine, in this process), or
//! on a Nuage DB server (over HTTP).
//!
//! | Address | Where |
//! |---|---|
//! | `nuage://data` | the folder `data` of the application (feature `nuage`) |
//! | `https://db.example.com`, `http://localhost:8080` | a server; its token is `NUAGE_TOKEN`, its branch `NUAGE_BRANCH` |
//!
//! Both read SQL: the queries are written once, in the dialect
//! [`Dialect::Nuage`], and each way of reaching the database (a
//! [`Transport`]) runs them. A transaction is the engine's: it reads the
//! database as it was when it started and is kept whole at its end, unless
//! another one changed a table it used meanwhile (a conflict: the
//! transaction runs again, see [`crate::orm::transaction`]).
//!
//! The engine has no savepoints to offer from outside: a transaction inside
//! another one that is undone starts the outer one afresh and runs its
//! earlier statements again; if one of them no longer answers what it did,
//! the whole transaction is a conflict, and runs again.

#[cfg(feature = "nuage")]
pub mod folder;
pub mod http;
pub mod server;

use std::hash::{Hash, Hasher};

use facile_core::util::tr;

use super::model::{Kind, Model};
use super::query::{Dialect, Query, Sql};
use super::sql::{add_columns, adjust_sql, aggregate_sql, create_table, delete_sql, indexes, insert_sql, message, select_sql, update_sql};
use super::{Backend, Cell, Row};

const D: Dialect = Dialect::Nuage;

/// What a statement answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// The names of the columns of `rows`; empty when the transport cannot tell them.
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
    /// Rows inserted, changed or removed.
    pub affected: i64,
    /// The id the inserted row got.
    pub last_id: Option<i64>,
}

/// Why a statement failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Another transaction changed a table this one used: it can run again.
    Conflict,
    /// The table does not exist.
    NoTable,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub why: Why,
    pub message: String,
}

impl Failure {
    pub fn other(message: impl Into<String>) -> Failure {
        Failure { why: Why::Other, message: message.into() }
    }
}

/// A way of reaching a Nuage DB database.
pub trait Transport {
    /// Runs one statement, in the open transaction when there is one. `rows`
    /// says the statement gives rows (a `SELECT`, a `RETURNING`).
    fn run(&mut self, text: &str, params: &[Cell], rows: bool) -> Result<Answer, Failure>;

    /// The names of the columns a `SELECT` gives, when [`run`](Self::run) could not tell them.
    fn names(&mut self, _text: &str, _params: &[Cell]) -> Option<Vec<String>> {
        None
    }

    fn begin(&mut self) -> Result<(), Failure>;

    /// Ends the open transaction: kept with `commit`, undone otherwise.
    fn end(&mut self, commit: bool) -> Result<(), Failure>;

    fn ping(&mut self) -> Result<(), String>;

    /// Resets a branch to its parent, or deletes it; whether there was one.
    fn branch(&mut self, _name: &str, _delete: bool) -> Result<bool, String> {
        Err(tr(
            "Nuage DB in a folder has no branches: they are those of a Nuage DB server (NUAGE_URL=https://...)",
            "Nuage DB dans un dossier n'a pas de branches : ce sont celles d'un serveur Nuage DB (NUAGE_URL=https://...)",
        ))
    }

    /// The key-value store of the database, when it has one.
    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        None
    }
}

/// The branch every connection to a server opens, whatever `NUAGE_BRANCH`
/// says: see [`use_branch`].
static BRANCH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// From now on, the connections this process opens to a Nuage DB server
/// (those of its tasks too) are on this branch, made from the main
/// database when it is missing: the tests of `facile test --nuage`, each
/// on a branch of its own. `None`: `NUAGE_BRANCH` decides again.
pub fn use_branch(name: Option<String>) {
    *BRANCH.lock().unwrap_or_else(|e| e.into_inner()) = name;
}

/// The database of an address (see the module).
pub fn open(url: &str) -> Result<Nuage, String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let branch = BRANCH.lock().unwrap_or_else(|e| e.into_inner()).clone().or_else(|| var("NUAGE_BRANCH"));
        let server = server::Server::open(url, var("NUAGE_TOKEN"), branch)?;
        return Ok(Nuage::over(Box::new(server)));
    }
    let path = url.strip_prefix("nuage://").or_else(|| url.strip_prefix("nuage:")).unwrap_or(url);
    if path.is_empty() {
        return Err(tr(
            "`nuage://` needs the folder that keeps the database: `nuage://data`",
            "`nuage://` attend le dossier qui garde la base : `nuage://data`",
        ));
    }
    #[cfg(feature = "nuage")]
    {
        Ok(Nuage::over(Box::new(folder::Folder::open(&crate::runtime::resolve(path))?)))
    }
    #[cfg(not(feature = "nuage"))]
    {
        Err(tr(
            "this build of facile has no Nuage DB in a folder: install it with `cargo install --git https://github.com/maxlestage/Facile facile --features nuage`, or give the address of a Nuage DB server in NUAGE_URL",
            "cette version de facile n'a pas Nuage DB dans un dossier : installez-la avec `cargo install --git https://github.com/maxlestage/Facile facile --features nuage`, ou donnez l'adresse d'un serveur Nuage DB dans NUAGE_URL",
        ))
    }
}

/// The address `NUAGE_URL` stands for: a server's as it is, a folder as `nuage://folder`.
pub fn address_of(nuage_url: &str) -> String {
    let u = nuage_url.trim();
    if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("nuage:") {
        u.to_string()
    } else {
        format!("nuage://{u}")
    }
}

/// How the database of an address is shown when the server starts: never with a token.
pub fn describe(address: &str) -> String {
    match address.strip_prefix("nuage://").or_else(|| address.strip_prefix("nuage:")) {
        Some(folder) => format!("nuage, local ({folder})"),
        None => match http::Address::parse(address) {
            Ok(a) => format!("nuage ({})", a.display()),
            Err(_) => "nuage".to_string(),
        },
    }
}

/// A statement the open transaction ran, and what it answered.
struct Ran {
    text: String,
    params: Vec<Cell>,
    rows: bool,
    answer: u64,
}

/// A number that two answers share only when they are the same.
fn print(a: &Answer) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    a.affected.hash(&mut h);
    a.last_id.hash(&mut h);
    a.rows.len().hash(&mut h);
    for row in &a.rows {
        for c in row {
            match c {
                Cell::Null => 0u8.hash(&mut h),
                Cell::Int(n) => (1u8, n).hash(&mut h),
                Cell::Float(f) => (2u8, f.to_bits()).hash(&mut h),
                Cell::Text(s) => (3u8, s).hash(&mut h),
                Cell::Bool(b) => (4u8, b).hash(&mut h),
            }
        }
    }
    h.finish()
}

fn conflict() -> String {
    tr(
        "Nuage DB: the transaction conflicted with another one (a table it used was changed meanwhile)",
        "Nuage DB : la transaction est entrée en conflit avec une autre (une table qu'elle utilisait a changé entre-temps)",
    )
}

/// Whether a statement written by hand gives rows.
fn gives_rows(text: &str) -> bool {
    let t = text.trim_start().trim_start_matches('(').trim_start();
    let word: String = t.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    matches!(word.as_str(), "select" | "with" | "values" | "explain") || text.to_ascii_lowercase().contains("returning")
}

/// A cell as a column of this kind holds it.
fn shaped(c: Cell, kind: Option<Kind>) -> Cell {
    match (c, kind) {
        (Cell::Int(n), Some(Kind::Bool)) => Cell::Bool(n != 0),
        (Cell::Int(n), Some(Kind::Float)) => Cell::Float(n as f64),
        (Cell::Float(f), Some(Kind::Int)) if f.fract() == 0.0 => Cell::Int(f as i64),
        (c, _) => c,
    }
}

pub struct Nuage {
    t: Box<dyn Transport>,
    /// A transaction is open.
    open: bool,
    /// What the open transaction ran, in order.
    ran: Vec<Ran>,
    /// Where `ran` was when each transaction inside it started.
    marks: Vec<usize>,
    /// The open transaction cannot be kept any more, and why.
    lost: Option<String>,
}

impl Nuage {
    pub fn over(t: Box<dyn Transport>) -> Nuage {
        Nuage { t, open: false, ran: Vec::new(), marks: Vec::new(), lost: None }
    }

    fn fail(&mut self, f: Failure) -> String {
        if f.why == Why::Conflict {
            super::note_conflict();
            if self.open {
                self.lost = Some(conflict());
            }
            return conflict();
        }
        message(f.message)
    }

    fn try_run(&mut self, text: &str, params: Vec<Cell>, rows: bool) -> Result<Answer, Failure> {
        if let Some(why) = &self.lost {
            return Err(Failure { why: Why::Conflict, message: why.clone() });
        }
        let answer = self.t.run(text, &params, rows)?;
        if self.open {
            self.ran.push(Ran { text: text.to_string(), params, rows, answer: print(&answer) });
        }
        Ok(answer)
    }

    fn run(&mut self, sql: Sql, rows: bool) -> Result<Answer, String> {
        self.try_run(&sql.text, sql.params, rows).map_err(|f| self.fail(f))
    }

    fn rows_of(&mut self, m: &Model, sql: Sql) -> Result<Vec<Row>, String> {
        let kinds: Vec<Option<Kind>> = m.column_names().map(|c| m.kind_of(c)).collect();
        let answer = self.run(sql, true)?;
        Ok(answer.rows.into_iter().map(|r| r.into_iter().zip(kinds.iter()).map(|(c, k)| shaped(c, *k)).collect()).collect())
    }

    /// The columns the table has; `None` when it does not exist, or when it cannot be told.
    fn columns(&mut self, m: &Model) -> Result<Option<Vec<String>>, String> {
        let text = format!("SELECT * FROM \"{}\" LIMIT 0", m.table);
        match self.try_run(&text, Vec::new(), true) {
            Ok(a) if !a.columns.is_empty() => Ok(Some(a.columns)),
            Ok(_) => Ok(self.t.names(&text, &[])),
            Err(f) if f.why == Why::NoTable => Ok(None),
            Err(f) => Err(self.fail(f)),
        }
    }

    /// Undoes what the transaction wrote since `mark`: the engine starts it
    /// afresh, and what it ran before `mark` runs again. A statement that no
    /// longer answers what it did means another transaction got in the way.
    fn back_to(&mut self, mark: usize) -> Result<(), String> {
        if self.lost.is_some() {
            return Ok(());
        }
        let ran: Vec<Ran> = self.ran.drain(..).take(mark).collect();
        let again = (|| {
            self.t.end(false)?;
            self.t.begin()?;
            for r in &ran {
                if print(&self.t.run(&r.text, &r.params, r.rows)?) != r.answer {
                    return Err(Failure { why: Why::Conflict, message: conflict() });
                }
            }
            Ok(())
        })();
        self.ran = ran;
        match again {
            Ok(()) => Ok(()),
            Err(f) => {
                // Whatever went wrong, what is left of the transaction is not what the application saw.
                self.lost = Some(conflict());
                super::note_conflict();
                Err(match f.why {
                    Why::Conflict => conflict(),
                    _ => f.message,
                })
            }
        }
    }
}

impl Backend for Nuage {
    fn kind(&self) -> &'static str {
        "nuage"
    }

    fn migrate(&mut self, m: &Model) -> Result<(), String> {
        let mut statements = match self.columns(m)? {
            Some(existing) => add_columns(m, &existing, D),
            None => {
                // No table, or one this transaction made on a server (which
                // cannot be asked its columns from here): made if it is
                // missing, then given each column it may lack.
                let mut all = vec![create_table(m, D)];
                if self.open {
                    all.extend(add_columns(m, &["id".to_string()], D));
                }
                all
            }
        };
        statements.extend(indexes(m, D).into_iter().map(|(_, s)| s));
        for s in statements {
            if let Err(f) = self.try_run(&s, Vec::new(), false) {
                // A column that is there already is what was asked for.
                if s.starts_with("ALTER TABLE") && f.message.contains("already has a column") {
                    continue;
                }
                return Err(format!("{s}: {}", self.fail(f)));
            }
        }
        Ok(())
    }

    fn lacking(&mut self, m: &Model) -> Result<Vec<String>, String> {
        let Some(existing) = self.columns(m)? else { return Ok(Vec::new()) };
        let rows = self.try_run(&format!("SELECT 1 FROM \"{}\" LIMIT 1", m.table), Vec::new(), true).map_err(|f| self.fail(f))?.rows;
        Ok(if rows.is_empty() { Vec::new() } else { super::sql::lacking_fields(m, &existing) })
    }

    fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
        self.rows_of(m, select_sql(m, q, D))
    }

    fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
        let sql = aggregate_sql(m, q, func, column, D)?;
        let kind = match func {
            "avg" => Some(Kind::Float),
            "count" => Some(Kind::Int),
            _ => m.kind_of(column),
        };
        let cell = self.run(sql, true)?.rows.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or(Cell::Null);
        Ok(shaped(cell, kind))
    }

    fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
        let none = || "no row inserted".to_string();
        if cols.is_empty() {
            // A row without values: its id is given, then the row is read.
            let id = self.run(insert_sql(m, cols, cells, D), false)?.last_id.ok_or_else(none)?;
            return self.rows_of(m, select_sql(m, &Query::eq("id", Cell::Int(id)), D))?.into_iter().next().ok_or_else(none);
        }
        self.rows_of(m, insert_sql(m, cols, cells, D))?.into_iter().next().ok_or_else(none)
    }

    fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
        Ok(self.run(update_sql(m, q, cols, cells, D), false)?.affected)
    }

    fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
        Ok(self.run(adjust_sql(m, q, cols, cells, adds, D), false)?.affected)
    }

    fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
        Ok(self.run(delete_sql(m, q, D), false)?.affected)
    }

    fn run(&mut self, text: &str, params: Vec<Cell>) -> Result<super::Ran, String> {
        if gives_rows(text) {
            return self.raw(text, params).map(|(names, rows)| super::Ran::Rows(names, rows));
        }
        self.try_run(text, params, false).map(|a| super::Ran::Changed(a.affected)).map_err(|f| self.fail(f))
    }

    fn raw(&mut self, text: &str, params: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
        let rows = gives_rows(text);
        let asked = (text.to_string(), params.clone());
        let mut answer = self.try_run(text, params, rows).map_err(|f| self.fail(f))?;
        if rows && answer.columns.is_empty() {
            // A server does not name the columns of what a transaction reads: asked apart.
            let width = answer.rows.first().map_or(0, Vec::len);
            answer.columns = match self.t.names(&asked.0, &asked.1) {
                Some(names) if names.len() == width || answer.rows.is_empty() => names,
                _ => (1..=width).map(|i| format!("column{i}")).collect(),
            };
        }
        Ok((answer.columns, answer.rows))
    }

    fn begin(&mut self, depth: usize) -> Result<(), String> {
        if depth > 0 {
            self.marks.push(self.ran.len());
            return Ok(());
        }
        self.ran.clear();
        self.marks.clear();
        self.lost = None;
        if let Err(f) = self.t.begin() {
            return Err(self.fail(f));
        }
        self.open = true;
        Ok(())
    }

    fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
        if depth > 0 {
            let mark = self.marks.pop().unwrap_or(0);
            return if commit { Ok(()) } else { self.back_to(mark) };
        }
        let lost = self.lost.take();
        self.open = false;
        self.ran.clear();
        self.marks.clear();
        let ended = self.t.end(commit && lost.is_none());
        match (ended, lost, commit) {
            (Err(f), _, _) => Err(self.fail(f)),
            (Ok(()), Some(why), true) => Err(why),
            (Ok(()), _, _) => Ok(()),
        }
    }

    fn ping(&mut self) -> Result<(), String> {
        self.t.ping()
    }

    fn branch(&mut self, name: &str, delete: bool) -> Result<bool, String> {
        self.t.branch(name, delete)
    }

    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        self.t.kv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn addresses() {
        assert_eq!(address_of("data"), "nuage://data");
        assert_eq!(address_of(" https://db.example.com "), "https://db.example.com");
        assert_eq!(address_of("nuage://data"), "nuage://data");
        assert_eq!(describe("nuage://data"), "nuage, local (data)");
        assert_eq!(describe("https://db.example.com/"), "nuage (https://db.example.com)");
        assert!(open("nuage://").map(|_| ()).unwrap_err().contains("nuage://data"));
        assert!(gives_rows("  select 1") && gives_rows("(SELECT 1)") && gives_rows("INSERT INTO t (a) VALUES (1) RETURNING id"));
        assert!(!gives_rows("UPDATE t SET a = 1") && !gives_rows("CREATE TABLE selects (id INT)"));
    }

    /// A transport that answers each statement with the number of statements
    /// it ran since its transaction began, plus `shift` (another transaction's doing).
    struct Counting {
        log: Rc<RefCell<Vec<String>>>,
        since_begin: i64,
        shift: Rc<RefCell<i64>>,
    }

    impl Transport for Counting {
        fn run(&mut self, text: &str, _: &[Cell], _: bool) -> Result<Answer, Failure> {
            self.log.borrow_mut().push(text.to_string());
            self.since_begin += 1;
            Ok(Answer { affected: self.since_begin + *self.shift.borrow(), ..Answer::default() })
        }

        fn begin(&mut self) -> Result<(), Failure> {
            self.log.borrow_mut().push("BEGIN".into());
            self.since_begin = 0;
            Ok(())
        }

        fn end(&mut self, commit: bool) -> Result<(), Failure> {
            self.log.borrow_mut().push(if commit { "COMMIT" } else { "ROLLBACK" }.into());
            Ok(())
        }

        fn ping(&mut self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn a_transaction_inside_another_is_undone_by_running_the_outer_one_again() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let shift = Rc::new(RefCell::new(0));
        let mut db = Nuage::over(Box::new(Counting { log: log.clone(), since_begin: 0, shift: shift.clone() }));
        let run = |db: &mut Nuage, text: &str| db.try_run(text, Vec::new(), false).map(|a| a.affected).map_err(|f| f.message);

        db.begin(0).unwrap();
        assert_eq!(run(&mut db, "a"), Ok(1));
        db.begin(1).unwrap();
        assert_eq!(run(&mut db, "b"), Ok(2));
        // Kept: nothing to do.
        db.finish(1, true).unwrap();
        db.begin(1).unwrap();
        assert_eq!(run(&mut db, "c"), Ok(3));
        // Undone: the transaction starts afresh, `a` and `b` run again and answer the same.
        db.finish(1, false).unwrap();
        assert_eq!(run(&mut db, "d"), Ok(3));
        db.finish(0, true).unwrap();
        assert_eq!(log.borrow().join(" "), "BEGIN a b c ROLLBACK BEGIN a b d COMMIT");

        // Another transaction changed what `a` answers: the whole transaction is lost, and says so.
        log.borrow_mut().clear();
        db.begin(0).unwrap();
        run(&mut db, "a").unwrap();
        db.begin(1).unwrap();
        run(&mut db, "b").unwrap();
        *shift.borrow_mut() = 10;
        let e = db.finish(1, false).unwrap_err();
        assert!(e.contains("conflicted"), "{e}");
        assert!(run(&mut db, "c").unwrap_err().contains("conflicted"));
        assert!(db.finish(0, true).unwrap_err().contains("conflicted"));
        assert_eq!(log.borrow().join(" "), "BEGIN a b ROLLBACK BEGIN a ROLLBACK");
        // The next transaction starts clean.
        *shift.borrow_mut() = 0;
        db.begin(0).unwrap();
        assert_eq!(run(&mut db, "a"), Ok(1));
        db.finish(0, false).unwrap();
    }
}
