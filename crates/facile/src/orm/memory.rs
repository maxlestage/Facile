//! `memory://`: tables in memory, shared by every worker of the server.
//! `memory://app.facile` keeps them in a file as well (see [`super::file`]).
//!
//! The tables and the way a query is run on their rows are also what the
//! backends that cannot run a query themselves use (Redis, and MongoDB for
//! what it does not translate): a [`Table`] is filled with their rows.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::file::{self, Journal};
use super::model::Model;
use super::query::{keeps, order_cells, Query};
use super::{Backend, Cell, Row};

/// A table: its rows by id, each with its cells in the order of `columns`
/// (a row's cell is found at a position, without hashing the column's name;
/// a row made before a column was added is shorter: that cell is null).
#[derive(Clone)]
pub struct Table {
    pub(super) columns: Vec<String>,
    pub(super) next_id: i64,
    pub(super) rows: BTreeMap<i64, Vec<Cell>>,
    /// For a model whose `id` is a text or a UUID: the column that holds it.
    /// The rows are still kept by a number of their own, which nothing shows.
    pub(super) key: Option<usize>,
}

/// Where a column of a model is in the rows of its table.
#[derive(Clone, Copy)]
enum Slot {
    /// `id`, the key of the row.
    Id,
    At(usize),
    /// A column the table has never had: null.
    Missing,
}

/// The cell of a row at a slot.
#[inline]
fn cell(id: i64, r: &[Cell], slot: Slot) -> Cell {
    match slot {
        Slot::Id => Cell::Int(id),
        Slot::At(i) => r.get(i).cloned().unwrap_or(Cell::Null),
        Slot::Missing => Cell::Null,
    }
}

fn row_of(slots: &[Slot], id: i64, r: &[Cell]) -> Row {
    slots.iter().map(|s| cell(id, r, *s)).collect()
}

impl Default for Table {
    /// No column, no row; the first row will have the id 1.
    fn default() -> Table {
        Table { columns: Vec::new(), next_id: 1, rows: BTreeMap::new(), key: None }
    }
}

impl Table {
    pub fn new() -> Table {
        Table::default()
    }

    /// A table with the columns of a model.
    pub fn of(m: &Model) -> Table {
        let mut t = Table::new();
        t.add_columns(m);
        t
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Adds the columns of the model the table lacks; whether it added some.
    pub fn add_columns(&mut self, m: &Model) -> bool {
        let before = self.columns.len();
        // An integer id is the number the row is kept by; another kind of id is a column.
        let own_id = if m.key == super::model::Kind::Int { 1 } else { 0 };
        for c in m.column_names().skip(own_id) {
            if c == "id" {
                self.position_or_add(c);
                continue;
            }
            if !self.columns.iter().any(|x| x == c) {
                self.columns.push(c.to_string());
            }
        }
        self.columns.len() != before
    }

    fn slot(&self, column: &str) -> Slot {
        if column == "id" {
            return self.key.map_or(Slot::Id, Slot::At);
        }
        self.columns.iter().position(|c| c == column).map_or(Slot::Missing, Slot::At)
    }

    /// The position of a column, added to the table when it has none of that name.
    pub(super) fn position_or_add(&mut self, column: &str) -> usize {
        match self.columns.iter().position(|c| c == column) {
            Some(i) => i,
            None => {
                self.columns.push(column.to_string());
                if column == "id" {
                    self.key = Some(self.columns.len() - 1);
                }
                self.columns.len() - 1
            }
        }
    }

    /// The slots of the columns of a model, in its order.
    fn slots(&self, m: &Model) -> Vec<Slot> {
        m.column_names().map(|c| self.slot(c)).collect()
    }

    /// The cells of a row that are not empty, with the names of their columns.
    pub fn named(&self, id: i64) -> impl Iterator<Item = (&str, &Cell)> {
        let row = self.rows.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        self.columns.iter().map(String::as_str).zip(row.iter()).filter(|(_, c)| !matches!(c, Cell::Null))
    }

    /// Puts a row in the table, whatever was there (rows read from a file or another database).
    pub fn put<'a>(&mut self, id: i64, cells: impl IntoIterator<Item = (&'a str, Cell)>) {
        let mut row = vec![Cell::Null; self.columns.len()];
        for (name, c) in cells {
            // An integer id is the number the row is kept by, not a cell of it.
            if name == "id" && !matches!(c, Cell::Text(_)) {
                continue;
            }
            let i = self.position_or_add(name);
            if row.len() <= i {
                row.resize(i + 1, Cell::Null);
            }
            row[i] = c;
        }
        self.rows.insert(id, row);
        self.next_id = self.next_id.max(id + 1);
    }

    /// The ids of the rows of the query, in its order, after its offset and limit.
    pub fn ids(&self, q: &Query) -> Vec<i64> {
        let mut ids: Vec<i64> = match q.only_ids() {
            // A row asked for by its id is found without reading the others.
            Some(mut ids) => {
                ids.sort_unstable();
                ids.dedup();
                ids.retain(|id| self.rows.contains_key(id));
                ids
            }
            None => self
                .rows
                .iter()
                .filter(|(id, r)| {
                    let get = |c: &str| cell(**id, r, self.slot(c));
                    keeps(q, &get)
                })
                .map(|(id, _)| *id)
                .collect(),
        };
        if !q.order.is_empty() || self.key.is_some() {
            let mut order: Vec<(Slot, bool)> = q.order.iter().map(|(c, desc)| (self.slot(c), *desc)).collect();
            // Without an order, by their id: the text, not the number they are kept by.
            if let (true, Some(k)) = (order.is_empty(), self.key) {
                order.push((Slot::At(k), false));
            }
            // The row is only looked up for a column other than `id`.
            let get = |id: i64, s: Slot| match s {
                Slot::Id => Cell::Int(id),
                _ => cell(id, &self.rows[&id], s),
            };
            ids.sort_by(|a, b| {
                for (s, desc) in &order {
                    let o = order_cells(&get(*a, *s), &get(*b, *s));
                    let o = if *desc { o.reverse() } else { o };
                    if o != std::cmp::Ordering::Equal {
                        return o;
                    }
                }
                a.cmp(b)
            });
        }
        let skip = q.offset.unwrap_or(0) as usize;
        let take = q.limit.map(|l| l as usize).unwrap_or(usize::MAX);
        ids.into_iter().skip(skip).take(take).collect()
    }

    pub fn select(&self, m: &Model, q: &Query) -> Vec<Row> {
        let slots = self.slots(m);
        self.ids(q).into_iter().map(|id| row_of(&slots, id, &self.rows[&id])).collect()
    }

    /// The row of an id, as the model reads it.
    pub fn row(&self, m: &Model, id: i64) -> Option<Row> {
        self.rows.get(&id).map(|r| row_of(&self.slots(m), id, r))
    }

    pub fn aggregate(&self, q: &Query, func: &str, column: &str) -> Cell {
        let ids = self.ids(q);
        if func == "count" {
            return Cell::Int(ids.len() as i64);
        }
        let slot = self.slot(column);
        let vals: Vec<Cell> = ids.iter().map(|id| cell(*id, &self.rows[id], slot)).filter(|c| !matches!(c, Cell::Null)).collect();
        if vals.is_empty() {
            return Cell::Null;
        }
        let num = |c: &Cell| match c {
            Cell::Int(n) => *n as f64,
            Cell::Float(f) => *f,
            _ => 0.0,
        };
        let all_int = vals.iter().all(|c| matches!(c, Cell::Int(_)));
        match func {
            "sum" if all_int => Cell::Int(vals.iter().map(|c| if let Cell::Int(n) = c { *n } else { 0 }).sum()),
            "sum" => Cell::Float(vals.iter().map(num).sum()),
            "avg" => Cell::Float(vals.iter().map(num).sum::<f64>() / vals.len() as f64),
            "min" => vals.iter().cloned().min_by(order_cells).unwrap_or(Cell::Null),
            "max" => vals.iter().cloned().max_by(order_cells).unwrap_or(Cell::Null),
            _ => Cell::Null,
        }
    }

    /// Adds a row with the next id of the table.
    pub fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> (i64, Row) {
        let id = self.next_id;
        (id, self.insert_as(id, m, cols, cells))
    }

    /// Adds a row whose id was made elsewhere (by Redis, say).
    pub fn insert_as(&mut self, id: i64, m: &Model, cols: &[String], cells: Vec<Cell>) -> Row {
        self.next_id = self.next_id.max(id + 1);
        let at: Vec<usize> = cols.iter().map(|c| self.position_or_add(c)).collect();
        let mut r = vec![Cell::Null; self.columns.len()];
        for (i, v) in at.into_iter().zip(cells) {
            r[i] = v;
        }
        let row = row_of(&self.slots(m), id, &r);
        self.rows.insert(id, r);
        row
    }

    /// Changes the rows of the query; their ids.
    pub fn update(&mut self, q: &Query, cols: &[String], cells: &[Cell]) -> Vec<i64> {
        self.adjust(q, cols, cells, &[])
    }

    /// Changes the rows of the query, adding numbers to some of their columns; their ids.
    pub fn adjust(&mut self, q: &Query, cols: &[String], cells: &[Cell], adds: &[(String, Cell)]) -> Vec<i64> {
        let ids = self.ids(q);
        let at: Vec<usize> = cols.iter().map(|c| self.position_or_add(c)).collect();
        let added: Vec<usize> = adds.iter().map(|(c, _)| self.position_or_add(c)).collect();
        let width = self.columns.len();
        for id in &ids {
            if let Some(r) = self.rows.get_mut(id) {
                if r.len() < width {
                    r.resize(width, Cell::Null);
                }
                for (i, v) in at.iter().zip(cells.iter()) {
                    if !added.contains(i) {
                        r[*i] = v.clone();
                    }
                }
                for (i, (_, by)) in added.iter().zip(adds) {
                    r[*i] = super::added(&r[*i], by);
                }
            }
        }
        ids
    }

    /// Removes the rows of the query; their ids.
    pub fn delete(&mut self, q: &Query) -> Vec<i64> {
        let ids = self.ids(q);
        for id in &ids {
            self.rows.remove(id);
        }
        ids
    }
}

// ----- the tables of `memory://` ----------------------------------------

pub type Tables = HashMap<String, Table>;

/// The tables of one address, and the file that keeps them when it names one.
#[derive(Default)]
pub struct Store {
    tables: Tables,
    journal: Option<Journal>,
    /// The key-value store (see [`crate::kv`]): in memory only, emptied when the server stops.
    kv: crate::kv::Mem,
}

type Shared = Arc<Mutex<Store>>;

/// The stores by address: `""` for `memory://`, the path of the file otherwise.
fn stores() -> MutexGuard<'static, HashMap<String, Shared>> {
    static STORES: OnceLock<Mutex<HashMap<String, Shared>>> = OnceLock::new();
    STORES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The store of an address, read from its file the first time.
fn shared(path: Option<&Path>) -> Result<Shared, String> {
    let key = path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut all = stores();
    if let Some(s) = all.get(&key) {
        return Ok(s.clone());
    }
    let store = match path {
        None => Store::default(),
        Some(p) => {
            let (tables, journal) = file::open(p)?;
            Store { tables, journal: Some(journal), kv: Default::default() }
        }
    };
    let s = Arc::new(Mutex::new(store));
    all.insert(key, s.clone());
    Ok(s)
}

/// Forgets the tables read from a file, as when the server stops: the next
/// `open` reads the file again (for tests).
pub fn close(path: &Path) {
    stores().remove(&*path.to_string_lossy());
}

/// Forgets the tables of `memory://`: the next `open` starts from nothing.
/// For the tests of applications (`facile test`), which each start so.
pub fn forget() {
    stores().remove("");
}

fn missing(m: &Model) -> String {
    facile_core::util::tr(
        &format!("the table `{}` does not exist: add its model to `models(app, [...])`", m.table),
        &format!("la table `{}` n'existe pas : ajoutez son modèle à `models(app, [...])`", m.table),
    )
}

/// What a transaction changed, to change it back. Only that: the other
/// workers write in the same tables meanwhile.
enum Undo {
    /// A row, before and after a write: none before it was added, none after it was deleted.
    Row { table: String, id: i64, before: Option<Vec<Cell>>, after: Option<Vec<Cell>> },
    /// How many columns a table had.
    Columns { table: String, before: usize },
}

impl Undo {
    fn run(self, tables: &mut Tables) {
        match self {
            Undo::Row { table, id, before, after } => {
                let Some(t) = tables.get_mut(&table) else { return };
                match (before, after) {
                    (None, _) => {
                        t.rows.remove(&id);
                        // The id serves again, unless others were given after it.
                        if t.next_id == id + 1 {
                            t.next_id = id;
                        }
                    }
                    (Some(before), None) => {
                        t.rows.entry(id).or_insert(before);
                    }
                    (Some(before), Some(after)) => {
                        let Some(row) = t.rows.get_mut(&id) else { return };
                        for (i, wrote) in after.into_iter().enumerate() {
                            // What another worker wrote there since stays.
                            if row.get(i) == Some(&wrote) {
                                row[i] = before.get(i).cloned().unwrap_or(Cell::Null);
                            }
                        }
                    }
                }
            }
            Undo::Columns { table, before } => {
                let Some(t) = tables.get_mut(&table) else { return };
                if t.rows.values().any(|r| r.iter().skip(before).any(|c| !matches!(c, Cell::Null))) {
                    return;
                }
                t.columns.truncate(before);
                t.key = t.key.filter(|k| *k < before);
                t.rows.values_mut().for_each(|r| r.truncate(before));
            }
        }
    }
}

/// One worker's hold on the tables of `memory://`.
pub struct Memory {
    store: Shared,
    /// Inside `db.transaction(...)`: how to undo what it wrote, the last write at the end.
    undo: Vec<Undo>,
    /// What the open transaction wrote, for the file: written when it is kept.
    pending: Vec<String>,
    /// Where `pending` and `undo` were when each level started.
    marks: Vec<(usize, usize)>,
    /// A level was undone: the file is written again from the tables.
    undone: bool,
}

impl Memory {
    /// `memory://` (no path), or `memory://file`.
    pub fn open(path: Option<&Path>) -> Result<Memory, String> {
        Ok(Memory { store: shared(path)?, undo: Vec::new(), pending: Vec::new(), marks: Vec::new(), undone: false })
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `write` on a table; `ids` gives the rows it is about to change.
    /// Inside a transaction, what it changes is noted, to be undone.
    fn write<R>(
        &mut self,
        m: &Model,
        ids: impl FnOnce(&Table) -> Vec<i64>,
        write: impl FnOnce(&mut Table) -> R,
        lines: impl FnOnce(&Table, &R) -> Vec<String>,
    ) -> Result<R, String> {
        let open = !self.marks.is_empty();
        let mut s = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let t = s.tables.get_mut(&m.table).ok_or_else(|| missing(m))?;
        let columns = t.columns.len();
        let before: Vec<(i64, Option<Vec<Cell>>)> = match open {
            true => ids(t).into_iter().map(|id| (id, t.rows.get(&id).cloned())).collect(),
            false => Vec::new(),
        };
        let out = write(t);
        if open {
            let table = || m.table.clone();
            if t.columns.len() != columns {
                self.undo.push(Undo::Columns { table: table(), before: columns });
            }
            let rows = before.into_iter().map(|(id, before)| Undo::Row { table: table(), id, before, after: t.rows.get(&id).cloned() });
            self.undo.extend(rows);
        }
        if s.journal.is_some() {
            let lines = lines(&s.tables[&m.table], &out);
            if !lines.is_empty() {
                log(&mut s, &mut self.pending, open, lines)?;
            }
        }
        Ok(out)
    }
}

/// Writes lines to the file of the store, or keeps them for the end of the transaction.
fn log(s: &mut Store, pending: &mut Vec<String>, in_transaction: bool, lines: Vec<String>) -> Result<(), String> {
    if in_transaction {
        pending.extend(lines);
        return Ok(());
    }
    let Store { tables, journal, .. } = s;
    match journal {
        Some(j) => j.append(&lines, tables),
        None => Ok(()),
    }
}

impl Backend for Memory {
    fn kind(&self) -> &'static str {
        "memory"
    }

    fn migrate(&mut self, m: &Model) -> Result<(), String> {
        self.lock().tables.entry(m.table.clone()).or_default();
        self.write(
            m,
            |_| Vec::new(),
            |t| t.add_columns(m),
            |t, changed| if *changed { vec![file::table_line(&m.table, t)] } else { Vec::new() },
        )?;
        Ok(())
    }

    fn lacking(&mut self, m: &Model) -> Result<Vec<String>, String> {
        let s = self.lock();
        // Without a file, the tables start empty with the server: nothing was there before.
        match s.tables.get(&m.table).filter(|t| s.journal.is_some() && !t.is_empty()) {
            Some(t) => Ok(m.fields.iter().filter(|f| !t.columns.contains(&f.name)).map(|f| f.name.clone()).collect()),
            None => Ok(Vec::new()),
        }
    }

    fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
        let s = self.lock();
        Ok(s.tables.get(&m.table).ok_or_else(|| missing(m))?.select(m, q))
    }

    fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
        let s = self.lock();
        Ok(s.tables.get(&m.table).ok_or_else(|| missing(m))?.aggregate(q, func, column))
    }

    fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
        self.write(m, |t| vec![t.next_id], |t| t.insert(m, cols, cells), |t, (id, _)| vec![file::put_line(&m.table, t, *id)])
            .map(|(_, row)| row)
    }

    fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
        self.adjust(m, q, cols, cells, &[])
    }

    fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
        // Under the lock of the tables from the read to the write: no other worker comes between.
        self.write(
            m,
            |t| t.ids(q),
            |t| t.adjust(q, cols, &cells, adds),
            |t, ids| ids.iter().map(|id| file::put_line(&m.table, t, *id)).collect(),
        )
        .map(|ids| ids.len() as i64)
    }

    fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
        let line = |_: &Table, ids: &Vec<i64>| if ids.is_empty() { Vec::new() } else { vec![file::del_line(&m.table, ids)] };
        self.write(m, |t| t.ids(q), |t| t.delete(q), line).map(|ids| ids.len() as i64)
    }

    fn begin(&mut self, _depth: usize) -> Result<(), String> {
        self.marks.push((self.pending.len(), self.undo.len()));
        Ok(())
    }

    fn finish(&mut self, _depth: usize, commit: bool) -> Result<(), String> {
        let Some((pending, undo)) = self.marks.pop() else { return Ok(()) };
        let mut s = self.store.lock().unwrap_or_else(|e| e.into_inner());
        if !commit {
            // The last write first.
            self.undo.drain(undo..).rev().for_each(|u| u.run(&mut s.tables));
            self.pending.truncate(pending);
            self.undone = true;
        }
        if !self.marks.is_empty() {
            return Ok(());
        }
        // The outermost level: what was written goes to the file now.
        self.undo.clear();
        let lines = std::mem::take(&mut self.pending);
        let undone = std::mem::take(&mut self.undone);
        let Store { tables, journal, .. } = &mut *s;
        match journal {
            // (Other workers may have written lines from what is undone: the
            // file is written again from the tables.)
            Some(j) if undone => j.compact(tables),
            Some(j) if !lines.is_empty() => j.append(&lines, tables),
            _ => Ok(()),
        }
    }

    fn matches_words(&self) -> bool {
        true
    }

    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        Some(self)
    }
}

/// The key-value store of `memory://`: each call under the lock of the
/// tables, so the workers see it whole.
impl crate::kv::Native for Memory {
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        self.lock().kv.get(key)
    }

    fn set(&mut self, key: &str, value: &str, how: &crate::kv::Set) -> Result<bool, String> {
        self.lock().kv.set(key, value, how)
    }

    fn delete(&mut self, key: &str) -> Result<bool, String> {
        self.lock().kv.delete(key)
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        self.lock().kv.incr(key, by, ttl_ms)
    }

    fn expire(&mut self, key: &str, ttl_ms: Option<u64>) -> Result<bool, String> {
        self.lock().kv.expire(key, ttl_ms)
    }

    fn ttl(&mut self, key: &str) -> Result<Option<u64>, String> {
        self.lock().kv.ttl(key)
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        self.lock().kv.keys(prefix)
    }

    fn clear(&mut self) -> Result<i64, String> {
        self.lock().kv.clear()
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{Field, Kind};
    use super::super::query::{Cond, Filter, Op};
    use super::*;

    pub fn model(table: &str, fields: &[(&str, Kind)]) -> Model {
        let field = |(name, kind): &(&str, Kind)| Field {
            name: name.to_string(),
            kind: *kind,
            required: false,
            unique: false,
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
            table: table.into(),
            fields: fields.iter().map(field).collect(),
            has_many: Vec::new(),
            timestamps: false,
            ..Default::default()
        }
    }

    #[test]
    fn rows_made_before_a_column_was_added() {
        let mut db = Memory::open(None).unwrap();
        let v1 = model("zz_memory_columns", &[("a", Kind::Int)]);
        db.migrate(&v1).unwrap();
        assert_eq!(db.insert(&v1, &["a".into()], vec![Cell::Int(1)]).unwrap(), vec![Cell::Int(1), Cell::Int(1)]);
        let v2 = model("zz_memory_columns", &[("a", Kind::Int), ("b", Kind::Text)]);
        db.migrate(&v2).unwrap();
        let all = Query::default();
        assert_eq!(db.select(&v2, &all).unwrap(), vec![vec![Cell::Int(1), Cell::Int(1), Cell::Null]]);
        // Columns given in another order, one of them twice: the last one counts.
        let cols: Vec<String> = ["b", "a", "b"].map(String::from).into();
        let row = db.insert(&v2, &cols, vec![Cell::Text("y".into()), Cell::Int(2), Cell::Text("z".into())]).unwrap();
        assert_eq!(row, vec![Cell::Int(2), Cell::Int(2), Cell::Text("z".into())]);
        // A column the table does not have yet, and a row widened by an update.
        let one = Query::eq("a", Cell::Int(1));
        assert_eq!(db.update(&v2, &one, &["b".into(), "c".into()], vec![Cell::Text("x".into()), Cell::Int(9)]).unwrap(), 1);
        let v3 = model("zz_memory_columns", &[("c", Kind::Int), ("b", Kind::Text)]);
        let by_b = Query { order: vec![("b".into(), true)], ..Query::default() };
        assert_eq!(
            db.select(&v3, &by_b).unwrap(),
            vec![vec![Cell::Int(2), Cell::Null, Cell::Text("z".into())], vec![Cell::Int(1), Cell::Int(9), Cell::Text("x".into())]]
        );
        assert_eq!(db.aggregate(&v3, &all, "sum", "c").unwrap(), Cell::Int(9));
        assert_eq!(db.aggregate(&v3, &all, "max", "id").unwrap(), Cell::Int(2));
        assert_eq!(db.aggregate(&v3, &all, "max", "nothing").unwrap(), Cell::Null);
        assert_eq!(db.delete(&v3, &one).unwrap(), 1);
        assert_eq!(db.select(&v1, &all).unwrap(), vec![vec![Cell::Int(2), Cell::Int(2)]]);
    }

    /// A transaction undone takes back its own writes, and nothing else.
    #[test]
    fn what_another_worker_writes_is_kept() {
        let (mut one, mut two) = (Memory::open(None).unwrap(), Memory::open(None).unwrap());
        let m = model("zz_memory_undone", &[("a", Kind::Int), ("b", Kind::Int)]);
        one.migrate(&m).unwrap();
        let cols: Vec<String> = ["a", "b"].map(String::from).into();
        let row = |a: i64, b: i64| vec![Cell::Int(a), Cell::Int(b)];
        let by = |a: i64| Query::eq("a", Cell::Int(a));
        let set = |db: &mut Memory, a: i64, column: &str, to: i64| db.update(&m, &by(a), &[column.into()], vec![Cell::Int(to)]).unwrap();
        let rows = |db: &mut Memory| -> Vec<Vec<i64>> {
            let of = |r: Row| r.iter().map(|c| if let Cell::Int(n) = c { *n } else { -1 }).collect();
            db.select(&m, &Query::default()).unwrap().into_iter().map(of).collect()
        };
        for a in 1..=4 {
            one.insert(&m, &cols, row(a, 0)).unwrap();
        }
        one.begin(0).unwrap();
        one.insert(&m, &cols, row(5, 0)).unwrap();
        two.insert(&m, &cols, row(6, 0)).unwrap();
        set(&mut one, 1, "b", 10);
        set(&mut two, 1, "a", 100);
        set(&mut two, 2, "b", 20);
        one.delete(&m, &by(3)).unwrap();
        // A level inside, undone alone.
        one.begin(1).unwrap();
        set(&mut one, 4, "b", 40);
        set(&mut one, 4, "b", 41);
        one.finish(1, false).unwrap();
        assert_eq!(rows(&mut two), [[1, 100, 10], [2, 2, 20], [4, 4, 0], [5, 5, 0], [6, 6, 0]]);
        // A level inside, kept, then undone with the one around it.
        one.begin(1).unwrap();
        set(&mut one, 4, "b", 42);
        one.finish(1, true).unwrap();
        one.finish(0, false).unwrap();
        assert_eq!(rows(&mut one), [[1, 100, 0], [2, 2, 20], [3, 3, 0], [4, 4, 0], [6, 6, 0]]);
        // The ids given are given again when nobody took one after them.
        one.begin(0).unwrap();
        one.insert(&m, &cols, row(7, 0)).unwrap();
        one.insert(&m, &cols, row(8, 0)).unwrap();
        one.finish(0, false).unwrap();
        assert_eq!(one.insert(&m, &cols, row(9, 0)).unwrap()[0], Cell::Int(7));
    }

    #[test]
    fn rows_asked_for_by_id() {
        let m = model("zz_memory_ids", &[("a", Kind::Int)]);
        let mut t = Table::of(&m);
        for n in 1..=5 {
            t.insert(&m, &["a".into()], vec![Cell::Int(n * 10)]);
        }
        let ids = |q: &Query| t.select(&m, q).into_iter().map(|r| r[0].clone()).collect::<Vec<_>>();
        assert_eq!(ids(&Query::eq("id", Cell::Int(3))), vec![Cell::Int(3)]);
        assert_eq!(ids(&Query::eq("id", Cell::Int(9))), vec![]);
        let among = |v: &[i64]| Filter::One(Cond::among("id", Op::In, v.iter().map(|n| Cell::Int(*n)).collect()));
        let q = Query { filters: vec![among(&[4, 2, 4, 8])], ..Query::default() };
        assert_eq!(ids(&q), vec![Cell::Int(2), Cell::Int(4)]);
        let q = Query { filters: vec![among(&[1, 2, 3])], order: vec![("a".into(), true)], limit: Some(2), ..Query::default() };
        assert_eq!(ids(&q), vec![Cell::Int(3), Cell::Int(2)]);
    }
}
