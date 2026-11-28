//! `memory://app.facile`: the tables of the in-memory database, kept in a file.
//!
//! The file is text. Its first line names the format; each line after it
//! is one change, with a checksum in front:
//!
//! ```text
//! facile-memory 1
//! 5f0c3a91 {"table":"taches","columns":["titre","fait"],"next":3}
//! 0b6e11d4 {"put":"taches","id":1,"row":{"titre":"Lait","fait":false}}
//! 9a41c0e7 {"del":"taches","ids":[1]}
//! ```
//!
//! A change is added at the end of the file, in one write, when it is kept
//! (at the end of its transaction). A line cut short by a crash has a wrong
//! checksum: it is dropped when the file is read, with what follows it.
//!
//! The file never holds a half-written state of the tables: it is written
//! whole to a file next to it, which then takes its place (a rename, which
//! the system does at once or not at all). That is done when the server
//! starts, when a transaction is undone, and each time the changes added
//! outnumber the rows well enough that reading them again would be slow.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value as Json};

use super::memory::{Table, Tables};
use super::Cell;

const HEADER: &str = "facile-memory 1";

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

fn checksum(text: &str) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(text.as_bytes());
    c.sum()
}

/// A cell as JSON (a number that is not finite has no JSON: null).
pub fn cell_json(c: &Cell) -> Json {
    match c {
        Cell::Null => Json::Null,
        Cell::Int(n) => json!(n),
        Cell::Float(f) => json!(f),
        Cell::Text(s) => json!(s),
        Cell::Bool(b) => json!(b),
    }
}

/// The cell a JSON value was written from.
pub fn json_cell(j: &Json) -> Cell {
    match j {
        Json::Null => Cell::Null,
        Json::Bool(b) => Cell::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Cell::Int(i),
            None => Cell::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Cell::Text(s.clone()),
        other => Cell::Text(other.to_string()),
    }
}

fn line(j: Json) -> String {
    let text = j.to_string();
    format!("{:08x} {text}\n", checksum(&text))
}

/// The line that says a table exists, with its columns and its next id.
pub fn table_line(name: &str, t: &Table) -> String {
    line(json!({"table": name, "columns": t.columns, "next": t.next_id}))
}

/// The line that writes a row (new, or changed).
pub fn put_line(name: &str, t: &Table, id: i64) -> String {
    let row: Map<String, Json> = t.named(id).map(|(k, c)| (k.to_string(), cell_json(c))).collect();
    line(json!({"put": name, "id": id, "row": row}))
}

/// The line that removes rows.
pub fn del_line(name: &str, ids: &[i64]) -> String {
    line(json!({"del": name, "ids": ids}))
}

/// Applies a line to the tables; `false` when it is damaged.
fn apply(tables: &mut Tables, text: &str) -> bool {
    let Some((sum, body)) = text.split_once(' ') else { return false };
    if u32::from_str_radix(sum, 16).ok() != Some(checksum(body)) {
        return false;
    }
    let Ok(j) = serde_json::from_str::<Json>(body) else { return false };
    if let Some(name) = j["table"].as_str() {
        let t = tables.entry(name.to_string()).or_default();
        for c in j["columns"].as_array().into_iter().flatten().filter_map(Json::as_str) {
            t.position_or_add(c);
        }
        t.next_id = t.next_id.max(j["next"].as_i64().unwrap_or(1));
    } else if let Some(name) = j["put"].as_str() {
        let (Some(id), Some(row)) = (j["id"].as_i64(), j["row"].as_object()) else { return false };
        let t = tables.entry(name.to_string()).or_default();
        t.put(id, row.iter().map(|(k, v)| (k.as_str(), json_cell(v))));
    } else if let Some(name) = j["del"].as_str() {
        if let Some(t) = tables.get_mut(name) {
            for id in j["ids"].as_array().into_iter().flatten().filter_map(Json::as_i64) {
                t.rows.remove(&id);
            }
        }
    } else {
        return false;
    }
    true
}

/// The open file, and how much was added to it since it was last written whole.
pub struct Journal {
    path: PathBuf,
    file: File,
    /// The lines added since the file was written whole.
    added: usize,
    /// The rows it held then.
    rows: usize,
}

fn failed(path: &Path, e: impl std::fmt::Display) -> String {
    tr(&format!("the database file {}: {e}", path.display()), &format!("le fichier de la base {} : {e}", path.display()))
}

/// Reads the file (made, with its folder, when it is not there) and writes it whole again.
pub fn open(path: &Path) -> Result<(Tables, Journal), String> {
    let mut tables = Tables::new();
    let mut damaged = false;
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let mut lines = text.split('\n');
            let first = lines.next().unwrap_or_default();
            if !bytes.is_empty() && first != HEADER {
                // Not ours: never written over.
                return Err(tr(
                    &format!(
                        "{} is not a database file of Facile (its first line is not `{HEADER}`): give `memory://` another file",
                        path.display()
                    ),
                    &format!(
                        "{} n'est pas un fichier de base de Facile (sa première ligne n'est pas `{HEADER}`) : donnez un autre fichier à `memory://`",
                        path.display()
                    ),
                ));
            }
            for l in lines {
                if l.is_empty() {
                    continue;
                }
                if !apply(&mut tables, l) {
                    damaged = true;
                    break;
                }
            }
            if damaged {
                // What could not be read is kept aside before the file is written again.
                let aside = with_suffix(path, ".damaged");
                let _ = fs::copy(path, &aside);
                eprintln!(
                    "{}",
                    tr(
                        &format!(
                            "facile: {} ends with a damaged line (a write cut short?): what follows it is dropped, a copy is kept in {}",
                            path.display(),
                            aside.display()
                        ),
                        &format!(
                            "facile : {} finit par une ligne abîmée (une écriture interrompue ?) : ce qui la suit est écarté, une copie est gardée dans {}",
                            path.display(),
                            aside.display()
                        ),
                    )
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                fs::create_dir_all(dir).map_err(|e| failed(path, e))?;
            }
        }
        Err(e) => return Err(failed(path, e)),
    }
    let file = write_whole(path, &tables)?;
    let rows = tables.values().map(Table::len).sum();
    Ok((tables, Journal { path: path.to_path_buf(), file, added: 0, rows }))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Writes the tables to a file next to `path`, which then takes its place;
/// gives the file open, to add to it.
fn write_whole(path: &Path, tables: &Tables) -> Result<File, String> {
    let tmp = with_suffix(path, ".tmp");
    let mut text = String::from(HEADER);
    text.push('\n');
    let mut names: Vec<&String> = tables.keys().collect();
    names.sort();
    for name in names {
        let t = &tables[name];
        text.push_str(&table_line(name, t));
        for id in t.rows.keys() {
            text.push_str(&put_line(name, t, *id));
        }
    }
    let write = || -> std::io::Result<File> {
        let mut f = File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        // On the disk before it takes the place of the file it replaces.
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            if let Ok(d) = File::open(dir) {
                let _ = d.sync_all();
            }
        }
        OpenOptions::new().append(true).open(path)
    };
    write().map_err(|e| failed(path, e))
}

impl Journal {
    /// Adds changes at the end of the file, in one write.
    pub fn append(&mut self, lines: &[String], tables: &Tables) -> Result<(), String> {
        self.added += lines.len();
        // Many more changes than rows: the file is written whole again, shorter.
        if self.added > 1000 + 2 * self.rows {
            return self.compact(tables);
        }
        let result = match lines {
            [one] => self.file.write_all(one.as_bytes()),
            many => self.file.write_all(many.concat().as_bytes()),
        };
        result.map_err(|e| failed(&self.path, e))
    }

    /// Writes the file whole again from the tables.
    pub fn compact(&mut self, tables: &Tables) -> Result<(), String> {
        self.file = write_whole(&self.path, tables)?;
        self.added = 0;
        self.rows = tables.values().map(Table::len).sum();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("facile-file-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("sub").join("base.facile")
    }

    fn row(t: &Table, id: i64) -> Vec<(String, Cell)> {
        t.named(id).map(|(k, c)| (k.to_string(), c.clone())).collect()
    }

    #[test]
    fn written_and_read_again() {
        let path = temp("again");
        let (mut tables, mut j) = open(&path).unwrap();
        assert!(tables.is_empty() && path.exists(), "the file and its folder are made");
        let t = tables.entry("t".into()).or_default();
        t.put(1, [("a", Cell::Text("é\n\"x\"".into())), ("n", Cell::Int(-3)), ("f", Cell::Float(1.0)), ("b", Cell::Bool(true))]);
        t.put(2, [("a", Cell::Null), ("n", Cell::Int(9))]);
        let lines = vec![table_line("t", t), put_line("t", t, 1), put_line("t", t, 2)];
        j.append(&lines, &tables).unwrap();
        tables.get_mut("t").unwrap().rows.remove(&2);
        j.append(&[del_line("t", &[2])], &tables).unwrap();
        drop(j);

        let (again, _) = open(&path).unwrap();
        let t = &again["t"];
        assert_eq!(t.len(), 1);
        assert_eq!(
            row(t, 1),
            vec![
                ("a".to_string(), Cell::Text("é\n\"x\"".into())),
                ("n".to_string(), Cell::Int(-3)),
                ("f".to_string(), Cell::Float(1.0)),
                ("b".to_string(), Cell::Bool(true))
            ]
        );
        // The id of a row that was removed is not given again.
        assert_eq!(t.next_id, 3);
        // Read again, the file was written whole: the table, then its row.
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 3);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_line_cut_short_is_dropped() {
        let path = temp("cut");
        let (mut tables, mut j) = open(&path).unwrap();
        let t = tables.entry("t".into()).or_default();
        t.put(1, [("a", Cell::Int(1))]);
        t.put(2, [("a", Cell::Int(2))]);
        j.append(&[table_line("t", t), put_line("t", t, 1)], &tables).unwrap();
        drop(j);
        // A crash in the middle of a write: half a line, without its end.
        let whole = put_line("t", &tables["t"], 2);
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&whole.as_bytes()[..whole.len() / 2]).unwrap();
        drop(f);

        let (again, _) = open(&path).unwrap();
        assert_eq!(again["t"].len(), 1, "the row whose line is whole");
        assert!(with_suffix(&path, ".damaged").exists(), "a copy of what was dropped");
        // The file is whole again: nothing damaged the next time.
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n') && text.lines().count() == 3, "{text}");
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn another_file_is_not_written_over() {
        let path = temp("other");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "SQLite format 3\0...").unwrap();
        let e = open(&path).err().expect("refused");
        assert!(e.contains("facile-memory 1"), "{e}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "SQLite format 3\0...");
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn written_whole_when_changes_outnumber_rows() {
        let path = temp("compact");
        let (mut tables, mut j) = open(&path).unwrap();
        tables.insert("t".into(), Table::new());
        for n in 0..1100 {
            let t = tables.get_mut("t").unwrap();
            t.put(1, [("a", Cell::Int(n))]);
            let l = put_line("t", t, 1);
            j.append(&[l], &tables).unwrap();
        }
        // 1100 changes of one row: the file holds far fewer lines than that.
        let lines = fs::read_to_string(&path).unwrap().lines().count();
        assert!(lines < 200, "{lines} lines");
        drop(j);
        let (again, _) = open(&path).unwrap();
        assert_eq!(row(&again["t"], 1), vec![("a".to_string(), Cell::Int(1099))]);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
