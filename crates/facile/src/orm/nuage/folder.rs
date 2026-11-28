//! Nuage DB in a folder: its engine, in this process (`nuage://data`).
//!
//! The engine is opened once per folder and shared by the workers; each has
//! its own transactions. The folder belongs to one process at a time (the
//! engine locks it): `facile db:seed` while the server runs is refused.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use facile_core::util::tr;
use memoire_orm::{Error, Value};
use nuage::{Embedded, EmbeddedTransaction, EngineOptions, SqlResult};
use serde_json::{json, Value as Json};

use super::{Answer, Failure, Transport, Why};
use crate::orm::Cell;

/// The engines open in this process, by folder.
fn engines() -> MutexGuard<'static, HashMap<PathBuf, Embedded>> {
    static ENGINES: OnceLock<Mutex<HashMap<PathBuf, Embedded>>> = OnceLock::new();
    ENGINES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Closes the engine of a folder, as when the server stops (for tests): the
/// next `open` reads the folder again.
pub fn close(path: &Path) {
    let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    engines().remove(&key);
}

pub struct Folder {
    db: Embedded,
    transaction: Option<EmbeddedTransaction>,
}

fn failure(e: Error) -> Failure {
    let why = match &e {
        Error::Conflict(_) | Error::StaleRow { .. } => Why::Conflict,
        Error::NoSuchTable(_) => Why::NoTable,
        _ => Why::Other,
    };
    let message = match &e {
        Error::Validation(m) | Error::Unsupported(m) | Error::Conversion(m) | Error::Constraint(m) => format!("Nuage DB: {m}"),
        other => format!("Nuage DB: {other}"),
    };
    Failure { why, message }
}

fn param(c: &Cell) -> Json {
    match c {
        Cell::Null => Json::Null,
        Cell::Int(n) => json!(n),
        Cell::Float(f) => json!(f),
        Cell::Text(s) => json!(s),
        Cell::Bool(b) => json!(b),
    }
}

fn cell(v: Value) -> Cell {
    match v {
        Value::Null => Cell::Null,
        Value::Bool(b) => Cell::Bool(b),
        Value::I32(n) => Cell::Int(n as i64),
        Value::I64(n) => Cell::Int(n),
        Value::F64(f) => Cell::Float(f),
        Value::Text(s) => Cell::Text(s),
        // Dates, UUIDs, JSON, bytes: as the engine writes them in an answer.
        other => match nuage::sql::value_to_json(&other) {
            Json::String(s) => Cell::Text(s),
            j => Cell::Text(j.to_string()),
        },
    }
}

fn id(v: Option<Value>) -> Option<i64> {
    match v {
        Some(Value::I64(n)) => Some(n),
        Some(Value::I32(n)) => Some(n as i64),
        _ => None,
    }
}

/// The results of the statements of a text, as one answer: the rows of the
/// last one that gives some, the rows changed by all.
fn answer(results: Vec<SqlResult>) -> Answer {
    let mut out = Answer::default();
    for r in results {
        out.affected += r.rows_affected as i64;
        if let Some(n) = id(r.last_insert_id) {
            out.last_id = Some(n);
        }
        if r.returns_rows {
            out.columns = r.columns;
            out.rows = r.rows.into_iter().map(|row| row.into_iter().map(cell).collect()).collect();
        }
    }
    out
}

impl Folder {
    pub fn open(path: &Path) -> Result<Folder, String> {
        let said = |e: &dyn std::fmt::Display| {
            tr(
                &format!("Nuage DB cannot open the folder `{}`: {e}", path.display()),
                &format!("Nuage DB ne peut pas ouvrir le dossier `{}` : {e}", path.display()),
            )
        };
        std::fs::create_dir_all(path).map_err(|e| said(&e))?;
        let key = path.canonicalize().map_err(|e| said(&e))?;
        let mut open = engines();
        if let Some(db) = open.get(&key) {
            return Ok(Folder { db: db.clone(), transaction: None });
        }
        let mut options = EngineOptions::default();
        // `NUAGE_ENCRYPTION_KEY`: the folder is encrypted, as a server's is.
        if let Some(secret) = std::env::var("NUAGE_ENCRYPTION_KEY").ok().filter(|s| !s.trim().is_empty()) {
            options.encryption = Some(nuage::Encryption::parse(&secret).map_err(|e| format!("NUAGE_ENCRYPTION_KEY: {e}"))?);
        }
        let db = Embedded::open_with(&key, options).map_err(|e| {
            let text = e.to_string();
            if text.contains("lock") || text.contains("already") {
                tr(
                    &format!("the folder `{}` is in use by another process (a server that runs on it?): stop it first, or use a Nuage DB server ({text})", path.display()),
                    &format!("le dossier `{}` est utilisé par un autre processus (un serveur qui tourne dessus ?) : arrêtez-le d'abord, ou utilisez un serveur Nuage DB ({text})", path.display()),
                )
            } else {
                said(&text)
            }
        })?;
        open.insert(key, db.clone());
        Ok(Folder { db, transaction: None })
    }
}

impl Transport for Folder {
    fn run(&mut self, text: &str, params: &[Cell], _rows: bool) -> Result<Answer, Failure> {
        let params: Vec<Json> = params.iter().map(param).collect();
        let results = match &self.transaction {
            Some(t) => t.sql(text, &params),
            None => self.db.sql(text, &params),
        };
        results.map(answer).map_err(failure)
    }

    fn begin(&mut self) -> Result<(), Failure> {
        self.transaction = Some(self.db.begin_now().map_err(failure)?);
        Ok(())
    }

    fn end(&mut self, commit: bool) -> Result<(), Failure> {
        let Some(t) = self.transaction.take() else { return Ok(()) };
        if commit { t.commit_now() } else { t.rollback_now() }.map_err(failure)
    }

    fn ping(&mut self) -> Result<(), String> {
        self.db.sql("SELECT 1", &[]).map(|_| ()).map_err(|e| failure(e).message)
    }
}
