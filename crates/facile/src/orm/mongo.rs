//! MongoDB: `mongodb://host/base` (`mongodb+srv://...` for Atlas). The
//! driver is only compiled with the feature `mongodb`; what a query becomes
//! for MongoDB (this half of the file) is always compiled, and tested
//! without a server.
//!
//! | Facile | MongoDB |
//! |---|---|
//! | a model | a collection of its name |
//! | a row | a document; its `id` is `_id` |
//! | an empty field | the field is not in the document |
//! | `unique`, `index` | an index named like the ones of the SQL databases |
//! | the next id | a counter in the collection `facile_counters` |
//! | a `:json` field | the value itself (a document, an array...) |
//!
//! Filters, sorting, `limit` and `offset` run in MongoDB, with the meaning
//! they have in SQL: a field that is empty is neither equal to a value nor
//! different from it, so `where_not(q :age ">" 18)` does not keep the rows
//! without an age.

use serde_json::{json, Map, Value as Json};

use super::file::cell_json;
use super::model::{Kind, Model};
use super::query::{like_regex, like_tokens, Cond, Filter, Op, Query, Tok};
use super::Cell;

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

/// The name of a column in a document.
fn path(column: &str) -> &str {
    if column == "id" {
        "_id"
    } else {
        column
    }
}

/// A filter no document passes.
fn never() -> Json {
    json!({"_id": {"$exists": false}})
}

/// A filter every document passes.
fn always() -> Json {
    json!({})
}

fn one(key: &str, value: Json) -> Json {
    let mut m = Map::new();
    m.insert(key.to_string(), value);
    Json::Object(m)
}

/// A text search (`contains`, `like`...) or its opposite, on a column of this kind.
fn matches(m: &Model, c: &Cond, pattern: &[Tok], ignore_case: bool, want: bool) -> Result<Json, String> {
    let f = path(&c.column);
    let regex = like_regex(pattern);
    // `s`: a `%` also covers the ends of lines.
    let options = if ignore_case { "si" } else { "s" };
    Ok(match m.kind_of(&c.column) {
        Some(Kind::Text | Kind::Date | Kind::DateTime) => {
            let re = json!({"$regex": regex, "$options": options});
            if want {
                one(f, re)
            } else {
                // A text that does not fit: not a field that is empty.
                one(f, json!({"$type": "string", "$not": re}))
            }
        }
        Some(Kind::Json) => {
            return Err(tr(
                &format!("MongoDB keeps `{}` as a document, not as a text: it cannot be searched with {:?}", c.column, c.op),
                &format!("MongoDB garde `{}` comme un document, pas comme un texte : on ne peut pas y chercher avec {:?}", c.column, c.op),
            ))
        }
        // A number, a boolean: compared as it is written.
        _ => {
            let fits = json!({"$regexMatch": {"input": {"$toString": format!("${f}")}, "regex": regex, "options": options}});
            if want {
                json!({"$expr": fits})
            } else {
                json!({"$expr": {"$and": [{"$ne": [{"$ifNull": [format!("${f}"), null]}, null]}, {"$not": [fits]}]}})
            }
        }
    })
}

/// A condition as a MongoDB filter; with `want` false, the filter of the
/// rows for which it is false (which is not all the others: see above).
fn cond(m: &Model, c: &Cond, want: bool) -> Result<Json, String> {
    let f = path(&c.column);
    let v = || cell_json(&c.value);
    let list = || -> Vec<Json> { c.values.iter().map(cell_json).collect() };
    // "Different from" alone would also keep the documents without the field.
    let differs = |v: Json| one(f, json!({"$nin": [null, v]}));
    let not_among = |mut vals: Vec<Json>| {
        vals.insert(0, Json::Null);
        one(f, json!({"$nin": vals}))
    };
    let compare = |op: &str| one(f, one(op, v()));
    Ok(match (c.op, want) {
        (Op::IsNull, true) | (Op::NotNull, false) => {
            if f == "_id" {
                never()
            } else {
                one(f, Json::Null)
            }
        }
        (Op::IsNull, false) | (Op::NotNull, true) => one(f, json!({"$ne": null})),
        (Op::Eq, true) | (Op::Ne, false) => compare("$eq"),
        (Op::Eq, false) | (Op::Ne, true) => differs(v()),
        (Op::Lt, true) | (Op::Ge, false) => compare("$lt"),
        (Op::Le, true) | (Op::Gt, false) => compare("$lte"),
        (Op::Gt, true) | (Op::Le, false) => compare("$gt"),
        (Op::Ge, true) | (Op::Lt, false) => compare("$gte"),
        (Op::In, true) | (Op::NotIn, false) => {
            if c.values.is_empty() {
                never()
            } else {
                one(f, json!({"$in": list()}))
            }
        }
        (Op::In, false) | (Op::NotIn, true) => {
            if c.values.is_empty() {
                always()
            } else {
                not_among(list())
            }
        }
        (Op::Between, want) => {
            let (lo, hi) = (c.values.first().map(cell_json).unwrap_or(Json::Null), c.values.get(1).map(cell_json).unwrap_or(Json::Null));
            if want {
                one(f, json!({"$gte": lo, "$lte": hi}))
            } else {
                json!({"$or": [one(f, json!({"$lt": lo})), one(f, json!({"$gt": hi}))]})
            }
        }
        (Op::Contains | Op::StartsWith | Op::EndsWith, want) => {
            let mut pattern: Vec<Tok> = c.value.as_text().chars().map(Tok::Lit).collect();
            if c.op != Op::StartsWith {
                pattern.insert(0, Tok::Many);
            }
            if c.op != Op::EndsWith {
                pattern.push(Tok::Many);
            }
            matches(m, c, &pattern, true, want)?
        }
        (Op::Like, want) => matches(m, c, &c.pattern, false, want)?,
        (Op::ILike, want) => matches(m, c, &like_tokens(&c.value.as_text()), true, want)?,
        // What every document that matches meets: its text holds each word
        // (the whole words are told from the rows, see `orm::words`, which
        // only sends this condition where it must hold).
        (Op::Matches, true) => {
            if c.words.is_empty() {
                return Ok(never());
            }
            let mut all = vec![one(f, json!({"$ne": null}))];
            for w in c.words.iter().filter(|w| w.is_ascii()) {
                let mut pattern: Vec<Tok> = w.chars().map(Tok::Lit).collect();
                pattern.insert(0, Tok::Many);
                pattern.push(Tok::Many);
                all.push(matches(m, c, &pattern, true, true)?);
            }
            json!({"$and": all})
        }
        (Op::Matches, false) => always(),
    })
}

fn group(m: &Model, fs: &[Filter], want: bool, all: bool) -> Result<Json, String> {
    // All of them, or the opposite of one of them: `$and`. (De Morgan.)
    let and = all == want;
    if fs.is_empty() {
        return Ok(if and { always() } else { never() });
    }
    let parts = fs.iter().map(|f| translate(m, f, want)).collect::<Result<Vec<_>, _>>()?;
    Ok(one(if and { "$and" } else { "$or" }, Json::Array(parts)))
}

fn translate(m: &Model, f: &Filter, want: bool) -> Result<Json, String> {
    match f {
        Filter::One(c) => cond(m, c, want),
        Filter::Not(inner) => translate(m, inner, !want),
        Filter::All(fs) => group(m, fs, want, true),
        Filter::Any(fs) => group(m, fs, want, false),
    }
}

/// The filter of a query: `{}` for all the rows.
pub fn filter(m: &Model, q: &Query) -> Result<Json, String> {
    Ok(match q.filters.as_slice() {
        [] => always(),
        [f] => translate(m, f, true)?,
        fs => group(m, fs, true, true)?,
    })
}

/// The order of a query: by id when it gives none, and by id among equals.
pub fn sort(q: &Query) -> Json {
    let mut o = Map::new();
    for (column, desc) in &q.order {
        o.entry(path(column).to_string()).or_insert(json!(if *desc { -1 } else { 1 }));
    }
    o.entry("_id".to_string()).or_insert(json!(1));
    Json::Object(o)
}

/// The fields MongoDB sends: the ones of the model; with `pick`, only
/// those, the id, and what `include` needs to find the related rows.
pub fn projection(m: &Model, q: &Query) -> Json {
    let mut o = Map::new();
    o.insert("_id".into(), json!(1));
    for c in m.column_names().skip(1) {
        let needed = q.pick.is_empty()
            || q.pick.iter().any(|p| p == c)
            || m.field(c).is_some_and(|f| f.refers.as_ref().is_some_and(|(_, relation)| q.includes.contains(relation)));
        if needed {
            o.insert(c.to_string(), json!(1));
        }
    }
    Json::Object(o)
}

/// The steps that compute `sum`, `avg`, `min` or `max` of a column: one
/// document `{value: ...}`, or none when no row has a value.
pub fn pipeline(m: &Model, q: &Query, func: &str, column: &str) -> Result<Vec<Json>, String> {
    let f = path(column);
    let mut steps = vec![json!({"$match": filter(m, q)?})];
    // A limit or an offset applies to the rows, not to the result.
    if q.limit.is_some() || q.offset.is_some() {
        steps.push(json!({"$sort": sort(q)}));
        if let Some(o) = q.offset {
            steps.push(json!({"$skip": o}));
        }
        if let Some(l) = q.limit {
            steps.push(json!({"$limit": l}));
        }
    }
    steps.push(json!({"$match": one(f, json!({"$ne": null}))}));
    steps.push(json!({"$group": {"_id": null, "value": one(&format!("${func}"), json!(format!("${f}")))}}));
    Ok(steps)
}

/// A cell as it is written in a document: a `:json` field is the value itself.
fn stored(c: &Cell, kind: Option<Kind>) -> Json {
    match (c, kind) {
        (Cell::Text(t), Some(Kind::Json)) => serde_json::from_str(t).unwrap_or_else(|_| Json::String(t.clone())),
        (c, _) => cell_json(c),
    }
}

/// The document of a new row: its id, and its fields that are not empty.
pub fn document(m: &Model, id: i64, cols: &[String], cells: &[Cell]) -> Json {
    keyed_document(m, json!(id), cols, cells)
}

/// The document of a new row whose id is given: a number MongoDB's counter
/// made, or the text (or UUID) of a model that has such ids.
pub fn keyed_document(m: &Model, id: Json, cols: &[String], cells: &[Cell]) -> Json {
    let mut o = Map::new();
    o.insert("_id".into(), id);
    for (c, v) in cols.iter().zip(cells) {
        if c != "id" && !matches!(v, Cell::Null) {
            o.insert(c.clone(), stored(v, m.kind_of(c)));
        }
    }
    Json::Object(o)
}

/// What changes rows: the fields given a value are set, the ones emptied are removed.
pub fn changes(m: &Model, cols: &[String], cells: &[Cell]) -> Json {
    adjustments(m, cols, cells, &[])
}

/// [`changes`], with numbers added to fields by MongoDB itself (`$inc`: a
/// field the document lacks counts as 0).
pub fn adjustments(m: &Model, cols: &[String], cells: &[Cell], adds: &[(String, Cell)]) -> Json {
    let (mut set, mut unset) = (Map::new(), Map::new());
    for (c, v) in cols.iter().zip(cells) {
        if adds.iter().any(|(a, _)| a == c) {
            continue;
        }
        match v {
            Cell::Null => unset.insert(c.clone(), json!("")),
            v => set.insert(c.clone(), stored(v, m.kind_of(c))),
        };
    }
    let mut o = Map::new();
    if !set.is_empty() {
        o.insert("$set".into(), Json::Object(set));
    }
    if !unset.is_empty() {
        o.insert("$unset".into(), Json::Object(unset));
    }
    if !adds.is_empty() {
        o.insert("$inc".into(), Json::Object(adds.iter().map(|(c, by)| (c.clone(), cell_json(by))).collect()));
    }
    Json::Object(o)
}

// ----- the driver -------------------------------------------------------

#[cfg(feature = "mongodb")]
mod driver {
    use mongodb::bson::{doc, Bson, Document};
    use mongodb::options::{IndexOptions, ReturnDocument};
    use mongodb::sync::{Client, ClientSession, Collection, Database};
    use mongodb::IndexModel;

    use super::*;
    use crate::orm::{Backend, Row};

    const COUNTERS: &str = "facile_counters";

    /// JSON as BSON, plainly: nothing in it is read as a special type.
    fn bson(j: &Json) -> Bson {
        match j {
            Json::Null => Bson::Null,
            Json::Bool(b) => Bson::Boolean(*b),
            Json::Number(n) => match n.as_i64() {
                Some(i) => Bson::Int64(i),
                None => Bson::Double(n.as_f64().unwrap_or(0.0)),
            },
            Json::String(s) => Bson::String(s.clone()),
            Json::Array(a) => Bson::Array(a.iter().map(bson).collect()),
            Json::Object(o) => Bson::Document(o.iter().map(|(k, v)| (k.clone(), bson(v))).collect()),
        }
    }

    fn document_of(j: &Json) -> Document {
        match bson(j) {
            Bson::Document(d) => d,
            _ => Document::new(),
        }
    }

    fn json_of(b: &Bson) -> Json {
        match b {
            Bson::Null => Json::Null,
            Bson::Boolean(x) => json!(x),
            Bson::Int32(n) => json!(n),
            Bson::Int64(n) => json!(n),
            Bson::Double(f) => json!(f),
            Bson::String(s) => json!(s),
            Bson::Array(a) => Json::Array(a.iter().map(json_of).collect()),
            Bson::Document(d) => Json::Object(d.iter().map(|(k, v)| (k.clone(), json_of(v))).collect()),
            other => other.clone().into_relaxed_extjson(),
        }
    }

    /// A value of a document as the cell of a column of this kind.
    fn cell_of(b: &Bson, kind: Kind) -> Cell {
        let c = match (b, kind) {
            (Bson::Null, _) => Cell::Null,
            (b, Kind::Json) => Cell::Text(json_of(b).to_string()),
            (Bson::Boolean(x), _) => Cell::Bool(*x),
            (Bson::Int32(n), _) => Cell::Int(*n as i64),
            (Bson::Int64(n), _) => Cell::Int(*n),
            (Bson::Double(f), _) => Cell::Float(*f),
            (Bson::String(s), _) => Cell::Text(s.clone()),
            (other, _) => Cell::Text(json_of(other).to_string()),
        };
        c.coerce(kind).unwrap_or(Cell::Null)
    }

    fn row_of(m: &Model, d: &Document) -> Row {
        m.column_names().map(|c| d.get(path(c)).map_or(Cell::Null, |b| cell_of(b, m.kind_of(c).unwrap_or(Kind::Text)))).collect()
    }

    /// An error as a message: a unique value taken is said plainly, and a
    /// transaction MongoDB asks to run again is a conflict (see `orm::transaction`).
    fn err(e: mongodb::error::Error) -> String {
        if e.contains_label("TransientTransactionError") || e.contains_label("UnknownTransactionCommitResult") {
            crate::orm::note_conflict();
        }
        let text = e.to_string();
        if text.contains("E11000") {
            return tr(
                &format!("a value that must be unique is already taken ({text})"),
                &format!("une valeur qui doit être unique est déjà prise ({text})"),
            );
        }
        format!("MongoDB: {text}")
    }

    /// How to undo a write, for the transactions MongoDB cannot undo itself.
    enum Undo {
        /// A row was added: removed.
        Remove(String, Bson),
        /// Rows were changed or removed: put back as they were.
        Restore(String, Vec<Document>),
    }

    pub struct Mongo {
        client: Client,
        db: Database,
        /// Whether the server has transactions (a replica set, or a sharded cluster).
        transactions: bool,
        session: Option<ClientSession>,
        /// How many transactions are open.
        depth: usize,
        /// How to undo what the open transactions wrote, oldest first.
        undo: Vec<Undo>,
        /// Where `undo` was when each transaction started.
        marks: Vec<usize>,
    }

    impl Mongo {
        pub fn open(url: &str) -> Result<Mongo, String> {
            let mut options = mongodb::options::ClientOptions::parse(url).run().map_err(err)?;
            // A server that does not answer is said within seconds, not half a minute.
            if options.server_selection_timeout.is_none() {
                options.server_selection_timeout = Some(std::time::Duration::from_secs(10));
            }
            if options.app_name.is_none() {
                options.app_name = Some("facile".into());
            }
            let client = Client::with_options(options).map_err(err)?;
            // The base named in the address, `facile` when it names none.
            let db = client.default_database().unwrap_or_else(|| client.database("facile"));
            let hello = db.run_command(doc! {"hello": 1}).run().map_err(err)?;
            let transactions = hello.contains_key("setName") || hello.get_str("msg") == Ok("isdbgrid");
            Ok(Mongo { client, db, transactions, session: None, depth: 0, undo: Vec::new(), marks: Vec::new() })
        }

        fn collection(&self, table: &str) -> Collection<Document> {
            self.db.collection::<Document>(table)
        }

        /// The documents of a filter, in an order, with what the query skips and keeps.
        fn find(
            &mut self,
            table: &str,
            filter: Document,
            q: Option<&Query>,
            projection: Option<Document>,
        ) -> Result<Vec<Document>, String> {
            let coll = self.collection(table);
            let mut find = coll.find(filter);
            if let Some(q) = q {
                find = find.sort(document_of(&sort(q)));
                if let Some(o) = q.offset {
                    find = find.skip(o as u64);
                }
                if let Some(l) = q.limit {
                    // MongoDB reads a limit of 0 as none.
                    if l == 0 {
                        return Ok(Vec::new());
                    }
                    find = find.limit(l);
                }
            }
            if let Some(p) = projection {
                find = find.projection(p);
            }
            match &mut self.session {
                Some(s) => {
                    let mut cursor = find.session(&mut *s).run().map_err(err)?;
                    let docs: Result<Vec<Document>, _> = cursor.iter(s).collect();
                    docs.map_err(err)
                }
                None => find.run().map_err(err)?.collect::<Result<Vec<Document>, _>>().map_err(err),
            }
        }

        /// The filter of the rows a write touches: the query's, or their ids when it has a limit or an offset.
        fn target(&mut self, m: &Model, q: &Query) -> Result<Document, String> {
            let filter = document_of(&filter(m, q)?);
            if q.limit.is_none() && q.offset.is_none() {
                return Ok(filter);
            }
            let ids: Vec<Bson> =
                self.find(&m.table, filter, Some(q), Some(doc! {"_id": 1}))?.iter().filter_map(|d| d.get("_id").cloned()).collect();
            Ok(doc! {"_id": {"$in": ids}})
        }

        /// Before a write inside a transaction: the rows as they are, to put them back.
        fn remember(&mut self, table: &str, filter: &Document) -> Result<(), String> {
            if self.depth > 0 {
                let before = self.find(table, filter.clone(), None, None)?;
                if !before.is_empty() {
                    self.undo.push(Undo::Restore(table.to_string(), before));
                }
            }
            Ok(())
        }

        fn delete_ids(&mut self, table: &str, filter: Document) -> Result<i64, String> {
            let coll = self.collection(table);
            let action = coll.delete_many(filter);
            let done = match &mut self.session {
                Some(s) => action.session(s).run(),
                None => action.run(),
            };
            done.map(|r| r.deleted_count as i64).map_err(err)
        }

        fn put_back(&mut self, table: &str, d: Document) -> Result<(), String> {
            let coll = self.collection(table);
            let id = d.get("_id").cloned().unwrap_or(Bson::Null);
            let action = coll.replace_one(doc! {"_id": id}, d).upsert(true);
            let done = match &mut self.session {
                Some(s) => action.session(s).run(),
                None => action.run(),
            };
            done.map(|_| ()).map_err(err)
        }

        /// Undoes what was written since `mark`, the last write first.
        fn undo_to(&mut self, mark: usize) -> Result<(), String> {
            while self.undo.len() > mark {
                match self.undo.pop() {
                    Some(Undo::Remove(table, id)) => {
                        self.delete_ids(&table, doc! {"_id": id})?;
                    }
                    Some(Undo::Restore(table, docs)) => {
                        for d in docs {
                            self.put_back(&table, d)?;
                        }
                    }
                    None => {}
                }
            }
            Ok(())
        }
    }

    impl Backend for Mongo {
        fn kind(&self) -> &'static str {
            "mongodb"
        }

        fn migrate(&mut self, m: &Model) -> Result<(), String> {
            let coll = self.collection(&m.table);
            for f in m.fields.iter().filter(|f| f.unique || f.index) {
                let name = format!("{}_{}_{}", m.table, f.name, if f.unique { "unique" } else { "index" });
                let mut options = IndexOptions::default();
                options.name = Some(name);
                if f.unique {
                    options.unique = Some(true);
                    // Only among the rows that have the field: several may be empty.
                    options.partial_filter_expression = Some(doc! {f.name.clone(): {"$exists": true}});
                }
                let index = IndexModel::builder().keys(doc! {f.name.clone(): 1}).options(options).build();
                coll.create_index(index).run().map_err(err)?;
            }
            // The groups of fields indexed, or unique, together.
            let groups = m.uniques.iter().map(|g| (g, true)).chain(m.indexes.iter().map(|g| (g, false)));
            for (group, unique) in groups {
                let mut keys = Document::new();
                let mut present = Document::new();
                for c in group {
                    keys.insert(c.clone(), 1);
                    present.insert(c.clone(), doc! {"$exists": true});
                }
                let mut options = IndexOptions::default();
                options.name = Some(format!("{}_{}_{}", m.table, group.join("_"), if unique { "unique" } else { "index" }));
                if unique {
                    options.unique = Some(true);
                    // Only among the rows that have every field of the group.
                    options.partial_filter_expression = Some(present);
                }
                coll.create_index(IndexModel::builder().keys(keys).options(options).build()).run().map_err(err)?;
            }
            Ok(())
        }

        fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
            let filter = document_of(&filter(m, q)?);
            let docs = self.find(&m.table, filter, Some(q), Some(document_of(&projection(m, q))))?;
            Ok(docs.iter().map(|d| row_of(m, d)).collect())
        }

        fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
            let coll = self.collection(&m.table);
            if func == "count" {
                if q.limit == Some(0) {
                    return Ok(Cell::Int(0));
                }
                let mut count = coll.count_documents(document_of(&filter(m, q)?));
                if let Some(o) = q.offset {
                    count = count.skip(o as u64);
                }
                if let Some(l) = q.limit {
                    count = count.limit(l as u64);
                }
                let n = match &mut self.session {
                    Some(s) => count.session(s).run(),
                    None => count.run(),
                };
                return n.map(|n| Cell::Int(n as i64)).map_err(err);
            }
            if q.limit == Some(0) {
                return Ok(Cell::Null);
            }
            let steps: Vec<Document> = pipeline(m, q, func, column)?.iter().map(document_of).collect();
            let action = coll.aggregate(steps);
            let first = match &mut self.session {
                Some(s) => {
                    let mut cursor = action.session(&mut *s).run().map_err(err)?;
                    cursor.next(s).transpose().map_err(err)?
                }
                None => action.run().map_err(err)?.next().transpose().map_err(err)?,
            };
            let kind = if func == "avg" { Kind::Float } else { m.kind_of(column).unwrap_or(Kind::Text) };
            Ok(first.and_then(|d| d.get("value").map(|b| cell_of(b, kind))).unwrap_or(Cell::Null))
        }

        fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
            let id = match cols.iter().position(|c| c == "id").filter(|_| m.key != Kind::Int) {
                // An id the row was given (a text, a UUID) is its `_id`.
                Some(i) => cell_json(&cells[i]),
                // The next id of the table: a counter, raised and read at once (outside any transaction: ids are never given twice).
                None => {
                    let counter = self
                        .db
                        .collection::<Document>(COUNTERS)
                        .find_one_and_update(doc! {"_id": m.table.clone()}, doc! {"$inc": {"seq": 1_i64}})
                        .upsert(true)
                        .return_document(ReturnDocument::After)
                        .run()
                        .map_err(err)?;
                    json!(counter.and_then(|d| d.get("seq").and_then(Bson::as_i64)).ok_or("MongoDB: the counter of ids gave no number")?)
                }
            };
            let d = document_of(&keyed_document(m, id, cols, &cells));
            let id = d.get("_id").cloned().unwrap_or(Bson::Null);
            let row = row_of(m, &d);
            let coll = self.collection(&m.table);
            let action = coll.insert_one(d);
            let done = match &mut self.session {
                Some(s) => action.session(s).run(),
                None => action.run(),
            };
            done.map_err(err)?;
            if self.depth > 0 {
                self.undo.push(Undo::Remove(m.table.clone(), id));
            }
            Ok(row)
        }

        fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
            self.adjust(m, q, cols, cells, &[])
        }

        fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
            let filter = self.target(m, q)?;
            self.remember(&m.table, &filter)?;
            let coll = self.collection(&m.table);
            let action = coll.update_many(filter, document_of(&adjustments(m, cols, &cells, adds)));
            let done = match &mut self.session {
                Some(s) => action.session(s).run(),
                None => action.run(),
            };
            done.map(|r| r.matched_count as i64).map_err(err)
        }

        fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
            let filter = self.target(m, q)?;
            self.remember(&m.table, &filter)?;
            self.delete_ids(&m.table, filter)
        }

        fn begin(&mut self, depth: usize) -> Result<(), String> {
            if depth == 0 {
                self.undo.clear();
                self.marks.clear();
                if self.transactions {
                    let mut s = self.client.start_session().run().map_err(err)?;
                    s.start_transaction().run().map_err(err)?;
                    self.session = Some(s);
                }
            }
            // A standalone server has no transactions, and none has savepoints:
            // what is written is noted, to be undone write by write.
            self.marks.push(self.undo.len());
            self.depth = depth + 1;
            Ok(())
        }

        fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
            let mark = self.marks.pop().unwrap_or(0);
            if depth > 0 {
                let undone = if commit { Ok(()) } else { self.undo_to(mark) };
                self.depth = depth;
                return undone;
            }
            let done = match (self.session.take(), commit) {
                (Some(mut s), true) => s.commit_transaction().run().map_err(err),
                (Some(mut s), false) => s.abort_transaction().run().map_err(err),
                (None, true) => Ok(()),
                (None, false) => self.undo_to(0),
            };
            self.depth = 0;
            self.undo.clear();
            done
        }

        fn documents(&self) -> bool {
            true
        }

        fn ping(&mut self) -> Result<(), String> {
            self.db.run_command(doc! {"ping": 1}).run().map(|_| ()).map_err(err)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn json_and_bson() {
            let j = json!({"a": 1, "b": 1.5, "c": [true, null, "x"], "d": {"$oid": "not an id"}});
            let b = bson(&j);
            assert_eq!(
                b,
                Bson::Document(doc! {"a": 1_i64, "b": 1.5, "c": [true, Bson::Null, "x"], "d": {"$oid": "not an id"}}),
                "nothing is read as a special type"
            );
            assert_eq!(json_of(&b), j);
            assert_eq!(cell_of(&Bson::Int32(3), Kind::Float), Cell::Float(3.0));
            assert_eq!(cell_of(&Bson::String("x".into()), Kind::Json), Cell::Text("\"x\"".into()));
            assert_eq!(cell_of(&bson(&json!(["a", 1])), Kind::Json), Cell::Text("[\"a\",1]".into()));
        }
    }
}

#[cfg(feature = "mongodb")]
pub use driver::Mongo;

#[cfg(test)]
mod tests {
    use super::super::model::Field;
    use super::*;

    fn model() -> Model {
        let field = |name: &str, kind, refers: Option<(&str, &str)>| Field {
            name: name.into(),
            kind,
            required: false,
            unique: false,
            index: false,
            default: None,
            min: None,
            max: None,
            email: false,
            one_of: Vec::new(),
            refers: refers.map(|(t, r)| (t.to_string(), r.to_string())),
            ..Default::default()
        };
        Model {
            table: "taches".into(),
            fields: vec![
                field("titre", Kind::Text, None),
                field("priorite", Kind::Int, None),
                field("fait", Kind::Bool, None),
                field("etiquettes", Kind::Json, None),
                field("projet_id", Kind::Int, Some(("projets", "projet"))),
            ],
            has_many: vec![],
            timestamps: true,
            ..Default::default()
        }
    }

    fn one_cond(column: &str, op: Op, value: Cell) -> Query {
        Query { filters: vec![Filter::One(Cond::new(column, op, value))], ..Query::default() }
    }

    fn among(column: &str, op: Op, values: &[i64]) -> Query {
        Query { filters: vec![Filter::One(Cond::among(column, op, values.iter().map(|n| Cell::Int(*n)).collect()))], ..Query::default() }
    }

    fn not(q: Query) -> Query {
        Query { filters: q.filters.into_iter().map(|f| Filter::Not(Box::new(f))).collect(), ..Query::default() }
    }

    fn f(q: &Query) -> Json {
        filter(&model(), q).unwrap()
    }

    #[test]
    fn comparisons() {
        assert_eq!(f(&Query::default()), json!({}));
        assert_eq!(f(&one_cond("fait", Op::Eq, Cell::Bool(false))), json!({"fait": {"$eq": false}}));
        // The id of a row is `_id` in its document.
        assert_eq!(f(&one_cond("id", Op::Eq, Cell::Int(3))), json!({"_id": {"$eq": 3}}));
        assert_eq!(f(&one_cond("priorite", Op::Ge, Cell::Int(3))), json!({"priorite": {"$gte": 3}}));
        assert_eq!(f(&one_cond("priorite", Op::Lt, Cell::Int(3))), json!({"priorite": {"$lt": 3}}));
        // Different from 3: not the rows without a priority.
        assert_eq!(f(&one_cond("priorite", Op::Ne, Cell::Int(3))), json!({"priorite": {"$nin": [null, 3]}}));
        assert_eq!(f(&among("priorite", Op::In, &[2, 4])), json!({"priorite": {"$in": [2, 4]}}));
        assert_eq!(f(&among("priorite", Op::NotIn, &[2, 4])), json!({"priorite": {"$nin": [null, 2, 4]}}));
        assert_eq!(f(&among("priorite", Op::Between, &[2, 4])), json!({"priorite": {"$gte": 2, "$lte": 4}}));
        // An empty field is a field the document does not have.
        assert_eq!(f(&one_cond("priorite", Op::IsNull, Cell::Null)), json!({"priorite": null}));
        assert_eq!(f(&one_cond("priorite", Op::NotNull, Cell::Null)), json!({"priorite": {"$ne": null}}));
        // No row among none; every row outside none.
        assert_eq!(f(&among("priorite", Op::In, &[])), json!({"_id": {"$exists": false}}));
        assert_eq!(f(&among("priorite", Op::NotIn, &[])), json!({}));
    }

    #[test]
    fn texts() {
        assert_eq!(
            f(&one_cond("titre", Op::Contains, Cell::Text("la.it".into()))),
            json!({"titre": {"$regex": "^.*la\\.it.*$", "$options": "si"}})
        );
        assert_eq!(
            f(&one_cond("titre", Op::StartsWith, Cell::Text("do".into()))),
            json!({"titre": {"$regex": "^do.*$", "$options": "si"}})
        );
        assert_eq!(f(&one_cond("titre", Op::EndsWith, Cell::Text("%".into()))), json!({"titre": {"$regex": "^.*%$", "$options": "si"}}));
        assert_eq!(
            f(&one_cond("titre", Op::Like, Cell::Text("S_r\\%%".into()))),
            json!({"titre": {"$regex": "^S.r%.*$", "$options": "s"}})
        );
        assert_eq!(f(&one_cond("titre", Op::ILike, Cell::Text("S%".into()))), json!({"titre": {"$regex": "^S.*$", "$options": "si"}}));
        // A number is searched as it is written.
        assert_eq!(
            f(&one_cond("priorite", Op::Contains, Cell::Text("1".into()))),
            json!({"$expr": {"$regexMatch": {"input": {"$toString": "$priorite"}, "regex": "^.*1.*$", "options": "si"}}})
        );
        let e = filter(&model(), &one_cond("etiquettes", Op::Contains, Cell::Text("x".into()))).unwrap_err();
        assert!(e.contains("etiquettes"), "{e}");
    }

    #[test]
    fn opposites() {
        // The rows whose priority is not above 3: the ones at 3 or below, not the ones without a priority.
        assert_eq!(f(&not(one_cond("priorite", Op::Gt, Cell::Int(3)))), json!({"priorite": {"$lte": 3}}));
        assert_eq!(f(&not(one_cond("priorite", Op::Eq, Cell::Int(3)))), json!({"priorite": {"$nin": [null, 3]}}));
        assert_eq!(f(&not(one_cond("priorite", Op::Ne, Cell::Int(3)))), json!({"priorite": {"$eq": 3}}));
        assert_eq!(f(&not(one_cond("priorite", Op::IsNull, Cell::Null))), json!({"priorite": {"$ne": null}}));
        assert_eq!(f(&not(among("priorite", Op::In, &[1]))), json!({"priorite": {"$nin": [null, 1]}}));
        assert_eq!(f(&not(among("priorite", Op::Between, &[2, 4]))), json!({"$or": [{"priorite": {"$lt": 2}}, {"priorite": {"$gt": 4}}]}));
        assert_eq!(
            f(&not(one_cond("titre", Op::Like, Cell::Text("a%".into())))),
            json!({"titre": {"$type": "string", "$not": {"$regex": "^a.*$", "$options": "s"}}})
        );
        // Not (a or b) is (not a) and (not b); twice not is the condition itself.
        let a = Filter::One(Cond::new("fait", Op::Eq, Cell::Bool(true)));
        let b = Filter::One(Cond::new("priorite", Op::Gt, Cell::Int(3)));
        let neither = Query { filters: vec![Filter::Not(Box::new(Filter::Any(vec![a.clone(), b.clone()])))], ..Query::default() };
        assert_eq!(f(&neither), json!({"$and": [{"fait": {"$nin": [null, true]}}, {"priorite": {"$lte": 3}}]}));
        let twice = Query { filters: vec![Filter::Not(Box::new(Filter::Not(Box::new(a.clone()))))], ..Query::default() };
        assert_eq!(f(&twice), json!({"fait": {"$eq": true}}));
        let not_both = Query { filters: vec![Filter::Not(Box::new(Filter::All(vec![a, b])))], ..Query::default() };
        assert_eq!(f(&not_both), json!({"$or": [{"fait": {"$nin": [null, true]}}, {"priorite": {"$lte": 3}}]}));
    }

    #[test]
    fn groups() {
        let a = Filter::One(Cond::new("fait", Op::Eq, Cell::Bool(true)));
        let b = Filter::One(Cond::new("priorite", Op::Gt, Cell::Int(3)));
        let c = Filter::One(Cond::new("titre", Op::Eq, Cell::Text("x".into())));
        let q = Query { filters: vec![a.clone(), Filter::Any(vec![b.clone(), Filter::All(vec![a, c])])], ..Query::default() };
        assert_eq!(
            f(&q),
            json!({"$and": [
                {"fait": {"$eq": true}},
                {"$or": [{"priorite": {"$gt": 3}}, {"$and": [{"fait": {"$eq": true}}, {"titre": {"$eq": "x"}}]}]}
            ]})
        );
        let none = Query { filters: vec![Filter::Any(vec![])], ..Query::default() };
        assert_eq!(f(&none), json!({"_id": {"$exists": false}}));
    }

    #[test]
    fn order_and_fields() {
        assert_eq!(sort(&Query::default()).to_string(), r#"{"_id":1}"#);
        let q = Query { order: vec![("priorite".into(), true), ("titre".into(), false)], ..Query::default() };
        // In the order asked, then by id among equals.
        assert_eq!(sort(&q).to_string(), r#"{"priorite":-1,"titre":1,"_id":1}"#);
        let by_id = Query { order: vec![("id".into(), true)], ..Query::default() };
        assert_eq!(sort(&by_id).to_string(), r#"{"_id":-1}"#);

        let m = model();
        assert_eq!(
            projection(&m, &Query::default()).to_string(),
            r#"{"_id":1,"titre":1,"priorite":1,"fait":1,"etiquettes":1,"projet_id":1,"created_at":1,"updated_at":1}"#
        );
        let picked = Query { pick: vec!["titre".into()], ..Query::default() };
        assert_eq!(projection(&m, &picked).to_string(), r#"{"_id":1,"titre":1}"#);
        // `include(:projet)` needs the field that says which project.
        let with = Query { pick: vec!["titre".into()], includes: vec!["projet".into()], ..Query::default() };
        assert_eq!(projection(&m, &with).to_string(), r#"{"_id":1,"titre":1,"projet_id":1}"#);

        // A field kept under another column name is asked by that name.
        let mut renamed = model();
        renamed.fields[0].column = Some("intitule".into());
        renamed.store();
        let stored = renamed.stored.clone().unwrap();
        let q = picked.renamed(&renamed);
        assert_eq!(projection(&stored, &q).to_string(), r#"{"_id":1,"intitule":1}"#);
    }

    #[test]
    fn aggregates() {
        let m = model();
        let q = one_cond("fait", Op::Eq, Cell::Bool(false));
        assert_eq!(
            Json::Array(pipeline(&m, &q, "sum", "priorite").unwrap()),
            json!([
                {"$match": {"fait": {"$eq": false}}},
                {"$match": {"priorite": {"$ne": null}}},
                {"$group": {"_id": null, "value": {"$sum": "$priorite"}}}
            ])
        );
        // A limit applies to the rows, before they are summed.
        let q = Query { limit: Some(2), offset: Some(1), ..Query::default() };
        assert_eq!(
            Json::Array(pipeline(&m, &q, "max", "id").unwrap()),
            json!([
                {"$match": {}},
                {"$sort": {"_id": 1}},
                {"$skip": 1},
                {"$limit": 2},
                {"$match": {"_id": {"$ne": null}}},
                {"$group": {"_id": null, "value": {"$max": "$_id"}}}
            ])
        );
    }

    #[test]
    fn documents() {
        let m = model();
        let cols: Vec<String> = ["titre", "priorite", "fait", "etiquettes"].map(String::from).into();
        let cells = vec![Cell::Text("Lait".into()), Cell::Null, Cell::Bool(false), Cell::Text("[\"a\",{\"b\":1}]".into())];
        // An empty field is left out; a `:json` field is the value, not its text.
        assert_eq!(document(&m, 7, &cols, &cells), json!({"_id": 7, "titre": "Lait", "fait": false, "etiquettes": ["a", {"b": 1}]}));
        assert_eq!(
            changes(&m, &cols, &cells),
            json!({"$set": {"titre": "Lait", "fait": false, "etiquettes": ["a", {"b": 1}]}, "$unset": {"priorite": ""}})
        );
        assert_eq!(changes(&m, &cols[1..2], &cells[1..2]), json!({"$unset": {"priorite": ""}}));
    }
}
