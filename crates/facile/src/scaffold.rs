//! `facile new NAME`: a small application, ready to develop and to test;
//! `facile new NAME --full`: a whole one, ready to deploy as well.

use std::path::Path;

/// A new application: one page with a route that takes a parameter, its
/// tests, a README of four commands. What it needs later (a model, an island,
/// the files of a deployment) is one command each (`facile add`, `facile deploy`).
const START: &[(&str, &str)] = &[
    ("app.ry", include_str!("../templates/minimal/app.ry")),
    ("tests/app_test.ry", include_str!("../templates/minimal/tests/app_test.ry")),
    ("README.md", include_str!("../templates/minimal/README.md")),
    (".gitignore", include_str!("../templates/gitignore")),
];

/// The same, with its comments and its texts in French (`--lang fr`).
const START_FR: &[(&str, &str)] = &[
    ("app.ry", include_str!("../templates/minimal/app.fr.ry")),
    ("tests/app_test.ry", include_str!("../templates/minimal/tests/app_test.fr.ry")),
    ("README.md", include_str!("../templates/minimal/README.fr.md")),
    (".gitignore", include_str!("../templates/minimal/gitignore.fr")),
];

/// What running in a container needs: `facile deploy docker`.
pub const DOCKER: &[(&str, &str)] = &[
    ("Dockerfile", include_str!("../templates/Dockerfile")),
    (".dockerignore", include_str!("../templates/dockerignore")),
    (".env.example", include_str!("../templates/env.example")),
];

/// The workflow of GitHub Actions: `facile deploy github`.
pub const GITHUB: &[(&str, &str)] = &[(".github/workflows/ci.yml", include_str!("../templates/ci.yml"))];

/// `--full`: a page, a model with its REST API, an island in the browser, tests.
const FULL: &[(&str, &str)] = &[
    ("app.ry", include_str!("../templates/app.ry")),
    ("models/task.ry", include_str!("../templates/models/task.ry")),
    ("client/counter.ry", include_str!("../templates/client/counter.ry")),
    ("public/style.css", include_str!("../templates/public/style.css")),
    ("tests/app_test.ry", include_str!("../templates/tests/app_test.ry")),
    ("README.md", include_str!("../templates/README.md")),
    (".gitignore", include_str!("../templates/gitignore")),
];

/// The table of the files, in the README of `--full`.
const FULL_FILES: &str = "| File | Role |
|---|---|
| `app.ry` | the application: its routes, its pages |
| `models/task.ry` | a model: a table of the database, and its REST API |
| `client/counter.ry` | a component that lives in the browser |
| `tests/` | the tests, run by `facile test` |
| `public/` | files served at `/static` |
| `.env.example` | the settings, to copy to `.env` |
| `Dockerfile`, `.dockerignore` | deployment |
| `.github/workflows/` | `ci.yml` checks and tests each push, then merges the green branches |";

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

/// Whether `name` can name an application: ASCII letters, digits, `-` and
/// `_`, starting with a letter, 64 characters at most. It is written in
/// `app.ry` and the README, and it becomes the folder.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The name of the application's Docker image: `Shop` gives `shop`. Docker
/// refuses capitals, some runs of `-` and `_`, and a name that ends with one.
pub fn image_name(name: &str) -> String {
    let mut image = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            image.push(c.to_ascii_lowercase());
        } else if !image.ends_with(['-', '_']) {
            image.push(c);
        }
    }
    image.trim_end_matches(['-', '_']).to_string()
}

/// What `facile new` writes.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// One page and its tests (the default; `--minimal` says the same).
    Start,
    /// `--full`: a page, a model and its API, an island, and what deploying needs.
    Full,
}

/// Writes a new application in the folder `name`. `french`: its comments and
/// its texts in French (`--lang fr`; the `--full` one is in English).
pub fn create(name: &str, kind: Kind, french: bool) -> Result<(), String> {
    let dir = Path::new(name);
    let shown = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    if !valid_name(&shown) {
        return Err(tr(
            &format!("`{shown}` is not a valid name: use letters, digits, `-` and `_`, starting with a letter, 64 characters at most (`facile new my-app`, `facile new blog2`, `facile new sites/todo_list`)"),
            &format!("`{shown}` n'est pas un nom valide : utilisez des lettres, des chiffres, `-` et `_`, en commençant par une lettre, 64 caractères au plus (`facile new mon-app`, `facile new blog2`, `facile new sites/liste_de_taches`)"),
        ));
    }
    if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(tr(&format!("`{name}` already exists and is not empty"), &format!("`{name}` existe déjà et n'est pas vide")));
    }
    let files: Vec<(&str, &str)> = match kind {
        Kind::Start if french => START_FR.to_vec(),
        Kind::Start => START.to_vec(),
        Kind::Full => FULL.iter().chain(DOCKER).chain(GITHUB).copied().collect(),
    };
    for (path, content) in &files {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let content = content.replace("{{files}}", FULL_FILES).replace("{{image}}", &image_name(&shown)).replace("{{name}}", &shown);
        std::fs::write(&file, content).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let n = files.len();
    let git = if init_git(dir) {
        tr(
            &format!("Git: a new repository, on the branch `{BRANCH}`; nothing is committed yet.\n"),
            &format!("Git : un nouveau dépôt, sur la branche `{BRANCH}` ; rien n'est encore commité.\n"),
        )
    } else {
        String::new()
    };
    let next = match kind {
        Kind::Full => tr(
            "Database: Nuage DB, in data/ while you develop; set NUAGE_URL and NUAGE_TOKEN (or DATABASE_URL) in production.\nNext: `facile add page about`, `facile add api Post title:string`; `facile help` lists the commands.\n",
            "Base de données : Nuage DB, dans data/ pendant le développement ; donnez NUAGE_URL et NUAGE_TOKEN (ou DATABASE_URL) en production.\nEnsuite : `facile add page about`, `facile add api Post title:string` ; `facile help` liste les commandes.\n",
        ),
        Kind::Start => tr(
            "Then, one command each, in its folder:\n  facile add page about                a page at /about\n  facile add model Post title:string   a table of the database (`add api`: with its REST API)\n  facile add island counter            a component that lives in the browser\n  facile deploy docker                 the files to deploy it (`github`: with a CI too)\n",
            "Ensuite, une commande pour chaque chose, dans son dossier :\n  facile add page about                une page sur /about\n  facile add model Post title:string   une table de la base (`add api` : avec son API REST)\n  facile add island counter            un composant qui vit dans le navigateur\n  facile deploy docker                 les fichiers pour la déployer (`github` : avec une CI aussi)\n",
        ),
    };
    println!(
        "{}",
        tr(
            &format!(
                "✓ {shown} created ({n} files).\n\n  cd {name}\n  facile dev        http://localhost:3000\n  facile test       its tests, in memory\n\n{git}{next}"
            ),
            &format!(
                "✓ {shown} est créée ({n} fichiers).\n\n  cd {name}\n  facile dev        http://localhost:3000\n  facile test       ses tests, en mémoire\n\n{git}{next}"
            ),
        )
    );
    Ok(())
}

/// The branch of the repository of a new application.
const BRANCH: &str = "main";

/// `git init` in the folder of a new application, when `git` is there and
/// the folder is not already inside a repository (an application made in a
/// folder of a larger project belongs to that project's repository).
/// Whether a repository was made; never an error: without `git`, or when it
/// fails, the application is as complete, without a repository.
fn init_git(dir: &Path) -> bool {
    use std::process::{Command, Stdio};
    let git = |args: &[&str]| {
        Command::new("git").args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()
    };
    match git(&["rev-parse", "--is-inside-work-tree"]) {
        // No `git` on this machine.
        Err(_) => return false,
        Ok(inside) if inside.success() => return false,
        Ok(_) => {}
    }
    let branch = format!("--initial-branch={BRANCH}");
    // A git from before 2.28 does not know the option: its own first branch then.
    git(&["init", "--quiet", &branch]).is_ok_and(|s| s.success()) || git(&["init", "--quiet"]).is_ok_and(|s| s.success())
}
