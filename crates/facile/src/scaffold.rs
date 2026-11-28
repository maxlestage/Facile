//! `facile new NAME`: a whole application, ready to develop, to test and to deploy.

use std::path::Path;

/// The files every new application has: (path, content); `{{nom}}` becomes its name.
const COMMON: &[(&str, &str)] = &[
    ("README.md", include_str!("../templates/README.md")),
    (".gitignore", include_str!("../templates/gitignore")),
    (".dockerignore", include_str!("../templates/dockerignore")),
    (".env.example", include_str!("../templates/env.example")),
    ("Dockerfile", include_str!("../templates/Dockerfile")),
    ("heroku.yml", include_str!("../templates/heroku.yml")),
    ("app.json", include_str!("../templates/app.json")),
    (".github/workflows/ci.yml", include_str!("../templates/ci.yml")),
];

/// A page, a model with its REST API, an island in the browser, tests.
const FULL: &[(&str, &str)] = &[
    ("app.ry", include_str!("../templates/app.ry")),
    ("models/tache.ry", include_str!("../templates/models/tache.ry")),
    ("client/compteur.ry", include_str!("../templates/client/compteur.ry")),
    ("public/style.css", include_str!("../templates/public/style.css")),
    ("tests/app_test.ry", include_str!("../templates/tests/app_test.ry")),
];

/// `--minimal`: one page, its test, nothing in the browser.
const MINIMAL: &[(&str, &str)] = &[
    ("app.ry", include_str!("../templates/minimal/app.ry")),
    ("tests/app_test.ry", include_str!("../templates/minimal/tests/app_test.ry")),
];

/// The table of the files, in the README.
const FULL_FILES: &str = "| File | Role |
|---|---|
| `app.ry` | the application: its routes, its pages |
| `models/tache.ry` | a model: a table of the database, and its REST API |
| `client/compteur.ry` | a component that lives in the browser |
| `tests/` | the tests, run by `facile test` |
| `public/` | files served at `/static` |
| `.env.example` | the settings, to copy to `.env` |
| `Dockerfile`, `heroku.yml`, `app.json` | deployment |";

const MINIMAL_FILES: &str = "| File | Role |
|---|---|
| `app.ry` | the application: its routes, its pages |
| `tests/` | the tests, run by `facile test` |
| `.env.example` | the settings, to copy to `.env` |
| `Dockerfile`, `heroku.yml`, `app.json` | deployment |";

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

pub fn create(name: &str, minimal: bool) -> Result<(), String> {
    let dir = Path::new(name);
    let shown = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    if shown.is_empty() || shown.contains(['"', '\\', '{', '}', '<', '>', '&']) || shown.starts_with('-') {
        return Err(tr("give a simple name: `facile new my-app`", "donnez un nom simple : `facile new mon-app`"));
    }
    if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(tr(&format!("`{name}` already exists and is not empty"), &format!("`{name}` existe déjà et n'est pas vide")));
    }
    let (files, table) = if minimal { (MINIMAL, MINIMAL_FILES) } else { (FULL, FULL_FILES) };
    for (path, content) in files.iter().chain(COMMON) {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let content = content.replace("{{fichiers}}", table).replace("{{nom}}", &shown);
        std::fs::write(&file, content).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let n = files.len() + COMMON.len();
    println!(
        "{}",
        tr(
            &format!(
                "✓ {shown} created ({n} files).\n\n  cd {name}\n  facile dev        http://localhost:3000\n  facile test       its tests, in memory\n\nDatabase: Nuage DB, in data/ while you develop; set NUAGE_URL and NUAGE_TOKEN (or DATABASE_URL) in production.\nNext: `facile make:page about`, `facile make:api Post title:string`; `facile help` lists the commands.\n"
            ),
            &format!(
                "✓ {shown} est créée ({n} fichiers).\n\n  cd {name}\n  facile dev        http://localhost:3000\n  facile test       ses tests, en mémoire\n\nBase de données : Nuage DB, dans data/ pendant le développement ; donnez NUAGE_URL et NUAGE_TOKEN (ou DATABASE_URL) en production.\nEnsuite : `facile make:page about`, `facile make:api Post title:string` ; `facile help` liste les commandes.\n"
            ),
        )
    );
    Ok(())
}
