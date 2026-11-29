//! SQLite, PostgreSQL and MySQL: the same queries, written in their SQL
//! (Nuage DB, in its own module, writes its statements with the same functions).

#[cfg(feature = "sqlite")]
use std::path::Path;

use facile_core::util::tr;

use super::model::{Field, Kind, Model};
use super::query::{quote_of, write_order_limit, write_where, Dialect, Query, Sql};
use super::Cell;
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
use super::{Backend, Ran, Row};

/// The longest text MySQL lets a unique or indexed column hold when the field says no `max`.
const MYSQL_KEY_TEXT: usize = 255;

/// Whether a field is part of an index, alone or with others.
fn keyed(m: &Model, f: &Field) -> bool {
    f.unique || f.index || m.uniques.iter().chain(&m.indexes).any(|g| g.contains(&f.name))
}

/// The type of the column of a field of the model.
fn type_of(m: &Model, f: &Field, d: Dialect) -> String {
    column_type(f.kind, Some(f), keyed(m, f), d)
}

fn column_type(kind: Kind, field: Option<&Field>, keyed: bool, d: Dialect) -> String {
    match (kind, d) {
        (Kind::Int, Dialect::Sqlite) => "INTEGER".into(),
        (Kind::Int, _) => "BIGINT".into(),
        (Kind::Float, Dialect::Sqlite) => "REAL".into(),
        (Kind::Float, Dialect::Postgres) => "DOUBLE PRECISION".into(),
        (Kind::Float, Dialect::Mysql | Dialect::Nuage) => "DOUBLE".into(),
        (Kind::Bool, Dialect::Sqlite) => "INTEGER".into(),
        (Kind::Bool, _) => "BOOLEAN".into(),
        // MySQL cannot index a TEXT column whole: a text that is unique or
        // indexed is a VARCHAR there, as long as the field's `max` (255 without one).
        (Kind::Text, Dialect::Mysql) => match field {
            Some(f) if keyed => format!("VARCHAR({})", mysql_key_length(f)),
            _ => "LONGTEXT".into(),
        },
        (Kind::Json | Kind::Binary, Dialect::Mysql) => "LONGTEXT".into(),
        (Kind::Date | Kind::DateTime | Kind::Time | Kind::Uuid, Dialect::Mysql) => "VARCHAR(40)".into(),
        _ => "TEXT".into(),
    }
}

fn mysql_key_length(f: &Field) -> usize {
    match f.max {
        Some(max) if max >= 1.0 => (max as usize).min(768),
        _ => MYSQL_KEY_TEXT,
    }
}

/// A name between the quotes of the dialect.
fn name(n: &str, d: Dialect) -> String {
    let q = quote_of(d);
    format!("{q}{n}{q}")
}

/// `CREATE TABLE IF NOT EXISTS ...`.
pub(super) fn create_table(m: &Model, d: Dialect) -> String {
    let mut cols = vec![match (m.key, d) {
        (Kind::Int, Dialect::Sqlite) => "\"id\" INTEGER PRIMARY KEY AUTOINCREMENT".to_string(),
        (Kind::Int, Dialect::Postgres | Dialect::Nuage) => "\"id\" BIGSERIAL PRIMARY KEY".to_string(),
        (Kind::Int, Dialect::Mysql) => "`id` BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY".to_string(),
        // An id the application gives (a text), or that Facile makes (a UUID).
        (Kind::Uuid, Dialect::Mysql) => "`id` VARCHAR(36) NOT NULL PRIMARY KEY".to_string(),
        (_, Dialect::Mysql) => format!("`id` VARCHAR({MYSQL_KEY_TEXT}) NOT NULL PRIMARY KEY"),
        (_, _) => "\"id\" TEXT NOT NULL PRIMARY KEY".to_string(),
    }];
    for f in &m.fields {
        cols.push(format!("{} {}", name(&f.name, d), type_of(m, f, d)));
    }
    if m.timestamps {
        let ty = column_type(Kind::DateTime, None, false, d);
        cols.push(format!("{} {ty}", name("created_at", d)));
        cols.push(format!("{} {ty}", name("updated_at", d)));
    }
    let mut out = format!("CREATE TABLE IF NOT EXISTS {} ({})", name(&m.table, d), cols.join(", "));
    if d == Dialect::Mysql {
        // Texts compared and sorted byte by byte, as the other databases do.
        out.push_str(" ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin");
    }
    out
}

/// The name of the index of a column: `taches_titre_unique`, `taches_projet_id_index`.
fn index_name(m: &Model, f: &Field, d: Dialect) -> String {
    let suffix = if f.unique { "unique" } else { "index" };
    let full = format!("{}_{}_{suffix}", m.table, f.name);
    // MySQL refuses a name longer than 64 characters: shortened, and still its own.
    if d == Dialect::Mysql && full.len() > 64 {
        let mut c = flate2::Crc::new();
        c.update(full.as_bytes());
        return format!("{:.22}_{:.22}_{:08x}_{suffix}", m.table, f.name, c.sum());
    }
    full
}

/// The name of the index of several columns: `adhesions_membre_id_equipe_id_unique`.
/// A name longer than every database allows is shortened, and still its own.
fn group_index_name(m: &Model, columns: &[String], unique: bool) -> String {
    let suffix = if unique { "unique" } else { "index" };
    let full = format!("{}_{}_{suffix}", m.table, columns.join("_"));
    if full.len() > 63 {
        let mut c = flate2::Crc::new();
        c.update(full.as_bytes());
        return format!("{:.22}_{:.22}_{:08x}_{suffix}", m.table, columns.join("_"), c.sum());
    }
    full
}

/// The indexes of several columns (`{unique: [[:a :b]] index: [[:c :d]]}`):
/// their names, whether they are unique, and their columns.
pub(super) fn group_indexes(m: &Model) -> Vec<(String, bool, &[String])> {
    let uniques = m.uniques.iter().map(|g| (group_index_name(m, g, true), true, g.as_slice()));
    let indexes = m.indexes.iter().map(|g| (group_index_name(m, g, false), false, g.as_slice()));
    uniques.chain(indexes).collect()
}

/// A column in an index. A JSON column is a LONGTEXT in MySQL: its index
/// covers the beginning of the text.
fn indexed(m: &Model, column: &str, d: Dialect) -> String {
    if d == Dialect::Mysql && matches!(m.kind_of(column), Some(Kind::Json | Kind::Binary)) {
        format!("{}({MYSQL_KEY_TEXT})", name(column, d))
    } else {
        name(column, d)
    }
}

/// The indexes of the model: their names, and the statements that make them.
pub(super) fn indexes(m: &Model, d: Dialect) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // SQLite and PostgreSQL only make the index when it is not there; for MySQL, the caller looks first.
    let guard = if d == Dialect::Mysql { "" } else { "IF NOT EXISTS " };
    let mut push = |index: String, unique: bool, columns: Vec<String>| {
        let unique = if unique { "UNIQUE " } else { "" };
        let statement = format!("CREATE {unique}INDEX {guard}{} ON {} ({})", name(&index, d), name(&m.table, d), columns.join(", "));
        out.push((index, statement));
    };
    for f in &m.fields {
        if f.unique || f.index {
            push(index_name(m, f, d), f.unique, vec![indexed(m, &f.name, d)]);
        }
    }
    for (index, unique, columns) in group_indexes(m) {
        push(index, unique, columns.iter().map(|c| indexed(m, c, d)).collect());
    }
    out
}

/// The fields of the model the columns of its table (`existing`) do not hold.
pub(super) fn lacking_fields(m: &Model, existing: &[String]) -> Vec<String> {
    m.fields.iter().filter(|f| !existing.iter().any(|c| c == &f.name)).map(|f| f.name.clone()).collect()
}

/// `ALTER TABLE ... ADD COLUMN` for the columns the table lacks.
pub(super) fn add_columns(m: &Model, existing: &[String], d: Dialect) -> Vec<String> {
    let mut out = Vec::new();
    let table = name(&m.table, d);
    for f in &m.fields {
        if !existing.iter().any(|c| c == &f.name) {
            out.push(format!("ALTER TABLE {table} ADD COLUMN {} {}", name(&f.name, d), type_of(m, f, d)));
        }
    }
    if m.timestamps {
        for c in ["created_at", "updated_at"] {
            if !existing.iter().any(|x| x == c) {
                out.push(format!("ALTER TABLE {table} ADD COLUMN {} {}", name(c, d), column_type(Kind::DateTime, None, false, d)));
            }
        }
    }
    out
}

fn push_columns(sql: &mut Sql, m: &Model) {
    for (i, c) in m.column_names().enumerate() {
        if i > 0 {
            sql.push(", ");
        }
        sql.ident(c);
    }
}

pub(super) fn select_sql(m: &Model, q: &Query, d: Dialect) -> Sql {
    let mut sql = Sql::new(d);
    sql.push("SELECT ");
    push_columns(&mut sql, m);
    sql.push(" FROM ").ident(&m.table);
    write_where(&mut sql, q);
    write_order_limit(&mut sql, q, m);
    sql
}

pub(super) fn aggregate_sql(m: &Model, q: &Query, func: &str, column: &str, d: Dialect) -> Result<Sql, String> {
    let f = match func {
        "count" => "COUNT",
        "sum" => "SUM",
        "avg" => "AVG",
        "min" => "MIN",
        "max" => "MAX",
        _ => return Err(format!("unknown aggregate `{func}`")),
    };
    let mut sql = Sql::new(d);
    // A limit or an offset applies to the rows, not to the result.
    let inner = q.limit.is_some() || q.offset.is_some();
    sql.push("SELECT ").push(f).push("(");
    if column == "*" {
        sql.push("*");
    } else {
        sql.ident(column);
    }
    sql.push(")");
    if d == Dialect::Postgres {
        // AVG and the SUM of BIGINT are NUMERIC, which comes back as a number this way.
        match (func, m.kind_of(column)) {
            ("avg", _) | ("sum", Some(Kind::Float)) => sql.push("::DOUBLE PRECISION"),
            ("sum", _) => sql.push("::BIGINT"),
            _ => &mut sql,
        };
    }
    if inner {
        let sub = select_sql(m, q, d);
        sql.push(" FROM (").push(&sub.text).push(") AS sub");
        sql.params = sub.params;
    } else {
        sql.push(" FROM ").ident(&m.table);
        write_where(&mut sql, q);
    }
    Ok(sql)
}

pub(super) fn insert_sql(m: &Model, cols: &[String], cells: Vec<Cell>, d: Dialect) -> Sql {
    let mut sql = Sql::new(d);
    sql.push("INSERT INTO ").ident(&m.table);
    if cols.is_empty() {
        sql.push(if d == Dialect::Mysql { " () VALUES ()" } else { " DEFAULT VALUES" });
    } else {
        sql.push(" (");
        for (i, c) in cols.iter().enumerate() {
            if i > 0 {
                sql.push(", ");
            }
            sql.ident(c);
        }
        sql.push(") VALUES (");
        for (i, v) in cells.into_iter().enumerate() {
            if i > 0 {
                sql.push(", ");
            }
            sql.param(v);
        }
        sql.push(")");
    }
    // MySQL gives the id of the new row, which is then read (it has no RETURNING);
    // Nuage DB too for a row without values (no RETURNING after DEFAULT VALUES).
    if d != Dialect::Mysql && !(d == Dialect::Nuage && cols.is_empty()) {
        sql.push(" RETURNING ");
        push_columns(&mut sql, m);
    }
    sql
}

pub(super) fn update_sql(m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, d: Dialect) -> Sql {
    adjust_sql(m, q, cols, cells, &[], d)
}

/// `UPDATE ... SET a = ?, n = COALESCE(n, 0) + ?`: values given to columns,
/// and numbers added to others by the database itself.
pub(super) fn adjust_sql(m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)], d: Dialect) -> Sql {
    let mut sql = Sql::new(d);
    sql.push("UPDATE ").ident(&m.table).push(" SET ");
    let mut first = true;
    for (c, v) in cols.iter().zip(cells) {
        if adds.iter().any(|(a, _)| a == c) {
            continue;
        }
        if !std::mem::take(&mut first) {
            sql.push(", ");
        }
        sql.ident(c).push(" = ").param(v);
    }
    for (c, by) in adds {
        if !std::mem::take(&mut first) {
            sql.push(", ");
        }
        sql.ident(c).push(" = COALESCE(").ident(c).push(", 0) + ").param(by.clone());
    }
    write_filtered(&mut sql, m, q);
    sql
}

pub(super) fn delete_sql(m: &Model, q: &Query, d: Dialect) -> Sql {
    let mut sql = Sql::new(d);
    sql.push("DELETE FROM ").ident(&m.table);
    write_filtered(&mut sql, m, q);
    sql
}

/// The rows of a query, for UPDATE and DELETE: with a limit or an offset,
/// through their ids (no database allows a LIMIT there).
fn write_filtered(sql: &mut Sql, m: &Model, q: &Query) {
    if q.limit.is_some() || q.offset.is_some() {
        let mysql = sql.dialect() == Dialect::Mysql;
        sql.push(" WHERE ").ident("id").push(" IN (");
        // MySQL reads the table it changes only through a table made from it.
        if mysql {
            sql.push("SELECT `id` FROM (");
        }
        sql.push("SELECT ").ident("id").push(" FROM ").ident(&m.table);
        write_where(sql, q);
        write_order_limit(sql, q, m);
        if mysql {
            sql.push(") AS sub");
        }
        sql.push(")");
    } else {
        write_where(sql, q);
    }
}

/// A database error as a message: a unique field taken is said plainly.
pub(super) fn message(e: String) -> String {
    let l = e.to_lowercase();
    if l.contains("unique") || l.contains("duplicate key") || l.contains("duplicate entry") {
        return tr(
            &format!("a value that must be unique is already taken ({e})"),
            &format!("une valeur qui doit être unique est déjà prise ({e})"),
        );
    }
    e
}

/// `BEGIN`, or the savepoint of a transaction inside another.
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
fn begin_sql(depth: usize) -> String {
    if depth == 0 {
        "BEGIN".to_string()
    } else {
        format!("SAVEPOINT facile_{depth}")
    }
}

/// What ends the transaction or the savepoint of this depth.
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
fn finish_sql(depth: usize, commit: bool) -> Vec<String> {
    match (depth, commit) {
        (0, true) => vec!["COMMIT".to_string()],
        (0, false) => vec!["ROLLBACK".to_string()],
        (n, true) => vec![format!("RELEASE SAVEPOINT facile_{n}")],
        (n, false) => vec![format!("ROLLBACK TO SAVEPOINT facile_{n}"), format!("RELEASE SAVEPOINT facile_{n}")],
    }
}

/// A number a database gave as text (the SUM of integers, in PostgreSQL and MySQL).
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn number(t: String) -> Cell {
    t.parse::<i64>().map(Cell::Int).or_else(|_| t.parse::<f64>().map(Cell::Float)).unwrap_or(Cell::Text(t))
}

// ----- SQLite -----------------------------------------------------------

#[cfg(feature = "sqlite")]
mod lite {
    use super::*;
    use rusqlite::functions::FunctionFlags;
    use rusqlite::types::{ToSqlOutput, Value as SqlValue, ValueRef};
    use rusqlite::{params_from_iter, Connection, ToSql};

    impl ToSql for Cell {
        fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
            Ok(match self {
                Cell::Null => ToSqlOutput::Owned(SqlValue::Null),
                Cell::Int(n) => ToSqlOutput::Owned(SqlValue::Integer(*n)),
                Cell::Float(f) => ToSqlOutput::Owned(SqlValue::Real(*f)),
                Cell::Text(s) => ToSqlOutput::Borrowed(ValueRef::Text(s.as_bytes())),
                Cell::Bool(b) => ToSqlOutput::Owned(SqlValue::Integer(*b as i64)),
            })
        }
    }

    fn read(v: ValueRef<'_>, kind: Option<Kind>) -> Cell {
        match (v, kind) {
            (ValueRef::Null, _) => Cell::Null,
            (ValueRef::Integer(n), Some(Kind::Bool)) => Cell::Bool(n != 0),
            (ValueRef::Integer(n), Some(Kind::Float)) => Cell::Float(n as f64),
            (ValueRef::Integer(n), _) => Cell::Int(n),
            (ValueRef::Real(f), _) => Cell::Float(f),
            (ValueRef::Text(t), _) => Cell::Text(String::from_utf8_lossy(t).into_owned()),
            (ValueRef::Blob(b), _) => Cell::Text(String::from_utf8_lossy(b).into_owned()),
        }
    }

    /// An error as a message; a database that stayed busy is a conflict (see `orm::transaction`).
    fn err(e: rusqlite::Error) -> String {
        if matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)) {
            crate::orm::note_conflict();
        }
        message(e.to_string())
    }

    fn kinds(m: &Model) -> Vec<Option<Kind>> {
        m.column_names().map(|c| m.kind_of(c)).collect()
    }

    pub struct Sqlite(Connection);

    impl Sqlite {
        pub fn open(path: &Path) -> Result<Sqlite, String> {
            let c = Connection::open(path).map_err(|e| format!("SQLite {}: {e}", path.display()))?;
            c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
                .map_err(|e| e.to_string())?;
            c.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
            // The lowercase of a text, for the comparisons that ignore the
            // case (`:contains`, `:ilike`, `search`): SQLite's own `lower`
            // and `LIKE` only know the ASCII letters.
            c.create_scalar_function("facile_lower", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
                Ok(match ctx.get_raw(0) {
                    ValueRef::Text(t) => Some(String::from_utf8_lossy(t).to_lowercase()),
                    _ => None,
                })
            })
            .map_err(|e| e.to_string())?;
            Ok(Sqlite(c))
        }

        /// How long a statement waits for a database another connection is writing to.
        pub fn busy_timeout(&self, d: std::time::Duration) -> Result<(), String> {
            self.0.busy_timeout(d).map_err(|e| e.to_string())
        }

        fn rows(&self, sql: &Sql, kinds: &[Option<Kind>]) -> Result<Vec<Row>, String> {
            let mut st = self.0.prepare_cached(&sql.text).map_err(err)?;
            let n = st.column_count();
            let mut out = Vec::new();
            let mut rs = st.query(params_from_iter(sql.params.iter())).map_err(err)?;
            while let Some(r) = rs.next().map_err(err)? {
                let mut row = Vec::with_capacity(n);
                for i in 0..n {
                    row.push(read(r.get_ref(i).map_err(err)?, kinds.get(i).copied().flatten()));
                }
                out.push(row);
            }
            Ok(out)
        }

        fn execute(&self, sql: &Sql) -> Result<i64, String> {
            let mut st = self.0.prepare_cached(&sql.text).map_err(err)?;
            st.execute(params_from_iter(sql.params.iter())).map(|n| n as i64).map_err(err)
        }

        /// The columns the table has; none when it does not exist.
        fn columns(&self, m: &Model) -> Result<Vec<String>, String> {
            let mut st = self.0.prepare(&format!("PRAGMA table_info(\"{}\")", m.table)).map_err(err)?;
            let names = st.query_map([], |r| r.get::<_, String>(1)).map_err(err)?;
            Ok(names.flatten().collect())
        }
    }

    impl Backend for Sqlite {
        fn kind(&self) -> &'static str {
            "sqlite"
        }

        fn lacking(&mut self, m: &Model) -> Result<Vec<String>, String> {
            let existing = self.columns(m)?;
            if existing.is_empty() {
                return Ok(Vec::new());
            }
            let rows = self.0.prepare(&format!("SELECT 1 FROM \"{}\" LIMIT 1", m.table)).and_then(|mut st| st.exists([])).map_err(err)?;
            Ok(if rows { lacking_fields(m, &existing) } else { Vec::new() })
        }

        fn migrate(&mut self, m: &Model) -> Result<(), String> {
            let existing = self.columns(m)?;
            let mut statements =
                if existing.is_empty() { vec![create_table(m, Dialect::Sqlite)] } else { add_columns(m, &existing, Dialect::Sqlite) };
            statements.extend(indexes(m, Dialect::Sqlite).into_iter().map(|(_, s)| s));
            for s in statements {
                self.0.execute_batch(&s).map_err(|e| format!("{s}: {e}"))?;
            }
            Ok(())
        }

        fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
            self.rows(&select_sql(m, q, Dialect::Sqlite), &kinds(m))
        }

        fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
            let sql = aggregate_sql(m, q, func, column, Dialect::Sqlite)?;
            let kind = if func == "avg" { Some(Kind::Float) } else { m.kind_of(column) };
            Ok(self.rows(&sql, &[kind])?.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or(Cell::Null))
        }

        fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
            self.rows(&insert_sql(m, cols, cells, Dialect::Sqlite), &kinds(m))?.into_iter().next().ok_or_else(|| "no row inserted".into())
        }

        fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
            self.execute(&update_sql(m, q, cols, cells, Dialect::Sqlite))
        }

        fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
            self.execute(&adjust_sql(m, q, cols, cells, adds, Dialect::Sqlite))
        }

        fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
            self.execute(&delete_sql(m, q, Dialect::Sqlite))
        }

        fn run(&mut self, text: &str, params: Vec<Cell>) -> Result<Ran, String> {
            let reads = self.0.prepare(text).map_err(err)?.column_count() > 0;
            if reads {
                return self.raw(text, params).map(|(names, rows)| Ran::Rows(names, rows));
            }
            let mut st = self.0.prepare(text).map_err(err)?;
            st.execute(params_from_iter(params.iter())).map(|n| Ran::Changed(n as i64)).map_err(err)
        }

        fn raw(&mut self, text: &str, params: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
            let mut st = self.0.prepare(text).map_err(err)?;
            let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
            let n = names.len();
            let mut out = Vec::new();
            let mut rs = st.query(params_from_iter(params.iter())).map_err(err)?;
            while let Some(r) = rs.next().map_err(err)? {
                let mut row = Vec::with_capacity(n);
                for i in 0..n {
                    row.push(read(r.get_ref(i).map_err(err)?, None));
                }
                out.push(row);
            }
            Ok((names, out))
        }

        fn begin(&mut self, depth: usize) -> Result<(), String> {
            self.0.execute_batch(&begin_sql(depth)).map_err(err)
        }

        fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
            let done = finish_sql(depth, commit).iter().try_for_each(|s| self.0.execute_batch(s).map_err(err));
            // A COMMIT refused because the database is busy leaves the transaction open.
            if done.is_err() && depth == 0 && commit {
                let _ = self.0.execute_batch("ROLLBACK");
            }
            done
        }

        fn ping(&mut self) -> Result<(), String> {
            self.0.execute_batch("SELECT 1").map_err(err)
        }
    }
}

#[cfg(feature = "sqlite")]
pub use lite::Sqlite;

// ----- PostgreSQL -------------------------------------------------------

#[cfg(feature = "postgres")]
mod pg {
    use super::*;
    use postgres::error::SqlState;
    use postgres::types::{to_sql_checked, IsNull, ToSql, Type};
    use postgres::Client;

    impl ToSql for Cell {
        fn to_sql(
            &self,
            ty: &Type,
            out: &mut postgres::types::private::BytesMut,
        ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
            match self {
                Cell::Null => Ok(IsNull::Yes),
                Cell::Int(n) => match *ty {
                    Type::INT2 => (*n as i16).to_sql(ty, out),
                    Type::INT4 => (*n as i32).to_sql(ty, out),
                    Type::FLOAT8 => (*n as f64).to_sql(ty, out),
                    Type::FLOAT4 => (*n as f32).to_sql(ty, out),
                    Type::TEXT | Type::VARCHAR => n.to_string().to_sql(ty, out),
                    Type::BOOL => (*n != 0).to_sql(ty, out),
                    _ => n.to_sql(ty, out),
                },
                Cell::Float(f) => match *ty {
                    Type::FLOAT4 => (*f as f32).to_sql(ty, out),
                    Type::INT8 => (*f as i64).to_sql(ty, out),
                    Type::INT4 => (*f as i32).to_sql(ty, out),
                    Type::TEXT | Type::VARCHAR => f.to_string().to_sql(ty, out),
                    _ => f.to_sql(ty, out),
                },
                Cell::Text(s) => match *ty {
                    Type::INT8 => s.parse::<i64>()?.to_sql(ty, out),
                    Type::INT4 => s.parse::<i32>()?.to_sql(ty, out),
                    Type::FLOAT8 => s.parse::<f64>()?.to_sql(ty, out),
                    Type::BOOL => (s == "true").to_sql(ty, out),
                    _ => s.as_str().to_sql(ty, out),
                },
                Cell::Bool(b) => match *ty {
                    Type::INT8 => (*b as i64).to_sql(ty, out),
                    Type::INT4 => (*b as i32).to_sql(ty, out),
                    Type::TEXT | Type::VARCHAR => b.to_string().to_sql(ty, out),
                    _ => b.to_sql(ty, out),
                },
            }
        }

        fn accepts(_: &Type) -> bool {
            true
        }

        to_sql_checked!();
    }

    fn read(r: &postgres::Row, i: usize) -> Cell {
        let ty = r.columns()[i].type_().clone();
        let cell = match ty {
            Type::INT8 => r.try_get::<_, Option<i64>>(i).ok().flatten().map(Cell::Int),
            Type::INT4 => r.try_get::<_, Option<i32>>(i).ok().flatten().map(|n| Cell::Int(n as i64)),
            Type::INT2 => r.try_get::<_, Option<i16>>(i).ok().flatten().map(|n| Cell::Int(n as i64)),
            Type::FLOAT8 => r.try_get::<_, Option<f64>>(i).ok().flatten().map(Cell::Float),
            Type::FLOAT4 => r.try_get::<_, Option<f32>>(i).ok().flatten().map(|f| Cell::Float(f as f64)),
            Type::BOOL => r.try_get::<_, Option<bool>>(i).ok().flatten().map(Cell::Bool),
            _ => r.try_get::<_, Option<String>>(i).ok().flatten().map(Cell::Text),
        };
        cell.unwrap_or(Cell::Null)
    }

    fn params(cells: &[Cell]) -> Vec<&(dyn ToSql + Sync)> {
        cells.iter().map(|c| c as &(dyn ToSql + Sync)).collect()
    }

    /// An error as a message; a serialization failure or a deadlock is a
    /// conflict (see `orm::transaction`).
    fn err(e: postgres::Error) -> String {
        if matches!(e.code(), Some(c) if *c == SqlState::T_R_SERIALIZATION_FAILURE || *c == SqlState::T_R_DEADLOCK_DETECTED) {
            crate::orm::note_conflict();
        }
        // With what the server said: "db error: ERROR: deadlock detected".
        match e.as_db_error() {
            Some(db) => message(format!("{e}: {db}")),
            None => message(e.to_string()),
        }
    }

    pub struct Postgres(Box<Client>);

    impl Postgres {
        pub fn open(url: &str) -> Result<Postgres, String> {
            // Heroku Postgres asks for TLS with a certificate of its own: `sslmode=require`
            // means encrypted, as libpq does, so certificates are not checked then.
            let require_only = url.contains("sslmode=require") || std::env::var("DYNO").is_ok();
            let tls = tokio_postgres_rustls::MakeRustlsConnect::new(crate::orm::tls::config(!require_only)?);
            // A server on this machine, or `sslmode=disable`: in clear.
            let local = ["@localhost", "@127.0.0.1", "@[::1]", "host=localhost", "host=/"].iter().any(|h| url.contains(h))
                && !url.contains("sslmode=require");
            let client =
                if url.contains("sslmode=disable") || local { Client::connect(url, postgres::NoTls) } else { Client::connect(url, tls) };
            let client = client.map_err(|e| format!("PostgreSQL: {e}"))?;
            Ok(Postgres(Box::new(client)))
        }

        /// `field(:text {fulltext: true})`: an index of the trigrams of the
        /// text, which serves the search of each word of a `:matches` (and
        /// `:contains`). It needs the extension `pg_trgm`, made here when
        /// the server allows it; without it the queries answer the same,
        /// by reading the rows.
        fn fulltext(&mut self, m: &Model) -> Result<(), String> {
            let wanted: Vec<&Field> = m.fields.iter().filter(|f| f.fulltext).collect();
            if wanted.is_empty() {
                return Ok(());
            }
            let has = |c: &mut Client| c.query("SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm'", &[]).map(|r| !r.is_empty());
            let mut ready = has(&mut self.0).map_err(err)?;
            // Not tried inside a transaction, which a refusal would undo whole.
            if !ready && !crate::orm::in_transaction() {
                let _ = self.0.batch_execute("CREATE EXTENSION IF NOT EXISTS pg_trgm");
                ready = has(&mut self.0).map_err(err)?;
            }
            if !ready {
                return Ok(());
            }
            for f in wanted {
                let index = format!("{:.24}_{:.24}_fulltext", m.table, f.name);
                let s = format!(
                    "CREATE INDEX IF NOT EXISTS {} ON {} USING gin ({} gin_trgm_ops)",
                    name(&index, Dialect::Postgres),
                    name(&m.table, Dialect::Postgres),
                    name(&f.name, Dialect::Postgres)
                );
                self.0.batch_execute(&s).map_err(|e| format!("{s}: {e}"))?;
            }
            Ok(())
        }

        /// The columns the table has; none when it does not exist.
        fn columns(&mut self, m: &Model) -> Result<Vec<String>, String> {
            let found = self
                .0
                .query(
                    "SELECT column_name::TEXT FROM information_schema.columns WHERE table_name = $1 AND table_schema = current_schema()",
                    &[&m.table],
                )
                .map_err(err)?;
            Ok(found.iter().map(|r| r.get::<_, String>(0)).collect())
        }

        fn rows(&mut self, sql: &Sql) -> Result<Vec<Row>, String> {
            let st = self.0.prepare(&sql.text).map_err(err)?;
            let rs = self.0.query(&st, &params(&sql.params)).map_err(err)?;
            Ok(rs.iter().map(|r| (0..r.len()).map(|i| read(r, i)).collect()).collect())
        }

        fn execute(&mut self, sql: &Sql) -> Result<i64, String> {
            self.0.execute(sql.text.as_str(), &params(&sql.params)).map(|n| n as i64).map_err(err)
        }
    }

    impl Backend for Postgres {
        fn kind(&self) -> &'static str {
            "postgres"
        }

        fn lacking(&mut self, m: &Model) -> Result<Vec<String>, String> {
            let existing = self.columns(m)?;
            if existing.is_empty() {
                return Ok(Vec::new());
            }
            let rows = self.0.query(format!("SELECT 1 FROM \"{}\" LIMIT 1", m.table).as_str(), &[]).map_err(err)?;
            Ok(if rows.is_empty() { Vec::new() } else { lacking_fields(m, &existing) })
        }

        fn migrate(&mut self, m: &Model) -> Result<(), String> {
            let existing = self.columns(m)?;
            let mut statements =
                if existing.is_empty() { vec![create_table(m, Dialect::Postgres)] } else { add_columns(m, &existing, Dialect::Postgres) };
            statements.extend(indexes(m, Dialect::Postgres).into_iter().map(|(_, s)| s));
            for s in statements {
                self.0.batch_execute(&s).map_err(|e| format!("{s}: {e}"))?;
            }
            self.fulltext(m)
        }

        fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
            self.rows(&select_sql(m, q, Dialect::Postgres))
        }

        fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
            let sql = aggregate_sql(m, q, func, column, Dialect::Postgres)?;
            let cell = self.rows(&sql)?.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or(Cell::Null);
            // SUM of BIGINT is NUMERIC, read as text: given back as a number.
            Ok(match cell {
                Cell::Text(t) if func != "min" && func != "max" => number(t),
                c => c,
            })
        }

        fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
            self.rows(&insert_sql(m, cols, cells, Dialect::Postgres))?.into_iter().next().ok_or_else(|| "no row inserted".into())
        }

        fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
            self.execute(&update_sql(m, q, cols, cells, Dialect::Postgres))
        }

        fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
            self.execute(&adjust_sql(m, q, cols, cells, adds, Dialect::Postgres))
        }

        fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
            self.execute(&delete_sql(m, q, Dialect::Postgres))
        }

        fn run(&mut self, text: &str, ps: Vec<Cell>) -> Result<Ran, String> {
            let st = self.0.prepare(text).map_err(err)?;
            if !st.columns().is_empty() {
                let names = st.columns().iter().map(|c| c.name().to_string()).collect();
                let rs = self.0.query(&st, &params(&ps)).map_err(err)?;
                return Ok(Ran::Rows(names, rs.iter().map(|r| (0..r.len()).map(|i| read(r, i)).collect()).collect()));
            }
            self.0.execute(&st, &params(&ps)).map(|n| Ran::Changed(n as i64)).map_err(err)
        }

        fn raw(&mut self, text: &str, ps: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
            let st = self.0.prepare(text).map_err(err)?;
            let names = st.columns().iter().map(|c| c.name().to_string()).collect();
            let rs = self.0.query(&st, &params(&ps)).map_err(err)?;
            Ok((names, rs.iter().map(|r| (0..r.len()).map(|i| read(r, i)).collect()).collect()))
        }

        fn begin(&mut self, depth: usize) -> Result<(), String> {
            self.0.batch_execute(&begin_sql(depth)).map_err(err)
        }

        fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
            finish_sql(depth, commit).iter().try_for_each(|s| self.0.batch_execute(s).map_err(err))
        }

        fn ping(&mut self) -> Result<(), String> {
            self.0.batch_execute("SELECT 1").map_err(err)
        }
    }
}

#[cfg(feature = "postgres")]
pub use pg::Postgres;

// ----- MySQL and MariaDB ------------------------------------------------

#[cfg(feature = "mysql")]
mod my {
    use std::time::{Duration, Instant};

    use super::*;
    use mysql::consts::{CapabilityFlags, ColumnType};
    use mysql::prelude::Queryable;
    use mysql::{Conn, Opts, OptsBuilder, Params, SslOpts, Value};

    fn value(c: &Cell) -> Value {
        match c {
            Cell::Null => Value::NULL,
            Cell::Int(n) => Value::Int(*n),
            Cell::Float(f) => Value::Double(*f),
            Cell::Text(s) => Value::Bytes(s.as_bytes().to_vec()),
            Cell::Bool(b) => Value::Int(*b as i64),
        }
    }

    /// A value of MySQL as a cell: of the kind the model says, or else of
    /// the type of the column (`decimal`: a number MySQL sends as text).
    fn read(v: Value, kind: Option<Kind>, decimal: bool) -> Cell {
        match (v, kind) {
            (Value::NULL, _) => Cell::Null,
            (Value::Int(n), Some(Kind::Bool)) => Cell::Bool(n != 0),
            (Value::Int(n), Some(Kind::Float)) => Cell::Float(n as f64),
            (Value::Int(n), _) => Cell::Int(n),
            (Value::UInt(n), Some(Kind::Bool)) => Cell::Bool(n != 0),
            (Value::UInt(n), _) => Cell::Int(n as i64),
            (Value::Float(f), _) => Cell::Float(f as f64),
            (Value::Double(f), _) => Cell::Float(f),
            (Value::Bytes(b), kind) => {
                let t = String::from_utf8_lossy(&b).into_owned();
                match kind {
                    Some(Kind::Int) => t.parse().map(Cell::Int).unwrap_or_else(|_| number(t)),
                    Some(Kind::Float) => t.parse().map(Cell::Float).unwrap_or(Cell::Text(t)),
                    Some(Kind::Bool) => Cell::Bool(t != "0" && !t.is_empty()),
                    Some(_) => Cell::Text(t),
                    None if decimal => number(t),
                    None => Cell::Text(t),
                }
            }
            (Value::Date(y, mo, d, 0, 0, 0, 0), _) => Cell::Text(format!("{y:04}-{mo:02}-{d:02}")),
            (Value::Date(y, mo, d, h, mi, s, _), _) => Cell::Text(format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")),
            (Value::Time(neg, d, h, mi, s, _), _) => {
                Cell::Text(format!("{}{:02}:{mi:02}:{s:02}", if neg { "-" } else { "" }, d * 24 + h as u32))
            }
        }
    }

    /// An error as a message; a deadlock or a lock waited for too long is a
    /// conflict (see `orm::transaction`).
    fn err(e: mysql::Error) -> String {
        match &e {
            mysql::Error::MySqlError(s) => {
                if matches!(s.code, 1213 | 1205) {
                    crate::orm::note_conflict();
                }
                message(format!("MySQL {}: {}", s.code, s.message))
            }
            other => format!("MySQL: {other}"),
        }
    }

    /// The options of an address: `mysql://user:password@host:3306/base`.
    /// `?sslmode=require` (or `ssl-mode=REQUIRED`) asks for TLS without
    /// checking the certificate, `verify_ca` and `verify_identity` check it.
    fn options(url: &str) -> Result<Opts, String> {
        let url = match url.strip_prefix("mariadb://") {
            Some(rest) => format!("mysql://{rest}"),
            None => url.to_string(),
        };
        let (base, query) = url.split_once('?').unwrap_or((&url, ""));
        let mut ssl: Option<SslOpts> = None;
        let mut kept = Vec::new();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, "true"));
            match (k.to_ascii_lowercase().replace('-', "_").as_str(), v.to_ascii_lowercase().replace('-', "_").as_str()) {
                ("sslmode" | "ssl_mode", "disable" | "disabled" | "prefer" | "preferred" | "allow") => ssl = None,
                ("sslmode" | "ssl_mode", "require" | "required") | ("ssl" | "tls" | "require_ssl", "true" | "1") => {
                    ssl = Some(SslOpts::default().with_danger_accept_invalid_certs(true))
                }
                ("sslmode" | "ssl_mode", "verify_ca") => ssl = Some(SslOpts::default().with_danger_skip_domain_validation(true)),
                ("sslmode" | "ssl_mode", "verify_identity" | "verify_full") => ssl = Some(SslOpts::default()),
                ("ssl" | "tls" | "require_ssl", _) => ssl = None,
                ("sslmode" | "ssl_mode", other) => {
                    return Err(tr(
                        &format!("MySQL: unknown `sslmode={other}`: use disable, require, verify_ca or verify_identity"),
                        &format!("MySQL : `sslmode={other}` inconnu : utilisez disable, require, verify_ca ou verify_identity"),
                    ))
                }
                _ => kept.push(pair),
            }
        }
        let url = if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) };
        let opts = Opts::from_url(&url).map_err(|e| format!("MySQL: {e}"))?;
        // An UPDATE says how many rows it found, not how many it changed
        // (a row given the values it already has is still found).
        let mut b = OptsBuilder::from_opts(opts).additional_capabilities(CapabilityFlags::CLIENT_FOUND_ROWS).stmt_cache_size(64);
        if ssl.is_some() {
            b = b.ssl_opts(ssl);
        }
        Ok(b.into())
    }

    /// A connection left alone this long is checked before it is used again
    /// (servers close the ones that stay idle).
    const IDLE: Duration = Duration::from_secs(30);

    pub struct Mysql {
        conn: Conn,
        opts: Opts,
        used: Instant,
        /// Inside a transaction: the connection is the transaction, never replaced.
        in_transaction: bool,
        /// The last statement failed on the connection itself, not on what it asked.
        lost: bool,
    }

    impl Mysql {
        pub fn open(url: &str) -> Result<Mysql, String> {
            let opts = options(url)?;
            let conn = Conn::new(opts.clone()).map_err(err)?;
            Ok(Mysql { conn, opts, used: Instant::now(), in_transaction: false, lost: false })
        }

        /// The connection, opened again when it was lost, or when the server
        /// closed it while it was idle.
        fn conn(&mut self) -> Result<&mut Conn, String> {
            if !self.in_transaction && (self.lost || (self.used.elapsed() > IDLE && self.conn.ping().is_err())) {
                self.conn = Conn::new(self.opts.clone()).map_err(err)?;
                self.lost = false;
            }
            self.used = Instant::now();
            Ok(&mut self.conn)
        }

        /// The message of an error; an error of the connection is noted, for the next statement.
        fn failed(&mut self, e: mysql::Error) -> String {
            self.lost |= !matches!(e, mysql::Error::MySqlError(_));
            err(e)
        }

        /// Runs a statement: the names of its columns, its rows, how many rows it touched, the id it made.
        fn run(&mut self, text: &str, params: &[Cell], kinds: Option<&[Option<Kind>]>) -> Result<Answer, String> {
            let params = if params.is_empty() { Params::Empty } else { Params::Positional(params.iter().map(value).collect()) };
            let answer = Self::read_all(self.conn()?, text, params, kinds);
            answer.map_err(|e| self.failed(e))
        }

        fn read_all(conn: &mut Conn, text: &str, params: Params, kinds: Option<&[Option<Kind>]>) -> mysql::Result<Answer> {
            let mut result = conn.exec_iter(text, params)?;
            let columns = result.columns();
            let names: Vec<String> = columns.as_ref().iter().map(|c| c.name_str().into_owned()).collect();
            let decimal: Vec<bool> = columns
                .as_ref()
                .iter()
                .map(|c| matches!(c.column_type(), ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL))
                .collect();
            // Asked before the rows are read: the result forgets them afterwards.
            let (affected, last_id) = (result.affected_rows() as i64, result.last_insert_id().unwrap_or(0) as i64);
            let mut rows = Vec::new();
            for row in result.by_ref() {
                let row = row?;
                let cells = row
                    .unwrap()
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| read(v, kinds.and_then(|k| k.get(i).copied().flatten()), decimal.get(i).copied().unwrap_or(false)))
                    .collect();
                rows.push(cells);
            }
            Ok(Answer { names, rows, affected, last_id })
        }

        /// A statement without parameters nor rows (tables, transactions).
        fn plain(&mut self, text: &str) -> Result<(), String> {
            let done = self.conn()?.query_drop(text);
            done.map_err(|e| self.failed(e))
        }
    }

    struct Answer {
        names: Vec<String>,
        rows: Vec<Row>,
        affected: i64,
        last_id: i64,
    }

    fn kinds(m: &Model) -> Vec<Option<Kind>> {
        m.column_names().map(|c| m.kind_of(c)).collect()
    }

    impl Backend for Mysql {
        fn kind(&self) -> &'static str {
            "mysql"
        }

        fn lacking(&mut self, m: &Model) -> Result<Vec<String>, String> {
            let existing: Vec<String> = Mysql::run(
                self,
                "SELECT column_name FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ?",
                &[Cell::Text(m.table.clone())],
                None,
            )?
            .rows
            .iter()
            .map(|r| r[0].as_text())
            .collect();
            if existing.is_empty() {
                return Ok(Vec::new());
            }
            let rows = Mysql::run(self, &format!("SELECT 1 FROM `{}` LIMIT 1", m.table), &[], None)?.rows;
            Ok(if rows.is_empty() { Vec::new() } else { lacking_fields(m, &existing) })
        }

        fn migrate(&mut self, m: &Model) -> Result<(), String> {
            let table = [Cell::Text(m.table.clone())];
            // The columns the table has, and the type of each.
            let columns = self
                .run(
                    "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ?",
                    &table,
                    None,
                )?
                .rows;
            let existing: Vec<String> = columns.iter().map(|r| r[0].as_text()).collect();
            let d = Dialect::Mysql;
            let mut statements = if existing.is_empty() { vec![create_table(m, d)] } else { add_columns(m, &existing, d) };
            let made: Vec<String> = self
                .run(
                    "SELECT DISTINCT index_name FROM information_schema.statistics WHERE table_schema = DATABASE() AND table_name = ?",
                    &table,
                    None,
                )?
                .rows
                .iter()
                .map(|r| r[0].as_text())
                .collect();
            for (index, statement) in indexes(m, d) {
                if made.contains(&index) {
                    continue;
                }
                // A text column made before it was unique or indexed is a
                // LONGTEXT: it becomes a VARCHAR, which an index can cover.
                let group = group_indexes(m).into_iter().find(|(n, _, _)| *n == index).map(|(_, _, columns)| columns);
                let covered = m.fields.iter().filter(|f| match group {
                    Some(columns) => columns.contains(&f.name),
                    None => index_name(m, f, d) == index,
                });
                for f in covered.filter(|f| f.kind == Kind::Text) {
                    let is_text = columns.iter().any(|r| r[0].as_text() == f.name && r[1].as_text().to_lowercase().ends_with("text"));
                    let modify = format!("ALTER TABLE {} MODIFY {} {}", name(&m.table, d), name(&f.name, d), type_of(m, f, d));
                    if is_text && !statements.contains(&modify) {
                        statements.push(modify);
                    }
                }
                statements.push(statement);
            }
            for s in statements {
                self.plain(&s).map_err(|e| format!("{s}: {e}"))?;
            }
            Ok(())
        }

        fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
            let sql = select_sql(m, q, Dialect::Mysql);
            Ok(self.run(&sql.text, &sql.params, Some(&kinds(m)))?.rows)
        }

        fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
            let sql = aggregate_sql(m, q, func, column, Dialect::Mysql)?;
            // The SUM and the AVG of integers are DECIMAL, sent as text.
            let kind = match func {
                "avg" => Some(Kind::Float),
                "count" => Some(Kind::Int),
                _ => m.kind_of(column),
            };
            Ok(self
                .run(&sql.text, &sql.params, Some(&[kind]))?
                .rows
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next())
                .unwrap_or(Cell::Null))
        }

        fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
            // An id the row was given is the one to read it back by; MySQL tells the one it made.
            let given = cols.iter().position(|c| c == "id").filter(|_| m.key != Kind::Int).map(|i| cells[i].clone());
            let sql = insert_sql(m, cols, cells, Dialect::Mysql);
            let made = Mysql::run(self, &sql.text, &sql.params, None)?.last_id;
            let id = given.unwrap_or(Cell::Int(made));
            self.select(m, &Query::eq("id", id))?.into_iter().next().ok_or_else(|| "no row inserted".into())
        }

        fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
            let sql = update_sql(m, q, cols, cells, Dialect::Mysql);
            Ok(self.run(&sql.text, &sql.params, None)?.affected)
        }

        fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
            let sql = adjust_sql(m, q, cols, cells, adds, Dialect::Mysql);
            Ok(self.run(&sql.text, &sql.params, None)?.affected)
        }

        fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
            let sql = delete_sql(m, q, Dialect::Mysql);
            Ok(self.run(&sql.text, &sql.params, None)?.affected)
        }

        fn run(&mut self, text: &str, params: Vec<Cell>) -> Result<Ran, String> {
            let a = Mysql::run(self, text, &params, None)?;
            Ok(if a.names.is_empty() { Ran::Changed(a.affected) } else { Ran::Rows(a.names, a.rows) })
        }

        fn raw(&mut self, text: &str, params: Vec<Cell>) -> Result<(Vec<String>, Vec<Row>), String> {
            let a = self.run(text, &params, None)?;
            Ok((a.names, a.rows))
        }

        fn begin(&mut self, depth: usize) -> Result<(), String> {
            self.plain(&begin_sql(depth))?;
            self.in_transaction = true;
            Ok(())
        }

        fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
            if depth == 0 {
                self.in_transaction = false;
            }
            finish_sql(depth, commit).iter().try_for_each(|s| self.conn.query_drop(s)).map_err(|e| self.failed(e))
        }

        fn ping(&mut self) -> Result<(), String> {
            self.plain("SELECT 1")
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn addresses() {
            let o = options("mariadb://ada:secret@db.example.com:3307/app?sslmode=require").unwrap();
            assert_eq!(
                (o.get_ip_or_hostname().as_ref(), o.get_tcp_port(), o.get_user(), o.get_db_name()),
                ("db.example.com", 3307, Some("ada"), Some("app"))
            );
            assert!(o.get_ssl_opts().is_some_and(|s| s.accept_invalid_certs()));
            assert!(o.get_additional_capabilities().contains(CapabilityFlags::CLIENT_FOUND_ROWS));
            let o = options("mysql://root@localhost/app").unwrap();
            assert!(o.get_ssl_opts().is_none() && o.get_tcp_port() == 3306);
            let o = options("mysql://root@localhost/app?ssl-mode=VERIFY_IDENTITY&tcp_connect_timeout_ms=500").unwrap();
            assert!(o.get_ssl_opts().is_some_and(|s| !s.accept_invalid_certs() && !s.skip_domain_validation()));
            assert_eq!(o.get_tcp_connect_timeout(), Some(Duration::from_millis(500)));
            assert!(options("mysql://root@localhost/app?sslmode=maybe").unwrap_err().contains("verify_ca"));
        }

        #[test]
        fn values() {
            assert_eq!(read(Value::Int(1), Some(Kind::Bool), false), Cell::Bool(true));
            assert_eq!(read(Value::Bytes(b"15".to_vec()), Some(Kind::Int), true), Cell::Int(15));
            assert_eq!(read(Value::Bytes(b"4.0000".to_vec()), Some(Kind::Float), true), Cell::Float(4.0));
            assert_eq!(read(Value::Bytes(b"4.5".to_vec()), None, true), Cell::Float(4.5));
            assert_eq!(read(Value::Bytes(b"4.5".to_vec()), None, false), Cell::Text("4.5".into()));
            assert_eq!(read(Value::Date(2026, 10, 19, 0, 0, 0, 0), None, false), Cell::Text("2026-10-19".into()));
            assert_eq!(read(Value::Date(2026, 10, 19, 8, 30, 0, 0), None, false), Cell::Text("2026-10-19T08:30:00Z".into()));
        }
    }
}

#[cfg(feature = "mysql")]
pub use my::Mysql;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orm::query::{Cond, Filter, Op};

    fn model() -> Model {
        Model { table: "taches".into(), fields: vec![], has_many: vec![], timestamps: false, ..Default::default() }
    }

    #[test]
    fn rows_are_sorted_the_same_way_by_every_database() {
        let text = |name: &str, kind: Kind| Field {
            name: name.into(),
            kind,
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
        };
        let m = Model {
            table: "taches".into(),
            fields: vec![text("titre", Kind::Text), text("poids", Kind::Float), text("echeance", Kind::Date)],
            has_many: vec![],
            timestamps: false,
            ..Default::default()
        };
        let q = Query {
            order: vec![("titre".into(), false), ("poids".into(), true), ("echeance".into(), true), ("id".into(), false)],
            ..Query::default()
        };
        // PostgreSQL is told what the others do by themselves: an empty
        // field is the smallest value, texts are compared byte by byte.
        let s = select_sql(&m, &q, Dialect::Postgres);
        assert!(
            s.text.ends_with(
                " ORDER BY \"titre\" COLLATE \"C\" ASC NULLS FIRST, \"poids\" DESC NULLS LAST, \"echeance\" COLLATE \"C\" DESC NULLS LAST, \"id\" ASC NULLS FIRST"
            ),
            "{}",
            s.text
        );
        // Nuage DB compares texts byte by byte already.
        let s = select_sql(&m, &q, Dialect::Nuage);
        assert!(
            s.text.ends_with(
                " ORDER BY \"titre\" ASC NULLS FIRST, \"poids\" DESC NULLS LAST, \"echeance\" DESC NULLS LAST, \"id\" ASC NULLS FIRST"
            ),
            "{}",
            s.text
        );
        let s = select_sql(&m, &q, Dialect::Sqlite);
        assert!(s.text.ends_with(" ORDER BY \"titre\" ASC, \"poids\" DESC, \"echeance\" DESC, \"id\" ASC"), "{}", s.text);
        let s = select_sql(&m, &q, Dialect::Mysql);
        assert!(s.text.ends_with(" ORDER BY `titre` ASC, `poids` DESC, `echeance` DESC, `id` ASC"), "{}", s.text);
    }

    #[test]
    fn writes_parameters_per_dialect() {
        let q = Query { filters: vec![Filter::One(Cond::new("id", Op::Gt, Cell::Int(3)))], limit: Some(5), ..Query::default() };
        let s = select_sql(&model(), &q, Dialect::Postgres);
        assert_eq!(s.text, "SELECT \"id\" FROM \"taches\" WHERE \"id\" > $1 ORDER BY \"id\" LIMIT 5");
        let s = select_sql(&model(), &q, Dialect::Sqlite);
        assert_eq!(s.text, "SELECT \"id\" FROM \"taches\" WHERE \"id\" > ? ORDER BY \"id\" LIMIT 5");
        let s = select_sql(&model(), &q, Dialect::Mysql);
        assert_eq!(s.text, "SELECT `id` FROM `taches` WHERE `id` > ? ORDER BY `id` LIMIT 5");
        let s = delete_sql(&model(), &q, Dialect::Sqlite);
        assert!(s.text.starts_with("DELETE FROM \"taches\" WHERE \"id\" IN (SELECT"), "{}", s.text);
        // MySQL reads the table it deletes from through a table made from it.
        let s = delete_sql(&model(), &q, Dialect::Mysql);
        assert_eq!(
            s.text,
            "DELETE FROM `taches` WHERE `id` IN (SELECT `id` FROM (SELECT `id` FROM `taches` WHERE `id` > ? ORDER BY `id` LIMIT 5) AS sub)"
        );
        let skip = Query { offset: Some(2), ..Query::default() };
        assert!(select_sql(&model(), &skip, Dialect::Mysql).text.ends_with("LIMIT 18446744073709551615 OFFSET 2"));
        assert_eq!(insert_sql(&model(), &[], vec![], Dialect::Mysql).text, "INSERT INTO `taches` () VALUES ()");
    }

    #[test]
    fn tables_per_dialect() {
        let field = |name: &str, kind, unique, max| Field {
            name: name.into(),
            kind,
            required: false,
            unique,
            index: false,
            default: None,
            min: None,
            max,
            email: false,
            one_of: Vec::new(),
            refers: None,
            ..Default::default()
        };
        let m = Model {
            table: "gens".into(),
            fields: vec![
                field("nom", Kind::Text, true, Some(80.0)),
                field("bio", Kind::Text, false, None),
                field("actif", Kind::Bool, false, None),
            ],
            has_many: vec![],
            timestamps: true,
            ..Default::default()
        };
        assert_eq!(
            create_table(&m, Dialect::Mysql),
            "CREATE TABLE IF NOT EXISTS `gens` (`id` BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, `nom` VARCHAR(80), `bio` LONGTEXT, \
             `actif` BOOLEAN, `created_at` VARCHAR(40), `updated_at` VARCHAR(40)) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        );
        assert_eq!(
            create_table(&m, Dialect::Postgres),
            "CREATE TABLE IF NOT EXISTS \"gens\" (\"id\" BIGSERIAL PRIMARY KEY, \"nom\" TEXT, \"bio\" TEXT, \"actif\" BOOLEAN, \
             \"created_at\" TEXT, \"updated_at\" TEXT)"
        );
        assert_eq!(
            indexes(&m, Dialect::Sqlite),
            vec![(
                "gens_nom_unique".to_string(),
                "CREATE UNIQUE INDEX IF NOT EXISTS \"gens_nom_unique\" ON \"gens\" (\"nom\")".to_string()
            )]
        );
        assert_eq!(indexes(&m, Dialect::Mysql)[0].1, "CREATE UNIQUE INDEX `gens_nom_unique` ON `gens` (`nom`)");
        // A name MySQL would refuse is shortened, and stays the same from one start to the next.
        let long = Model { table: "t".repeat(40), fields: vec![field(&"c".repeat(40), Kind::Int, true, None)], ..m.clone() };
        let n = index_name(&long, &long.fields[0], Dialect::Mysql);
        assert!(n.len() <= 64 && n == index_name(&long, &long.fields[0], Dialect::Mysql), "{n}");
        assert_eq!(index_name(&long, &long.fields[0], Dialect::Postgres).len(), 88);
    }
}
