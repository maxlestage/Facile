//! Templates in files: `template("page.html" {title: "Home"})` renders a
//! file of the application's `templates/` folder with minijinja, the
//! language of Jinja: inheritance (`{% extends %}`, `{% block %}`),
//! `{% include %}`, macros, loops, conditions and filters. Values are
//! escaped in the files whose name ends with `.html`, `.htm` or `.xml`.
//!
//! Every file of the folder is read and compiled when the application is
//! loaded: a mistake stops `facile check`, `facile serve` and `facile dev`
//! with the file and the line. The files do not change while the server
//! runs (`facile dev` starts again when one changes), so rendering reads
//! nothing but its data: a page made from a template is kept by the cache of
//! pure responses exactly when the data it was given was.
//!
//! The workers of a server share the compiled templates. An application
//! without a `templates/` folder runs nothing of this.

/// The folder of the templates, in the application's folder.
pub const FOLDER: &str = "templates";

#[cfg(feature = "templates")]
mod engine {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock};

    use super::FOLDER;
    use facile_core::util::tr;
    use minijinja::{Environment, Value as Jinja};
    use rythme::value::Value;

    /// The largest template file read.
    const MAX_FILE: u64 = 4 << 20;

    /// The compiled templates of an application.
    pub struct Templates {
        env: Environment<'static>,
        /// The names of the files, for the message of a name that is none of them.
        names: Vec<String>,
    }

    thread_local! {
        /// The templates of this thread's application: `None` without a folder.
        static CURRENT: RefCell<Option<Arc<Templates>>> = const { RefCell::new(None) };
    }

    /// What was compiled, by folder, with what its files were then: the workers
    /// of a server compile once, and a folder that changed is compiled again.
    type Compiled = Vec<(PathBuf, Vec<(String, u64, u128)>, Arc<Templates>)>;

    fn compiled() -> &'static Mutex<Compiled> {
        static C: OnceLock<Mutex<Compiled>> = OnceLock::new();
        C.get_or_init(|| Mutex::new(Vec::new()))
    }

    /// The files of the folder, by name (`layouts/base.html`), with their size and their date.
    fn files(folder: &Path) -> Vec<(String, PathBuf, u64, u128)> {
        let mut out = Vec::new();
        let mut stack = vec![folder.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let path = e.path();
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file() {
                    let relative = path
                        .strip_prefix(folder)
                        .unwrap_or(&path)
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    let modified =
                        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                    out.push((relative, path, meta.len(), modified));
                }
            }
        }
        out.sort();
        out
    }

    /// Where a mistake of minijinja is: `templates/page.html, line 3: ...`.
    fn told(e: &minijinja::Error) -> String {
        let what = match e.detail() {
            Some(d) => format!("{}: {d}", e.kind()),
            None => e.kind().to_string(),
        };
        let mut out = match (e.name(), e.line()) {
            (Some(name), Some(line)) => {
                tr(&format!("{FOLDER}/{name}, line {line}: {what}"), &format!("{FOLDER}/{name}, ligne {line} : {what}"))
            }
            (Some(name), None) => format!("{FOLDER}/{name}: {what}"),
            _ => what,
        };
        // A mistake in a template that another one includes or extends: where it came from.
        let mut source = std::error::Error::source(e);
        while let Some(s) = source {
            if let Some(inner) = s.downcast_ref::<minijinja::Error>() {
                out.push_str(&format!(" ({})", told(inner)));
                break;
            }
            source = s.source();
        }
        out
    }

    fn compile(found: &[(String, PathBuf, u64, u128)]) -> Result<Templates, String> {
        let mut env = Environment::new();
        let mut names = Vec::new();
        for (name, path, len, _) in found {
            if *len > MAX_FILE {
                return Err(tr(
                    &format!("{FOLDER}/{name} takes {len} bytes, and a template {MAX_FILE} at most"),
                    &format!("{FOLDER}/{name} prend {len} octets, et un modèle {MAX_FILE} au plus"),
                ));
            }
            let bytes = std::fs::read(path)
                .map_err(|e| tr(&format!("{FOLDER}/{name} cannot be read: {e}"), &format!("{FOLDER}/{name} ne se lit pas : {e}")))?;
            // A file that is not text (an image kept there) is no template: it is left aside.
            let Ok(source) = String::from_utf8(bytes) else { continue };
            env.add_template_owned(name.clone(), source).map_err(|e| told(&e))?;
            names.push(name.clone());
        }
        Ok(Templates { env, names })
    }

    /// Reads and compiles the templates of the application whose folder is
    /// `root`, when it has a `templates/` folder; on its thread.
    pub fn prepare(root: &Path) -> Result<(), String> {
        let folder = root.join(FOLDER);
        if !folder.is_dir() {
            CURRENT.with(|c| *c.borrow_mut() = None);
            return Ok(());
        }
        let found = files(&folder);
        let stamp: Vec<(String, u64, u128)> = found.iter().map(|(n, _, len, at)| (n.clone(), *len, *at)).collect();
        let mut all = compiled().lock().unwrap_or_else(|p| p.into_inner());
        let templates = match all.iter().find(|(f, s, _)| *f == folder && *s == stamp) {
            Some((_, _, t)) => t.clone(),
            None => {
                let t = Arc::new(compile(&found)?);
                all.retain(|(f, ..)| *f != folder);
                all.push((folder, stamp, t.clone()));
                t
            }
        };
        drop(all);
        CURRENT.with(|c| *c.borrow_mut() = Some(templates));
        Ok(())
    }

    /// What a value of Rythme is in a template: records and dicts are maps,
    /// lists are lists, `Some(x)` is `x` and `None` is none, a view is its HTML
    /// (written as it is).
    pub fn value(v: &Value) -> Jinja {
        use facile_core::util::{payload, variant_name};
        match v {
            Value::Unit => Jinja::from(()),
            Value::Bool(b) => Jinja::from(*b),
            Value::Int(n) => Jinja::from(*n),
            Value::Float(x) => Jinja::from(*x),
            Value::Text(t) => Jinja::from(t.as_str()),
            Value::Symbol(s) => Jinja::from(&*s.name()),
            Value::List(l) => l.iter().map(value).collect(),
            Value::Set(_) | Value::Big(_) => json(&facile_core::json::to_json(v)),
            Value::Record(r) if facile_core::view::is_element(r) || (r.len() == 1 && r.get("raw").is_some()) => {
                Jinja::from_safe_string(facile_core::view::render(v))
            }
            Value::Record(r) => {
                let map: BTreeMap<Jinja, Jinja> = r.iter().map(|(k, x)| (Jinja::from(&**k), value(x))).collect();
                Jinja::from(map)
            }
            Value::Dict(_) => json(&facile_core::json::to_json(v)),
            Value::Variant(_) => match variant_name(v).as_deref() {
                Some("None") => Jinja::from(()),
                Some("Some" | "Ok") => value(&payload(v)),
                _ => json(&facile_core::json::to_json(v)),
            },
            _ => Jinja::from(()),
        }
    }

    /// A JSON value as a value of a template.
    fn json(j: &serde_json::Value) -> Jinja {
        match j {
            serde_json::Value::Null => Jinja::from(()),
            serde_json::Value::Bool(b) => Jinja::from(*b),
            serde_json::Value::Number(n) => match n.as_i64() {
                Some(i) => Jinja::from(i),
                None => Jinja::from(n.as_f64().unwrap_or(0.0)),
            },
            serde_json::Value::String(s) => Jinja::from(s.as_str()),
            serde_json::Value::Array(a) => a.iter().map(json).collect(),
            serde_json::Value::Object(o) => {
                let map: BTreeMap<Jinja, Jinja> = o.iter().map(|(k, x)| (Jinja::from(k.as_str()), json(x))).collect();
                Jinja::from(map)
            }
        }
    }

    /// The text of the template `name` given `data`.
    pub fn render(name: &str, data: &Value) -> Result<String, String> {
        let Some(templates) = CURRENT.with(|c| c.borrow().clone()) else {
            return Err(tr(
                &format!("there is no `{FOLDER}` folder next to app.ry: put `{name}` in `{FOLDER}/{name}`"),
                &format!("il n'y a pas de dossier `{FOLDER}` à côté d'app.ry : mettez `{name}` dans `{FOLDER}/{name}`"),
            ));
        };
        let template = templates.env.get_template(name).map_err(|e| {
            if e.kind() == minijinja::ErrorKind::TemplateNotFound {
                let known = templates.names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
                tr(
                    &format!("there is no template `{name}` in `{FOLDER}/`; it holds {known}"),
                    &format!("il n'y a pas de modèle `{name}` dans `{FOLDER}/` ; il contient {known}"),
                )
            } else {
                told(&e)
            }
        })?;
        template.render(value(data)).map_err(|e| told(&e))
    }
}

#[cfg(feature = "templates")]
pub use engine::{prepare, render, value};

/// A build of facile without templates (`--no-default-features`): nothing
/// is read, and `template` says how to have them.
#[cfg(not(feature = "templates"))]
pub fn prepare(_: &std::path::Path) -> Result<(), String> {
    Ok(())
}

#[cfg(not(feature = "templates"))]
pub fn render(_: &str, _: &rythme::value::Value) -> Result<String, String> {
    Err(facile_core::util::tr(
        "this build of facile has no templates: install it with `cargo install --git https://github.com/maxlestage/Facile facile --features templates`",
        "cette version de facile n'a pas les modèles : installez-la avec `cargo install --git https://github.com/maxlestage/Facile facile --features templates`",
    ))
}
