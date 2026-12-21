//! `facile`: create, check, develop and serve Facile applications.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use facile::runtime::{self, Global, Runtime};
use facile::server;

mod commands;
mod deploy;
mod doctor;
mod make;
mod scaffold;

// Requests allocate many small values (records, texts): mimalloc keeps each
// thread's own memory close at hand.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

/// What `facile`, `facile help` and `facile --help` show: the few commands a
/// first application needs. `facile help all` gives every one.
fn short_usage() -> String {
    tr(
        "Facile: web applications written in Rythme.

  facile new NAME        create an application in the folder NAME
  facile dev             serve it on http://localhost:3000, reloaded at each change
  facile test            run its tests
  facile check           find its mistakes, without running it
  facile add page NAME   add a page; also `add model`, `add api`, `add island`, `add auth`...
  facile deploy heroku   write the files a deployment needs; also `docker`, `github`

Every command and option: facile help all",
        "Facile : des applications web écrites en Rythme.

  facile new NOM         crée une application dans le dossier NOM
  facile dev             la sert sur http://localhost:3000, rechargée à chaque changement
  facile test            lance ses tests
  facile check           trouve ses erreurs, sans la lancer
  facile add page NOM    ajoute une page ; aussi `add model`, `add api`, `add island`, `add auth`...
  facile deploy heroku   écrit les fichiers d'un déploiement ; aussi `docker`, `github`

Toutes les commandes et les options : facile help all",
    )
}

/// `facile help all`: every command.
fn usage() -> String {
    tr(
        "Facile: web applications written in Rythme.

Usage:
  facile new NAME          create an application (a folder NAME): one page and its tests;
                           --full: a page, a model and its REST API, an island, the files
                           of a deployment (--minimal: the default)
  facile dev [APP]         serve with live reload and detailed errors
  facile serve [APP]       serve for production (PORT, WEB_CONCURRENCY, DATABASE_URL or NUAGE_URL,
                           TLS_CERT and TLS_KEY for HTTPS)
  facile check [APP]       check the application without serving it
  facile fix [APP]         apply the safe fixes `facile check` finds (code written before Rythme 3.0)
  facile test [APP]        run the tests written in Rythme, in memory (--filter NAME, --sqlite, --nuage)
  facile routes [APP]      list the routes, with what each one does
  facile doctor [APP]      check what the project needs: the application, the database,
                           APP_KEY, the certificate of HTTPS, the port...
  facile add KIND ...      the same as `facile make:KIND ...`: `facile add page about`
  facile make:model, make:api, make:page, make:island, make:migration, make:test, make:auth,
  make:admin, make:deploy  generators: `facile make` lists them
  facile deploy docker|heroku|github
                           write the files of a deployment (Dockerfile, heroku.yml, app.json,
                           GitHub Actions workflows): `facile help deploy`
  facile db:migrate [APP]  run the migrations that have not run yet
  facile db:status [APP]   list the migrations, and which ones ran
  facile db:seed [APP]     run the functions given to `seed(app ...)`
  facile nuage create [NAME]   a new application on a Nuage DB server (NUAGE_URL,
                           NUAGE_ADMIN_TOKEN); its address and token go in .env
  facile nuage list        the applications of that server
  facile reference         every function of Facile, as Markdown
  facile version

APP is a folder holding app.ry, or a .ry file (default: the current folder).
A .env file in that folder (KEY=value lines) is read at startup; the
variables the environment already has win.
Options: --port N, --workers N, --lang fr|en|es|de|pt|zh",
        "Facile : des applications web écrites en Rythme.

Utilisation :
  facile new NOM           crée une application (un dossier NOM) : une page et ses tests ;
                           --full : une page, un modèle et son API REST, un îlot, les fichiers
                           d'un déploiement (--minimal : le choix par défaut)
  facile dev [APP]         sert avec rechargement et erreurs détaillées
  facile serve [APP]       sert pour la production (PORT, WEB_CONCURRENCY, DATABASE_URL ou NUAGE_URL,
                           TLS_CERT et TLS_KEY pour HTTPS)
  facile check [APP]       vérifie l'application sans la servir
  facile fix [APP]         applique les corrections sûres que trouve `facile check` (le code d'avant Rythme 3.0)
  facile test [APP]        lance les tests écrits en Rythme, en mémoire (--filter NOM, --sqlite, --nuage)
  facile routes [APP]      liste les routes, avec ce que fait chacune
  facile doctor [APP]      vérifie ce dont le projet a besoin : l'application, la base,
                           APP_KEY, le certificat de HTTPS, le port...
  facile add GENRE ...     la même chose que `facile make:GENRE ...` : `facile add page about`
  facile make:model, make:api, make:page, make:island, make:migration, make:test, make:auth,
  make:admin, make:deploy  générateurs : `facile make` les liste
  facile deploy docker|heroku|github
                           écrit les fichiers d'un déploiement (Dockerfile, heroku.yml, app.json,
                           workflows GitHub Actions) : `facile help deploy`
  facile db:migrate [APP]  exécute les migrations qui ne sont pas encore passées
  facile db:status [APP]   liste les migrations, et celles qui sont passées
  facile db:seed [APP]     exécute les fonctions données à `seed(app ...)`
  facile nuage create [NOM]    une nouvelle application sur un serveur Nuage DB (NUAGE_URL,
                           NUAGE_ADMIN_TOKEN) ; son adresse et son jeton vont dans .env
  facile nuage list        les applications de ce serveur
  facile reference         toutes les fonctions de Facile, en Markdown
  facile version

APP est un dossier qui contient app.ry, ou un fichier .ry (par défaut : le dossier actuel).
Un fichier .env dans ce dossier (des lignes CLE=valeur) est lu au démarrage ;
les variables que l'environnement a déjà l'emportent.
Options : --port N, --workers N, --lang fr|en|es|de|pt|zh",
    )
}

#[derive(Default)]
struct Options {
    command: String,
    target: Option<String>,
    /// What follows the target (`facile nuage`, `facile test`), or the
    /// command itself (`facile make:model Post title:string`).
    rest: Vec<String>,
    port: Option<u16>,
    workers: Option<usize>,
    /// `--print`: `facile nuage create` shows the variables instead of writing them.
    print: bool,
    /// `--full`: `facile new` with a model, an island and the files of a
    /// deployment (`--minimal`, the default, is still read).
    full: bool,
    /// The language `--lang` gave: `facile new --lang fr` writes French comments.
    lang: Option<String>,
    /// `--api` and `--admin`: what `facile make:model` adds to the model.
    api: bool,
    admin: bool,
    /// `--filter NAME`: the tests `facile test` runs.
    filters: Vec<String>,
    /// `--sqlite`: `facile test` on SQLite in memory.
    sqlite: bool,
    /// `--nuage`: `facile test` on a branch of the Nuage DB server, one for each test.
    nuage: bool,
}

fn parse_args() -> Result<Options, String> {
    let mut args = std::env::args().skip(1);
    let mut o = Options::default();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--port" | "-p" => {
                o.port =
                    Some(args.next().and_then(|p| p.parse().ok()).ok_or_else(|| tr("--port needs a number", "--port attend un nombre"))?)
            }
            "--workers" | "-w" => {
                o.workers = Some(
                    args.next().and_then(|p| p.parse().ok()).ok_or_else(|| tr("--workers needs a number", "--workers attend un nombre"))?,
                )
            }
            "--lang" => {
                let l = args.next().unwrap_or_default();
                match rythme::lang::parse(&l) {
                    Some(lang) => {
                        rythme::lang::set(lang);
                        o.lang = Some(rythme::lang::code().to_string());
                    }
                    None => return Err(tr(&format!("unknown language `{l}`"), &format!("langue inconnue `{l}`"))),
                }
            }
            "--print" => o.print = true,
            "--minimal" => o.full = false,
            "--full" => o.full = true,
            "--api" => o.api = true,
            "--admin" => o.admin = true,
            "--sqlite" => o.sqlite = true,
            "--nuage" => o.nuage = true,
            "--filter" | "--filtre" | "-f" => o.filters.push(
                args.next()
                    .ok_or_else(|| tr("--filter needs a part of the name of a test", "--filter attend une partie du nom d'un test"))?,
            ),
            "-h" | "--help" => o.command = "help".into(),
            "-V" | "--version" => o.command = "version".into(),
            _ if o.command.is_empty() => o.command = a,
            _ if o.command.starts_with("make:") => o.rest.push(a),
            _ if o.target.is_none() => o.target = Some(a),
            _ if matches!(o.command.as_str(), "nuage" | "test" | "add") => o.rest.push(a),
            _ => return Err(tr(&format!("unexpected argument `{a}`"), &format!("argument inattendu `{a}`"))),
        }
    }
    Ok(o)
}

/// The application file: `APP/app.ry`, or `APP` itself.
fn entry(target: Option<&str>) -> Result<PathBuf, String> {
    let t = PathBuf::from(target.unwrap_or("."));
    let file = if t.is_dir() { t.join("app.ry") } else { t };
    if !file.is_file() {
        return Err(tr(
            &format!("no application here: `{}` does not exist (create one with `facile new name`)", file.display()),
            &format!("pas d'application ici : `{}` n'existe pas (créez-en une avec `facile new nom`)", file.display()),
        ));
    }
    Ok(file.canonicalize().unwrap_or(file))
}

fn set_global(file: &Path, production: bool) {
    let root = file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    // Paths written in the application (`read("docs/a.md")`, `sqlite://app.db`)
    // are read from its folder, wherever `facile` was started.
    let _ = std::env::set_current_dir(&root);
    // Its `.env` file, before anything reads the environment (and before any thread starts).
    runtime::load_env_file(&root);
    runtime::set_global(Global { root, entry: file.to_path_buf(), production, lang: rythme::lang::code().to_string() });
}

/// Runs `f` on a thread with a large stack (Rythme recursion), like the workers.
fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            f()
        })
        .expect("thread")
        .join()
        .expect("thread")
}

fn main() -> ExitCode {
    rythme::lang::set(rythme::lang::detect());
    let o = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("facile: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match o.command.as_str() {
        "" | "help" => {
            match o.target.as_deref() {
                None => println!("{}", short_usage()),
                Some("make" | "add") => println!("{}", make::usage()),
                Some("deploy") => println!("{}", deploy::usage()),
                Some(_) => println!("{}", usage()),
            }
            Ok(())
        }
        "version" => {
            println!("facile {} (Rythme {})", env!("CARGO_PKG_VERSION"), rythme::VERSION);
            Ok(())
        }
        "new" => match o.target.as_deref() {
            Some(name) => {
                scaffold::create(name, if o.full { scaffold::Kind::Full } else { scaffold::Kind::Start }, o.lang.as_deref() == Some("fr"))
            }
            None => {
                Err(tr("give the name of the application: `facile new my-app`", "donnez le nom de l'application : `facile new mon-app`"))
            }
        },
        "check" => check(o.target.as_deref()),
        "fix" => fix(o.target.as_deref()),
        "reference" => {
            print!("{}", reference());
            Ok(())
        }
        "routes" => routes(o.target.as_deref()),
        "test" => return test(&o),
        "doctor" => match doctor::run(o.target.as_deref(), o.port) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(e) => Err(e),
        },
        "make" => {
            println!("{}", make::usage());
            Ok(())
        }
        make if make.starts_with("make:") => make::run(make, &o.rest, o.api, o.admin),
        // `facile add page about` is `facile make:page about`.
        "add" => match o.target.as_deref() {
            None => {
                println!("{}", make::usage());
                Ok(())
            }
            Some(kind) => make::run(&format!("make:{kind}"), &o.rest, o.api, o.admin),
        },
        "deploy" => deploy::run(o.target.as_deref()),
        "build" => Err(nothing_to_build()),
        "db:migrate" => database(o.target.as_deref(), commands::Db::Migrate),
        "db:status" => database(o.target.as_deref(), commands::Db::Status),
        "db:seed" => database(o.target.as_deref(), commands::Db::Seed),
        "nuage" => nuage(&o),
        "serve" | "start" => serve(&o, std::env::var("FACILE_ENV").map(|e| e != "development").unwrap_or(true)),
        "run-dev" => {
            // Started by `facile dev`: the pages reload when it starts this server again.
            if std::env::var_os("FACILE_LIVE_RELOAD").is_some_and(|v| !v.is_empty()) {
                runtime::set_live_reload();
                follow_parent();
            }
            serve(&o, false)
        }
        "dev" => dev(&o),
        other => Err(tr(
            &format!("unknown command `{other}`\n\n{}", short_usage()),
            &format!("commande inconnue `{other}`\n\n{}", short_usage()),
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("facile: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What `facile build` says: there is no such command, and why.
fn nothing_to_build() -> String {
    tr(
        "there is nothing to build: `facile serve` runs the application from its source files, compresses the static files when it starts, and holds the WebAssembly of the islands. Before a deployment, run `facile check` (the whole application), `facile test` (its tests) and `facile doctor` (what it needs)",
        "il n'y a rien à construire : `facile serve` exécute l'application depuis ses fichiers source, compresse les fichiers statiques au démarrage, et contient le WebAssembly des îlots. Avant un déploiement, lancez `facile check` (toute l'application), `facile test` (ses tests) et `facile doctor` (ce dont elle a besoin)",
    )
}

/// Every function Facile adds to Rythme, as Markdown, in the language of the messages.
fn reference() -> String {
    use facile::host::{admin, app, auth, chain, client, mw, ops, page, request, respond, session, store, stream, template, ws};
    use facile_core::{browser, effects, evaluate, markdown, scene, view};
    use rythme::builtins::Builtin;
    let fr = rythme::lang::code() == "fr";
    let mut out = String::new();
    out.push_str(if fr {
        "# Référence\n\nToutes les fonctions que Facile ajoute à Rythme, avec ce qu'elles font. Cette page est écrite par `facile reference --lang fr`, à partir du code.\n"
    } else {
        "# Reference\n\nEvery function Facile adds to Rythme, with what it does. This page is written by `facile reference --lang en`, from the code.\n"
    });
    let section = |out: &mut String, title: &str, list: &[&Builtin], prefix: &str| {
        out.push_str(&format!(
            "\n## {title}\n\n| {} | {} |\n|---|---|\n",
            if fr { "Fonction" } else { "Function" },
            if fr { "Effet" } else { "Effect" }
        ));
        for b in list {
            let sig = if prefix.is_empty() || b.sig.contains('.') { b.sig.to_string() } else { format!("{prefix}{}", b.sig) };
            let doc = if fr { b.fr } else { b.en };
            out.push_str(&format!("| `{sig}` | {} |\n", doc.replace('|', "\\|").replace('\n', " ")));
        }
    };
    let all = |l: &'static [Builtin]| l.iter().collect::<Vec<_>>();
    section(&mut out, "Application", &[all(app::APP), all(admin::ADMIN)].concat(), "");
    section(&mut out, if fr { "Exploitation" } else { "Operations" }, &all(ops::OPS), "");
    section(
        &mut out,
        if fr { "Requête" } else { "Request" },
        &[request::ACCESSORS.iter().collect::<Vec<_>>(), all(request::BODIES)].concat(),
        "",
    );
    section(&mut out, if fr { "Réponses" } else { "Responses" }, &all(respond::RESPOND), "");
    section(&mut out, "Sessions", &all(session::SESSION), "");
    section(
        &mut out,
        "auth",
        &[vec![&auth::ACCOUNTS, &auth::LOGIN_REQUIRED, &auth::ADMIN_REQUIRED, &auth::USERS], all(auth::AUTH)].concat(),
        "",
    );
    section(&mut out, "Middlewares", &[&chain::NEXT], "");
    section(&mut out, "mw", &[all(mw::MW), all(mw::FUNCTIONS)].concat(), "");
    section(&mut out, "WebSocket", &[all(ws::ON_WS), vec![&ws::EVENT_JSON], all(ws::WS)].concat(), "");
    section(
        &mut out,
        if fr { "Flux et Server-Sent Events" } else { "Streams and Server-Sent Events" },
        &[all(stream::ON_SSE), all(stream::SSE)].concat(),
        "",
    );
    section(
        &mut out,
        if fr { "Pages et vues" } else { "Pages and views" },
        &[all(page::PAGE), all(template::TEMPLATE), all(view::VIEW), all(markdown::MARKDOWN)].concat(),
        "",
    );
    section(
        &mut out,
        if fr { "Îlots : effets" } else { "Islands: effects" },
        &[all(effects::EFFECTS), all(evaluate::EVALUATE)].concat(),
        "",
    );
    section(
        &mut out,
        if fr { "Îlots : des enregistrements dans le navigateur" } else { "Islands: records in the browser" },
        &all(browser::BROWSER),
        "",
    );
    section(&mut out, if fr { "Îlots : 3D" } else { "Islands: 3D" }, &all(scene::SCENE3D), "");
    section(&mut out, if fr { "Modèles et requêtes" } else { "Models and queries" }, &all(facile::orm::host::ORM), "");
    section(&mut out, "db", &all(facile::orm::host::DB), "");
    section(
        &mut out,
        if fr { "Nuage DB, migrations et données de départ" } else { "Nuage DB, migrations and seeds" },
        &all(store::STORE),
        "",
    );
    section(&mut out, "kv", &all(store::KV), "");
    section(&mut out, if fr { "client (dans les tests)" } else { "client (in tests)" }, &all(client::CLIENT), "");
    let tags: Vec<String> = view::TAGS.iter().map(|b| format!("`{}`", b.name)).collect();
    out.push_str(&format!(
        "\n## {}\n\n{}\n\n{}\n",
        if fr { "Éléments HTML" } else { "HTML elements" },
        if fr {
            "Chacun s'appelle `tag()`, `tag(enfants)`, `tag(attributs)` ou `tag(attributs enfants)` ; `h(\"nom\" ...)` donne les autres."
        } else {
            "Each is called `tag()`, `tag(children)`, `tag(attributes)` or `tag(attributes children)`; `h(\"name\" ...)` gives the others."
        },
        tags.join(", ")
    ));
    out
}

fn check(target: Option<&str>) -> Result<(), String> {
    let file = entry(target)?;
    set_global(&file, false);
    let f = file.clone();
    let loaded = on_big_stack(move || Runtime::load(&f, false).map(|r| (r.name.clone(), r.routes.len())).map_err(|e| e.0));
    let (name, n) = loaded?;
    println!("{}", tr(&format!("✓ {name}: no problems found, {n} route(s)"), &format!("✓ {name} : aucun problème trouvé, {n} route(s)")));
    Ok(())
}

/// `facile fix [APP]`: applies the safe fixes of the problems that `facile
/// check` finds (the ways of writing removed in Rythme 3.0, a misspelt
/// keyword...), in every file of the application, until none is left.
fn fix(target: Option<&str>) -> Result<(), String> {
    let file = entry(target)?;
    set_global(&file, false);
    let mut applied = 0;
    let mut changed: Vec<String> = Vec::new();
    // Each pass can reveal the next problems (a file is checked once the files it uses are fine).
    for _ in 0..20 {
        let f = file.clone();
        let edits = on_big_stack(move || {
            rythme::diagnostic::keep_shown();
            let _ = Runtime::load(&f, false);
            let diags = rythme::diagnostic::take_kept();
            let mut files: Vec<u32> = diags.iter().flat_map(|d| d.fixes.iter().flat_map(|x| x.edits.iter().map(|(s, _)| s.file))).collect();
            files.sort_unstable();
            files.dedup();
            // A file loaded twice (by the server and by its islands) is fixed once.
            let mut seen = std::collections::HashSet::new();
            files
                .into_iter()
                .filter_map(|id| {
                    let source = rythme::source::get(id)?;
                    if !seen.insert(source.name.clone()) {
                        return None;
                    }
                    let chosen = rythme::fix::chosen(&diags, id, false);
                    (!chosen.is_empty()).then(|| (source.name.clone(), chosen))
                })
                .collect::<Vec<_>>()
        });
        if edits.is_empty() {
            break;
        }
        let mut any = false;
        for (path, chosen) in edits {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let all: Vec<_> = chosen.iter().flat_map(|(_, e)| e.iter().cloned()).collect();
            let next = rythme::fix::apply(&text, &all);
            if next == text {
                continue;
            }
            std::fs::write(&path, &next).map_err(|e| format!("{path}: {e}"))?;
            for (title, _) in &chosen {
                println!("  ✓ {path}: {title}");
            }
            applied += chosen.len();
            if !changed.contains(&path) {
                changed.push(path);
            }
            any = true;
        }
        if !any {
            break;
        }
    }
    println!(
        "{}",
        tr(
            &format!("{applied} fix(es) applied in {} file(s)", changed.len()),
            &format!("{applied} correction(s) appliquée(s) dans {} fichier(s)", changed.len())
        )
    );
    check(target)
}

fn routes(target: Option<&str>) -> Result<(), String> {
    let file = entry(target)?;
    set_global(&file, false);
    let f = file.clone();
    let (routes, docs) = on_big_stack(move || Runtime::load(&f, false).map(|r| (r.routes.clone(), r.route_docs.clone())).map_err(|e| e.0))?;
    print!("{}", routes_table(&routes, &docs));
    Ok(())
}

/// One line per route: its method, its path and, when something says it, what it does.
fn routes_table(routes: &[(String, String)], docs: &[String]) -> String {
    let width = routes.iter().map(|(_, p)| p.chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    for (i, (m, p)) in routes.iter().enumerate() {
        match docs.get(i).filter(|d| !d.is_empty()) {
            Some(doc) => out.push_str(&format!("{m:<7} {p:<width$}  {doc}\n")),
            None => out.push_str(&format!("{m:<7} {p}\n")),
        }
    }
    out
}

/// `facile test [APP] [FILE...] [--filter NAME]`: the tests written in
/// Rythme, against the application, in memory.
fn test(o: &Options) -> ExitCode {
    let fail = |e: String| {
        eprintln!("facile: {e}");
        ExitCode::FAILURE
    };
    // The first word is the application when it is a folder that holds one
    // (or when this folder holds none); the others are files and folders of tests.
    let mut words: Vec<String> = o.target.iter().cloned().collect();
    words.extend(o.rest.iter().cloned());
    let app = match words.first() {
        Some(w) if Path::new(w).join("app.ry").is_file() || !Path::new("app.ry").is_file() => Some(words.remove(0)),
        _ => None,
    };
    let file = match entry(app.as_deref()) {
        Ok(f) => f,
        Err(e) => return fail(e),
    };
    // Named from where `facile` was started, before the folder of the application becomes the current one.
    let mut paths: Vec<PathBuf> = words.iter().map(|w| std::path::absolute(w).unwrap_or_else(|_| PathBuf::from(w))).collect();
    set_global(&file, false);
    // A key for the sessions and the logins of the tests, without the line that says none was given.
    if std::env::var_os("APP_KEY").is_none_or(|k| k.is_empty()) {
        std::env::set_var("APP_KEY", facile::secure::random_key());
    }
    if paths.is_empty() {
        paths.push(file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")));
    }
    let options = facile::testing::Options { filters: o.filters.clone(), sqlite: o.sqlite, nuage: o.nuage };
    let run = options.clone();
    match on_big_stack(move || facile::testing::run(&file, &paths, &run)) {
        Ok(summary) if summary.ok(&options) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(e) => fail(e),
    }
}

/// `facile db:migrate`, `db:status`, `db:seed`: the application is loaded
/// as the server loads it, its database opened, and nothing is served.
fn database(target: Option<&str>, what: commands::Db) -> Result<(), String> {
    let file = entry(target)?;
    set_global(&file, std::env::var("FACILE_ENV").map(|e| e != "development").unwrap_or(false));
    let f = file.clone();
    let out = on_big_stack(move || {
        let mut rt = Runtime::load(&f, false).map_err(|e| e.0)?;
        if let Some(l) = &rt.settings.lang {
            runtime::set_app_lang(l);
        }
        commands::database(&mut rt, what)
    })?;
    print!("{out}");
    Ok(())
}

/// `facile nuage create [NAME] [DESCRIPTION]`, `facile nuage list`: in the current folder.
fn nuage(o: &Options) -> Result<(), String> {
    // The management token is the environment's own: never the one of a `.env` file.
    let admin_token = std::env::var("NUAGE_ADMIN_TOKEN").ok();
    let root = PathBuf::from(".");
    runtime::load_env_file(&root);
    let mut args: Vec<String> = o.target.iter().cloned().collect();
    args.extend(o.rest.iter().cloned());
    commands::nuage(&root, &args, o.print, admin_token)
}

fn serve(o: &Options, production: bool) -> Result<(), String> {
    let file = entry(o.target.as_deref())?;
    set_global(&file, production);
    // Loaded once here to show its problems once, and read its settings.
    let f = file.clone();
    let given_port = o.port;
    let settings = on_big_stack(move || {
        Runtime::load(&f, false).map(|mut r| {
            if let Some(l) = &r.settings.lang {
                runtime::set_app_lang(l);
            }
            // A port another program holds stops the start before anything is
            // written in the database.
            let port = runtime::choose_port(given_port, std::env::var("PORT").ok().as_deref(), r.settings.port);
            let taken = server::free(SocketAddr::from(([0, 0, 0, 0], port))).err().map(|e| listen_error(port, &e));
            // The tables are made, and `on_start` runs, once, before the workers start.
            let database = r.database_name();
            let started = taken.or_else(|| r.start(true).err());
            (
                r.settings.workers,
                r.settings.body_limit,
                r.name.clone(),
                started,
                r.settings.port,
                r.settings.quiet,
                database,
                r.settings.tls.clone(),
            )
        })
    })
    .map_err(|e| e.0)?;
    let (workers, body_limit, name, db_error, port, quiet, database, tls) = settings;
    if let Some(e) = db_error {
        return Err(e);
    }
    let port = runtime::choose_port(o.port, std::env::var("PORT").ok().as_deref(), port);
    let mut config = server::Config { addr: SocketAddr::from(([0, 0, 0, 0], port)), ..server::Config::default() };
    if let Some(w) = o.workers.or_else(|| std::env::var("WEB_CONCURRENCY").ok().and_then(|w| w.parse().ok())).or(workers) {
        config.workers = w.max(1);
    }
    if let Some(b) = body_limit {
        config.max_body = b;
    }
    // HTTPS in the server: `TLS_CERT` and `TLS_KEY`, or `settings(app {tls: {...}})`.
    // A certificate that cannot be used stops the server here, before it listens.
    let var = |k: &str| std::env::var(k).ok();
    let tls = runtime::choose_tls(var("TLS_CERT").as_deref(), var("TLS_KEY").as_deref(), tls.as_ref())?;
    let mut address = format!("http://localhost:{port}");
    if let Some(t) = &tls {
        let challenges = t.challenges.as_deref().map(runtime::resolve);
        server::tls::setup(&mut config, &runtime::resolve(&t.cert), &runtime::resolve(&t.key), t.http2, t.http3, t.redirect, challenges)?;
        // Cookies are `Secure` from now on: said before the workers load the application.
        runtime::set_https(true);
        if t.http3 {
            // Browsers learn from the responses that HTTP/3 is spoken on the same port.
            runtime::set_http3(port);
        }
        address = format!("https://localhost:{port}{}{}", if t.http2 { " · HTTP/2" } else { "" }, if t.http3 { " · HTTP/3" } else { "" });
    }
    let mode = if production { "production".to_string() } else { tr("development", "développement") };
    if !quiet {
        println!("Facile · {name} · {address} · {} workers · {mode} · {database}", config.workers);
    }
    server::serve(config, move |w| {
        let mut rt = match Runtime::load(&file, true) {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("facile: {}", e.0);
                std::process::exit(1);
            }
        };
        let _ = w;
        if let Err(e) = rt.start(false) {
            eprintln!("facile: {e}");
            std::process::exit(1);
        }
        rt.into_service()
    })
    .map_err(|e| listen_error(port, &e))
}

/// Why the server cannot listen on `port`.
fn listen_error(port: u16, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => tr(
            &format!("the port {port} is already in use: another program (or another `facile`) listens on it. Stop it, or choose another port: `--port 8080`, or `PORT=8080`"),
            &format!("le port {port} est déjà pris : un autre programme (ou un autre `facile`) l'écoute. Arrêtez-le, ou choisissez un autre port : `--port 8080`, ou `PORT=8080`"),
        ),
        _ => tr(&format!("cannot listen on port {port}: {e}"), &format!("impossible d'écouter sur le port {port} : {e}")),
    }
}

/// Whether a change of this file starts the server of `facile dev` again:
/// the Rythme files (the application, its pages, its models, its migrations,
/// the components of the browser), the Markdown the application reads when
/// it starts, and everything in `public/` and in `templates/`.
fn watched(name: &str, in_public: bool) -> bool {
    in_public || name.ends_with(".ry") || name.ends_with(".md")
}

/// The newest change among the files `facile dev` watches (and `.env`).
/// Hidden folders, `target` and `node_modules` are not read; the files of a
/// database (`data/`, `app.db`) are of no watched kind.
fn last_change(root: &Path) -> SystemTime {
    let mut newest = std::fs::metadata(root.join(".env")).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut stack = vec![(root.to_path_buf(), false)];
    while let Some((dir, in_public)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        // A file added or removed changes its folder.
        if in_public {
            if let Ok(t) = std::fs::metadata(&dir).and_then(|m| m.modified()) {
                newest = newest.max(t);
            }
        }
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            if p.is_dir() {
                stack.push((p, in_public || ((name == "public" || name == facile::templates::FOLDER) && dir == root)));
            } else if watched(&name, in_public) {
                if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                    newest = newest.max(t);
                }
            }
        }
    }
    newest
}

/// Stops the server `facile dev` started as `facile serve` stops: told by
/// `SIGTERM`, it finishes what it writes; after 15 seconds it is killed.
fn stop_server(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id()) {
            // SAFETY: `kill` only sends a signal, to the process this one started and has not waited for yet.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let until = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < until {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// In the server `facile dev` started: when `facile dev` is gone (killed
/// without a chance to stop it), the server stops by itself.
fn follow_parent() {
    #[cfg(unix)]
    {
        let parent = std::os::unix::process::parent_id();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(300));
            if std::os::unix::process::parent_id() != parent {
                server::stop();
                return;
            }
        });
    }
}

/// Serves in a child process, started again when a file of the application changes.
fn dev(o: &Options) -> Result<(), String> {
    let file = entry(o.target.as_deref())?;
    let root = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // The key of an application that has none (see `facile::session`): the
    // same for each server started here, so that a reload logs nobody out.
    let key = facile::secure::random_key();
    // Stopped by a signal (`kill`, Ctrl-C, the terminal that closes), the
    // server it started stops too: nothing is left holding the port.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT, signal_hook::consts::SIGHUP] {
        let _ = signal_hook::flag::register(sig, stop.clone());
    }
    let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg("run-dev").arg(&file).env("FACILE_ENV", "development").env("FACILE_DEV_KEY", &key).env("FACILE_LIVE_RELOAD", "1");
        if let Some(p) = o.port {
            cmd.arg("--port").arg(p.to_string());
        }
        if let Some(w) = o.workers {
            cmd.arg("--workers").arg(w.to_string());
        }
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let stamp = last_change(&root);
        loop {
            std::thread::sleep(Duration::from_millis(300));
            if stopped() {
                stop_server(&mut child);
                return Ok(());
            }
            if let Ok(Some(_)) = child.try_wait() {
                // Stopped (an error in the application): wait for a change.
                while last_change(&root) == stamp {
                    if stopped() {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
                break;
            }
            if last_change(&root) != stamp {
                let _ = child.kill();
                let _ = child.wait();
                println!("{}", tr("↻ a file changed: reloading", "↻ un fichier a changé : rechargement"));
                break;
            }
        }
    }
}
