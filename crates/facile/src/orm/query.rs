//! Queries, as values: `taches |> where(:fait false) |> order_by(:priorite :desc) |> limit(10)`.
//!
//! A query only describes rows; `db.all(q)`, `db.first(q)`, `db.count(q)`...
//! run it. The same query becomes SQL (SQLite, PostgreSQL, MySQL), a
//! MongoDB filter, or is evaluated on rows in memory (`memory://`, Redis).

use std::cmp::Ordering;

use facile_core::util::{field, name_of, tr};
use rythme::value::Value;

use super::model::{Kind, Model};
use super::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// The text contains the value (case ignored).
    Contains,
    StartsWith,
    EndsWith,
    /// A pattern: `%` for any text, `_` for one character (`\%` and `\_` for the characters themselves).
    Like,
    /// The same pattern, case ignored.
    ILike,
    In,
    NotIn,
    /// Between two values, both included.
    Between,
    IsNull,
    NotNull,
    /// The text holds every word of the value, as whole words (case ignored).
    Matches,
}

/// The operators of `where`, as messages list them.
pub const OPERATORS: &str =
    "=, !=, <, <=, >, >=, :contains, :starts_with, :ends_with, :like, :ilike, :matches, :in, :not_in, :between, :is_null, :not_null";

/// The words of a text, for `:matches`: its runs of letters and digits, in
/// lowercase, each once.
pub fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase();
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// Whether a text holds every one of the words (see [`words`]) as a whole
/// word, whatever the case. No word is never held.
pub fn holds_words(wanted: &[String], text: &str) -> bool {
    if wanted.is_empty() {
        return false;
    }
    let mut found = vec![false; wanted.len()];
    let mut missing = wanted.len();
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        // A plain word is compared without making its lowercase.
        let hit = if word.is_ascii() {
            wanted.iter().position(|w| w.eq_ignore_ascii_case(word))
        } else {
            let lower = word.to_lowercase();
            wanted.iter().position(|w| *w == lower)
        };
        if let Some(i) = hit.filter(|i| !found[*i]) {
            found[i] = true;
            missing -= 1;
            if missing == 0 {
                return true;
            }
        }
    }
    false
}

impl Op {
    pub fn parse(s: &str) -> Option<Op> {
        Some(match s {
            "=" | "==" | "eq" => Op::Eq,
            "!=" | "<>" | "ne" => Op::Ne,
            "<" | "lt" => Op::Lt,
            "<=" | "le" => Op::Le,
            ">" | "gt" => Op::Gt,
            ">=" | "ge" => Op::Ge,
            "contains" | "icontains" => Op::Contains,
            "starts_with" => Op::StartsWith,
            "ends_with" => Op::EndsWith,
            "like" => Op::Like,
            "ilike" => Op::ILike,
            "in" | "is_in" => Op::In,
            "not_in" | "not in" => Op::NotIn,
            "between" => Op::Between,
            "matches" => Op::Matches,
            "is_null" => Op::IsNull,
            "not_null" | "is_not_null" => Op::NotNull,
            _ => return None,
        })
    }
}

/// A piece of a `:like` pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Lit(char),
    /// `_`: one character, whichever.
    One,
    /// `%`: any text, even empty.
    Many,
}

/// Reads a pattern: `%`, `_`, and `\` before a character that stands for itself.
pub fn like_tokens(pattern: &str) -> Vec<Tok> {
    let mut out = Vec::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '%' => Tok::Many,
            '_' => Tok::One,
            '\\' => Tok::Lit(chars.next().unwrap_or('\\')),
            c => Tok::Lit(c),
        });
    }
    out
}

/// Whether a text fits a pattern (the whole text, as SQL's LIKE).
pub fn like_matches(pattern: &[Tok], text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    // Where to come back to after the last `%`: the token after it, and the next character to try.
    let (mut p, mut t) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(Tok::Many) => {
                back = Some((p + 1, t));
                p += 1;
            }
            Some(Tok::One) => {
                p += 1;
                t += 1;
            }
            Some(Tok::Lit(c)) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match back {
                Some((bp, bt)) => {
                    p = bp;
                    t = bt + 1;
                    back = Some((bp, bt + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|k| *k == Tok::Many)
}

/// The pattern as SQL's LIKE reads it with `ESCAPE '|'` (the same text for every dialect).
pub fn like_sql(pattern: &[Tok]) -> String {
    let mut out = String::with_capacity(pattern.len() + 4);
    for k in pattern {
        match k {
            Tok::Many => out.push('%'),
            Tok::One => out.push('_'),
            Tok::Lit(c) => {
                if matches!(c, '%' | '_' | '|') {
                    out.push('|');
                }
                out.push(*c);
            }
        }
    }
    out
}

/// The pattern for SQLite's GLOB, which tells upper from lower case (LIKE does not there).
pub fn like_glob(pattern: &[Tok]) -> String {
    let mut out = String::with_capacity(pattern.len() + 4);
    for k in pattern {
        match k {
            Tok::Many => out.push('*'),
            Tok::One => out.push('?'),
            Tok::Lit(c) if matches!(c, '*' | '?' | '[') => {
                out.push('[');
                out.push(*c);
                out.push(']');
            }
            Tok::Lit(c) => out.push(*c),
        }
    }
    out
}

/// The pattern as a regular expression (MongoDB), anchored at both ends.
pub fn like_regex(pattern: &[Tok]) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    out.push('^');
    for k in pattern {
        match k {
            Tok::Many => out.push_str(".*"),
            Tok::One => out.push('.'),
            Tok::Lit(c) => {
                if "\\^$.|?*+()[]{}/-".contains(*c) {
                    out.push('\\');
                }
                out.push(*c);
            }
        }
    }
    out.push('$');
    out
}

/// A text where nothing is a wildcard.
fn literal(text: &str) -> Vec<Tok> {
    text.chars().map(Tok::Lit).collect()
}

#[derive(Clone, Debug)]
pub struct Cond {
    pub column: String,
    pub op: Op,
    pub value: Cell,
    /// For `in` and `not_in`; the two bounds of `between`.
    pub values: Vec<Cell>,
    /// For `like` and `ilike`: the pattern, read once (lowercase for `ilike`).
    pub pattern: Vec<Tok>,
    /// For `matches`: the words to find, read once.
    pub words: Vec<String>,
}

impl Cond {
    /// `column op value`.
    pub fn new(column: &str, op: Op, value: Cell) -> Cond {
        let pattern = match op {
            Op::Like => like_tokens(&value.as_text()),
            Op::ILike => like_tokens(&value.as_text().to_lowercase()),
            _ => Vec::new(),
        };
        let words = if op == Op::Matches { words(&value.as_text()) } else { Vec::new() };
        Cond { column: column.to_string(), op, value, values: Vec::new(), pattern, words }
    }

    /// `column IN (values)`, `NOT IN`, or `BETWEEN` its two values.
    pub fn among(column: &str, op: Op, values: Vec<Cell>) -> Cond {
        Cond { column: column.to_string(), op, value: Cell::Null, values, pattern: Vec::new(), words: Vec::new() }
    }
}

/// What a query keeps: a condition, one of several (`where_any`), all of
/// several (a group inside `where_any`), or the opposite of one (`where_not`).
#[derive(Clone, Debug)]
pub enum Filter {
    One(Cond),
    Any(Vec<Filter>),
    All(Vec<Filter>),
    Not(Box<Filter>),
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub filters: Vec<Filter>,
    pub order: Vec<(String, bool)>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub includes: Vec<String>,
    pub pick: Vec<String>,
    /// One of the conditions is a `:matches`: the databases that cannot
    /// tell whole words themselves are helped (see `orm::words`).
    pub matches: bool,
}

impl Query {
    /// The rows whose `column` is `value`.
    pub fn eq(column: &str, value: Cell) -> Query {
        Query { filters: vec![Filter::One(Cond::new(column, Op::Eq, value))], ..Query::default() }
    }

    /// Whether the query is all the rows of the table, in the order of their ids.
    pub fn is_all(&self) -> bool {
        self.filters.is_empty() && self.limit.is_none() && self.offset.is_none()
    }

    /// The ids asked for, when the query is only `id = n` or `id IN (...)`.
    pub fn only_ids(&self) -> Option<Vec<i64>> {
        let [Filter::One(c)] = self.filters.as_slice() else { return None };
        if c.column != "id" {
            return None;
        }
        let int = |c: &Cell| match c {
            Cell::Int(n) => Some(*n),
            _ => None,
        };
        match c.op {
            Op::Eq => Some(vec![int(&c.value)?]),
            Op::In => c.values.iter().map(int).collect(),
            _ => None,
        }
    }
}

impl Filter {
    /// Whether one of its conditions is a `:matches`.
    pub fn has_matches(&self) -> bool {
        match self {
            Filter::One(c) => c.op == Op::Matches,
            Filter::Any(fs) | Filter::All(fs) => fs.iter().any(Filter::has_matches),
            Filter::Not(f) => f.has_matches(),
        }
    }

    /// The filter with its fields named by their columns.
    fn renamed(&self, m: &Model) -> Filter {
        match self {
            Filter::One(c) => Filter::One(Cond { column: m.column_of(&c.column).to_string(), ..c.clone() }),
            Filter::Any(fs) => Filter::Any(fs.iter().map(|f| f.renamed(m)).collect()),
            Filter::All(fs) => Filter::All(fs.iter().map(|f| f.renamed(m)).collect()),
            Filter::Not(f) => Filter::Not(Box::new(f.renamed(m))),
        }
    }
}

impl Query {
    /// The query as the database reads it, when fields of the model are
    /// kept under other column names.
    pub fn renamed(&self, m: &Model) -> Query {
        Query {
            filters: self.filters.iter().map(|f| f.renamed(m)).collect(),
            order: self.order.iter().map(|(c, desc)| (m.column_of(c).to_string(), *desc)).collect(),
            limit: self.limit,
            offset: self.offset,
            includes: self.includes.clone(),
            pick: self.pick.iter().map(|p| m.column_of(p).to_string()).collect(),
            matches: self.matches,
        }
    }
}

/// A value of Rythme as a cell of the database, for a column of this kind.
pub fn cell_of(v: &Value) -> Cell {
    match v {
        Value::Unit => Cell::Null,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Int(n) => Cell::Int(*n),
        Value::Float(f) => Cell::Float(*f),
        Value::Text(s) => Cell::Text(s.to_string()),
        Value::Symbol(s) => Cell::Text(s.name().to_string()),
        Value::Variant(var) => match facile_core::util::variant_name(v).as_deref() {
            Some("None") => Cell::Null,
            Some("Some") | Some("Ok") => cell_of(&var.fields[0]),
            _ => Cell::Text(facile_core::json::to_json_text(v)),
        },
        other => Cell::Text(facile_core::json::to_json_text(other)),
    }
}

impl Query {
    /// Reads a query value (or a model value, which is the query of all its rows).
    pub fn from_value(v: &Value, model: &Model) -> Result<Query, String> {
        let mut q = Query::default();
        let list = |k: &str| -> Vec<Value> {
            match field(v, k) {
                Some(Value::List(l)) => l.iter().cloned().collect(),
                _ => Vec::new(),
            }
        };
        let check = |c: &str| -> Result<String, String> {
            if model.kind_of(c).is_some() {
                Ok(c.to_string())
            } else {
                Err(tr(
                    &format!("`{}` has no field `{c}` (fields: {})", model.table, model.columns().join(", ")),
                    &format!("`{}` n'a pas de champ `{c}` (champs : {})", model.table, model.columns().join(", ")),
                ))
            }
        };
        let cond = |w: &Value| -> Result<Cond, String> {
            let column = check(&field(w, "field").and_then(name_of).unwrap_or_default())?;
            let op_name = field(w, "op").and_then(name_of).unwrap_or_else(|| "=".into());
            let op = Op::parse(&op_name).ok_or_else(|| {
                tr(
                    &format!("unknown operator `{op_name}`: use {OPERATORS}"),
                    &format!("opérateur inconnu `{op_name}` : utilisez {OPERATORS}"),
                )
            })?;
            let value = field(w, "value").cloned().unwrap_or(Value::Unit);
            let (op, cell) = match (op, cell_of(&value)) {
                (Op::Eq, Cell::Null) => (Op::IsNull, Cell::Null),
                (Op::Ne, Cell::Null) => (Op::NotNull, Cell::Null),
                (op, c) => (op, c),
            };
            let kind = model.kind_of(&column).unwrap_or(super::model::Kind::Text);
            let fit = |c: Cell| -> Result<Cell, String> {
                c.clone().coerce(kind).ok_or_else(|| {
                    tr(
                        &format!("`{column}` holds values of kind {}: {} cannot be compared with it", kind.name(), c.as_text()),
                        &format!("`{column}` contient des valeurs de sorte {} : {} ne peut pas lui être comparé", kind.name(), c.as_text()),
                    )
                })
            };
            Ok(match (op, &value) {
                (Op::In | Op::NotIn, Value::List(l)) => {
                    Cond::among(&column, op, l.iter().map(|x| fit(cell_of(x))).collect::<Result<Vec<_>, _>>()?)
                }
                (Op::In | Op::NotIn, _) => {
                    return Err(tr("`in` and `not_in` take a list of values", "`in` et `not_in` prennent une liste de valeurs"));
                }
                (Op::Between, Value::List(l)) if l.len() == 2 => {
                    Cond::among(&column, op, l.iter().map(|x| fit(cell_of(x))).collect::<Result<Vec<_>, _>>()?)
                }
                (Op::Between, _) => {
                    return Err(tr(
                        "`between` takes the two bounds in a list: `where(q :price :between [10 20])`",
                        "`between` prend les deux bornes dans une liste : `where(q :prix :between [10 20])`",
                    ));
                }
                (Op::Contains | Op::StartsWith | Op::EndsWith | Op::Like | Op::ILike | Op::Matches, _) => {
                    Cond::new(&column, op, Cell::Text(cell.as_text()))
                }
                (Op::IsNull | Op::NotNull, _) => Cond::new(&column, op, Cell::Null),
                _ => Cond::new(&column, op, fit(cell)?),
            })
        };
        // A condition, or a group: `{any: [...]}`, `{all: [...]}`, `{not: ...}`.
        fn filter(w: &Value, cond: &dyn Fn(&Value) -> Result<Cond, String>) -> Result<Filter, String> {
            let group = |l: &rythme::value::List| l.iter().map(|c| filter(c, cond)).collect::<Result<Vec<_>, _>>();
            if let Some(Value::List(any)) = field(w, "any") {
                Ok(Filter::Any(group(any)?))
            } else if let Some(Value::List(all)) = field(w, "all") {
                Ok(Filter::All(group(all)?))
            } else if let Some(inner) = field(w, "not") {
                Ok(Filter::Not(Box::new(filter(inner, cond)?)))
            } else {
                Ok(Filter::One(cond(w)?))
            }
        }
        for w in list("wheres") {
            q.filters.push(filter(&w, &cond)?);
        }
        q.matches = q.filters.iter().any(Filter::has_matches);
        for o in list("order") {
            let c = check(&field(&o, "field").and_then(name_of).unwrap_or_default())?;
            let desc = field(&o, "dir").and_then(name_of).is_some_and(|d| d == "desc");
            q.order.push((c, desc));
        }
        q.limit = match field(v, "limit") {
            Some(Value::Int(n)) => Some((*n).max(0)),
            _ => None,
        };
        q.offset = match field(v, "offset") {
            Some(Value::Int(n)) => Some((*n).max(0)),
            _ => None,
        };
        q.includes = list("includes").iter().filter_map(name_of).collect();
        for p in list("pick").iter().filter_map(name_of) {
            q.pick.push(check(&p)?);
        }
        Ok(q)
    }
}

// ----- SQL --------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
    /// MySQL and MariaDB.
    Mysql,
    /// Nuage DB: the SQL its engine reads, close to PostgreSQL's, with `?` parameters.
    Nuage,
}

/// SQL being written, with its parameters.
pub struct Sql {
    pub text: String,
    pub params: Vec<Cell>,
    dialect: Dialect,
}

impl Sql {
    pub fn new(dialect: Dialect) -> Sql {
        Sql { text: String::new(), params: Vec::new(), dialect }
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn push(&mut self, s: &str) -> &mut Sql {
        self.text.push_str(s);
        self
    }

    /// A parameter: `?` for SQLite, MySQL and Nuage DB, `$n` for PostgreSQL.
    pub fn param(&mut self, c: Cell) -> &mut Sql {
        self.params.push(c);
        match self.dialect {
            Dialect::Sqlite | Dialect::Mysql | Dialect::Nuage => self.text.push('?'),
            Dialect::Postgres => {
                self.text.push('$');
                self.text.push_str(&self.params.len().to_string());
            }
        }
        self
    }

    pub fn ident(&mut self, name: &str) -> &mut Sql {
        // Names were checked by `valid_name`; quoted all the same.
        let quote = quote_of(self.dialect);
        self.text.push(quote);
        self.text.push_str(name);
        self.text.push(quote);
        self
    }

    /// The column as a text, for LIKE (a number is compared as it is written).
    fn text_of(&mut self, column: &str) -> &mut Sql {
        match self.dialect {
            Dialect::Sqlite => self.ident(column),
            Dialect::Postgres | Dialect::Nuage => self.push("CAST(").ident(column).push(" AS TEXT)"),
            Dialect::Mysql => self.push("CAST(").ident(column).push(" AS CHAR)"),
        }
    }
}

/// What a name is written between: `"taches"`, or `` `taches` `` for MySQL.
pub fn quote_of(d: Dialect) -> char {
    if d == Dialect::Mysql {
        '`'
    } else {
        '"'
    }
}

/// `column LIKE pattern`, case ignored or not, as each database says it.
fn write_like(sql: &mut Sql, column: &str, pattern: &[Tok], ignore_case: bool) {
    match (sql.dialect, ignore_case) {
        // SQLite only knows the case of ASCII letters: both sides go through
        // `facile_lower`, which the connection is given when it opens and
        // which knows the other letters (`É` and `é`), as the other databases do.
        (Dialect::Sqlite, true) => {
            sql.push("facile_lower(CAST(").ident(column).push(" AS TEXT)) LIKE facile_lower(");
            sql.param(Cell::Text(like_sql(pattern))).push(") ESCAPE '|'");
        }
        // GLOB tells upper from lower case (LIKE does not there).
        (Dialect::Sqlite, false) => {
            sql.ident(column).push(" GLOB ").param(Cell::Text(like_glob(pattern)));
        }
        (Dialect::Postgres | Dialect::Nuage, _) => {
            sql.text_of(column).push(if ignore_case { " ILIKE " } else { " LIKE " });
            sql.param(Cell::Text(like_sql(pattern))).push(" ESCAPE '|'");
        }
        (Dialect::Mysql, true) => {
            sql.push("LOWER(").text_of(column).push(") LIKE LOWER(").param(Cell::Text(like_sql(pattern))).push(") ESCAPE '|'");
        }
        (Dialect::Mysql, false) => {
            sql.text_of(column).push(" COLLATE utf8mb4_bin LIKE ").param(Cell::Text(like_sql(pattern))).push(" ESCAPE '|'");
        }
    }
}

fn write_cond(sql: &mut Sql, c: &Cond) {
    match c.op {
        Op::IsNull => {
            sql.ident(&c.column).push(" IS NULL");
        }
        Op::NotNull => {
            sql.ident(&c.column).push(" IS NOT NULL");
        }
        Op::In | Op::NotIn => {
            if c.values.is_empty() {
                sql.push(if c.op == Op::In { "1 = 0" } else { "1 = 1" });
                return;
            }
            sql.ident(&c.column).push(if c.op == Op::In { " IN (" } else { " NOT IN (" });
            for (i, v) in c.values.iter().enumerate() {
                if i > 0 {
                    sql.push(", ");
                }
                sql.param(v.clone());
            }
            sql.push(")");
        }
        Op::Between => {
            let (lo, hi) = (c.values.first().cloned().unwrap_or(Cell::Null), c.values.get(1).cloned().unwrap_or(Cell::Null));
            sql.ident(&c.column).push(" BETWEEN ").param(lo).push(" AND ").param(hi);
        }
        Op::Contains | Op::StartsWith | Op::EndsWith => {
            let mut pattern = literal(&c.value.as_text());
            if c.op != Op::StartsWith {
                pattern.insert(0, Tok::Many);
            }
            if c.op != Op::EndsWith {
                pattern.push(Tok::Many);
            }
            write_like(sql, &c.column, &pattern, true);
        }
        // What every row that matches meets: its text holds each word (the
        // whole words are told from the rows, see `orm::words`). A word with
        // letters outside ASCII is not asked for: databases do not agree on
        // their lowercase.
        Op::Matches => {
            if c.words.is_empty() {
                sql.push("1 = 0");
                return;
            }
            sql.push("(").ident(&c.column).push(" IS NOT NULL");
            for w in c.words.iter().filter(|w| w.is_ascii()) {
                sql.push(" AND ");
                let mut pattern = literal(w);
                pattern.insert(0, Tok::Many);
                pattern.push(Tok::Many);
                write_like(sql, &c.column, &pattern, true);
            }
            sql.push(")");
        }
        Op::Like => write_like(sql, &c.column, &c.pattern, false),
        // The pattern was put in lowercase for the rows in memory: the database gets it as written.
        Op::ILike => write_like(sql, &c.column, &like_tokens(&c.value.as_text()), true),
        op => {
            sql.ident(&c.column);
            sql.push(match op {
                Op::Eq => " = ",
                Op::Ne => " <> ",
                Op::Lt => " < ",
                Op::Le => " <= ",
                Op::Gt => " > ",
                _ => " >= ",
            });
            sql.param(c.value.clone());
        }
    }
}

fn write_group(sql: &mut Sql, fs: &[Filter], joiner: &str, empty: &str) {
    sql.push("(");
    if fs.is_empty() {
        sql.push(empty);
    }
    for (j, f) in fs.iter().enumerate() {
        if j > 0 {
            sql.push(joiner);
        }
        write_filter(sql, f);
    }
    sql.push(")");
}

fn write_filter(sql: &mut Sql, f: &Filter) {
    match f {
        Filter::One(c) => write_cond(sql, c),
        Filter::Any(fs) => write_group(sql, fs, " OR ", "1 = 0"),
        Filter::All(fs) => write_group(sql, fs, " AND ", "1 = 1"),
        Filter::Not(inner) => {
            sql.push("NOT (");
            write_filter(sql, inner);
            sql.push(")");
        }
    }
}

/// ` WHERE ...` for the filters of a query.
pub fn write_where(sql: &mut Sql, q: &Query) {
    for (i, f) in q.filters.iter().enumerate() {
        sql.push(if i == 0 { " WHERE " } else { " AND " });
        write_filter(sql, f);
    }
}

/// ` ORDER BY ... LIMIT ... OFFSET ...`. Rows come in the same order from
/// every database: an empty field before the others, texts byte by byte.
pub fn write_order_limit(sql: &mut Sql, q: &Query, m: &Model) {
    if q.order.is_empty() {
        sql.push(" ORDER BY ").ident("id");
        // Ids that are texts, byte by byte as everywhere else.
        if sql.dialect == Dialect::Postgres && m.key != Kind::Int {
            sql.push(" COLLATE \"C\"");
        }
    } else {
        for (i, (c, desc)) in q.order.iter().enumerate() {
            sql.push(if i == 0 { " ORDER BY " } else { ", " });
            sql.ident(c);
            // PostgreSQL alone sorts texts by the collation of its database
            // (`a` before `B` in `en_US`).
            let text = m.kind_of(c).is_some_and(Kind::is_text);
            if sql.dialect == Dialect::Postgres && text {
                sql.push(" COLLATE \"C\"");
            }
            sql.push(match (sql.dialect, *desc) {
                // PostgreSQL and Nuage DB put NULL after the values: they are told not to.
                (Dialect::Postgres | Dialect::Nuage, false) => " ASC NULLS FIRST",
                (Dialect::Postgres | Dialect::Nuage, true) => " DESC NULLS LAST",
                (_, false) => " ASC",
                (_, true) => " DESC",
            });
        }
    }
    if let Some(l) = q.limit {
        sql.push(&format!(" LIMIT {l}"));
    } else if q.offset.is_some() {
        // An offset alone: these two want a limit before it.
        match sql.dialect {
            Dialect::Sqlite => sql.push(" LIMIT -1"),
            Dialect::Mysql => sql.push(" LIMIT 18446744073709551615"),
            Dialect::Postgres | Dialect::Nuage => sql,
        };
    }
    if let Some(o) = q.offset {
        sql.push(&format!(" OFFSET {o}"));
    }
}

// ----- in memory --------------------------------------------------------

fn cmp_cells(a: &Cell, b: &Cell) -> Option<Ordering> {
    match (a, b) {
        (Cell::Int(x), Cell::Int(y)) => Some(x.cmp(y)),
        (Cell::Int(x), Cell::Float(y)) => (*x as f64).partial_cmp(y),
        (Cell::Float(x), Cell::Int(y)) => x.partial_cmp(&(*y as f64)),
        (Cell::Float(x), Cell::Float(y)) => x.partial_cmp(y),
        (Cell::Text(x), Cell::Text(y)) => Some(x.cmp(y)),
        (Cell::Bool(x), Cell::Bool(y)) => Some(x.cmp(y)),
        (Cell::Null, Cell::Null) => Some(Ordering::Equal),
        _ => None,
    }
}

/// The order of `ORDER BY`: NULL first, like SQLite.
pub fn order_cells(a: &Cell, b: &Cell) -> Ordering {
    match (a, b) {
        (Cell::Null, Cell::Null) => Ordering::Equal,
        (Cell::Null, _) => Ordering::Less,
        (_, Cell::Null) => Ordering::Greater,
        _ => cmp_cells(a, b).unwrap_or(Ordering::Equal),
    }
}

/// Whether a condition holds for a row, as SQL says it: `None` when the
/// cell is empty (NULL is neither equal to nor different from anything, so
/// the opposite of the condition does not hold either).
fn holds(c: &Cond, get: &dyn Fn(&str) -> Cell) -> Option<bool> {
    let v = get(&c.column);
    match c.op {
        Op::IsNull => return Some(matches!(v, Cell::Null)),
        Op::NotNull => return Some(!matches!(v, Cell::Null)),
        // No value is among none, an empty cell either (SQL is given `1 = 0` for it).
        Op::In if c.values.is_empty() => return Some(false),
        Op::NotIn if c.values.is_empty() => return Some(true),
        _ => {}
    }
    if matches!(v, Cell::Null) {
        return None;
    }
    let eq = |x: &Cell, y: &Cell| cmp_cells(x, y) == Some(Ordering::Equal);
    Some(match c.op {
        Op::Eq => eq(&v, &c.value),
        Op::Ne => !eq(&v, &c.value),
        Op::Lt => cmp_cells(&v, &c.value) == Some(Ordering::Less),
        Op::Le => matches!(cmp_cells(&v, &c.value), Some(Ordering::Less | Ordering::Equal)),
        Op::Gt => cmp_cells(&v, &c.value) == Some(Ordering::Greater),
        Op::Ge => matches!(cmp_cells(&v, &c.value), Some(Ordering::Greater | Ordering::Equal)),
        Op::In => c.values.iter().any(|x| eq(&v, x)),
        Op::NotIn => !c.values.iter().any(|x| eq(&v, x)),
        Op::Between => match (c.values.first(), c.values.get(1)) {
            (Some(lo), Some(hi)) => {
                matches!(cmp_cells(&v, lo), Some(Ordering::Greater | Ordering::Equal))
                    && matches!(cmp_cells(&v, hi), Some(Ordering::Less | Ordering::Equal))
            }
            _ => false,
        },
        Op::Contains | Op::StartsWith | Op::EndsWith => {
            let hay = v.as_text().to_lowercase();
            let needle = c.value.as_text().to_lowercase();
            match c.op {
                Op::Contains => hay.contains(&needle),
                Op::StartsWith => hay.starts_with(&needle),
                _ => hay.ends_with(&needle),
            }
        }
        Op::Matches => holds_words(&c.words, &v.as_text()),
        Op::Like => like_matches(&c.pattern, &v.as_text()),
        Op::ILike => like_matches(&c.pattern, &v.as_text().to_lowercase()),
        Op::IsNull | Op::NotNull => unreachable!(),
    })
}

/// A filter for a row, with SQL's three values: true, false, unknown.
fn truth(f: &Filter, get: &dyn Fn(&str) -> Cell) -> Option<bool> {
    match f {
        Filter::One(c) => holds(c, get),
        Filter::Not(inner) => truth(inner, get).map(|b| !b),
        Filter::Any(fs) => {
            let mut unknown = false;
            for f in fs {
                match truth(f, get) {
                    Some(true) => return Some(true),
                    None => unknown = true,
                    Some(false) => {}
                }
            }
            if unknown {
                None
            } else {
                Some(false)
            }
        }
        Filter::All(fs) => {
            let mut unknown = false;
            for f in fs {
                match truth(f, get) {
                    Some(false) => return Some(false),
                    None => unknown = true,
                    Some(true) => {}
                }
            }
            if unknown {
                None
            } else {
                Some(true)
            }
        }
    }
}

/// Whether a row (read by `get`) is kept by the filters.
#[inline]
pub fn keeps(q: &Query, get: &dyn Fn(&str) -> Cell) -> bool {
    keeps_all(&q.filters, get)
}

/// Whether a row (read by `get`) is kept by each of these filters.
#[inline]
pub fn keeps_all(filters: &[Filter], get: &dyn Fn(&str) -> Cell) -> bool {
    filters.iter().all(|f| truth(f, get) == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn like(pattern: &str, text: &str) -> bool {
        like_matches(&like_tokens(pattern), text)
    }

    #[test]
    fn patterns() {
        assert!(like("%lait%", "du lait frais"));
        assert!(like("lait", "lait"));
        assert!(!like("lait", "du lait"));
        assert!(like("l_it", "lait"));
        assert!(!like("l_it", "laait"));
        assert!(like("%", ""));
        assert!(like("a%b%c", "a-b-b-c"));
        assert!(!like("a%b%c", "a-b-b-d"));
        assert!(like("100\\%", "100%"));
        assert!(!like("100\\%", "1000"));
        assert!(like("a\\_b", "a_b"));
        assert!(!like("a\\_b", "axb"));
        assert!(like("é_é", "éàé"));
        assert!(!like("Lait", "lait"));
        // The same pattern for each database.
        let p = like_tokens("50\\%_|%");
        assert_eq!(like_sql(&p), "50|%_||%");
        assert_eq!(like_glob(&like_tokens("a*b?_[%")), "a[*]b[?]?[[]*");
        assert_eq!(like_regex(&like_tokens("a.b_%")), "^a\\.b..*$");
    }

    fn row(a: Cell) -> impl Fn(&str) -> Cell {
        move |_| a.clone()
    }

    #[test]
    fn three_values() {
        let gt = Filter::One(Cond::new("a", Op::Gt, Cell::Int(3)));
        let not_gt = Filter::Not(Box::new(gt.clone()));
        let q = |f: &Filter| Query { filters: vec![f.clone()], ..Query::default() };
        assert!(keeps(&q(&gt), &row(Cell::Int(4))));
        assert!(!keeps(&q(&not_gt), &row(Cell::Int(4))));
        assert!(keeps(&q(&not_gt), &row(Cell::Int(2))));
        // An empty cell is neither above 3 nor not above 3.
        assert!(!keeps(&q(&gt), &row(Cell::Null)));
        assert!(!keeps(&q(&not_gt), &row(Cell::Null)));
        let null = Filter::One(Cond::new("a", Op::IsNull, Cell::Null));
        assert!(keeps(&q(&Filter::Not(Box::new(null.clone()))), &row(Cell::Int(1))));
        assert!(keeps(&q(&Filter::Any(vec![gt.clone(), null])), &row(Cell::Null)));
        let between = Filter::One(Cond::among("a", Op::Between, vec![Cell::Int(2), Cell::Int(4)]));
        assert!(keeps(&q(&between), &row(Cell::Int(2))) && keeps(&q(&between), &row(Cell::Int(4))));
        assert!(!keeps(&q(&between), &row(Cell::Int(5))));
        let all = Filter::All(vec![gt, Filter::One(Cond::new("a", Op::Lt, Cell::Int(9)))]);
        assert!(keeps(&q(&all), &row(Cell::Int(5))) && !keeps(&q(&all), &row(Cell::Int(9))));
    }

    #[test]
    fn writes_groups() {
        let q = Query {
            filters: vec![
                Filter::Not(Box::new(Filter::One(Cond::new("a", Op::Eq, Cell::Int(1))))),
                Filter::Any(vec![
                    Filter::All(vec![
                        Filter::One(Cond::new("b", Op::Like, Cell::Text("x%".into()))),
                        Filter::One(Cond::among("c", Op::Between, vec![Cell::Int(1), Cell::Int(2)])),
                    ]),
                    Filter::One(Cond::new("d", Op::ILike, Cell::Text("%Y".into()))),
                ]),
            ],
            ..Query::default()
        };
        let text = |d| {
            let mut s = Sql::new(d);
            write_where(&mut s, &q);
            s.text
        };
        assert_eq!(
            text(Dialect::Postgres),
            " WHERE NOT (\"a\" = $1) AND ((CAST(\"b\" AS TEXT) LIKE $2 ESCAPE '|' AND \"c\" BETWEEN $3 AND $4) OR CAST(\"d\" AS TEXT) ILIKE $5 ESCAPE '|')"
        );
        assert_eq!(
            text(Dialect::Sqlite),
            " WHERE NOT (\"a\" = ?) AND ((\"b\" GLOB ? AND \"c\" BETWEEN ? AND ?) OR facile_lower(CAST(\"d\" AS TEXT)) LIKE facile_lower(?) ESCAPE '|')"
        );
        assert_eq!(
            text(Dialect::Mysql),
            " WHERE NOT (`a` = ?) AND ((CAST(`b` AS CHAR) COLLATE utf8mb4_bin LIKE ? ESCAPE '|' AND `c` BETWEEN ? AND ?) OR LOWER(CAST(`d` AS CHAR)) LIKE LOWER(?) ESCAPE '|')"
        );
    }
}
