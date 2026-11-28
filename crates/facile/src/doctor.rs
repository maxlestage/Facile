//! `facile doctor`: checks what a Facile project needs, one line per check.
//!
//! ```text
//! facile 0.1.4 (Rythme 1.0.0)
//!
//!   ✓ the application loads: Blog, 12 routes
//!   ✓ the database answers: nuage, local (data)
//!   ! APP_KEY is not set: fine while you develop
//!       → in production: `openssl rand -base64 48`
//! ```
//!
//! `✗` is a problem (the command then ends with a status other than 0), `!`
//! something to know.

use std::path::Path;

use facile::runtime::{self, Runtime};

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

/// What a check found.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Ok,
    /// Something to know: not a problem.
    Note,
    Problem,
}

#[derive(Debug)]
pub struct Check {
    pub level: Level,
    pub text: String,
    /// What to do about it.
    pub hint: Option<String>,
}

fn ok(text: String) -> Check {
    Check { level: Level::Ok, text, hint: None }
}

fn note(text: String, hint: String) -> Check {
    Check { level: Level::Note, text, hint: Some(hint) }
}

fn problem(text: String, hint: String) -> Check {
    Check { level: Level::Problem, text, hint: Some(hint) }
}

/// What loading the application told, on the thread that loaded it.
struct Loaded {
    name: String,
    routes: usize,
    database: String,
    /// `Err`: the database does not answer, and why.
    answers: Result<(), String>,
    /// The migrations that have not run yet (when the database answers).
    pending: usize,
    accounts: bool,
    port: Option<u16>,
    /// The folders of static files it serves that do not exist: prefix, folder.
    missing_folders: Vec<(String, String)>,
}

fn inspect(file: &Path) -> Result<Loaded, String> {
    let mut rt = Runtime::load(file, false).map_err(|e| e.0)?;
    let database = rt.database_name();
    // Only the database is opened: nothing starts, no key is looked for.
    let answers = facile::orm::open(&rt.database_url()).and_then(|()| facile::orm::ping());
    let pending = match &answers {
        Ok(()) => rt.migration_status().map(|all| all.iter().filter(|m| m.applied_at.is_none()).count()).unwrap_or(0),
        Err(_) => 0,
    };
    Ok(Loaded {
        name: rt.name.clone(),
        routes: rt.routes.len(),
        database,
        answers,
        pending,
        accounts: facile::auth::enabled(),
        port: rt.settings.port,
        missing_folders: rt
            .assets
            .iter()
            .filter(|(_, folder)| !folder.is_dir())
            .map(|(prefix, folder)| (prefix.clone(), folder.display().to_string()))
            .collect(),
    })
}

/// The `.ry` files of a folder and its subfolders.
fn rythme_files(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "ry") {
                out.push(p);
            }
        }
    }
    out
}

/// The checks of the application `file`; `port` is the one `--port` gave.
pub fn checks(file: &Path, port: Option<u16>, production: bool) -> Vec<Check> {
    let root = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut out = Vec::new();
    let f = file.to_path_buf();
    let loaded = crate::on_big_stack(move || inspect(&f));
    let loaded = match loaded {
        Ok(l) => {
            out.push(ok(tr(
                &format!("the application loads: {}, {} route(s)", l.name, l.routes),
                &format!("l'application se charge : {}, {} route(s)", l.name, l.routes),
            )));
            Some(l)
        }
        Err(e) => {
            out.push(problem(
                tr(&format!("the application does not load: {e}"), &format!("l'application ne se charge pas : {e}")),
                tr("`facile check` shows where and why", "`facile check` montre où et pourquoi"),
            ));
            None
        }
    };
    if let Some(l) = &loaded {
        match &l.answers {
            Ok(()) => {
                out.push(ok(tr(&format!("the database answers: {}", l.database), &format!("la base de données répond : {}", l.database))))
            }
            // A folder of Nuage DB belongs to one process: the server that develops on it holds it.
            Err(e) if e.contains("another process") || e.contains("autre processus") => out.push(note(
                tr(
                    &format!("the database ({}) is held by a server that runs: it was not asked", l.database),
                    &format!("la base de données ({}) est tenue par un serveur qui tourne : elle n'a pas été interrogée", l.database),
                ),
                tr("stop `facile dev` to check it too", "arrêtez `facile dev` pour la vérifier aussi"),
            )),
            Err(e) => out.push(problem(
                tr(
                    &format!("the database does not answer ({}): {e}", l.database),
                    &format!("la base de données ne répond pas ({}) : {e}", l.database),
                ),
                tr(
                    "check NUAGE_URL and NUAGE_TOKEN, or DATABASE_URL (the environment, then the `.env` file)",
                    "vérifiez NUAGE_URL et NUAGE_TOKEN, ou DATABASE_URL (l'environnement, puis le fichier `.env`)",
                ),
            )),
        }
        // The folders the application serves.
        for (prefix, folder) in &l.missing_folders {
            out.push(problem(
                tr(
                    &format!("the folder `{folder}`, served at `{prefix}`, does not exist: its files would not be found"),
                    &format!("le dossier `{folder}`, servi sous `{prefix}`, n'existe pas : ses fichiers seraient introuvables"),
                ),
                tr(
                    "make the folder, or change `assets(app prefix folder)` in the application",
                    "créez le dossier, ou changez `assets(app préfixe dossier)` dans l'application",
                ),
            ));
        }
        if l.pending > 0 {
            out.push(note(
                tr(
                    &format!("{} migration(s) have not run yet", l.pending),
                    &format!("{} migration(s) ne sont pas encore passées", l.pending),
                ),
                tr(
                    "`facile db:migrate` runs them (the server too, when it starts)",
                    "`facile db:migrate` les exécute (le serveur aussi, au démarrage)",
                ),
            ));
        }
    }
    // The key of the sessions and the logins.
    let accounts = loaded.as_ref().is_some_and(|l| l.accounts);
    match std::env::var("APP_KEY").ok().filter(|k| !k.is_empty()) {
        Some(k) if k.len() < facile::secure::signing::MIN_KEY_BYTES => out.push(problem(
            tr("APP_KEY is too short: 32 bytes or more", "APP_KEY est trop courte : 32 octets ou plus"),
            tr("make one with `openssl rand -base64 48`", "faites-en une avec `openssl rand -base64 48`"),
        )),
        Some(_) => out.push(ok(tr(
            "APP_KEY is set: sessions and logins survive a restart",
            "APP_KEY est donnée : sessions et connexions survivent à un redémarrage",
        ))),
        None if production => out.push(problem(
            tr(
                "APP_KEY is not set, in production: sessions and logins would stop working at each restart",
                "APP_KEY n'est pas donnée, en production : sessions et connexions cesseraient de marcher à chaque redémarrage",
            ),
            tr(
                "set it on your host: `openssl rand -base64 48` makes one",
                "donnez-la chez votre hébergeur : `openssl rand -base64 48` en fait une",
            ),
        )),
        None => out.push(note(
            if accounts {
                tr("APP_KEY is not set: fine while you develop", "APP_KEY n'est pas donnée : sans gravité pendant le développement")
            } else {
                tr(
                    "APP_KEY is not set: needed by sessions and accounts only",
                    "APP_KEY n'est pas donnée : seules les sessions et les comptes en ont besoin",
                )
            },
            tr(
                "in production, set it on your host: `openssl rand -base64 48` makes one",
                "en production, donnez-la chez votre hébergeur : `openssl rand -base64 48` en fait une",
            ),
        )),
    }
    // The browser's side: the components of client/, and the runtime inside facile.
    let components = rythme_files(&root.join("client")).len();
    if components > 0 {
        let wasm = facile::assets::find("facile.wasm").map(|(_, bytes, _)| bytes).unwrap_or_default();
        if wasm.starts_with(b"\0asm") && wasm.len() > 1024 {
            out.push(ok(tr(
                &format!(
                    "islands: {components} component(s) in client/, the WebAssembly runtime is inside facile ({} kB)",
                    wasm.len() / 1024
                ),
                &format!(
                    "îlots : {components} composant(s) dans client/, le runtime WebAssembly est dans facile ({} ko)",
                    wasm.len() / 1024
                ),
            )));
        } else {
            out.push(problem(
                tr(
                    &format!("islands: {components} component(s) in client/, but this facile has no WebAssembly runtime"),
                    &format!("îlots : {components} composant(s) dans client/, mais ce facile n'a pas de runtime WebAssembly"),
                ),
                tr(
                    "install it again: `cargo install --git https://github.com/maxlestage/Facile facile --locked`",
                    "réinstallez-le : `cargo install --git https://github.com/maxlestage/Facile facile --locked`",
                ),
            ));
        }
    }
    // The tests.
    let tests = rythme_files(&root.join("tests")).len();
    if tests > 0 {
        out.push(ok(tr(
            &format!("{tests} file(s) of tests in tests/: `facile test` runs them"),
            &format!("{tests} fichier(s) de tests dans tests/ : `facile test` les lance"),
        )));
    } else {
        out.push(note(
            tr("no tests in tests/", "pas de tests dans tests/"),
            tr("`facile make:test home` writes a first one", "`facile make:test accueil` en écrit un premier"),
        ));
    }
    // `.env` holds secrets: never in Git.
    if root.join(".env").is_file() {
        let ignored = std::fs::read_to_string(root.join(".gitignore"))
            .is_ok_and(|g| g.lines().any(|l| matches!(l.trim(), ".env" | "/.env" | ".env*")));
        if ignored {
            out.push(ok(tr("`.env` is read, and kept out of Git by .gitignore", "`.env` est lu, et tenu hors de Git par .gitignore")));
        } else {
            out.push(note(
                tr("`.env` is read, but .gitignore does not list it", "`.env` est lu, mais .gitignore ne le liste pas"),
                tr("add a line `.env` to .gitignore: it holds secrets", "ajoutez une ligne `.env` à .gitignore : il contient des secrets"),
            ));
        }
    }
    // The port the server would listen on.
    let port = runtime::choose_port(port, std::env::var("PORT").ok().as_deref(), loaded.as_ref().and_then(|l| l.port));
    match std::net::TcpListener::bind(("0.0.0.0", port)) {
        Ok(_) => out.push(ok(tr(&format!("the port {port} is free"), &format!("le port {port} est libre")))),
        Err(_) => out.push(note(
            tr(
                &format!("the port {port} is taken (a server already runs?)"),
                &format!("le port {port} est pris (un serveur tourne déjà ?)"),
            ),
            tr(
                &format!("another one: `facile dev --port {}`", port.saturating_add(1)),
                &format!("un autre : `facile dev --port {}`", port.saturating_add(1)),
            ),
        )),
    }
    out
}

/// The lines of the checks, and whether none is a problem.
pub fn report(checks: &[Check]) -> (String, bool) {
    let mut out = String::new();
    for c in checks {
        let mark = match c.level {
            Level::Ok => "✓",
            Level::Note => "!",
            Level::Problem => "✗",
        };
        out.push_str(&format!("  {mark} {}\n", c.text));
        if let Some(h) = &c.hint {
            out.push_str(&format!("      → {h}\n"));
        }
    }
    let problems = checks.iter().filter(|c| c.level == Level::Problem).count();
    out.push('\n');
    out.push_str(&match problems {
        0 => tr(
            "Ready: `facile dev` to develop, `facile test` to test, `facile serve` in production.\n",
            "Prêt : `facile dev` pour développer, `facile test` pour tester, `facile serve` en production.\n",
        ),
        n => tr(&format!("{n} problem(s) to fix.\n"), &format!("{n} problème(s) à corriger.\n")),
    });
    (out, problems == 0)
}

/// `facile doctor [APP]`: `Ok(false)` when a check found a problem.
pub fn run(target: Option<&str>, port: Option<u16>) -> Result<bool, String> {
    println!("facile {} (Rythme {})\n", env!("CARGO_PKG_VERSION"), rythme::VERSION);
    let Ok(file) = crate::entry(target) else {
        println!(
            "{}",
            tr(
                "  ! no application here (no app.ry)\n      → `facile new my-app` makes one; run `facile doctor` in its folder\n",
                "  ! pas d'application ici (pas d'app.ry)\n      → `facile new mon-app` en crée une ; lancez `facile doctor` dans son dossier\n",
            )
        );
        return Ok(true);
    };
    let production = std::env::var("FACILE_ENV").is_ok_and(|e| e == "production");
    crate::set_global(&file, production);
    let (text, fine) = report(&checks(&file, port, production));
    print!("{text}");
    Ok(fine)
}
