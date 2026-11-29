//! A Nuage DB server, over HTTP: its SQL (`POST /v1/sql`), its transactions
//! (`POST /v1/transactions`, then each statement with the transaction's
//! header), its branches, its key-value store (`/v1/kv`) and, with the
//! management token, its applications (`/api/apps`).
//!
//! The token goes in the `Authorization` header of each request, never in
//! an address, a message or a log.

use std::collections::HashMap;
use std::sync::Mutex;

use facile_core::util::tr;
use serde_json::{json, Value as Json};

use super::http::{percent, Address, Answer as Http, Client};
use super::{Answer, Failure, Transport, Why};
use crate::kv::{Commands, Reply};
use crate::orm::{Cell, Row};

const BRANCH_HEADER: &str = "nuage-branch";
const TRANSACTION_HEADER: &str = "nuage-transaction";

/// The branches this process made sure exist (once for all the workers).
static BRANCHES: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub struct Server {
    http: Client,
    branch: Option<String>,
    /// The open transaction, as the server names it.
    transaction: Option<String>,
    /// The columns of the statements a transaction asked the names of.
    names: HashMap<String, Vec<String>>,
}

/// What a server says when it refuses: `{"error": {"kind", "message"}}`.
fn refusal(a: &Http) -> (String, String) {
    let j: Option<Json> = serde_json::from_slice(&a.body).ok();
    let e = j.as_ref().and_then(|j| j.get("error"));
    let text = |k: &str| e.and_then(|e| e.get(k)).and_then(Json::as_str).unwrap_or_default().to_string();
    let message = match text("message") {
        m if !m.is_empty() => m,
        _ => {
            let body = String::from_utf8_lossy(&a.body);
            if body.trim().is_empty() {
                format!("HTTP {}", a.status)
            } else {
                body.chars().take(300).collect()
            }
        }
    };
    (text("kind"), message)
}

fn failure(a: &Http) -> Failure {
    let (kind, message) = refusal(a);
    let why = match kind.as_str() {
        "conflict" | "stale_row" => Why::Conflict,
        "no_such_table" => Why::NoTable,
        _ => Why::Other,
    };
    let message = match (a.status, kind.as_str()) {
        (401 | 403, _) => tr(
            &format!("the Nuage DB server refuses the token: {message} (check NUAGE_TOKEN)"),
            &format!("le serveur Nuage DB refuse le jeton : {message} (vérifiez NUAGE_TOKEN)"),
        ),
        // The same words as the engine's, which the ORM reads to say which value is taken.
        (_, "unique_violation") => format!("unique constraint violated ({message})"),
        (_, "transaction_finished") => tr(
            "the Nuage DB server gave up this transaction: it was left without a statement for too long (30 seconds, unless the server says otherwise). Keep slow work out of `db.transaction`",
            "le serveur Nuage DB a abandonné cette transaction : elle est restée trop longtemps sans instruction (30 secondes, sauf réglage du serveur). Gardez le travail lent hors de `db.transaction`",
        ),
        _ => format!("Nuage DB: {message}"),
    };
    Failure { why, message }
}

/// Whether a statement changes nothing: one `SELECT`, alone in its text.
/// When in doubt, no: a statement taken for a write is only never sent twice.
fn only_reads(text: &str) -> bool {
    let t = text.trim().trim_end_matches(';').trim_end();
    let first = t.trim_start_matches(|c: char| c == '(' || c.is_whitespace());
    let word = first.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
    word.eq_ignore_ascii_case("select") && !t.contains(';')
}

/// The commands of the store that change nothing.
fn command_reads(args: &[&str]) -> bool {
    args.first().is_some_and(|c| ["GET", "EXISTS", "PTTL", "TTL", "KEYS"].iter().any(|r| r.eq_ignore_ascii_case(c)))
}

/// A cell as plain JSON (what `/v1/sql` and the store read).
fn plain(c: &Cell) -> Json {
    match c {
        Cell::Null => Json::Null,
        Cell::Int(n) => json!(n),
        Cell::Float(f) => json!(f),
        Cell::Text(s) => json!(s),
        Cell::Bool(b) => json!(b),
    }
}

/// A cell as the protocol of statements writes a value: a float says it is one.
fn wire(c: &Cell) -> Json {
    match c {
        Cell::Float(f) if f.is_finite() => json!({ "f64": f }),
        Cell::Float(_) => Json::Null,
        c => plain(c),
    }
}

/// A value read from either form: plain, or tagged (`{"f64": 1.5}`, `{"json": ...}`, `{"date": "..."}`).
fn cell(j: Json) -> Cell {
    match j {
        Json::Null => Cell::Null,
        Json::Bool(b) => Cell::Bool(b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Cell::Int(i),
            None => Cell::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Cell::Text(s),
        Json::Object(map) if map.len() == 1 => {
            let (tag, v) = map.into_iter().next().expect("one field");
            match (tag.as_str(), v) {
                ("i32", Json::Number(n)) => Cell::Int(n.as_i64().unwrap_or(0)),
                ("f64", Json::Number(n)) => Cell::Float(n.as_f64().unwrap_or(0.0)),
                ("f64", Json::String(s)) => Cell::Float(match s.as_str() {
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    _ => f64::NAN,
                }),
                ("json", v) => Cell::Text(v.to_string()),
                (_, Json::String(s)) => Cell::Text(s),
                (tag, v) => Cell::Text(json!({ tag: v }).to_string()),
            }
        }
        other => Cell::Text(other.to_string()),
    }
}

fn rows_of(j: Option<Json>) -> Vec<Row> {
    match j {
        Some(Json::Array(rows)) => rows
            .into_iter()
            .map(|r| match r {
                Json::Array(cells) => cells.into_iter().map(cell).collect(),
                other => vec![cell(other)],
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn id_of(j: Option<&Json>) -> Option<i64> {
    match j {
        Some(Json::Number(n)) => n.as_i64(),
        Some(Json::Object(map)) => map.get("i32").and_then(Json::as_i64),
        _ => None,
    }
}

/// One result of `/v1/sql`: `{"columns", "rows"}` and/or `{"rows_affected", "last_insert_id"}`.
fn result(mut j: Json, into: &mut Answer) {
    if let Some(Json::Array(columns)) = j.get_mut("columns").map(Json::take) {
        into.columns = columns.into_iter().filter_map(|c| c.as_str().map(str::to_string)).collect();
        into.rows = rows_of(j.get_mut("rows").map(Json::take));
    }
    into.affected += j.get("rows_affected").and_then(Json::as_i64).unwrap_or(0);
    if let Some(id) = id_of(j.get("last_insert_id")) {
        into.last_id = Some(id);
    }
}

impl Server {
    /// Connects, checks the token, and makes the branch if it is missing.
    pub fn open(url: &str, token: Option<String>, branch: Option<String>) -> Result<Server, String> {
        let address = Address::parse(url)?;
        let shown = address.display();
        let mut s = Server { http: Client::new(address, token), branch: None, transaction: None, names: HashMap::new() };
        let a = s.http.request("GET", "/v1/ping", &[], b"")?;
        if a.status != 200 {
            let (_, message) = refusal(&a);
            return Err(match a.status {
                401 | 403 => tr(
                    &format!("the Nuage DB server {shown} refuses the token: {message} (set NUAGE_TOKEN to a token of the application: `facile nuage create`)"),
                    &format!("le serveur Nuage DB {shown} refuse le jeton : {message} (mettez dans NUAGE_TOKEN un jeton de l'application : `facile nuage create`)"),
                ),
                _ => tr(
                    &format!("{shown} does not answer as a Nuage DB server (HTTP {}): {message}", a.status),
                    &format!("{shown} ne répond pas comme un serveur Nuage DB (HTTP {}) : {message}", a.status),
                ),
            });
        }
        if let Some(name) = branch.filter(|b| b != "main") {
            s.ensure_branch(&name, &shown)?;
            s.branch = Some(name);
        }
        Ok(s)
    }

    /// The branch exists, or is made from the main database.
    fn ensure_branch(&mut self, name: &str, shown: &str) -> Result<(), String> {
        let known = format!("{shown}#{name}");
        let mut made = BRANCHES.lock().unwrap_or_else(|e| e.into_inner());
        if made.contains(&known) {
            return Ok(());
        }
        let a = self.http.request("GET", "/v1/branches", &[], b"")?;
        if a.status != 200 {
            return Err(failure(&a).message);
        }
        let list: Json = serde_json::from_slice(&a.body).unwrap_or(Json::Null);
        let exists = list
            .get("branches")
            .and_then(Json::as_array)
            .is_some_and(|l| l.iter().any(|b| b.get("name").and_then(Json::as_str) == Some(name)));
        if !exists {
            let a = self.http.request("POST", "/v1/branches", &[], json!({ "name": name }).to_string().as_bytes())?;
            // Another instance of the application may have made it meanwhile.
            if !(200..300).contains(&a.status) && a.status != 409 {
                let (_, message) = refusal(&a);
                return Err(tr(
                    &format!("the branch `{name}` (NUAGE_BRANCH) could not be made on {shown}: {message}"),
                    &format!("la branche `{name}` (NUAGE_BRANCH) n'a pas pu être créée sur {shown} : {message}"),
                ));
            }
        }
        made.push(known);
        Ok(())
    }

    /// A request on the database: with the branch, and the transaction when
    /// asked. `reads` says it changes nothing: if its connection is lost,
    /// the client may send it again (see [`Client::read`]).
    fn send(&mut self, method: &str, path: &str, in_transaction: bool, body: &[u8], reads: bool) -> Result<Http, Failure> {
        let mut headers: Vec<(&str, &str)> = Vec::with_capacity(2);
        if let Some(b) = &self.branch {
            headers.push((BRANCH_HEADER, b));
        }
        if let (true, Some(t)) = (in_transaction, &self.transaction) {
            headers.push((TRANSACTION_HEADER, t));
        }
        let answer = if reads { self.http.read(method, path, &headers, body) } else { self.http.request(method, path, &headers, body) };
        answer.map_err(Failure::other)
    }

    fn ok(a: Http) -> Result<Json, Failure> {
        if !(200..300).contains(&a.status) {
            return Err(failure(&a));
        }
        serde_json::from_slice(&a.body).map_err(|e| Failure::other(format!("Nuage DB: an answer that is not JSON ({e})")))
    }

    fn sql(&mut self, text: &str, params: &[Cell]) -> Result<Answer, Failure> {
        let body = json!({ "sql": text, "params": params.iter().map(plain).collect::<Vec<_>>(), "arrays": true });
        let mut j = Self::ok(self.send("POST", "/v1/sql", false, body.to_string().as_bytes(), only_reads(text))?)?;
        let mut answer = Answer::default();
        match j.get_mut("results").map(Json::take) {
            // Several statements in one text: the rows of the last one that gives some.
            Some(Json::Array(list)) => list.into_iter().for_each(|r| result(r, &mut answer)),
            _ => result(j, &mut answer),
        }
        Ok(answer)
    }
}

impl Transport for Server {
    fn run(&mut self, text: &str, params: &[Cell], rows: bool) -> Result<Answer, Failure> {
        if self.transaction.is_none() {
            return self.sql(text, params);
        }
        let body = json!({ "query": { "raw": text, "params": params.iter().map(wire).collect::<Vec<_>>() } });
        let path = if rows { "/v1/fetch" } else { "/v1/execute" };
        let mut j = Self::ok(self.send("POST", path, true, body.to_string().as_bytes(), only_reads(text))?)?;
        Ok(if rows {
            Answer { rows: rows_of(j.get_mut("rows").map(Json::take)), ..Answer::default() }
        } else {
            Answer {
                affected: j.get("rowsAffected").and_then(Json::as_i64).unwrap_or(0),
                last_id: id_of(j.get("lastInsertId")),
                ..Answer::default()
            }
        })
    }

    /// `POST /v1/branches/<name>/reset`, `DELETE /v1/branches/<name>`.
    fn branch(&mut self, name: &str, delete: bool) -> Result<bool, String> {
        let plain = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !plain || name == "main" {
            return Err(tr(
                &format!("`{name}` is not a branch to reset or delete: a name of letters, digits, `-`, `_` and `.`, and not `main`"),
                &format!("`{name}` n'est pas une branche à remettre à zéro ou supprimer : un nom de lettres, chiffres, `-`, `_` et `.`, et pas `main`"),
            ));
        }
        if delete && self.branch.as_deref() == Some(name) {
            return Err(tr(
                &format!("the branch `{name}` is the one this application runs on (NUAGE_BRANCH): it is not deleted from inside"),
                &format!("la branche `{name}` est celle sur laquelle tourne cette application (NUAGE_BRANCH) : elle ne se supprime pas de l'intérieur"),
            ));
        }
        let a = match delete {
            true => self.http.request("DELETE", &format!("/v1/branches/{name}"), &[], b"")?,
            false => self.http.request("POST", &format!("/v1/branches/{name}/reset"), &[], b"")?,
        };
        if delete {
            // Asked for again, it is made again.
            let shown = self.http.shown();
            BRANCHES.lock().unwrap_or_else(|e| e.into_inner()).retain(|known| *known != format!("{shown}#{name}"));
        }
        match a.status {
            200..=299 => Ok(true),
            404 => Ok(false),
            _ => Err(failure(&a).message),
        }
    }

    /// The columns of a `SELECT`, asked outside the transaction: the same
    /// statement around which nothing is read (`LIMIT 0`). Kept by its text.
    fn names(&mut self, text: &str, params: &[Cell]) -> Option<Vec<String>> {
        if let Some(n) = self.names.get(text) {
            return Some(n.clone());
        }
        let first: String = text.trim_start().chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        if !first.eq_ignore_ascii_case("select") {
            return None;
        }
        let probe = format!("SELECT * FROM ({}) AS facile_names LIMIT 0", text.trim().trim_end_matches(';'));
        let columns = self.sql(&probe, params).ok()?.columns;
        if columns.is_empty() {
            return None;
        }
        if self.names.len() >= 256 {
            self.names.clear();
        }
        self.names.insert(text.to_string(), columns.clone());
        Some(columns)
    }

    fn begin(&mut self) -> Result<(), Failure> {
        let j = Self::ok(self.send("POST", "/v1/transactions", false, b"", false)?)?;
        let id = j.get("id").and_then(Json::as_str).ok_or_else(|| Failure::other("Nuage DB: a transaction without a name"))?;
        self.transaction = Some(id.to_string());
        Ok(())
    }

    fn end(&mut self, commit: bool) -> Result<(), Failure> {
        let Some(id) = self.transaction.take() else { return Ok(()) };
        let path = format!("/v1/transactions/{}/{}", percent(&id), if commit { "commit" } else { "rollback" });
        match Self::ok(self.send("POST", &path, false, b"", false)?) {
            Ok(_) => Ok(()),
            // Undoing a transaction the server already forgot is done.
            Err(_) if !commit => Ok(()),
            Err(f) => Err(f),
        }
    }

    fn ping(&mut self) -> Result<(), String> {
        let a = self.send("GET", "/v1/ping", false, b"", true).map_err(|f| f.message)?;
        if a.status == 200 {
            Ok(())
        } else {
            Err(failure(&a).message)
        }
    }

    fn kv(&mut self) -> Option<&mut dyn crate::kv::Native> {
        Some(self)
    }
}

// ----- the key-value store ----------------------------------------------

fn reply(j: &Json) -> Reply {
    match j {
        Json::Null => Reply::Nil,
        Json::Number(n) => Reply::Int(n.as_i64().unwrap_or(0)),
        Json::String(s) => Reply::Text(s.clone()),
        Json::Bool(b) => Reply::Int(*b as i64),
        Json::Array(items) => Reply::List(items.iter().map(reply).collect()),
        Json::Object(_) => Reply::Nil,
    }
}

impl Server {
    /// A request on the store (it has no branches: one store per application).
    fn kv_request(&mut self, method: &str, path: &str, body: &[u8], reads: bool) -> Result<Json, String> {
        let a = if reads { self.http.read(method, path, &[], body)? } else { self.http.request(method, path, &[], body)? };
        if !(200..300).contains(&a.status) {
            return Err(failure(&a).message);
        }
        serde_json::from_slice(&a.body).map_err(|e| format!("Nuage DB: an answer that is not JSON ({e})"))
    }
}

impl Commands for Server {
    fn command(&mut self, args: &[&str]) -> Result<Reply, String> {
        let j = self.kv_request("POST", "/v1/kv", json!(args).to_string().as_bytes(), command_reads(args))?;
        match j.get("result") {
            Some(Json::Object(o)) => {
                Err(format!("Nuage DB: {}", o.get("error").and_then(Json::as_str).unwrap_or("the store refused the command")))
            }
            Some(r) => Ok(reply(r)),
            None => Ok(Reply::Nil),
        }
    }

    fn incr(&mut self, key: &str, by: i64, ttl_ms: Option<u64>) -> Result<i64, String> {
        let mut path = format!("/v1/kv/{}?incr={by}", percent(key));
        if let Some(t) = ttl_ms {
            path.push_str(&format!("&ttl={}", t.max(1) as f64 / 1000.0));
        }
        let a = self.http.request("POST", &path, &[], b"")?;
        if !(200..300).contains(&a.status) {
            let (_, message) = refusal(&a);
            return Err(if message.contains("not an integer") { crate::kv::not_a_number(key) } else { failure(&a).message });
        }
        let j: Json = serde_json::from_slice(&a.body).unwrap_or(Json::Null);
        j.get("value").and_then(Json::as_i64).ok_or_else(|| "Nuage DB: a counter without a value".to_string())
    }

    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        // `KEYS` reads a pattern: the characters that mean something in one stand for themselves.
        let mut pattern = String::with_capacity(prefix.len() + 1);
        for c in prefix.chars() {
            if matches!(c, '*' | '?' | '[' | ']' | '\\') {
                pattern.push('\\');
            }
            pattern.push(c);
        }
        pattern.push('*');
        Ok(match self.command(&["KEYS", &pattern])? {
            Reply::List(items) => items
                .into_iter()
                .filter_map(|r| match r {
                    Reply::Text(k) => Some(k),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    fn clear(&mut self) -> Result<i64, String> {
        let j = self.kv_request("DELETE", "/v1/kv", b"", false)?;
        Ok(j.get("deleted").and_then(Json::as_i64).unwrap_or(0))
    }
}

// ----- the applications of a server -------------------------------------

/// An application made on a server: its name, and the token that opens it.
#[derive(Debug, PartialEq)]
pub struct Made {
    pub name: String,
    pub url: String,
    pub token: String,
}

/// What an application is on a server: its name, its description, how many tokens open it.
#[derive(Debug, PartialEq)]
pub struct Listed {
    pub name: String,
    pub description: String,
    pub tokens: usize,
}

/// The management API of a server (`/api/apps`), with its management token.
pub struct Admin {
    http: Client,
    shown: String,
}

impl Admin {
    pub fn new(url: &str, admin_token: &str) -> Result<Admin, String> {
        let address = Address::parse(url)?;
        Ok(Admin { shown: address.display(), http: Client::new(address, Some(admin_token.to_string())) })
    }

    fn explain(&self, a: &Http, name: &str) -> String {
        let (kind, message) = refusal(a);
        let shown = &self.shown;
        match (a.status, kind.as_str()) {
            (409, _) | (_, "unique_violation") => tr(
                &format!("{shown} already has an application `{name}`: pick another name (`facile nuage create {name}-2`), or make it a new token in the server's console"),
                &format!("{shown} a déjà une application `{name}` : prenez un autre nom (`facile nuage create {name}-2`), ou créez-lui un jeton dans la console du serveur"),
            ),
            (401, _) => tr(
                &format!("{shown} refused NUAGE_ADMIN_TOKEN: use the NUAGE_ADMIN_TOKEN of the server's settings"),
                &format!("{shown} a refusé NUAGE_ADMIN_TOKEN : utilisez le NUAGE_ADMIN_TOKEN des réglages du serveur"),
            ),
            (403 | 404, _) => tr(
                &format!("{shown}: {message} (a Nuage DB server of 0.4.2 or later, with NUAGE_ADMIN_TOKEN set)"),
                &format!("{shown} : {message} (un serveur Nuage DB 0.4.2 ou plus récent, avec NUAGE_ADMIN_TOKEN défini)"),
            ),
            _ => format!("{shown}: {message}"),
        }
    }

    /// Makes an application, with a database of its own, and its first token.
    pub fn create(&mut self, name: &str, description: &str) -> Result<Made, String> {
        let body = json!({ "name": name, "description": description });
        let a = self.http.request("POST", "/api/apps", &[], body.to_string().as_bytes())?;
        if !(200..300).contains(&a.status) {
            return Err(self.explain(&a, name));
        }
        let j: Json = serde_json::from_slice(&a.body).map_err(|e| format!("{}: {e}", self.shown))?;
        let text = |v: Option<&Json>| v.and_then(Json::as_str).unwrap_or_default().to_string();
        let token = text(j.get("token"));
        if token.is_empty() {
            return Err(tr(
                &format!("{} made the application but gave no token", self.shown),
                &format!("{} a créé l'application mais n'a pas donné de jeton", self.shown),
            ));
        }
        // The address the server knows itself by, or the one it was reached at.
        let url = match text(j.get("env").and_then(|e| e.get("NUAGE_URL"))) {
            u if u.starts_with("http") => u,
            _ => self.shown.clone(),
        };
        let made = text(j.get("application").and_then(|a| a.get("name")));
        Ok(Made { name: if made.is_empty() { name.to_string() } else { made }, url, token })
    }

    /// The applications of the server.
    pub fn list(&mut self) -> Result<Vec<Listed>, String> {
        let a = self.http.request("GET", "/api/apps", &[], b"")?;
        if !(200..300).contains(&a.status) {
            return Err(self.explain(&a, ""));
        }
        let j: Json = serde_json::from_slice(&a.body).map_err(|e| format!("{}: {e}", self.shown))?;
        let list = j.get("applications").or_else(|| j.get("apps")).and_then(Json::as_array).cloned().unwrap_or_default();
        Ok(list
            .iter()
            .map(|a| Listed {
                name: a.get("name").and_then(Json::as_str).unwrap_or_default().to_string(),
                description: a.get("description").and_then(Json::as_str).unwrap_or_default().to_string(),
                tokens: a.get("tokens").and_then(Json::as_array).map_or(0, Vec::len)
                    + usize::from(a.get("env_token").or_else(|| a.get("envToken")).and_then(Json::as_bool).unwrap_or(false)),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_of_both_forms() {
        assert_eq!(cell(json!(null)), Cell::Null);
        assert_eq!(cell(json!(7)), Cell::Int(7));
        assert_eq!(cell(json!(1.5)), Cell::Float(1.5));
        assert_eq!(cell(json!({"f64": 2.0})), Cell::Float(2.0));
        assert_eq!(cell(json!({"i32": 3})), Cell::Int(3));
        assert_eq!(cell(json!({"json": ["a", 1]})), Cell::Text("[\"a\",1]".into()));
        assert_eq!(cell(json!({"date": "2026-11-01"})), Cell::Text("2026-11-01".into()));
        assert_eq!(cell(json!(true)), Cell::Bool(true));
        assert_eq!(wire(&Cell::Float(4.0)), json!({"f64": 4.0}));
        assert_eq!(wire(&Cell::Int(4)), json!(4));
        assert_eq!(plain(&Cell::Float(4.0)).to_string(), "4.0");
        let mut a = Answer::default();
        result(json!({"columns": ["id", "n"], "rows": [[1, 2.5], [2, null]], "rows_affected": 2, "last_insert_id": 2}), &mut a);
        assert_eq!(a.columns, ["id", "n"]);
        assert_eq!(a.rows, vec![vec![Cell::Int(1), Cell::Float(2.5)], vec![Cell::Int(2), Cell::Null]]);
        assert_eq!((a.affected, a.last_id), (2, Some(2)));
    }

    #[test]
    fn what_only_reads() {
        for read in ["SELECT 1", "  select * from t where a = ?;", "(SELECT a FROM t) UNION (SELECT a FROM u)", "SELECT\n* FROM t"] {
            assert!(only_reads(read), "{read}");
        }
        for write in [
            "INSERT INTO t (a) VALUES (1) RETURNING id",
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "SELECT 1; DELETE FROM t",
            "WITH gone AS (DELETE FROM t RETURNING id) SELECT * FROM gone",
            "selection",
            "",
        ] {
            assert!(!only_reads(write), "{write}");
        }
        assert!(command_reads(&["GET", "k"]) && command_reads(&["pttl", "k"]) && command_reads(&["KEYS", "*"]));
        assert!(
            !command_reads(&["SET", "k", "v"]) && !command_reads(&["DEL", "k"]) && !command_reads(&["PERSIST", "k"]) && !command_reads(&[])
        );
    }

    #[test]
    fn refusals() {
        let http = |status, body: &str| Http { status, body: body.as_bytes().to_vec(), ttl_ms: None };
        let f = failure(&http(409, r#"{"error": {"kind": "conflict", "message": "transaction conflict on table `t`", "table": "t"}}"#));
        assert_eq!(f.why, Why::Conflict);
        let f = failure(&http(404, r#"{"error": {"kind": "no_such_table", "message": "table `t` does not exist"}}"#));
        assert_eq!((f.why, f.message.as_str()), (Why::NoTable, "Nuage DB: table `t` does not exist"));
        let f = failure(&http(409, r#"{"error": {"kind": "unique_violation", "message": "unique constraint violated on `t.nom`"}}"#));
        assert!(f.why == Why::Other && f.message.starts_with("unique constraint violated"), "{f:?}");
        let f = failure(&http(401, r#"{"error": {"kind": "unauthorized", "message": "this token opens no application"}}"#));
        assert!(f.message.contains("NUAGE_TOKEN") && f.message.contains("opens no application"), "{f:?}");
        assert_eq!(failure(&http(502, "")).message, "Nuage DB: HTTP 502");
        let f = failure(&http(409, r#"{"error": {"kind": "transaction_finished", "message": "transaction already finished"}}"#));
        assert!(f.why == Why::Other && f.message.contains("gave up this transaction"), "{f:?}");
    }
}
