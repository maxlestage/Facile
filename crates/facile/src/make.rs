//! The generators, `facile make:*`: they write the Rythme you would write by
//! hand (a model, its REST API, a page, an island, a migration, a test,
//! accounts, an admin panel) and add its lines to `app.ry`. `facile add page
//! about` is `facile make:page about`.
//!
//! A generator never overwrites a file. What it writes is formatted as
//! `rythme fmt` formats it, and the application is loaded afterwards: when
//! `app.ry` cannot take the new lines (it was written another way), it is
//! left as it was and the lines to add are printed.

use std::path::{Path, PathBuf};

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

pub fn usage() -> String {
    tr(
        "`facile add KIND ...` is `facile make:KIND ...`: `facile add page about`, `facile add api Post title:string`.

  facile make:page about   a page (pages/about.ry), its route /about and a test
  facile make:model Post title:string body:text published:bool \"views:int?\" slug:string:unique
                           a model (models/post.ry), added to the application;
                           --api adds its REST API, --admin puts it in the admin panel
  facile make:api Post title:string
                           the model, its REST API at /api/posts and a test of it
  facile make:island counter
                           a component that lives in the browser (client/counter.ry),
                           shown at /counter, and a test
  facile make:auth         accounts: sign-up, login, password resets, two-factor codes
  facile make:admin Post Comment
                           the models in the admin panel, at /admin
  facile make:migration add_slug
                           a versioned migration (migrations/0001_add_slug.ry)
  facile make:test checkout    a test file (tests/checkout_test.ry)
  facile make:deploy heroku    the files of a deployment: `facile deploy` (docker, heroku, github)

Field kinds: string, text, int, float, bool, date, datetime, json, belongs_to.
`?` after the kind makes the field optional; `:unique` and `:index` follow it.",
        "`facile add GENRE ...` est `facile make:GENRE ...` : `facile add page about`, `facile add api Post title:string`.

  facile make:page about   une page (pages/about.ry), sa route /about et un test
  facile make:model Post title:string body:text published:bool \"views:int?\" slug:string:unique
                           un modèle (models/post.ry), ajouté à l'application ;
                           --api ajoute son API REST, --admin le met dans le panneau d'administration
  facile make:api Post title:string
                           le modèle, son API REST sur /api/posts et un test de celle-ci
  facile make:island counter
                           un composant qui vit dans le navigateur (client/counter.ry),
                           montré sur /counter, et un test
  facile make:auth         les comptes : inscription, connexion, mots de passe oubliés, codes à deux facteurs
  facile make:admin Post Comment
                           les modèles dans le panneau d'administration, sur /admin
  facile make:migration add_slug
                           une migration versionnée (migrations/0001_add_slug.ry)
  facile make:test checkout    un fichier de tests (tests/checkout_test.ry)
  facile make:deploy heroku    les fichiers d'un déploiement : `facile deploy` (docker, heroku, github)

Genres de champs : string, text, int, float, bool, date, datetime, json, belongs_to.
`?` après le genre rend le champ facultatif ; `:unique` et `:index` le suivent.",
    )
}

// ----- names ----------------------------------------------------------------

/// `BlogPost`, `blog-post` and `blog post` as `blog_post`.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut previous_lower = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && previous_lower {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            previous_lower = false;
        }
    }
    out.trim_matches('_').to_string()
}

/// `post` as `posts`, `category` as `categories`, `box` as `boxes`.
pub fn plural(name: &str) -> String {
    let ends = |s: &str| name.ends_with(s);
    let vowel_y = ["ay", "ey", "iy", "oy", "uy"].iter().any(|s| ends(s));
    if ends("y") && !vowel_y && name.len() > 1 {
        format!("{}ies", &name[..name.len() - 1])
    } else if ends("s") || ends("x") || ends("z") || ends("ch") || ends("sh") {
        format!("{name}es")
    } else {
        format!("{name}s")
    }
}

/// `blog_post` as `Blog post`.
pub fn title(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// A name of Rythme: lowercase letters, digits and `_`, starting with a letter.
fn is_name(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether a top-level name would hide a function of Rythme or of Facile (warning W003), or is a word of the language.
fn taken(name: &str) -> bool {
    const WORDS: [&str; 22] = [
        "fn", "if", "then", "else", "match", "end", "do", "use", "as", "type", "test", "and", "or", "not", "true", "false", "for", "in",
        "while", "async", "await", "return",
    ];
    if WORDS.contains(&name) {
        return true;
    }
    let mut it = rythme::interp::Interp::new();
    facile::host::install(&mut it);
    it.globals.contains_key(&rythme::symbol::Sym::new(name))
}

/// The name given to a generator, as a name of Rythme.
fn named(given: Option<&String>, example: &str) -> Result<String, String> {
    let Some(given) = given else {
        return Err(tr(&format!("give a name: `{example}`"), &format!("donnez un nom : `{example}`")));
    };
    let name = snake(given);
    if !is_name(&name) {
        return Err(tr(
            &format!("`{given}` is not a name: use letters, digits and `_`, starting with a letter (`{example}`)"),
            &format!("`{given}` n'est pas un nom : utilisez des lettres, des chiffres et `_`, en commençant par une lettre (`{example}`)"),
        ));
    }
    Ok(name)
}

// ----- fields ---------------------------------------------------------------

struct Field {
    name: String,
    /// `:text`, `:int`... or `belongs_to`.
    kind: &'static str,
    /// A `string`: one line of text, 255 characters at most.
    short: bool,
    optional: bool,
    unique: bool,
    index: bool,
}

const KINDS: &str = "string, text, int, float, bool, date, datetime, time, json, uuid, binary, belongs_to";

fn parse_field(spec: &str) -> Result<Field, String> {
    let wrong = |en: String, fr: String| Err(tr(&en, &fr));
    let mut parts = spec.split(':');
    let name = parts.next().unwrap_or_default();
    let Some(kind) = parts.next() else {
        return wrong(
            format!("`{spec}` is not a field: write `name:kind` (`title:string`), with one of {KINDS}"),
            format!("`{spec}` n'est pas un champ : écrivez `nom:genre` (`title:string`), avec l'un de {KINDS}"),
        );
    };
    if !is_name(name) {
        return wrong(
            format!("`{name}` is not a field name: use lowercase letters, digits and `_`, starting with a letter (`{}`)", snake(name)),
            format!(
                "`{name}` n'est pas un nom de champ : utilisez des minuscules, des chiffres et `_`, en commençant par une lettre (`{}`)",
                snake(name)
            ),
        );
    }
    if matches!(name, "id" | "created_at" | "updated_at" | "facile") {
        return wrong(
            format!("`{name}` is a field every model already has: leave it out"),
            format!("`{name}` est un champ que tout modèle a déjà : retirez-le"),
        );
    }
    let optional = kind.ends_with('?');
    let (kind, short) = match kind.trim_end_matches('?').to_ascii_lowercase().as_str() {
        "string" | "str" => (":text", true),
        "text" => (":text", false),
        "int" | "integer" | "i64" | "i32" => (":int", false),
        "float" | "f64" | "number" => (":float", false),
        "bool" | "boolean" => (":bool", false),
        "date" => (":date", false),
        "datetime" => (":datetime", false),
        "json" => (":json", false),
        "time" => (":time", false),
        "uuid" => (":uuid", false),
        "binary" | "bytes" | "blob" => (":binary", false),
        "belongs_to" | "references" => ("belongs_to", false),
        other => {
            return wrong(
                format!("`{other}` is not a kind of field (in `{spec}`): use one of {KINDS}"),
                format!("`{other}` n'est pas un genre de champ (dans `{spec}`) : utilisez l'un de {KINDS}"),
            )
        }
    };
    let mut field = Field { name: name.to_string(), kind, short, optional, unique: false, index: false };
    for rule in parts {
        match rule {
            "unique" => field.unique = true,
            "index" => field.index = true,
            other => {
                return wrong(
                    format!("`{other}` is not a rule (in `{spec}`): after the kind come `:unique` and `:index`"),
                    format!("`{other}` n'est pas une règle (dans `{spec}`) : après le genre viennent `:unique` et `:index`"),
                )
            }
        }
    }
    Ok(field)
}

impl Field {
    /// The line of the field in its model.
    fn line(&self) -> String {
        if self.kind == "belongs_to" {
            return format!("  {}: belongs_to(\"{}\")", self.name, plural(&self.name));
        }
        let mut rules = Vec::new();
        if self.kind == ":bool" && !self.optional {
            // A box left unticked is `false`, not a missing field.
            rules.push("default: false".to_string());
        } else if !self.optional {
            rules.push("required: true".to_string());
        }
        if self.unique {
            rules.push("unique: true".to_string());
        }
        if self.index {
            rules.push("index: true".to_string());
        }
        if self.short {
            rules.push("max: 255".to_string());
        }
        if rules.is_empty() {
            format!("  {}: {}", self.name, self.kind)
        } else {
            format!("  {}: field({} {{{}}})", self.name, self.kind, rules.join(" "))
        }
    }

    /// A value a test can send for this field, as Rythme; `None` for a field a test leaves out.
    fn sample(&self) -> Option<String> {
        if self.optional || self.kind == "belongs_to" {
            return None;
        }
        Some(match self.kind {
            ":text" => format!("\"{} of a test\"", title(&self.name)),
            ":int" => "3".to_string(),
            ":float" => "1.5".to_string(),
            ":bool" => "true".to_string(),
            ":date" => "\"2026-01-31\"".to_string(),
            ":datetime" => "\"2026-01-31T08:30:00Z\"".to_string(),
            ":time" => "\"08:30:00\"".to_string(),
            ":uuid" => "\"550e8400-e29b-41d4-a716-446655440000\"".to_string(),
            ":binary" => "\"aGVsbG8=\"".to_string(),
            _ => "{note: \"a value\"}".to_string(),
        })
    }
}

// ----- app.ry ---------------------------------------------------------------

/// `app.ry`, as lines a generator adds to.
struct AppFile {
    lines: Vec<String>,
    /// What was added, for the report.
    added: Vec<String>,
}

/// Where the name of a pipeline step starts in a line: `  |> on_get("/" home)` gives `on_get(...`.
fn step_of(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("|>").map(str::trim_start)
}

/// The function a pipeline step calls: `auth.accounts`, `on_get`.
fn call_name(step: &str) -> &str {
    step.split('(').next().unwrap_or("").trim()
}

/// The name a `use` line gives its file: `use models/post` gives `post`, `use "a.ry" as b` gives `b`.
fn use_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix("use ")?.trim();
    if let Some((_, name)) = rest.rsplit_once(" as ") {
        return Some(name.trim().to_string());
    }
    let path = rest.trim_matches('"').trim_end_matches(".ry");
    Some(path.rsplit('/').next().unwrap_or(path).to_string())
}

impl AppFile {
    fn new(text: &str) -> AppFile {
        AppFile { lines: text.lines().map(str::to_string).collect(), added: Vec::new() }
    }

    fn text(&self) -> String {
        let mut out = self.lines.join("\n");
        out.push('\n');
        out
    }

    fn has(&self, part: &str) -> bool {
        self.lines.iter().any(|l| !l.trim_start().starts_with('#') && l.contains(part))
    }

    /// Adds `use folder/name`, after the other `use` lines. An error when
    /// another file already goes by that name.
    fn add_use(&mut self, folder: &str, name: &str) -> Result<(), String> {
        let line = format!("use {folder}/{name}");
        if self.lines.iter().any(|l| l.trim() == line) {
            return Ok(());
        }
        if let Some(other) = self.lines.iter().find(|l| use_name(l).as_deref() == Some(name)) {
            return Err(tr(
                &format!("app.ry already uses a file under the name `{name}` (`{}`): choose another name", other.trim()),
                &format!("app.ry utilise déjà un fichier sous le nom `{name}` (`{}`) : choisissez un autre nom", other.trim()),
            ));
        }
        match self.lines.iter().rposition(|l| l.starts_with("use ")) {
            Some(i) => self.lines.insert(i + 1, line.clone()),
            None => {
                // After the comment the file starts with.
                let start = self.lines.iter().position(|l| !l.starts_with('#')).unwrap_or(self.lines.len());
                let mut new = Vec::new();
                if start > 0 {
                    new.push(String::new());
                }
                new.push(line.clone());
                if self.lines.get(start).is_some_and(|l| !l.trim().is_empty()) {
                    new.push(String::new());
                }
                self.lines.splice(start..start, new);
            }
        }
        self.added.push(line);
        Ok(())
    }

    /// The last line of the application: the end of the expression the file ends with.
    fn last_line(&self) -> Option<usize> {
        self.lines.iter().rposition(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
    }

    /// The lines of the pipeline steps that call one of `names`, from the
    /// last one: (first line, last line) of each step.
    fn steps(&self, names: &[&str]) -> Vec<(usize, usize)> {
        let Some(last) = self.last_line() else { return Vec::new() };
        // The steps of the last expression: lines that start with `|>`, up to its first line.
        let mut starts = Vec::new();
        let mut i = last;
        loop {
            let line = &self.lines[i];
            if step_of(line).is_some() {
                starts.push(i);
            } else if !line.starts_with([' ', '\t', ')', ']', '}', '#']) && !line.trim().is_empty() {
                break;
            }
            if i == 0 {
                break;
            }
            i -= 1;
        }
        let mut found = Vec::new();
        let mut end = last;
        for start in starts {
            let step = step_of(&self.lines[start]).unwrap_or("");
            if names.contains(&call_name(step)) {
                found.push((start, end));
            }
            end = start.saturating_sub(1);
        }
        found
    }

    /// Adds `|> step` as the first step of the application, right after
    /// `app("name")`; at the end when it has no step on a line of its own.
    fn add_first_step(&mut self, step: &str) {
        let Some(last) = self.last_line() else {
            return self.add_step(step, &[]);
        };
        // The first line of the steps of the last expression.
        let mut first = None;
        let mut i = last;
        loop {
            let line = &self.lines[i];
            if line.trim_start().starts_with("|>") {
                first = Some(i);
            } else if !line.starts_with([' ', '\t', ')', ']', '}', '#']) && !line.trim().is_empty() {
                break;
            }
            if i == 0 {
                break;
            }
            i -= 1;
        }
        match first {
            Some(at) => {
                let line = &self.lines[at];
                let indent = line[..line.len() - line.trim_start().len()].to_string();
                self.lines.insert(at, format!("{indent}|> {step}"));
                self.added.push(format!("|> {step}"));
            }
            None => self.add_step(step, &[]),
        }
    }

    /// Adds `|> step` to the application: after the last step that calls one
    /// of `after`, or at the end.
    fn add_step(&mut self, step: &str, after: &[&str]) {
        let Some(last) = self.last_line() else {
            self.lines.push(format!("app(\"App\")\n  |> {step}"));
            self.added.push(format!("|> {step}"));
            return;
        };
        let at = self.steps(after).first().map(|(_, end)| *end).unwrap_or(last);
        let indent = self
            .lines
            .iter()
            .rev()
            .find(|l| step_of(l).is_some())
            .map(|l| l[..l.len() - l.trim_start().len()].to_string())
            .filter(|i| !i.is_empty())
            .unwrap_or_else(|| "  ".to_string());
        self.lines.insert(at + 1, format!("{indent}|> {step}"));
        self.added.push(format!("|> {step}"));
    }

    /// Adds `item` to the list that follows `opening` in the last step that
    /// calls `name` (`models([`, or `models: [` in `admin_panel(`). `false`
    /// when there is no such step, or no such list in it.
    fn add_to_list(&mut self, name: &str, opening: &str, item: &str) -> bool {
        for (start, end) in self.steps(&[name]) {
            let text = self.lines[start..=end].join("\n");
            let Some(open) = text.find(opening).map(|i| i + opening.len()) else { continue };
            // The bracket that closes the list.
            let mut depth = 1;
            let mut close = None;
            for (i, c) in text[open..].char_indices() {
                match c {
                    '[' => depth += 1,
                    ']' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(open + i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { continue };
            let inside = &text[open..close];
            if inside.split_whitespace().any(|x| x == item) {
                return true;
            }
            let new = if inside.trim().is_empty() {
                format!("{}{item}{}", &text[..open], &text[close..])
            } else if inside.contains('\n') {
                // One item per line: a line more, like the one before.
                let before = text[..close].trim_end();
                let indent: String = before.rsplit('\n').next().unwrap_or("").chars().take_while(|c| c.is_whitespace()).collect();
                let closing = text[before.len()..close].rsplit('\n').next().unwrap_or("");
                format!("{before}\n{indent}{item}\n{closing}{}", &text[close..])
            } else {
                format!("{} {item}{}", text[..close].trim_end(), &text[close..])
            };
            self.lines.splice(start..=end, new.lines().map(str::to_string));
            self.added.push(format!("{name}: {item}"));
            return true;
        }
        false
    }
}

// ----- the project ----------------------------------------------------------

/// What a generator does: the files it writes, and `app.ry` with its lines.
struct Plan {
    files: Vec<(PathBuf, String)>,
    app: AppFile,
    /// What to tell once it is done.
    next: Vec<String>,
    /// A route the application must have once the lines are added: the
    /// proof that they reached the application the file ends with.
    route: Option<(&'static str, String)>,
}

/// Formats Rythme as `rythme fmt` does; as it is when it cannot be read.
fn formatted(code: &str) -> String {
    rythme::format::format(code).unwrap_or_else(|_| code.to_string())
}

/// What a generator reads of the application once it is loaded.
#[derive(Clone)]
struct Loaded {
    /// The versions of its migrations.
    versions: Vec<i64>,
    /// Its routes: method, path.
    routes: Vec<(String, String)>,
}

fn load(file: &Path) -> Result<Loaded, String> {
    let f = file.to_path_buf();
    crate::on_big_stack(move || {
        facile::runtime::Runtime::load(&f, true)
            .map(|r| Loaded { versions: r.migration_versions(), routes: r.routes.clone() })
            .map_err(|e| e.0)
    })
}

/// The variable of the model a file of `models/` defines (`posts = model("posts" {`).
fn model_variable(root: &Path, name: &str) -> Result<String, String> {
    let path = root.join("models").join(format!("{name}.ry"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        tr(
            &format!("no model `{name}` (models/{name}.ry does not exist): make it with `facile make:model {name} title:string`"),
            &format!("pas de modèle `{name}` (models/{name}.ry n'existe pas) : créez-le avec `facile make:model {name} title:string`"),
        )
    })?;
    text.lines()
        .find_map(|l| {
            let (variable, rest) = l.split_once('=')?;
            (rest.trim_start().starts_with("model(") && is_name(variable.trim())).then(|| variable.trim().to_string())
        })
        .ok_or_else(|| {
            tr(
                &format!(
                    "models/{name}.ry defines no model: it holds a line like `{} = model(\"{}\" {{...}})`",
                    plural(name),
                    plural(name)
                ),
                &format!(
                    "models/{name}.ry ne définit pas de modèle : il contient une ligne comme `{} = model(\"{}\" {{...}})`",
                    plural(name),
                    plural(name)
                ),
            )
        })
}

/// An application that keeps data and says nowhere where: it keeps it with
/// Nuage DB in the folder `data/` (without it, the data would be in memory,
/// gone at each start). `NUAGE_URL` or `DATABASE_URL` still win in production.
fn keep_data(plan: &mut Plan) {
    if plan.app.has("nuage(") || plan.app.has("database(") {
        return;
    }
    plan.app.add_first_step("nuage(\"data\")");
    plan.next.push(tr(
        "the data is kept by Nuage DB in the folder data/ (`nuage(\"data\")`); in production, set NUAGE_URL and NUAGE_TOKEN, or DATABASE_URL",
        "les données sont gardées par Nuage DB dans le dossier data/ (`nuage(\"data\")`) ; en production, donnez NUAGE_URL et NUAGE_TOKEN, ou DATABASE_URL",
    ));
}

/// `make:model` and `make:api`.
fn model(plan: &mut Plan, args: &[String], api: bool, admin: bool) -> Result<(), String> {
    let name = named(args.first(), "facile make:model Post title:string")?;
    let table = plural(&name);
    if table == "users" {
        return Err(tr(
            "the table `users` is the one of the accounts: `facile make:auth` gives the application its users, and `auth.users` is their model",
            "la table `users` est celle des comptes : `facile make:auth` donne ses utilisateurs à l'application, et `auth.users` est leur modèle",
        ));
    }
    if taken(&table) {
        return Err(tr(
            &format!("`{table}`, the name of the model, is already a function of Facile or of Rythme: choose another name"),
            &format!("`{table}`, le nom du modèle, est déjà une fonction de Facile ou de Rythme : choisissez un autre nom"),
        ));
    }
    let fields = args[1..].iter().map(|s| parse_field(s)).collect::<Result<Vec<_>, _>>()?;
    for (i, f) in fields.iter().enumerate() {
        if fields[..i].iter().any(|g| g.name == f.name) {
            return Err(tr(&format!("the field `{}` is given twice", f.name), &format!("le champ `{}` est donné deux fois", f.name)));
        }
    }
    let mut code =
        format!("## The {}: a table of the database (`{table}`), also sent and received as JSON.\n", title(&table).to_lowercase());
    if fields.is_empty() {
        code.push_str(&format!("{table} = model(\"{table}\" {{}})\n"));
    } else {
        code.push_str(&format!("{table} = model(\"{table}\" {{\n"));
        for f in &fields {
            code.push_str(&f.line());
            code.push('\n');
        }
        code.push_str("})\n");
    }
    plan.files.push((PathBuf::from(format!("models/{name}.ry")), code));
    plan.app.add_use("models", &name)?;
    keep_data(plan);
    let value = format!("{name}.{table}");
    if !plan.app.add_to_list("models", "models([", &value) {
        plan.app.add_step(&format!("models([{value}])"), &["models", "database", "nuage"]);
    }
    if api {
        let path = format!("/api/{table}");
        plan.app.add_step(&format!("resource(\"{path}\" {value})"), &["resource", "models"]);
        plan.route = Some(("GET", path.clone()));
        let sent: Vec<String> = fields.iter().filter_map(|f| f.sample().map(|v| format!("{}: {v}", f.name))).collect();
        let mut test = format!(
            "# The REST API of the {table} (`resource(\"{path}\" {value})` in app.ry), tested\n# by `facile test`: in memory, on an empty database.\n\ntest \"the API of {table} creates a row, then lists it\"\n  created = client.post(\"{path}\" {{json: {{{}}}}})\n  assert_eq(created.status 201)\n",
            sent.join(" ")
        );
        if let Some(f) = fields.iter().find(|f| f.sample().is_some()) {
            test.push_str(&format!("  assert_eq(created.json.{} {})\n", f.name, f.sample().unwrap_or_default()));
        }
        test.push_str(&format!(
            "  listed = client.get(\"{path}\")\n  assert_eq(listed.status 200)\n  assert_eq(len(listed.json) 1)\n  assert_eq(client.get(\"{path}/{{created.json.id}}\").status 200)\nend\n"
        ));
        if fields.iter().any(|f| !f.optional && f.kind != ":bool" && f.kind != "belongs_to") {
            test.push_str(&format!(
                "\ntest \"the API of {table} refuses a row without its required fields\"\n  assert_eq(client.post(\"{path}\" {{json: {{}}}}).status 422)\nend\n"
            ));
        }
        plan.files.push((PathBuf::from(format!("tests/{table}_api_test.ry")), test));
        plan.next.push(tr(
            &format!("the API: GET, POST {path}; GET, PUT, PATCH, DELETE {path}/:id"),
            &format!("l'API : GET, POST {path} ; GET, PUT, PATCH, DELETE {path}/:id"),
        ));
    }
    if admin {
        // The model is not on the disk yet: its variable is the one just written.
        admin_models(plan, &[(name.clone(), value)])?;
    }
    if fields.is_empty() {
        plan.next.push(tr(
            &format!("add its fields in models/{name}.ry: `title: field(:text {{required: true max: 120}})`"),
            &format!("ajoutez ses champs dans models/{name}.ry : `title: field(:text {{required: true max: 120}})`"),
        ));
    }
    Ok(())
}

/// Puts models (`(file name, value)`) in the admin panel.
fn admin_models(plan: &mut Plan, models: &[(String, String)]) -> Result<(), String> {
    let mut missing = Vec::new();
    for (name, value) in models {
        if value != "auth.users" {
            plan.app.add_use("models", name)?;
        }
        if !plan.app.add_to_list("admin_panel", "models: [", value) {
            missing.push(value.clone());
        }
    }
    if !missing.is_empty() {
        if plan.app.has("admin_panel(") {
            return Err(tr(
                &format!("app.ry already has an admin panel whose list of models was not found: add {} to its `models: [...]`", missing.join(", ")),
                &format!("app.ry a déjà un panneau d'administration dont la liste des modèles n'a pas été trouvée : ajoutez {} à son `models: [...]`", missing.join(", ")),
            ));
        }
        plan.app.add_step(
            &format!("admin_panel({{models: [{}]}})", missing.join(" ")),
            &["admin_panel", "auth.accounts", "resource", "models"],
        );
    }
    plan.next.push(tr(
        "the admin panel is at /admin: with accounts, for the administrators; without them, for this machine only, while you develop",
        "le panneau d'administration est sur /admin : avec des comptes, pour les administrateurs ; sans eux, pour cette machine seulement, pendant le développement",
    ));
    Ok(())
}

fn admin(plan: &mut Plan, args: &[String], root: &Path) -> Result<(), String> {
    if args.is_empty() {
        return Err(tr(
            "give the models to manage: `facile make:admin Post Comment` (`auth.users` for the users of the accounts)",
            "donnez les modèles à gérer : `facile make:admin Post Comment` (`auth.users` pour les utilisateurs des comptes)",
        ));
    }
    let mut models = Vec::new();
    for given in args {
        if given == "auth.users" || snake(given) == "users" || snake(given) == "user" {
            if !plan.app.has("auth.accounts(") {
                return Err(tr(
                    "`auth.users` needs accounts: run `facile make:auth` first",
                    "`auth.users` demande des comptes : lancez d'abord `facile make:auth`",
                ));
            }
            models.push(("users".to_string(), "auth.users".to_string()));
            continue;
        }
        let name = named(Some(given), "facile make:admin Post")?;
        let variable = model_variable(root, &name)?;
        models.push((name.clone(), format!("{name}.{variable}")));
    }
    admin_models(plan, &models)
}

fn page(plan: &mut Plan, args: &[String]) -> Result<(), String> {
    let name = named(args.first(), "facile make:page about")?;
    let path = format!("/{}", name.replace('_', "-"));
    let shown = title(&name);
    plan.files.push((
        PathBuf::from(format!("pages/{name}.ry")),
        format!(
            "## `GET {path}`, rendered on the server with its SEO tags.\nfn show(req) = page({{title: \"{shown}\" description: \"{shown}.\" theme: true}} main([\n  h1(\"{shown}\")\n  p(\"Edit pages/{name}.ry.\")\n]))\n"
        ),
    ));
    plan.files.push((
        PathBuf::from(format!("tests/{name}_test.ry")),
        format!(
            "# The page {path} (pages/{name}.ry), tested by `facile test`.\n\ntest \"GET {path} shows the page\"\n  response = client.get(\"{path}\")\n  assert_eq(response.status 200)\n  assert(response.body.contains(\"<h1>{shown}</h1>\") \"the heading of the page\")\nend\n"
        ),
    ));
    plan.app.add_use("pages", &name)?;
    plan.app.add_step(&format!("on_get(\"{path}\" {name}.show)"), &["on_get", "resource", "models"]);
    plan.route = Some(("GET", path.clone()));
    plan.next.push(tr(&format!("the page: http://localhost:3000{path}"), &format!("la page : http://localhost:3000{path}")));
    Ok(())
}

/// `make:island counter`: a component in `client/`, shown on a page of its own.
fn island(plan: &mut Plan, args: &[String]) -> Result<(), String> {
    let name = named(args.first(), "facile make:island counter")?;
    let path = format!("/{}", name.replace('_', "-"));
    let shown = title(&name);
    plan.files.push((
        PathBuf::from(format!("client/{name}.ry")),
        format!(
            "# An island: a component computed on the server, then alive in the browser\n# (Rythme compiled to WebAssembly). Each click sends a message to `update`,\n# which returns the new state; `view` draws it.\n\nfn init(props) = {{n: props.start}}\n\nfn update(state message) = match message\n  :plus -> {{..state n: state.n + 1}}\n  :minus -> {{..state n: state.n - 1}}\nend\n\nfn view(state) = div({{style: \"display: flex; gap: 1rem; align-items: center\"}} [\n  button({{on_click: :minus \"aria-label\": \"minus\"}} [\"−\"])\n  strong([state.n])\n  button({{on_click: :plus \"aria-label\": \"plus\"}} [\"+\"])\n])\n\ncomponent = {{name: \"{name}\" init update view}}\n"
        ),
    ));
    plan.files.push((
        PathBuf::from(format!("tests/{name}_test.ry")),
        format!(
            "# The island {name} (client/{name}.ry), tested by `facile test`: its first view\n# is computed on the server, in the page.\n\ntest \"GET {path} shows the island\"\n  response = client.get(\"{path}\")\n  assert_eq(response.status 200)\n  assert(response.body.contains(\"data-component=\\\"{name}\\\"\") \"the island is in the page\")\nend\n"
        ),
    ));
    plan.app.add_use("client", &name)?;
    plan.app.add_step(
        &format!("on_get(\"{path}\" fn(req) = page({{title: \"{shown}\" theme: true}} main(island({name}.component {{start: 0}}))))"),
        &["on_get", "resource", "models"],
    );
    plan.route = Some(("GET", path.clone()));
    plan.next.push(tr(
        &format!("the island: http://localhost:3000{path}; put `island({name}.component {{start: 0}})` in any page"),
        &format!("l'îlot : http://localhost:3000{path} ; mettez `island({name}.component {{start: 0}})` dans n'importe quelle page"),
    ));
    Ok(())
}

fn test_file(plan: &mut Plan, args: &[String]) -> Result<(), String> {
    let name = named(args.first(), "facile make:test checkout")?;
    let name = name.strip_suffix("_test").unwrap_or(&name).to_string();
    plan.files.push((
        PathBuf::from(format!("tests/{name}_test.ry")),
        format!(
            "# Run by `facile test`: against the application, in memory, on an empty\n# database where `on_start` ran. `client.get`, `client.post`... send\n# requests; `client.login({{email: \"ada@example.com\"}})` logs a user in.\n\ntest \"{}\"\n  response = client.get(\"/\")\n  assert_eq(response.status 200)\nend\n",
            title(&name).to_lowercase()
        ),
    ));
    Ok(())
}

fn migration(plan: &mut Plan, args: &[String], root: &Path, versions: &[i64]) -> Result<(), String> {
    let name = named(args.first(), "facile make:migration add_slug")?;
    // After the migrations of the application, and after the files of the folder.
    let mut last = versions.iter().copied().max().unwrap_or(0);
    if let Ok(entries) = std::fs::read_dir(root.join("migrations")) {
        for e in entries.flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            if file.ends_with(&format!("_{name}.ry")) {
                return Err(tr(
                    &format!("the migration `{name}` already exists (migrations/{file}): give this one another name"),
                    &format!("la migration `{name}` existe déjà (migrations/{file}) : donnez un autre nom à celle-ci"),
                ));
            }
            let digits: String = file.chars().take_while(char::is_ascii_digit).collect();
            last = last.max(digits.parse().unwrap_or(0));
        }
    }
    let version = last + 1;
    // A file of the folder has its own top-level names, and sees those of app.ry: a name no application has.
    let function = format!("migrate_{name}");
    plan.files.push((
        PathBuf::from(format!("migrations/{version:04}_{name}.ry")),
        format!(
            "# Migration {version}: {name}. It runs once, in a transaction, when the server\n# starts and with `facile db:migrate`; `facile db:status` lists the migrations.\n#\n# A step is SQL in a text, a model (its table is made or completed), a\n# function that uses `db`, a record with a step for each database, or a list\n# of steps. A file that needs a model uses the file that defines it:\n#   use ../models/post\n#   migration({version} \"{name}\" [post.posts {function}])\n\nfn {function}()\n  # db.update_where(post.posts |> where(:slug None) {{slug: \"to-come\"}})?\n  Ok(\"nothing to change yet\")\nend\n\nmigration({version} \"{name}\" {function})\n"
        ),
    ));
    if !plan.app.has("migrations(\"migrations\")") {
        plan.app.add_step("migrations(\"migrations\")", &["migrations", "models", "database", "nuage"]);
    }
    plan.next.push(tr(
        "write its steps, then `facile db:migrate` (or start the server): `facile db:status` lists the migrations",
        "écrivez ses étapes, puis `facile db:migrate` (ou démarrez le serveur) : `facile db:status` liste les migrations",
    ));
    Ok(())
}

fn auth(plan: &mut Plan) -> Result<(), String> {
    if plan.app.has("auth.accounts(") {
        return Err(tr(
            "the application already has accounts (`auth.accounts` in app.ry)",
            "l'application a déjà des comptes (`auth.accounts` dans app.ry)",
        ));
    }
    keep_data(plan);
    plan.app.add_step("auth.accounts()", &["resource", "models", "database", "nuage"]);
    plan.route = Some(("GET", "/login".to_string()));
    plan.files.push((
        PathBuf::from("tests/accounts_test.ry"),
        "# The accounts (`auth.accounts()` in app.ry), tested by `facile test`:\n# passwords are hashed with almost no work there, and `client.login` logs a\n# user in without the login page.\n\ntest \"the account page is for users who logged in\"\n  assert_eq(client.get(\"/account\").status 401)\n  user = client.login({email: \"ada@example.com\" name: \"Ada\"})\n  assert_eq(user.email \"ada@example.com\")\n  assert_eq(client.get(\"/account\").status 200)\n  client.logout()\n  assert_eq(client.get(\"/account\").status 401)\nend\n\ntest \"a visitor who asks for a page is sent to the login page\"\n  response = client.get(\"/account\" {headers: {accept: \"text/html\"}})\n  assert_eq(response.status 303)\n  assert(response.headers.location.starts_with(\"/login\") \"to the login page\")\nend\n"
            .to_string(),
    ));
    plan.next.push(tr(
        "the pages: /register, /login, /account, /forgot-password; guard a route with `on_get(\"/dashboard\" dashboard [auth.login_required])`, read the user with `req.user()`",
        "les pages : /register, /login, /account, /forgot-password ; gardez une route avec `on_get(\"/dashboard\" dashboard [auth.login_required])`, lisez l'utilisateur avec `req.user()`",
    ));
    plan.next.push(tr(
        "in production, set APP_KEY (`openssl rand -base64 48`): it signs the sessions and the logins",
        "en production, donnez APP_KEY (`openssl rand -base64 48`) : elle signe les sessions et les connexions",
    ));
    Ok(())
}

/// Prints a line. A generator finishes its work even when nobody reads
/// what it says (`facile make:page about | head -1`).
fn say(line: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// Runs a generator in the current folder, which holds `app.ry`.
pub fn run(command: &str, args: &[String], api: bool, admin_too: bool) -> Result<(), String> {
    if command == "make:deploy" {
        return crate::deploy::run(args.first().map(String::as_str));
    }
    let root = PathBuf::from(".");
    let app_path = root.join("app.ry");
    let Ok(original) = std::fs::read_to_string(&app_path) else {
        return Err(tr(
            "no app.ry here: run the generators in the folder of the application (`facile new my-app` makes one)",
            "pas d'app.ry ici : lancez les générateurs dans le dossier de l'application (`facile new mon-app` en crée une)",
        ));
    };
    let file = app_path.canonicalize().unwrap_or(app_path.clone());
    crate::set_global(&file, false);
    // The application as it is: whether it loads, and its migrations.
    let before = load(&file);
    let versions = before.clone().map(|l| l.versions).unwrap_or_default();
    let mut plan = Plan { files: Vec::new(), app: AppFile::new(&original), next: Vec::new(), route: None };
    match command {
        "make:model" => model(&mut plan, args, api, admin_too)?,
        "make:api" => model(&mut plan, args, true, admin_too)?,
        "make:page" => page(&mut plan, args)?,
        "make:island" => island(&mut plan, args)?,
        "make:test" => test_file(&mut plan, args)?,
        "make:migration" => migration(&mut plan, args, &root, &versions)?,
        "make:auth" => auth(&mut plan)?,
        "make:admin" => admin(&mut plan, args, &root)?,
        other => {
            return Err(tr(
                &format!("unknown generator `{other}`:\n\n{}", usage()),
                &format!("générateur inconnu `{other}` :\n\n{}", usage()),
            ));
        }
    }
    // Nothing is written when one of the files exists.
    if let Some((path, _)) = plan.files.iter().find(|(p, _)| root.join(p).exists()) {
        return Err(tr(
            &format!("`{}` already exists: a generator never overwrites a file (delete it, or choose another name)", path.display()),
            &format!(
                "`{}` existe déjà : un générateur n'écrase jamais un fichier (supprimez-le, ou choisissez un autre nom)",
                path.display()
            ),
        ));
    }
    for (path, content) in &plan.files {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&full, formatted(content)).map_err(|e| format!("{}: {e}", full.display()))?;
        say(&format!("✓ {}", path.display()));
    }
    if !plan.app.added.is_empty() {
        let mut new = plan.app.text();
        // An application that was formatted stays formatted.
        if formatted(&original) == original {
            new = formatted(&new);
        }
        std::fs::write(&app_path, &new).map_err(|e| format!("app.ry: {e}"))?;
        let lines = plan.app.added.iter().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n");
        // Loaded again: the lines are read, and the route they add is there.
        let after = load(&file).and_then(|loaded| match &plan.route {
            Some((method, path)) if !loaded.routes.iter().any(|(m, p)| m == method && p == path) => Err(String::new()),
            _ => Ok(()),
        });
        match (after, &before) {
            (Ok(()), _) => say(&format!("✓ app.ry\n{lines}")),
            (Err(_), Err(_)) => say(&tr(
                &format!("! app.ry had errors before (see `facile check`): these lines were added without being checked\n{lines}"),
                &format!(
                    "! app.ry avait déjà des erreurs (voir `facile check`) : ces lignes ont été ajoutées sans être vérifiées\n{lines}"
                ),
            )),
            (Err(_), Ok(_)) => {
                // Written another way than the generators expect: left as it was.
                std::fs::write(&app_path, &original).map_err(|e| format!("app.ry: {e}"))?;
                return Err(tr(
                    &format!("the files are written, but app.ry could not take their lines (it is left as it was). Add them yourself, the `use` lines at the top and the others to the application:\n{lines}"),
                    &format!("les fichiers sont écrits, mais app.ry n'a pas pu recevoir leurs lignes (il est laissé tel quel). Ajoutez-les vous-même, les lignes `use` en haut et les autres à l'application :\n{lines}"),
                ));
            }
        }
    }
    for line in &plan.next {
        say(&format!("  {line}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(snake("BlogPost"), "blog_post");
        assert_eq!(snake("blog-post"), "blog_post");
        assert_eq!(snake("Post"), "post");
        assert_eq!(snake("APIKey"), "apikey");
        assert_eq!(snake(" add slug "), "add_slug");
        assert_eq!(snake("v2Thing"), "v2_thing");
        assert_eq!(plural("post"), "posts");
        assert_eq!(plural("category"), "categories");
        assert_eq!(plural("day"), "days");
        assert_eq!(plural("box"), "boxes");
        assert_eq!(plural("class"), "classes");
        assert_eq!(plural("blog_post"), "blog_posts");
        assert_eq!(title("blog_post"), "Blog post");
        assert!(is_name("add_slug2") && !is_name("2fast") && !is_name("Post") && !is_name(""));
    }

    #[test]
    fn fields() {
        let line = |s: &str| parse_field(s).map(|f| f.line());
        assert_eq!(line("title:string").unwrap(), "  title: field(:text {required: true max: 255})");
        assert_eq!(line("body:text").unwrap(), "  body: field(:text {required: true})");
        assert_eq!(line("published:bool").unwrap(), "  published: field(:bool {default: false})");
        assert_eq!(line("views:int?").unwrap(), "  views: :int");
        assert_eq!(line("slug:string:unique").unwrap(), "  slug: field(:text {required: true unique: true max: 255})");
        assert_eq!(line("code:string?:unique:index").unwrap(), "  code: field(:text {unique: true index: true max: 255})");
        assert_eq!(line("price:float").unwrap(), "  price: field(:float {required: true})");
        assert_eq!(line("due:date?").unwrap(), "  due: :date");
        assert_eq!(line("author:belongs_to").unwrap(), "  author: belongs_to(\"authors\")");
        assert!(line("title").unwrap_err().contains("name:kind"));
        assert!(line("title:varchar").unwrap_err().contains("string, text, int"));
        assert!(line("Title:string").unwrap_err().contains("field name"));
        assert!(line("id:int").unwrap_err().contains("already has"));
        assert!(line("title:string:primary").unwrap_err().contains(":unique"));
    }

    const APP: &str = "# An application.\n\nuse client/counter\n\nfn home(req) = \"x\"\n\napp(\"x\")\n  |> nuage(\"data\")\n  |> models([task.tasks])\n  |> resource(\"/api/tasks\" task.tasks)\n  |> on_get(\"/\" home)\n  |> middleware(mw.shield())\n";

    #[test]
    fn lines_go_where_their_kind_is() {
        let mut app = AppFile::new(APP);
        app.add_use("models", "post").unwrap();
        assert!(app.add_to_list("models", "models([", "post.posts"));
        app.add_step("resource(\"/api/posts\" post.posts)", &["resource", "models"]);
        app.add_step("on_get(\"/about\" about.show)", &["on_get"]);
        app.add_step("auth.accounts()", &["nothing"]);
        let text = app.text();
        assert!(text.contains("use client/counter\nuse models/post\n"), "{text}");
        assert!(text.contains("  |> models([task.tasks post.posts])\n  |> resource(\"/api/tasks\" task.tasks)\n  |> resource(\"/api/posts\" post.posts)\n  |> on_get(\"/\" home)\n  |> on_get(\"/about\" about.show)\n  |> middleware(mw.shield())\n  |> auth.accounts()\n"), "{text}");
        // Twice is once.
        assert!(app.add_to_list("models", "models([", "post.posts"));
        app.add_use("models", "post").unwrap();
        assert_eq!(app.text(), text);
        // Another file under the same name is refused.
        assert!(app.add_use("pages", "post").unwrap_err().contains("another name"));
    }

    #[test]
    fn an_application_written_on_one_line_or_without_use() {
        let mut app = AppFile::new("app(\"x\") |> on_get(\"/\" fn(req) = \"x\")\n# the end\n");
        app.add_use("pages", "about").unwrap();
        app.add_step("on_get(\"/about\" about.show)", &["on_get"]);
        assert_eq!(
            app.text(),
            "use pages/about\n\napp(\"x\") |> on_get(\"/\" fn(req) = \"x\")\n  |> on_get(\"/about\" about.show)\n# the end\n"
        );
        let mut app = AppFile::new("# A comment.\n\nx = 1\n\napp(\"x\")\n");
        app.add_use("pages", "about").unwrap();
        assert!(!app.add_to_list("models", "models([", "a.b"));
        app.add_step("models([a.b])", &["models"]);
        assert_eq!(app.text(), "# A comment.\n\nuse pages/about\n\nx = 1\n\napp(\"x\")\n  |> models([a.b])\n");
    }

    #[test]
    fn the_database_comes_first() {
        let mut app = AppFile::new("# A.\n\napp(\"x\")\n  |> on_get(\"/\" home)\n  |> middleware(mw.shield())  # the shield\n");
        app.add_first_step("nuage(\"data\")");
        app.add_step("models([a.b])", &["models", "database", "nuage"]);
        assert_eq!(
            app.text(),
            "# A.\n\napp(\"x\")\n  |> nuage(\"data\")\n  |> models([a.b])\n  |> on_get(\"/\" home)\n  |> middleware(mw.shield())  # the shield\n"
        );
        // On one line: at the end.
        let mut app = AppFile::new("app(\"x\") |> on_get(\"/\" home)\n");
        app.add_first_step("nuage(\"data\")");
        assert_eq!(app.text(), "app(\"x\") |> on_get(\"/\" home)\n  |> nuage(\"data\")\n");
    }

    #[test]
    fn the_models_of_the_admin_panel() {
        let mut app = AppFile::new("app(\"x\")\n  |> admin_panel({models: [a.b] title: \"Back\"})\n");
        assert!(app.add_to_list("admin_panel", "models: [", "c.d"));
        assert_eq!(app.text(), "app(\"x\")\n  |> admin_panel({models: [a.b c.d] title: \"Back\"})\n");
        let mut app =
            AppFile::new("app(\"x\")\n  |> admin_panel({\n    models: [\n      a.b\n    ]\n    title: \"Back\"\n  })\n  |> health()\n");
        assert!(app.add_to_list("admin_panel", "models: [", "c.d"));
        assert_eq!(
            app.text(),
            "app(\"x\")\n  |> admin_panel({\n    models: [\n      a.b\n      c.d\n    ]\n    title: \"Back\"\n  })\n  |> health()\n"
        );
        let mut app = AppFile::new("app(\"x\")\n  |> admin_panel({models: []})\n");
        assert!(app.add_to_list("admin_panel", "models: [", "c.d"));
        assert_eq!(app.text(), "app(\"x\")\n  |> admin_panel({models: [c.d]})\n");
    }
}
