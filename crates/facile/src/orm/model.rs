//! Models: `taches = model("taches" {titre: field(:text {required: true}) fait: :bool})`.

use std::rc::Rc;

use facile_core::util::{field, name_of, tr};
use rythme::value::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Int,
    Float,
    Bool,
    /// `2026-10-19`, kept as text.
    Date,
    /// `2026-10-19T08:30:00Z`, kept as text.
    DateTime,
    /// Any value, kept as JSON.
    Json,
    /// `550e8400-e29b-41d4-a716-446655440000`, kept as text; made when a new row gives none.
    Uuid,
    /// Bytes, kept as Base64 text.
    Binary,
    /// `08:30:00`, kept as text.
    Time,
}

/// What happens to the rows that belong to a row when it is deleted
/// (`belongs_to("projets" {on_delete: :cascade})`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OnDelete {
    /// The row is not deleted while rows belong to it.
    #[default]
    Restrict,
    /// The rows that belong to it are deleted with it.
    Cascade,
    /// The rows that belong to it are kept, without their reference.
    SetNull,
    /// Nothing is checked: the reference may name a row that does not exist.
    Ignore,
}

impl OnDelete {
    pub fn parse(s: &str) -> Option<OnDelete> {
        Some(match s {
            "restrict" => OnDelete::Restrict,
            "cascade" => OnDelete::Cascade,
            "set_null" => OnDelete::SetNull,
            "ignore" => OnDelete::Ignore,
            _ => return None,
        })
    }
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "text" | "string" => Kind::Text,
            "int" | "integer" => Kind::Int,
            "float" | "number" => Kind::Float,
            "bool" | "boolean" => Kind::Bool,
            "date" => Kind::Date,
            "datetime" | "timestamp" => Kind::DateTime,
            "json" => Kind::Json,
            "uuid" => Kind::Uuid,
            "binary" | "bytes" | "blob" => Kind::Binary,
            "time" => Kind::Time,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Int => "int",
            Kind::Float => "float",
            Kind::Bool => "bool",
            Kind::Date => "date",
            Kind::DateTime => "datetime",
            Kind::Json => "json",
            Kind::Uuid => "uuid",
            Kind::Binary => "binary",
            Kind::Time => "time",
        }
    }

    /// Whether values of this kind are kept as text by the databases.
    pub fn is_text(self) -> bool {
        !matches!(self, Kind::Int | Kind::Float | Kind::Bool)
    }
}

/// A time as it is kept: `08:30:00` (the seconds are 00 when it gives none).
/// `None` when the text is not a time of the day.
pub fn time_text(t: &str) -> Option<String> {
    let t = t.trim();
    let mut parts = t.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next().unwrap_or("00"));
    let two = |x: &str, below: u32| {
        (x.len() == 2 && x.bytes().all(|b| b.is_ascii_digit())).then(|| x.parse::<u32>().ok()).flatten().filter(|n| *n < below)
    };
    (parts.next().is_none() && two(h, 24).is_some() && two(m, 60).is_some() && two(s, 60).is_some()).then(|| format!("{h}:{m}:{s}"))
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes as Base64, the way a `:binary` field is kept and written in JSON.
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of a Base64 text (with `+/` or `-_`, with or without its `=`,
/// spaces and line ends left out). `None` when it is not Base64.
pub fn base64_bytes(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut ended = false;
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'=' => {
                ended = true;
                continue;
            }
            _ if ended => return None,
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // What is left over is padding: fewer than 6 bits, all zero.
    (bits < 6 && acc == 0).then_some(out)
}

/// The kinds, as messages list them.
pub const KINDS: &str = ":text, :int, :float, :bool, :date, :datetime, :time, :json, :uuid, :binary";

#[derive(Clone)]
pub struct Field {
    /// The name in records, and the column (`projet_id` for `projet: belongs_to(...)`).
    pub name: String,
    pub kind: Kind,
    pub required: bool,
    pub unique: bool,
    pub index: bool,
    pub default: Option<Value>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub email: bool,
    pub one_of: Vec<Value>,
    /// `belongs_to("projets")`: the table referred to, and the relation's name (`projet`).
    pub refers: Option<(String, String)>,
    /// For a reference: what deleting the row referred to does to this one.
    pub on_delete: OnDelete,
    /// `field(:text {column: "e_mail"})`: the name of the column, when it is not the field's.
    pub column: Option<String>,
    /// `field(:text {fulltext: true})`: prepared for `:matches`, where the database can.
    pub fulltext: bool,
}

impl Default for Field {
    /// An optional text without rules.
    fn default() -> Field {
        Field {
            name: String::new(),
            kind: Kind::Text,
            required: false,
            unique: false,
            index: false,
            default: None,
            min: None,
            max: None,
            email: false,
            one_of: Vec::new(),
            refers: None,
            on_delete: OnDelete::Restrict,
            column: None,
            fulltext: false,
        }
    }
}

impl Field {
    /// Whether the reference is kept true: the row referred to exists, and
    /// deleting it does what `on_delete` says.
    pub fn checked(&self) -> bool {
        self.refers.is_some() && self.on_delete != OnDelete::Ignore
    }
}

/// `projets` has many `taches` through their field `projet_id`.
#[derive(Clone, Debug, Default)]
pub struct HasMany {
    pub name: String,
    pub table: String,
    pub foreign: String,
    /// `has_many("etiquettes" {through: "articles_etiquettes"})`: the table
    /// whose rows link both, with its field towards this model and its
    /// field towards the other (found when they are not given).
    pub through: Option<Through>,
}

/// The table between two models that have many of each other.
#[derive(Clone, Debug, Default)]
pub struct Through {
    pub table: String,
    /// The field of the table between that refers to this model (`article_id`), when given.
    pub from: Option<String>,
    /// Its field that refers to the other model (`etiquette_id`), when given.
    pub to: Option<String>,
}

#[derive(Clone)]
pub struct Model {
    pub table: String,
    pub fields: Vec<Field>,
    pub has_many: Vec<HasMany>,
    pub timestamps: bool,
    /// The kind of `id`: an integer the database makes (the default), a
    /// text the application gives, or a UUID made when a row gives none.
    pub key: Kind,
    /// `{unique: [[:user :team]]}`: groups of fields no two rows may share.
    pub uniques: Vec<Vec<String>>,
    /// `{index: [[:team :role]]}`: groups of fields indexed together.
    pub indexes: Vec<Vec<String>>,
    /// The model as the database holds it, when a field is kept under
    /// another column name: the same fields, named by their columns.
    pub stored: Option<Rc<Model>>,
}

impl Default for Model {
    /// No field, an integer `id`, no timestamps.
    fn default() -> Model {
        Model {
            table: String::new(),
            fields: Vec::new(),
            has_many: Vec::new(),
            timestamps: false,
            key: Kind::Int,
            uniques: Vec::new(),
            indexes: Vec::new(),
            stored: None,
        }
    }
}

/// A name of table or column: it goes in SQL as it is, so it is checked.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Model {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The columns: `id`, the fields, then the timestamps.
    pub fn columns(&self) -> Vec<String> {
        self.column_names().map(String::from).collect()
    }

    /// The names of the columns, in the same order, without making texts
    /// (each row read from the database goes through them).
    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        let stamps: &[&'static str] = if self.timestamps { &["created_at", "updated_at"] } else { &[] };
        std::iter::once("id").chain(self.fields.iter().map(|f| f.name.as_str())).chain(stamps.iter().copied())
    }

    /// The kind of a column (`id` and the timestamps included).
    pub fn kind_of(&self, column: &str) -> Option<Kind> {
        match column {
            "id" => Some(self.key),
            "created_at" | "updated_at" if self.timestamps => Some(Kind::DateTime),
            _ => self.field(column).map(|f| f.kind),
        }
    }

    pub fn from_value(v: &Value) -> Result<Model, String> {
        if field(v, "facile").and_then(name_of).as_deref() != Some("model") {
            return Err(tr("this is not a model made by `model(...)`", "ce n'est pas un modèle fait par `model(...)`"));
        }
        let table = field(v, "table").map(|t| t.display()).unwrap_or_default();
        let mut fields = Vec::new();
        let mut has_many = Vec::new();
        if let Some(Value::List(l)) = field(v, "fields") {
            for f in l.iter() {
                let name = field(f, "name").map(|n| n.display()).unwrap_or_default();
                if let Some(t) = field(f, "has_many") {
                    let through = field(f, "through").map(|t| Through {
                        table: t.display(),
                        from: field(f, "from").and_then(name_of),
                        to: field(f, "to").and_then(name_of),
                    });
                    has_many.push(HasMany {
                        name,
                        table: t.display(),
                        foreign: field(f, "foreign").map(|x| x.display()).unwrap_or_default(),
                        through,
                    });
                    continue;
                }
                let refers = field(f, "refers").map(|t| (t.display(), field(f, "relation").map(|r| r.display()).unwrap_or_default()));
                let kind = match &refers {
                    // A reference holds the `id` of the row it names: of the kind that model gives it.
                    Some((other, _)) => model_named(other).map_or(Kind::Int, |m| m.key),
                    None => field(f, "kind").and_then(name_of).and_then(|k| Kind::parse(&k)).unwrap_or(Kind::Text),
                };
                let num = |k: &str| match field(f, k) {
                    Some(Value::Int(n)) => Some(*n as f64),
                    Some(Value::Float(x)) => Some(*x),
                    _ => None,
                };
                let flag = |k: &str| matches!(field(f, k), Some(Value::Bool(true)));
                fields.push(Field {
                    name,
                    kind,
                    required: flag("required"),
                    unique: flag("unique"),
                    index: flag("index") || refers.is_some(),
                    default: field(f, "default").filter(|d| !matches!(d, Value::Unit)).cloned(),
                    min: num("min"),
                    max: num("max"),
                    email: flag("email"),
                    one_of: match field(f, "one_of") {
                        Some(Value::List(l)) => l.iter().cloned().collect(),
                        _ => Vec::new(),
                    },
                    on_delete: field(f, "on_delete").and_then(name_of).and_then(|o| OnDelete::parse(&o)).unwrap_or_default(),
                    column: field(f, "column").map(|c| c.display()).filter(|c| !c.is_empty()),
                    fulltext: flag("fulltext"),
                    refers,
                });
            }
        }
        // The kind of `id` and the groups of fields: said by few models (see `model` in `host`).
        let more = field(v, "more");
        let groups = |k: &str| -> Vec<Vec<String>> {
            match more.and_then(|m| field(m, k)) {
                Some(Value::List(l)) => l
                    .iter()
                    .filter_map(|g| match g {
                        Value::List(names) => Some(names.iter().filter_map(name_of).collect()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            }
        };
        let mut m = Model {
            table,
            fields,
            has_many,
            timestamps: !matches!(field(v, "timestamps"), Some(Value::Bool(false))),
            key: more.and_then(|m| field(m, "key")).and_then(name_of).and_then(|k| Kind::parse(&k)).unwrap_or(Kind::Int),
            uniques: groups("uniques"),
            indexes: groups("indexes"),
            stored: None,
        };
        m.store();
        Ok(m)
    }

    /// Works out the model as the database holds it (see `stored`); to call
    /// again when a field changes.
    pub fn store(&mut self) {
        self.stored = None;
        if self.fields.iter().all(|f| f.column.is_none()) {
            return;
        }
        let mut s = self.clone();
        for f in &mut s.fields {
            if let Some(c) = f.column.take() {
                f.name = c;
            }
        }
        let column = |n: &String| self.column_of(n).to_string();
        s.uniques = self.uniques.iter().map(|g| g.iter().map(column).collect()).collect();
        s.indexes = self.indexes.iter().map(|g| g.iter().map(column).collect()).collect();
        self.stored = Some(Rc::new(s));
    }

    /// The column that keeps a field: its name, unless the field names another.
    pub fn column_of<'a>(&'a self, name: &'a str) -> &'a str {
        match self.field(name) {
            Some(Field { column: Some(c), .. }) => c,
            _ => name,
        }
    }

    /// Where a column is in the rows of the model.
    pub fn position(&self, column: &str) -> Option<usize> {
        self.column_names().position(|c| c == column)
    }

    /// Whether writing a row must look at other tables first: one of its
    /// fields refers to a row that must exist.
    pub fn refers_checked(&self) -> bool {
        self.fields.iter().any(Field::checked)
    }
}

thread_local! {
    /// Models already read, by table: reading a model value again is avoided.
    static MODELS: std::cell::RefCell<std::collections::HashMap<String, Rc<Model>>> = Default::default();
    /// The models of the application that runs on this thread (those given
    /// to `models`, `resource` and `admin_panel`, and those a migration
    /// made): the ones whose references are kept true when a row is deleted.
    static LIVE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The references to each table, found once: see [`children`].
    static CHILDREN: std::cell::RefCell<std::collections::HashMap<String, Rc<[Child]>>> = Default::default();
}

/// A field of a model that refers to the rows of a table.
#[derive(Clone)]
pub struct Child {
    pub model: Rc<Model>,
    /// The field (`projet_id`).
    pub field: String,
    pub on_delete: OnDelete,
}

/// The model of a model value (read once per table).
pub fn model_of(v: &Value) -> Result<Rc<Model>, String> {
    let table = field(v, "table").map(|t| t.display()).unwrap_or_default();
    if let Some(m) = MODELS.with(|m| m.borrow().get(&table).cloned()) {
        return Ok(m);
    }
    let m = Rc::new(Model::from_value(v)?);
    MODELS.with(|ms| ms.borrow_mut().insert(table, m.clone()));
    CHILDREN.with(|c| c.borrow_mut().clear());
    // The references to this table hold its `id`: they are of its kind,
    // whichever of the two models was written first.
    let key = m.key;
    let stale: Vec<Rc<Model>> = MODELS.with(|ms| {
        ms.borrow()
            .values()
            .filter(|o| o.fields.iter().any(|f| f.kind != key && f.refers.as_ref().is_some_and(|(t, _)| *t == m.table)))
            .cloned()
            .collect()
    });
    for old in stale {
        let mut fixed = (*old).clone();
        for f in &mut fixed.fields {
            if f.refers.as_ref().is_some_and(|(t, _)| *t == m.table) {
                f.kind = key;
            }
        }
        fixed.store();
        MODELS.with(|ms| ms.borrow_mut().insert(fixed.table.clone(), Rc::new(fixed)));
    }
    Ok(model_named(&m.table).unwrap_or(m))
}

/// A model known by its table (for relations).
pub fn model_named(table: &str) -> Option<Rc<Model>> {
    MODELS.with(|m| m.borrow().get(table).cloned())
}

/// Forgets what was read of a table's model (it is being defined again).
pub fn forget(table: &str) {
    MODELS.with(|m| m.borrow_mut().remove(table));
    CHILDREN.with(|c| c.borrow_mut().clear());
    super::host::forget_shape(table);
}

/// The tables of the application that starts on this thread: the
/// references between them are kept true (see [`children`]).
pub fn set_live(tables: Vec<String>) {
    LIVE.with(|l| *l.borrow_mut() = tables);
    CHILDREN.with(|c| c.borrow_mut().clear());
}

/// One more table of the application (a migration made it).
pub fn add_live(table: &str) {
    LIVE.with(|l| {
        let mut l = l.borrow_mut();
        if !l.iter().any(|t| t == table) {
            l.push(table.to_string());
            CHILDREN.with(|c| c.borrow_mut().clear());
        }
    });
}

/// The fields of the application's models that refer to the rows of a
/// table and must stay true when one is deleted. Found once per table.
pub fn children(table: &str) -> Rc<[Child]> {
    if let Some(found) = CHILDREN.with(|c| c.borrow().get(table).cloned()) {
        return found;
    }
    let mut out = Vec::new();
    for name in LIVE.with(|l| l.borrow().clone()) {
        let Some(model) = model_named(&name) else { continue };
        for f in model.fields.iter().filter(|f| f.checked() && f.refers.as_ref().is_some_and(|(t, _)| t == table)) {
            out.push(Child { model: model.clone(), field: f.name.clone(), on_delete: f.on_delete });
        }
    }
    let found: Rc<[Child]> = out.into();
    CHILDREN.with(|c| c.borrow_mut().insert(table.to_string(), found.clone()));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_bytes() {
        assert_eq!(time_text("08:30").as_deref(), Some("08:30:00"));
        assert_eq!(time_text(" 23:59:59 ").as_deref(), Some("23:59:59"));
        for wrong in ["24:00", "8:30", "08:60", "08:30:61", "08", "08:30:00:00", "ab:cd", ""] {
            assert_eq!(time_text(wrong), None, "{wrong}");
        }
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\xfe\x10"] {
            assert_eq!(base64_bytes(&base64(bytes)).as_deref(), Some(bytes));
        }
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        // The alphabet of URLs, without padding, on several lines.
        assert_eq!(base64_bytes("__79\nEA").as_deref(), Some(&b"\xff\xfe\xfd\x10"[..]));
        assert_eq!(base64_bytes("Zm9v!"), None);
        assert_eq!(base64_bytes("Zm9vY"), None);
        assert_eq!(base64_bytes("Zg==Zg"), None);
    }
}
