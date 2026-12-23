//! Redis: `redis://[user:password@]host[:port][/number][?prefix=name]`
//! (`rediss://` over TLS).
//!
//! # What is stored
//!
//! Every key starts with a prefix, `facile` unless the address says
//! `?prefix=name` (several applications can then share one server):
//!
//! | Key | Type | Content |
//! |---|---|---|
//! | `facile:tables` | set | the names of the tables |
//! | `facile:{taches}:rows` | hash | id → the row, a JSON object |
//! | `facile:{taches}:u:titre` | hash | for a unique field: value → id |
//! | `facile:{taches}:seq` | text | the last id made |
//! | `facile:{taches}:ver` | text | a number that each write raises |
//!
//! Rows are plain JSON (`HGET facile:{taches}:rows 1`): other programs
//! can read them.
//!
//! # Queries
//!
//! A row asked for by its id (`db.find`, `where(:id ...)`, `include`) is
//! read alone, and `db.count` of a whole table is one `HLEN`. Any other
//! query reads the rows of its table and is run on them here, exactly as
//! `memory://` runs it: Redis suits sessions, caches, queues and tables of
//! a modest size.
//!
//! # Writes
//!
//! Each write is one script, which Redis runs alone: it first checks what
//! it relies on (the unique values are free, the rows are still as they
//! were read), then writes everything. A write that finds the rows changed
//! by another client reads them again.
//!
//! A transaction keeps what it reads and writes here, and sends it all at
//! the end, in one script that first checks that no table it used has
//! changed: otherwise nothing is written, and `db.transaction` runs again.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::rc::Rc;
use std::time::Duration;

use facile_core::util::tr;
use serde_json::{Map, Value as Json};

use super::file::cell_json;
use super::memory::Table;
use super::model::{Kind, Model};
use super::query::Query;
use super::{Backend, Cell, Row};

// ----- the protocol -----------------------------------------------------

/// What the server answers.
#[derive(Debug, PartialEq)]
enum Reply {
    Nil,
    Int(i64),
    Data(Vec<u8>),
    Array(Vec<Reply>),
    /// An error of the server (`-ERR ...`): the connection is still good.
    Error(String),
}

impl Reply {
    fn text(&self) -> String {
        match self {
            Reply::Data(d) => String::from_utf8_lossy(d).into_owned(),
            Reply::Int(n) => n.to_string(),
            _ => String::new(),
        }
    }

    fn into_array(self) -> Vec<Reply> {
        match self {
            Reply::Array(a) => a,
            _ => Vec::new(),
        }
    }
}

enum Stream {
    Plain(TcpStream),
    #[cfg(feature = "tls")]
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// Where the server is, read from the address.
#[derive(Clone, Debug, PartialEq)]
struct Address {
    tls: bool,
    /// `#insecure` (or `?insecure=true`) after a `rediss://` address: encrypted, the certificate not checked.
    verify: bool,
    host: String,
    port: u16,
    user: Option<String>,
    password: Option<String>,
    database: Option<i64>,
    prefix: String,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(n) => {
                out.push(n);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Address {
    fn parse(url: &str) -> Result<Address, String> {
        let bad = || {
            tr(
                &format!("`{url}` is not a Redis address: write redis://host:6379, redis://:password@host:6379/0 or rediss://... for TLS"),
                &format!(
                    "`{url}` n'est pas une adresse Redis : écrivez redis://hôte:6379, redis://:motdepasse@hôte:6379/0 ou rediss://... pour TLS"
                ),
            )
        };
        let (tls, rest) = match (url.strip_prefix("redis://"), url.strip_prefix("rediss://")) {
            (Some(r), _) => (false, r),
            (_, Some(r)) => (true, r),
            _ => return Err(bad()),
        };
        let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (credentials, server) = match authority.rsplit_once('@') {
            Some((c, s)) => (Some(c), s),
            None => (None, authority),
        };
        let (user, password) = match credentials {
            Some(c) => {
                let (u, p) = c.split_once(':').unwrap_or(("", c));
                ((!u.is_empty()).then(|| percent_decode(u)), (!p.is_empty()).then(|| percent_decode(p)))
            }
            None => (None, None),
        };
        // `[::1]:6379`, `host:6379`, or `host`.
        let (host, port) = match server.strip_prefix('[').and_then(|s| s.split_once(']')) {
            Some((h, p)) => (h, p.strip_prefix(':')),
            None => match server.rsplit_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (server, None),
            },
        };
        let port = match port {
            Some(p) => p.parse().map_err(|_| bad())?,
            None => 6379,
        };
        let database = match path.trim_matches('/') {
            "" => None,
            n => Some(n.parse().map_err(|_| bad())?),
        };
        let mut prefix = "facile".to_string();
        let mut verify = fragment != "insecure";
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            match pair.split_once('=') {
                Some(("prefix", p)) if !p.is_empty() => prefix = percent_decode(p),
                Some(("insecure", "true" | "1")) => verify = false,
                _ => {}
            }
        }
        if host.is_empty() {
            return Err(bad());
        }
        Ok(Address { tls, verify, host: host.to_string(), port, user, password, database, prefix })
    }
}

struct Conn {
    address: Address,
    stream: BufReader<Stream>,
    /// The script of writes, as the server names it once it has it.
    apply: String,
}

fn io(e: std::io::Error) -> String {
    format!("Redis: {e}")
}

const APPLY: &str = r#"
local arity = {V=2, A=3, E=3, HSET=3, HDEL=2, INCR=1}
local n = #ARGV
local i = 1
while i <= n do
  local op = ARGV[i]
  local k = KEYS[tonumber(ARGV[i + 1])]
  if op == 'V' then
    local cur = redis.call('GET', k)
    if cur == false then cur = '0' end
    if cur ~= ARGV[i + 2] then return {'conflict'} end
  elseif op == 'A' then
    local cur = redis.call('HGET', k, ARGV[i + 2])
    if cur ~= false and cur ~= ARGV[i + 3] then return {'taken', ARGV[i + 2]} end
  elseif op == 'E' then
    local cur = redis.call('HGET', k, ARGV[i + 2])
    if cur == false then cur = '' end
    if cur ~= ARGV[i + 3] then return {'conflict'} end
  end
  i = i + 1 + arity[op]
end
i = 1
while i <= n do
  local op = ARGV[i]
  local k = KEYS[tonumber(ARGV[i + 1])]
  if op == 'HSET' then redis.call('HSET', k, ARGV[i + 2], ARGV[i + 3])
  elseif op == 'HDEL' then redis.call('HDEL', k, ARGV[i + 2])
  elseif op == 'INCR' then redis.call('INCR', k)
  end
  i = i + 1 + arity[op]
end
return {'ok'}
"#;

/// A table read whole: its version, then its rows.
const LOAD: &str = "return {redis.call('GET', KEYS[1]) or '0', redis.call('HVALS', KEYS[2])}";

impl Conn {
    fn open(address: &Address) -> Result<Conn, String> {
        let target = (address.host.as_str(), address.port);
        let addr = target.to_socket_addrs().map_err(io)?.next().ok_or_else(|| format!("Redis: {}: no address", address.host))?;
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(io)?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
        let stream = if address.tls {
            #[cfg(feature = "tls")]
            {
                let config = super::tls::config(address.verify)?;
                let name = rustls::pki_types::ServerName::try_from(address.host.clone()).map_err(|e| format!("Redis: {e}"))?;
                let client = rustls::ClientConnection::new(std::sync::Arc::new(config), name).map_err(|e| format!("Redis: {e}"))?;
                Stream::Tls(Box::new(rustls::StreamOwned::new(client, tcp)))
            }
            #[cfg(not(feature = "tls"))]
            {
                return Err(tr(
                    "this build of facile has no TLS for `rediss://`: build it with the feature `tls`, or use `redis://`",
                    "cette version de facile n'a pas TLS pour `rediss://` : compilez-la avec la fonctionnalité `tls`, ou utilisez `redis://`",
                ));
            }
        } else {
            Stream::Plain(tcp)
        };
        let mut c = Conn { address: address.clone(), stream: BufReader::new(stream), apply: String::new() };
        if let Some(p) = &address.password {
            let mut args: Vec<&[u8]> = vec![b"AUTH"];
            if let Some(u) = &address.user {
                args.push(u.as_bytes());
            }
            args.push(p.as_bytes());
            c.send(&args)?.ok()?;
        }
        if let Some(n) = address.database {
            c.send(&[b"SELECT", n.to_string().as_bytes()])?.ok()?;
        }
        c.apply = c.send(&[b"SCRIPT", b"LOAD", APPLY.as_bytes()])?.ok()?.text();
        Ok(c)
    }

    /// One command, one answer.
    fn send(&mut self, args: &[&[u8]]) -> Result<Reply, String> {
        let mut out = Vec::with_capacity(16 + args.iter().map(|a| a.len() + 16).sum::<usize>());
        out.extend_from_slice(format!("*{}\r\n", args.len()).as_bytes());
        for a in args {
            out.extend_from_slice(format!("${}\r\n", a.len()).as_bytes());
            out.extend_from_slice(a);
            out.extend_from_slice(b"\r\n");
        }
        let s = self.stream.get_mut();
        s.write_all(&out).map_err(io)?;
        s.flush().map_err(io)?;
        read_reply(&mut self.stream).map_err(io)
    }

    /// A command; when the connection was lost, on a new one (every write
    /// checks what it relies on, so sending it again is safe).
    fn call(&mut self, args: &[&[u8]]) -> Result<Reply, String> {
        match self.send(args) {
            Ok(r) => Ok(r),
            Err(_) => {
                *self = Conn::open(&self.address)?;
                self.send(args)
            }
        }
    }

    fn eval(&mut self, script: &str, keys: &[String], args: &[Vec<u8>]) -> Result<Reply, String> {
        let n = keys.len().to_string();
        let mut all: Vec<&[u8]> = vec![b"EVAL", script.as_bytes(), n.as_bytes()];
        all.extend(keys.iter().map(|k| k.as_bytes()));
        all.extend(args.iter().map(|a| a.as_slice()));
        self.call(&all)?.ok()
    }

    /// Runs the script of writes, by its name; with its text when the server no longer has it.
    fn apply(&mut self, keys: &[String], args: &[Vec<u8>]) -> Result<Reply, String> {
        let n = keys.len().to_string();
        let sha = self.apply.clone();
        let mut all: Vec<&[u8]> = vec![b"EVALSHA", sha.as_bytes(), n.as_bytes()];
        all.extend(keys.iter().map(|k| k.as_bytes()));
        all.extend(args.iter().map(|a| a.as_slice()));
        match self.call(&all)? {
            Reply::Error(e) if e.starts_with("NOSCRIPT") => self.eval(APPLY, keys, args),
            r => r.ok(),
        }
    }
}

impl Reply {
    /// The answer, or the error the server gave instead.
    fn ok(self) -> Result<Reply, String> {
        match self {
            Reply::Error(e) => Err(format!("Redis: {e}")),
            r => Ok(r),
        }
    }
}

fn read_line(r: &mut impl BufRead) -> std::io::Result<String> {
    let mut line = Vec::new();
    r.read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\r\n") {
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed"));
    }
    line.truncate(line.len() - 2);
    Ok(String::from_utf8_lossy(&line).into_owned())
}

fn read_reply(r: &mut impl BufRead) -> std::io::Result<Reply> {
    let line = read_line(r)?;
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "unexpected answer");
    let (kind, rest) = line.split_at(line.len().min(1));
    Ok(match kind {
        "+" => Reply::Data(rest.as_bytes().to_vec()),
        "-" => Reply::Error(rest.to_string()),
        ":" => Reply::Int(rest.parse().map_err(|_| invalid())?),
        "$" => {
            let n: i64 = rest.parse().map_err(|_| invalid())?;
            if n < 0 {
                Reply::Nil
            } else {
                let mut data = vec![0; n as usize + 2];
                r.read_exact(&mut data)?;
                data.truncate(n as usize);
                Reply::Data(data)
            }
        }
        "*" => {
            let n: i64 = rest.parse().map_err(|_| invalid())?;
            if n < 0 {
                Reply::Nil
            } else {
                let mut items = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    items.push(read_reply(r)?);
                }
                Reply::Array(items)
            }
        }
        _ => return Err(invalid()),
    })
}

// ----- rows as JSON -----------------------------------------------------

/// A cell as it is written in a row: a `:json` field is the value itself, not its text.
fn to_json(c: &Cell, kind: Option<Kind>) -> Json {
    match (c, kind) {
        (Cell::Text(t), Some(Kind::Json)) => serde_json::from_str(t).unwrap_or_else(|_| Json::String(t.clone())),
        (c, _) => cell_json(c),
    }
}

/// A value of a row as the cell of a column of this kind.
fn from_json(j: &Json, kind: Kind) -> Cell {
    let c = match (j, kind) {
        (Json::Null, _) => Cell::Null,
        (j, Kind::Json) => Cell::Text(j.to_string()),
        (Json::Bool(b), _) => Cell::Bool(*b),
        (Json::Number(n), _) => match n.as_i64() {
            Some(i) => Cell::Int(i),
            None => Cell::Float(n.as_f64().unwrap_or(0.0)),
        },
        (Json::String(s), _) => Cell::Text(s.clone()),
        (other, _) => Cell::Text(other.to_string()),
    };
    c.coerce(kind).unwrap_or(Cell::Null)
}

/// In the row of a model whose `id` is a text or a UUID: the number the
/// row is kept by (its `id` is then the text).
const ROW: &str = "_row";

/// The row of a model as a JSON object, on top of what the object already held.
fn encode(m: &Model, id: i64, row: &[Cell], base: Option<&str>) -> String {
    let mut o: Map<String, Json> = base.and_then(|b| serde_json::from_str(b).ok()).unwrap_or_default();
    let own_id = if m.key == Kind::Int {
        o.insert("id".into(), Json::from(id));
        1
    } else {
        o.insert(ROW.into(), Json::from(id));
        0
    };
    for (name, c) in m.column_names().zip(row).skip(own_id) {
        match c {
            Cell::Null => {
                o.shift_remove(name);
            }
            c => {
                o.insert(name.to_string(), to_json(c, m.kind_of(name)));
            }
        }
    }
    Json::Object(o).to_string()
}

/// The id and the cells of a row, for the columns of the model.
fn decode(m: &Model, text: &str) -> Option<(i64, Vec<(String, Cell)>)> {
    let j: Json = serde_json::from_str(text).ok()?;
    let o = j.as_object()?;
    let (id, own_id) = if m.key == Kind::Int { (o.get("id")?.as_i64()?, 1) } else { (o.get(ROW)?.as_i64()?, 0) };
    let cells = m
        .column_names()
        .skip(own_id)
        .filter_map(|c| o.get(c).map(|v| (c.to_string(), from_json(v, m.kind_of(c).unwrap_or(Kind::Text)))))
        .collect();
    Some((id, cells))
}

/// A table of the rows given, as the model reads them.
fn table_of<'a>(m: &Model, rows: impl IntoIterator<Item = &'a str>) -> Table {
    let mut t = Table::of(m);
    for text in rows {
        if let Some((id, cells)) = decode(m, text) {
            t.put(id, cells.iter().map(|(k, c)| (k.as_str(), c.clone())));
        }
    }
    t
}

/// What must be unique in a model: each unique field, and each group of
/// fields that is unique together (named `a+b`).
fn unique_names(m: &Model) -> Vec<(String, Vec<&str>)> {
    // An id the application gives is unique like a unique field.
    let id = (m.key != Kind::Int).then(|| ("id".to_string(), vec!["id"]));
    let single = m.fields.iter().filter(|f| f.unique).map(|f| (f.name.clone(), vec![f.name.as_str()]));
    let groups = m.uniques.iter().map(|g| (g.join("+"), g.iter().map(String::as_str).collect()));
    id.into_iter().chain(single).chain(groups).collect()
}

/// What separates the values of a group that is unique together.
const TOGETHER: &str = "\u{1f}";

/// The unique fields (and groups of fields) of a model that have a value
/// in this row: their names and the values, as text.
fn uniques(m: &Model, row: &[Cell]) -> Vec<(String, String)> {
    unique_names(m)
        .into_iter()
        .filter_map(|(name, columns)| {
            let mut values = Vec::with_capacity(columns.len());
            for c in columns {
                match row.get(m.position(c)?) {
                    // An empty field is never taken, alone or in a group.
                    Some(Cell::Null) | None => return None,
                    Some(c) => values.push(c.as_text()),
                }
            }
            Some((name, values.join(TOGETHER)))
        })
        .collect()
}

fn taken(value: &str) -> String {
    let value = &value.replace(TOGETHER, ", ");
    tr(
        &format!("a value that must be unique is already taken (`{value}`)"),
        &format!("une valeur qui doit être unique est déjà prise (`{value}`)"),
    )
}

// ----- writes -----------------------------------------------------------

/// What a script of writes is given: the keys it names by their place, and
/// its steps (`V` version, `A` unique value free, `E` row as it was read,
/// then `HSET`, `HDEL`, `INCR`).
#[derive(Default)]
struct Script {
    keys: Vec<String>,
    args: Vec<Vec<u8>>,
}

impl Script {
    fn key(&mut self, key: String) -> Vec<u8> {
        let i = match self.keys.iter().position(|k| *k == key) {
            Some(i) => i,
            None => {
                self.keys.push(key);
                self.keys.len() - 1
            }
        };
        (i + 1).to_string().into_bytes()
    }

    fn step(&mut self, op: &str, key: String, rest: &[&str]) {
        let k = self.key(key);
        self.args.push(op.as_bytes().to_vec());
        self.args.push(k);
        self.args.extend(rest.iter().map(|r| r.as_bytes().to_vec()));
    }
}

enum Outcome {
    Done,
    /// What the write relied on has changed.
    Conflict,
    /// A unique value another row has.
    Taken(String),
}

/// A table inside a transaction: its rows as they were read, and what was done to them since.
#[derive(Clone)]
struct Held {
    model: Model,
    table: Table,
    /// The version of the table when it was read.
    version: String,
    /// The rows as they were read, by id.
    original: Rc<HashMap<i64, String>>,
    /// The ids written, changed or removed.
    changed: BTreeSet<i64>,
}

/// What changes rows: columns, the cells they get, and the numbers added to some columns.
type Change<'a> = (&'a [String], &'a [Cell], &'a [(String, Cell)]);

/// How many times a write that found its rows changed by another client reads them again.
const RETRIES: usize = 32;
/// How many rows one script changes: a larger write goes in several.
const CHUNK: usize = 500;

pub struct Redis {
    conn: Conn,
    prefix: String,
    /// Inside a transaction: the tables it has read.
    held: Option<HashMap<String, Held>>,
    /// The tables as they were when each savepoint started.
    saved: Vec<HashMap<String, Held>>,
}

impl Redis {
    pub fn open(url: &str) -> Result<Redis, String> {
        let address = Address::parse(url)?;
        let conn = Conn::open(&address)?;
        Ok(Redis { conn, prefix: address.prefix, held: None, saved: Vec::new() })
    }

    fn rows_key(&self, table: &str) -> String {
        format!("{}:{{{table}}}:rows", self.prefix)
    }

    fn seq_key(&self, table: &str) -> String {
        format!("{}:{{{table}}}:seq", self.prefix)
    }

    fn version_key(&self, table: &str) -> String {
        format!("{}:{{{table}}}:ver", self.prefix)
    }

    fn unique_key(&self, table: &str, column: &str) -> String {
        format!("{}:{{{table}}}:u:{column}", self.prefix)
    }

    fn run(&mut self, script: Script) -> Result<Outcome, String> {
        let reply = self.conn.apply(&script.keys, &script.args)?.into_array();
        Ok(match reply.first().map(Reply::text).as_deref() {
            Some("ok") => Outcome::Done,
            Some("taken") => Outcome::Taken(reply.get(1).map(Reply::text).unwrap_or_default()),
            _ => Outcome::Conflict,
        })
    }

    /// The rows the query may keep, as texts: the ones of the ids it asks for, or all of them.
    fn fetch(&mut self, m: &Model, q: &Query) -> Result<Vec<String>, String> {
        let key = self.rows_key(&m.table);
        let reply = match q.only_ids() {
            Some(ids) if ids.is_empty() => return Ok(Vec::new()),
            Some(ids) => {
                let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
                let mut args: Vec<&[u8]> = vec![b"HMGET", key.as_bytes()];
                args.extend(ids.iter().map(|i| i.as_bytes()));
                self.conn.call(&args)?.ok()?
            }
            None => self.conn.call(&[b"HVALS", key.as_bytes()])?.ok()?,
        };
        Ok(reply.into_array().iter().filter(|r| matches!(r, Reply::Data(_))).map(Reply::text).collect())
    }

    /// The table of a model inside the transaction, read (with its version) the first time.
    fn hold(&mut self, m: &Model) -> Result<&mut Held, String> {
        let known = self.held.as_ref().is_some_and(|h| h.contains_key(&m.table));
        if !known {
            let keys = [self.version_key(&m.table), self.rows_key(&m.table)];
            let reply = self.conn.eval(LOAD, &keys, &[])?.into_array();
            let version = reply.first().map(Reply::text).unwrap_or_default();
            let rows: Vec<String> = reply.into_iter().nth(1).map(Reply::into_array).unwrap_or_default().iter().map(Reply::text).collect();
            let table = table_of(m, rows.iter().map(String::as_str));
            let original = rows.into_iter().filter_map(|text| decode(m, &text).map(|(id, _)| (id, text))).collect();
            let held = Held { model: m.clone(), table, version, original: Rc::new(original), changed: BTreeSet::new() };
            self.held.get_or_insert_with(HashMap::new).insert(m.table.clone(), held);
        }
        Ok(self.held.as_mut().and_then(|h| h.get_mut(&m.table)).expect("the table was just read"))
    }

    /// Adds to a script what changes the row `id` from `old` to `new` (either may be missing).
    fn write_row(&self, s: &mut Script, m: &Model, id: i64, old: Option<&str>, new: Option<&[Cell]>, check: bool) {
        let rows = self.rows_key(&m.table);
        let id_text = id.to_string();
        if check {
            // The row is still what was read (or still missing).
            s.step("E", rows.clone(), &[&id_text, old.unwrap_or("")]);
        }
        // The unique values the row had, and the ones it has now.
        let before = old.and_then(|o| table_of(m, [o]).row(m, id)).map(|r| uniques(m, &r)).unwrap_or_default();
        let after = new.map(|r| uniques(m, r)).unwrap_or_default();
        for (column, value) in &after {
            if !before.contains(&(column.clone(), value.clone())) {
                if check {
                    s.step("A", self.unique_key(&m.table, column), &[value, &id_text]);
                }
                s.step("HSET", self.unique_key(&m.table, column), &[value, &id_text]);
            }
        }
        for (column, value) in &before {
            if !after.contains(&(column.clone(), value.clone())) {
                s.step("HDEL", self.unique_key(&m.table, column), &[value]);
            }
        }
        match new {
            Some(row) => s.step("HSET", rows, &[&id_text, &encode(m, id, row, old)]),
            None => s.step("HDEL", rows, &[&id_text]),
        }
    }

    /// Changes or removes the rows of a query, outside a transaction: read,
    /// then written by a script that checks they are still as they were read.
    fn rewrite(&mut self, m: &Model, q: &Query, change: Option<Change<'_>>) -> Result<i64, String> {
        for _ in 0..RETRIES {
            let texts = self.fetch(m, q)?;
            let mut table = table_of(m, texts.iter().map(String::as_str));
            let original: HashMap<i64, &str> = texts.iter().filter_map(|t| decode(m, t).map(|(id, _)| (id, t.as_str()))).collect();
            let ids = match change {
                Some((cols, cells, adds)) => table.adjust(q, cols, cells, adds),
                None => table.ids(q),
            };
            if ids.is_empty() {
                return Ok(0);
            }
            let mut conflict = false;
            for chunk in ids.chunks(CHUNK) {
                let mut s = Script::default();
                for id in chunk {
                    let new = change.and_then(|_| table.row(m, *id));
                    self.write_row(&mut s, m, *id, original.get(id).copied(), new.as_deref(), true);
                }
                s.step("INCR", self.version_key(&m.table), &[]);
                match self.run(s)? {
                    Outcome::Done => {}
                    Outcome::Taken(v) => return Err(taken(&v)),
                    Outcome::Conflict => {
                        conflict = true;
                        break;
                    }
                }
            }
            if !conflict {
                return Ok(ids.len() as i64);
            }
        }
        Err(tr(
            "Redis: the rows kept being changed by other clients while they were written: try again",
            "Redis : les lignes n'ont cessé d'être changées par d'autres clients pendant leur écriture : réessayez",
        ))
    }

    /// Sends what the transaction wrote, in one script that first checks
    /// that no table it used has changed since it was read.
    fn commit(&mut self, held: HashMap<String, Held>) -> Result<(), String> {
        if held.values().all(|h| h.changed.is_empty()) {
            return Ok(());
        }
        let mut s = Script::default();
        for (name, h) in &held {
            s.step("V", self.version_key(name), &[&h.version]);
        }
        for (name, h) in &held {
            for id in &h.changed {
                let new = h.table.row(&h.model, *id);
                self.write_row(&mut s, &h.model, *id, h.original.get(id).map(String::as_str), new.as_deref(), false);
            }
            if !h.changed.is_empty() {
                s.step("INCR", self.version_key(name), &[]);
            }
        }
        match self.run(s)? {
            Outcome::Done => Ok(()),
            _ => {
                super::note_conflict();
                Err(tr(
                    "Redis: another client changed the tables of the transaction while it ran: nothing was written",
                    "Redis : un autre client a changé les tables de la transaction pendant qu'elle s'exécutait : rien n'a été écrit",
                ))
            }
        }
    }
}

/// Inside a transaction: whether another row already has one of the unique values being written.
fn check_unique(h: &Held, cols: &[String], cells: &[Cell], ids: &[i64]) -> Result<(), String> {
    for f in h.model.fields.iter().filter(|f| f.unique) {
        let Some(value) = cols.iter().position(|c| *c == f.name).map(|i| &cells[i]).filter(|c| !matches!(c, Cell::Null)) else {
            continue;
        };
        let same = h.table.ids(&Query::eq(&f.name, value.clone()));
        if ids.len() > 1 || same.iter().any(|id| !ids.contains(id)) {
            return Err(taken(&value.as_text()));
        }
    }
    Ok(())
}

impl Backend for Redis {
    fn kind(&self) -> &'static str {
        "redis"
    }

    fn migrate(&mut self, m: &Model) -> Result<(), String> {
        self.conn.call(&[b"SADD", format!("{}:tables", self.prefix).as_bytes(), m.table.as_bytes()])?.ok()?;
        // A field that became unique after rows were written: its values are noted now.
        for (name, _) in unique_names(m) {
            let key = self.unique_key(&m.table, &name);
            if self.conn.call(&[b"EXISTS", key.as_bytes()])?.ok()? != Reply::Int(0) {
                continue;
            }
            for text in self.fetch(m, &Query::default())? {
                // The number each row is kept by, and the row as the model reads it.
                let Some((id, _)) = decode(m, &text) else { continue };
                let Some(row) = table_of(m, [text.as_str()]).row(m, id) else { continue };
                if let Some((_, value)) = uniques(m, &row).into_iter().find(|(c, _)| *c == name) {
                    self.conn.call(&[b"HSETNX", key.as_bytes(), value.as_bytes(), id.to_string().as_bytes()])?.ok()?;
                }
            }
        }
        Ok(())
    }

    fn select(&mut self, m: &Model, q: &Query) -> Result<Vec<Row>, String> {
        if self.held.is_some() {
            return Ok(self.hold(m)?.table.select(m, q));
        }
        let rows = self.fetch(m, q)?;
        Ok(table_of(m, rows.iter().map(String::as_str)).select(m, q))
    }

    fn aggregate(&mut self, m: &Model, q: &Query, func: &str, column: &str) -> Result<Cell, String> {
        if self.held.is_some() {
            return Ok(self.hold(m)?.table.aggregate(q, func, column));
        }
        if func == "count" && q.is_all() {
            let key = self.rows_key(&m.table);
            return self.conn.call(&[b"HLEN", key.as_bytes()])?.ok().map(|r| match r {
                Reply::Int(n) => Cell::Int(n),
                _ => Cell::Int(0),
            });
        }
        let rows = self.fetch(m, q)?;
        Ok(table_of(m, rows.iter().map(String::as_str)).aggregate(q, func, column))
    }

    fn insert(&mut self, m: &Model, cols: &[String], cells: Vec<Cell>) -> Result<Row, String> {
        // The id is made by Redis even inside a transaction: no other client gets the same.
        let key = self.seq_key(&m.table);
        let Reply::Int(id) = self.conn.call(&[b"INCR", key.as_bytes()])?.ok()? else {
            return Err("Redis: INCR did not give a number".into());
        };
        if self.held.is_some() {
            let h = self.hold(m)?;
            check_unique(h, cols, &cells, &[id])?;
            h.changed.insert(id);
            return Ok(h.table.insert_as(id, m, cols, cells));
        }
        let row = Table::of(m).insert_as(id, m, cols, cells);
        let mut s = Script::default();
        self.write_row(&mut s, m, id, None, Some(&row), true);
        s.step("INCR", self.version_key(&m.table), &[]);
        match self.run(s)? {
            Outcome::Done => Ok(row),
            Outcome::Taken(v) => Err(taken(&v)),
            Outcome::Conflict => Err(format!("Redis: the row {id} of `{}` already exists", m.table)),
        }
    }

    fn update(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>) -> Result<i64, String> {
        self.adjust(m, q, cols, cells, &[])
    }

    /// The rows are read, changed here, and written by a script that first
    /// checks they are still as they were read (or, in a transaction, that
    /// their table has not changed): a number is added to what the row
    /// holds when it is written, never to an older value.
    fn adjust(&mut self, m: &Model, q: &Query, cols: &[String], cells: Vec<Cell>, adds: &[(String, Cell)]) -> Result<i64, String> {
        if self.held.is_some() {
            let h = self.hold(m)?;
            let ids = h.table.ids(q);
            check_unique(h, cols, &cells, &ids)?;
            h.table.adjust(q, cols, &cells, adds);
            h.changed.extend(ids.iter().copied());
            return Ok(ids.len() as i64);
        }
        self.rewrite(m, q, Some((cols, &cells, adds)))
    }

    fn delete(&mut self, m: &Model, q: &Query) -> Result<i64, String> {
        if self.held.is_some() {
            let h = self.hold(m)?;
            let ids = h.table.delete(q);
            h.changed.extend(ids.iter().copied());
            return Ok(ids.len() as i64);
        }
        self.rewrite(m, q, None)
    }

    fn begin(&mut self, depth: usize) -> Result<(), String> {
        if depth == 0 {
            self.held = Some(HashMap::new());
            self.saved.clear();
        } else {
            self.saved.push(self.held.clone().unwrap_or_default());
        }
        Ok(())
    }

    fn finish(&mut self, depth: usize, commit: bool) -> Result<(), String> {
        if depth > 0 {
            // A savepoint undone: the tables as they were when it started.
            if let (Some(saved), false) = (self.saved.pop(), commit) {
                self.held = Some(saved);
            }
            return Ok(());
        }
        self.saved.clear();
        match (self.held.take(), commit) {
            (Some(held), true) => self.commit(held),
            _ => Ok(()),
        }
    }

    fn matches_words(&self) -> bool {
        true
    }

    fn documents(&self) -> bool {
        true
    }

    fn ping(&mut self) -> Result<(), String> {
        self.conn.call(&[b"PING"])?.ok().map(|_| ())
    }

    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        Some(self)
    }
}

// ----- the key-value store ----------------------------------------------

/// A counter and, when this call creates it, its expiry: in one step.
const COUNT: &str = "local had = redis.call('EXISTS', KEYS[1]) \
local v = redis.call('INCRBY', KEYS[1], ARGV[1]) \
if had == 0 and ARGV[2] ~= '' then redis.call('PEXPIRE', KEYS[1], ARGV[2]) end \
return v";

/// The keys of the store are Redis's own, under `<prefix>:kv:` (see [`crate::kv`]).
impl crate::kv::Commands for Redis {
    fn command(&mut self, args: &[&str]) -> Result<crate::kv::Reply, String> {
        let key = format!("{}:kv:{}", self.prefix, args.get(1).copied().unwrap_or_default());
        let mut all: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
        if all.len() > 1 {
            all[1] = key.as_bytes();
        }
        fn told(r: Reply) -> crate::kv::Reply {
            match r {
                Reply::Int(n) => crate::kv::Reply::Int(n),
                Reply::Nil => crate::kv::Reply::Nil,
                Reply::Array(items) => crate::kv::Reply::List(items.into_iter().map(told).collect()),
                other => crate::kv::Reply::Text(other.text()),
            }
        }
        self.conn.call(&all)?.ok().map(told)
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        let name = format!("{}:kv:{key}", self.prefix);
        let ttl = ttl_ms.map(|t| t.max(1).to_string()).unwrap_or_default();
        match self.conn.eval(COUNT, &[name], &[by.to_string().into_bytes(), ttl.into_bytes()]) {
            Ok(Reply::Int(n)) => Ok(n),
            Ok(_) => Err("Redis: a counter without a value".into()),
            Err(e) if e.contains("not an integer") => Err(crate::kv::not_a_number(key)),
            Err(e) => Err(e),
        }
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let base = format!("{}:kv:", self.prefix);
        // `SCAN` reads a pattern: the characters that mean something in one stand for themselves.
        let mut pattern = String::with_capacity(base.len() + prefix.len() + 1);
        for c in base.chars().chain(prefix.chars()) {
            if matches!(c, '*' | '?' | '[' | ']' | '\\') {
                pattern.push('\\');
            }
            pattern.push(c);
        }
        pattern.push('*');
        let mut keys = Vec::new();
        let mut cursor = "0".to_string();
        loop {
            let mut reply =
                self.conn.call(&[b"SCAN", cursor.as_bytes(), b"MATCH", pattern.as_bytes(), b"COUNT", b"1000"])?.ok()?.into_array();
            let found = reply.pop().map(Reply::into_array).unwrap_or_default();
            cursor = reply.pop().map(|r| r.text()).unwrap_or_else(|| "0".into());
            keys.extend(found.iter().filter_map(|k| k.text().strip_prefix(&base).map(str::to_string)));
            if cursor == "0" {
                return Ok(keys);
            }
        }
    }

    fn clear(&mut self) -> Result<i64, String> {
        let keys = crate::kv::Commands::keys(self, "")?;
        let mut deleted = 0;
        for chunk in keys.chunks(500) {
            let names: Vec<String> = chunk.iter().map(|k| format!("{}:kv:{k}", self.prefix)).collect();
            let mut all: Vec<&[u8]> = vec![b"DEL"];
            all.extend(names.iter().map(|n| n.as_bytes()));
            if let Reply::Int(n) = self.conn.call(&all)?.ok()? {
                deleted += n;
            }
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Field;
    use super::*;

    #[test]
    fn addresses() {
        let a = Address::parse("redis://localhost").unwrap();
        assert_eq!((a.host.as_str(), a.port, a.tls, a.database, a.prefix.as_str()), ("localhost", 6379, false, None, "facile"));
        let a = Address::parse("rediss://ada:p%40ss@cache.example.com:6380/3?prefix=boutique#insecure").unwrap();
        assert_eq!(
            a,
            Address {
                tls: true,
                verify: false,
                host: "cache.example.com".into(),
                port: 6380,
                user: Some("ada".into()),
                password: Some("p@ss".into()),
                database: Some(3),
                prefix: "boutique".into(),
            }
        );
        // The certificate is checked, unless the address says not to: with `#insecure`, or in the options.
        let checked = |url: &str| Address::parse(url).unwrap().verify;
        assert!(checked("rediss://cache.example.com") && checked("rediss://cache.example.com?insecure=false"));
        assert!(!checked("rediss://cache.example.com?insecure=true") && !checked("rediss://cache.example.com/1?prefix=a&insecure=1"));
        // A password alone; an IPv6 address.
        let a = Address::parse("redis://:secret@[::1]:7000/").unwrap();
        assert_eq!((a.user, a.password.as_deref(), a.host.as_str(), a.port), (None, Some("secret"), "::1", 7000));
        assert!(Address::parse("redis://host:port").unwrap_err().contains("redis://"));
        assert!(Address::parse("redis:///1").is_err());
    }

    #[test]
    fn answers() {
        let read = |bytes: &[u8]| read_reply(&mut std::io::Cursor::new(bytes.to_vec()));
        assert_eq!(read(b"+OK\r\n").unwrap(), Reply::Data(b"OK".to_vec()));
        assert_eq!(read(b":-12\r\n").unwrap(), Reply::Int(-12));
        assert_eq!(read(b"$-1\r\n").unwrap(), Reply::Nil);
        assert_eq!(read(b"$5\r\nli\r\nt\r\n").unwrap(), Reply::Data(b"li\r\nt".to_vec()));
        assert_eq!(read(b"-ERR no\r\n").unwrap(), Reply::Error("ERR no".into()));
        assert_eq!(
            read(b"*3\r\n$1\r\na\r\n*1\r\n:1\r\n$-1\r\n").unwrap(),
            Reply::Array(vec![Reply::Data(b"a".to_vec()), Reply::Array(vec![Reply::Int(1)]), Reply::Nil])
        );
        // An answer cut short is an error of the connection, not an empty answer.
        assert!(read(b"$5\r\nli").is_err());
        assert!(read(b"+OK").is_err());
    }

    /// With a server (`FACILE_TEST_REDIS`): a connection that was lost is opened again.
    #[test]
    fn a_lost_connection_is_opened_again() {
        let Ok(url) = std::env::var("FACILE_TEST_REDIS") else {
            eprintln!("FACILE_TEST_REDIS is not set: not tested");
            return;
        };
        let mut db = Redis::open(&url).unwrap();
        db.ping().unwrap();
        match db.conn.stream.get_ref() {
            Stream::Plain(tcp) => tcp.shutdown(std::net::Shutdown::Both).unwrap(),
            #[cfg(feature = "tls")]
            Stream::Tls(s) => s.sock.shutdown(std::net::Shutdown::Both).unwrap(),
        }
        // The command fails on the dead connection, and is sent again on a new one.
        db.ping().unwrap();
        assert!(!db.conn.apply.is_empty(), "the script of writes is known to the new connection");
        // An error of the server is not a lost connection: said, and the connection goes on.
        // (A key of its own, written as a text: the test does not count on what other tests left.)
        db.conn.call(&[b"SET", b"facile_test:wrong_type", b"x"]).unwrap().ok().unwrap();
        let e = db.conn.call(&[b"HGET", b"facile_test:wrong_type", b"x"]).unwrap().ok().unwrap_err();
        assert!(e.starts_with("Redis: WRONGTYPE"), "{e}");
        db.conn.call(&[b"DEL", b"facile_test:wrong_type"]).unwrap().ok().unwrap();
        db.ping().unwrap();
    }

    fn model() -> Model {
        let field = |name: &str, kind, unique| Field {
            name: name.into(),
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
            table: "gens".into(),
            fields: vec![
                field("nom", Kind::Text, true),
                field("age", Kind::Int, false),
                field("poids", Kind::Float, false),
                field("actif", Kind::Bool, false),
                field("tags", Kind::Json, false),
            ],
            has_many: vec![],
            timestamps: false,
            ..Default::default()
        }
    }

    #[test]
    fn rows_as_json() {
        let m = model();
        let row = vec![Cell::Int(7), Cell::Text("Ada".into()), Cell::Int(36), Cell::Null, Cell::Bool(true), Cell::Text("[\"a\",1]".into())];
        let text = encode(&m, 7, &row, None);
        assert_eq!(text, r#"{"id":7,"nom":"Ada","age":36,"actif":true,"tags":["a",1]}"#);
        let t = table_of(&m, [text.as_str()]);
        assert_eq!(t.row(&m, 7).unwrap(), row);
        assert_eq!(uniques(&m, &row), vec![("nom".to_string(), "Ada".to_string())]);
        // A change keeps what the model does not know of the row, and drops what became empty.
        let changed = vec![Cell::Int(7), Cell::Text("Ada".into()), Cell::Null, Cell::Float(1.5), Cell::Bool(false), Cell::Null];
        let text = encode(&m, 7, &changed, Some(r#"{"id":7,"nom":"Ada","age":36,"ailleurs":"x","tags":[1]}"#));
        assert_eq!(text, r#"{"id":7,"nom":"Ada","ailleurs":"x","poids":1.5,"actif":false}"#);
        // A whole number in a float column, a number written as text: read as the column says.
        let t = table_of(&m, [r#"{"id":1,"poids":2,"age":"41","actif":1}"#]);
        assert_eq!(t.row(&m, 1).unwrap(), vec![Cell::Int(1), Cell::Null, Cell::Int(41), Cell::Float(2.0), Cell::Bool(true), Cell::Null]);
    }

    #[test]
    fn scripts_name_their_keys_once() {
        let mut s = Script::default();
        s.step("E", "k:rows".into(), &["1", "{}"]);
        s.step("HSET", "k:u".into(), &["Ada", "1"]);
        s.step("HSET", "k:rows".into(), &["1", "{\"id\":1}"]);
        assert_eq!(s.keys, vec!["k:rows".to_string(), "k:u".to_string()]);
        let args: Vec<String> = s.args.iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect();
        assert_eq!(args, ["E", "1", "1", "{}", "HSET", "2", "Ada", "1", "HSET", "1", "1", "{\"id\":1}"]);
    }
}
