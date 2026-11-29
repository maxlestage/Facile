//! `:matches` on the databases that cannot tell whole words themselves.
//!
//! `where(q :title :matches "rust orm")` keeps the rows whose text holds
//! every word, as whole words, whatever the case: "An ORM for Rust!" and
//! not "rusty". The words are the runs of letters and digits, the same for
//! every database ([`super::query::words`]).
//!
//! `memory://` and Redis run their conditions here, on the rows: they tell
//! whole words. The others (SQL, MongoDB) have no way that is the same
//! everywhere: they are asked for the rows whose text *contains* each word
//! (which every matching row does), and the whole words are told here,
//! from those rows. A `:matches` inside `where_not` or `where_any` is not
//! sent at all: the rows of the other conditions are read, and sorted out
//! here. What comes after the conditions (`offset`, `limit`, the
//! aggregates, the rows a write changes) is then done on the rows kept.

use super::memory::Table;
use super::model::Model;
use super::query::{keeps_all, Cond, Filter, Op, Query};
use super::{Backend, Cell, Row};

/// The rows of a query that has a `:matches`, from a database that was
/// asked for a little more.
pub fn select(db: &mut dyn Backend, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
    let (wider, told) = wider(q);
    let mut rows = db.select(m, &wider)?;
    let at = |column: &str| m.position(column);
    rows.retain(|row| keeps_all(&told, &|column| at(column).and_then(|i| row.get(i)).cloned().unwrap_or(Cell::Null)));
    let skip = q.offset.unwrap_or(0) as usize;
    let take = q.limit.map_or(usize::MAX, |l| l as usize);
    Ok(rows.into_iter().skip(skip).take(take).collect())
}

/// What the database is asked for a query that has a `:matches` (every
/// row that may be kept, in the order of the query), and the conditions
/// that are then told from its rows.
pub fn wider(q: &Query) -> (Query, Vec<Filter>) {
    // The conditions the database runs whole, and those told from its rows.
    let (asked, told): (Vec<Filter>, Vec<Filter>) = q.filters.iter().cloned().partition(|f| !f.has_matches());
    let mut wider = Query { filters: asked, order: q.order.clone(), ..Query::default() };
    // A `:matches` alone is sent: the database keeps the rows that contain the words.
    wider.filters.extend(told.iter().filter(|f| matches!(f, Filter::One(_))).cloned());
    (wider, told)
}

/// `count`, `sum`, `avg`, `min` or `max` over those rows.
pub fn aggregate(db: &mut dyn Backend, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
    let rows = select(db, m, q)?;
    if func == "count" {
        return Ok(Cell::Int(rows.len() as i64));
    }
    // Worked out as `memory://` does it, on a table of those rows.
    let mut table = Table::of(m);
    for (n, row) in rows.into_iter().enumerate() {
        // Kept by its own id when it is a number (the aggregate may be asked of it).
        let id = match row.first() {
            Some(Cell::Int(id)) => *id,
            _ => n as i64 + 1,
        };
        table.put(id, m.column_names().zip(row));
    }
    Ok(table.aggregate(&Query::default(), func, column))
}

/// The query of those rows by their ids, for a write: in pieces a database takes.
pub fn by_ids(db: &mut dyn Backend, m: &Model, q: &Query) -> Result<Vec<Query>, String> {
    let ids: Vec<Cell> = select(db, m, q)?.into_iter().filter_map(|r| r.into_iter().next()).collect();
    Ok(ids
        .chunks(super::MANY)
        .map(|some| Query { filters: vec![Filter::One(Cond::among("id", Op::In, some.to_vec()))], ..Query::default() })
        .collect())
}
