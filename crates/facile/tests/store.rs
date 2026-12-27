//! The key-value store, versioned migrations and seeds, on each database:
//! the memory, a memory file, SQLite, Nuage DB in a folder, and the servers
//! whose address a variable gives (see `tests/orm.rs`, plus
//! `FACILE_TEST_NUAGE`, the address of a Nuage DB server whose token is in
//! `NUAGE_TOKEN`).

mod support;

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Barrier, Mutex, MutexGuard};

use facile::orm::model::{Field, Kind, Model};
use facile::orm::query::Query;
use facile::runtime::Runtime;
use facile::testing::{parse_response, request};

fn folder() -> PathBuf {
    support::apps().join("store")
}

/// Loads `tests/apps/store/<file>` on the database `url` and gives it to
/// `f` before it starts, on a thread with a worker's stack.
fn loaded(file: &str, url: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let entry = folder().join(file);
    let url = url.to_string();
    support::on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.settings.database = Some(url);
        f(&mut rt);
    });
}

/// The same, started.
fn started(file: &str, url: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    loaded(file, url, |rt| {
        rt.start(true).expect("it starts");
        f(rt);
    });
}

fn get(rt: &mut Runtime, target: &str) -> (u16, String) {
    let (s, _, b) = parse_response(&rt.respond(&request("GET", target, &[], "")));
    (s, b)
}

/// The tests of one server use the same tables and the same keys: one at a time.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A database of the tests: its name, its address, and what to remove afterwards.
struct Base {
    name: &'static str,
    url: String,
    /// Kept by a server: its tests run one at a time.
    shared: bool,
    path: Option<PathBuf>,
}

impl Base {
    fn local(name: &'static str, scheme: &str, tag: &str, file: &str) -> Base {
        let dir = std::env::temp_dir().join(format!("facile-store-{name}-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = if file.is_empty() { dir.clone() } else { dir.join(file) };
        Base { name, url: format!("{scheme}://{}", path.display()), shared: false, path: Some(dir) }
    }

    /// Closes what the process holds of it, as when the server stops.
    fn close(&self) {
        let Some(dir) = &self.path else { return };
        match self.name {
            "memory file" => facile::orm::memory::close(&dir.join("base.facile")),
            #[cfg(feature = "nuage")]
            "nuage folder" => facile::orm::nuage::folder::close(dir),
            _ => {}
        }
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        self.close();
        if let Some(dir) = &self.path {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Every database reachable here; `tag` names the test, whose files are its own.
fn bases(tag: &str) -> Vec<Base> {
    let mut all = vec![
        Base { name: "memory", url: "memory://".into(), shared: true, path: None },
        Base::local("memory file", "memory", tag, "base.facile"),
        Base::local("sqlite", "sqlite", tag, "base.db"),
        #[cfg(feature = "nuage")]
        Base::local("nuage folder", "nuage", tag, ""),
    ];
    let servers = [
        ("postgres", "FACILE_TEST_POSTGRES"),
        ("mysql", "FACILE_TEST_MYSQL"),
        ("redis", "FACILE_TEST_REDIS"),
        #[cfg(feature = "mongodb")]
        ("mongodb", "FACILE_TEST_MONGODB"),
        ("nuage server", "FACILE_TEST_NUAGE"),
    ];
    for (name, variable) in servers {
        match std::env::var(variable).ok().filter(|u| !u.is_empty()) {
            Some(url) => all.push(Base { name, url, shared: true, path: None }),
            None => eprintln!("{variable} is not set: not tested"),
        }
    }
    all
}

/// Runs `f` on each database, one at a time for the ones a server keeps.
fn on_each(tag: &str, f: impl Fn(&Base)) {
    for base in bases(tag) {
        let _alone = base.shared.then(alone);
        eprintln!("{tag}: {}", base.name);
        f(&base);
    }
}

// ----- the key-value store ----------------------------------------------

#[test]
fn the_store_on_each_database() {
    on_each("store", |base| {
        let name = base.name;
        started("app.ry", &base.url, move |rt| {
            let (s, b) = get(rt, "/magasin");
            assert_eq!((s, b.as_str()), (200, "ok"), "{name}: {b}");
            // Twice: on what the first run left (nothing).
            let (s, b) = get(rt, "/magasin");
            assert_eq!((s, b.as_str()), (200, "ok"), "{name}: {b}");
            // Inside a transaction.
            let (s, b) = get(rt, "/dedans");
            assert_eq!((s, b.as_str()), (200, "ok"), "{name}: {b}");
            // What the store refuses says what to write instead.
            for (case, said) in [
                ("texte", "is not a whole number"),
                ("option", "unknown option `dure`: use ttl (seconds), if_absent, if_present or keep_ttl"),
                ("duree", "an expiry is a number of seconds"),
                ("zero", "a number of seconds above 0"),
                ("cle", "a key is a text of 1 to 512 bytes"),
                ("incr", "the option is the expiry of a counter this call creates"),
            ] {
                let (s, b) = get(rt, &format!("/refus?cas={case}"));
                assert!(s == 500 && b.contains(said), "{name}, {case}: {s} {b}");
            }
        });
    });
}

/// What a request reads from the store is never kept as the answer of its path.
#[test]
fn what_is_read_from_the_store_is_not_kept() {
    on_each("kept", |base| {
        let name = base.name;
        started("app.ry", &base.url, move |rt| {
            assert_eq!(get(rt, "/depart"), (200, "parti".into()), "{name}");
            assert_eq!(get(rt, "/lu").1, "rien", "{name}");
            assert_eq!(get(rt, "/compte").1, "1", "{name}");
            assert_eq!(get(rt, "/compte").1, "2", "{name}");
            assert_eq!(get(rt, "/lu").1, "2", "{name}");
            assert_eq!(get(rt, "/compte").1, "3", "{name}");
            assert_eq!(get(rt, "/lu").1, "3", "{name}");
            assert_eq!(get(rt, "/depart").1, "parti", "{name}");
            assert_eq!(get(rt, "/lu").1, "rien", "{name}");
        });
    });
}

/// Several workers count on the same key at once: no step is lost, and one
/// lock is taken by one of them only.
#[test]
fn counters_and_locks_hold_between_workers() {
    const WORKERS: usize = 4;
    const EACH: usize = 25;
    on_each("workers", |base| {
        let name = base.name;
        started("app.ry", &base.url, |rt| {
            assert_eq!(get(rt, "/depart").0, 200);
            facile::kv::delete("course:verrou").unwrap();
        });
        let ready = Arc::new(Barrier::new(WORKERS));
        let winners = Arc::new(Mutex::new(0));
        let threads: Vec<_> = (0..WORKERS)
            .map(|_| {
                let (url, ready, winners) = (base.url.clone(), ready.clone(), winners.clone());
                std::thread::spawn(move || {
                    started("app.ry", &url, move |rt| {
                        ready.wait();
                        if facile::kv::set_if_absent("course:verrou", "moi", Some(60_000)).unwrap() {
                            *winners.lock().unwrap() += 1;
                        }
                        for _ in 0..EACH {
                            let (s, b) = get(rt, "/compte");
                            assert_eq!(s, 200, "{b}");
                        }
                    })
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(*winners.lock().unwrap(), 1, "{name}: one worker takes the lock");
        started("app.ry", &base.url, move |rt| {
            assert_eq!(get(rt, "/lu").1, (WORKERS * EACH).to_string(), "{name}");
            assert!(facile::kv::delete("course:verrou").unwrap());
        });
    });
}

/// The store from Rust, as the rest of Facile uses it.
#[test]
fn the_store_from_rust() {
    use facile::kv;
    on_each("rust", |base| {
        let name = base.name;
        started("app.ry", &base.url, move |_| {
            kv::clear().unwrap();
            assert_eq!(kv::get("jeton"), Ok(None), "{name}");
            kv::set("jeton", "abc").unwrap();
            assert_eq!(kv::get("jeton"), Ok(Some("abc".into())), "{name}");
            assert_eq!(kv::exists("jeton"), Ok(true));
            // A token used once: the first one to take it has it.
            assert_eq!(kv::set_if_absent("unique", "1", Some(60_000)), Ok(true), "{name}");
            assert_eq!(kv::set_if_absent("unique", "2", Some(60_000)), Ok(false), "{name}");
            assert!(matches!(kv::ttl("unique"), Ok(Some(ms)) if ms > 55_000 && ms <= 60_000), "{name}");
            // A rate limit in one step: a counter with its window.
            assert_eq!(kv::incr("limite", 1, Some(60_000)), Ok(1), "{name}");
            assert_eq!(kv::incr("limite", 1, Some(60_000)), Ok(2), "{name}");
            assert!(matches!(kv::ttl("limite"), Ok(Some(_))), "{name}");
            kv::set_for("court", "x", 40).unwrap();
            assert_eq!(kv::expire("jeton", Some(40)), Ok(true));
            std::thread::sleep(std::time::Duration::from_millis(120));
            assert_eq!((kv::get("court"), kv::get("jeton")), (Ok(None), Ok(None)), "{name}");
            assert_eq!(kv::set_if_absent("court", "y", None), Ok(true), "{name}: an expired key is free");
            assert_eq!(kv::ttl("court"), Ok(None));
            assert_eq!(kv::expire("court", Some(60_000)), Ok(true));
            assert_eq!(kv::expire("court", None), Ok(true));
            assert_eq!(kv::ttl("court"), Ok(None));
            assert_eq!(kv::keys("li"), Ok(vec!["limite".to_string()]), "{name}");
            assert_eq!(kv::keys("").map(|k| k.len()), Ok(3), "{name}");
            assert_eq!(kv::delete("limite"), Ok(true));
            assert_eq!(kv::delete("limite"), Ok(false));
            // A long key, and one too long.
            let long = "k".repeat(kv::MAX_KEY);
            kv::set(&long, "v").unwrap();
            assert_eq!(kv::get(&long), Ok(Some("v".into())), "{name}");
            assert!(kv::set(&format!("{long}k"), "v").unwrap_err().contains("513 bytes"));
            // A large value, with every kind of character.
            let large = "é☀\n\"'\\%_".repeat(4000);
            kv::set("gros", &large).unwrap();
            assert_eq!(kv::get("gros").unwrap().as_deref(), Some(large.as_str()), "{name}");
            assert_eq!(kv::clear(), Ok(4), "{name}");
        });
    });
}

/// A file database keeps its keys when the server starts again; the memory
/// (even kept in a file) starts empty.
#[test]
fn the_keys_of_a_table_outlive_the_server() {
    for base in bases("outlive").into_iter().filter(|b| !b.shared) {
        let name = base.name;
        started("app.ry", &base.url, |_| {
            facile::kv::clear().unwrap();
            facile::kv::set("reste", "oui").unwrap();
            facile::kv::set_for("part", "oui", 30).unwrap();
        });
        base.close();
        std::thread::sleep(std::time::Duration::from_millis(60));
        started("app.ry", &base.url, move |_| {
            let kept = facile::kv::get("reste").unwrap();
            if name == "memory file" {
                assert_eq!(kept, None, "{name}: the store of the memory is emptied by a restart");
            } else {
                assert_eq!(kept.as_deref(), Some("oui"), "{name}");
            }
            assert_eq!(facile::kv::get("part"), Ok(None), "{name}");
        });
    }
}

// ----- migrations and seeds ---------------------------------------------

fn field(name: &str, kind: Kind) -> Field {
    Field {
        name: name.into(),
        kind,
        required: false,
        unique: false,
        index: false,
        default: None,
        min: None,
        max: None,
        email: false,
        one_of: Vec::new(),
        refers: None,
        ..Default::default()
    }
}

/// Empties the tables the migrations' applications use, and the one that
/// remembers the migrations: as a database that never saw them.
fn fresh(url: &str) {
    let url = url.to_string();
    support::on_worker(move || {
        let mut db = facile::orm::connect(&url).expect("the database opens");
        let tables = [
            Model {
                table: "mig_articles".into(),
                fields: vec![field("titre", Kind::Text), field("slug", Kind::Text), field("vues", Kind::Int)],
                has_many: vec![],
                timestamps: true,
                ..Default::default()
            },
            Model {
                table: "mig_traces".into(),
                fields: vec![field("quoi", Kind::Text)],
                has_many: vec![],
                timestamps: false,
                ..Default::default()
            },
            Model {
                table: facile::migrations::TABLE.into(),
                fields: vec![field("version", Kind::Int), field("name", Kind::Text), field("applied_at", Kind::DateTime)],
                has_many: vec![],
                timestamps: false,
                ..Default::default()
            },
        ];
        for m in &tables {
            db.migrate(m).unwrap();
            db.delete(m, &Query::default()).unwrap();
        }
    });
}

#[test]
fn migrations_run_once_in_the_order_of_their_versions() {
    on_each("migrations", |base| {
        let name = base.name;
        fresh(&base.url);
        // Whether the SQL step of the last migration has something to do here.
        let sql = name == "sqlite";
        loaded("migrations.ry", &base.url, move |rt| {
            rt.start(false).expect("the database opens");
            let before = rt.migration_status().unwrap();
            assert_eq!(before.iter().map(|s| s.version).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6], "{name}");
            assert!(before.iter().all(|s| s.applied_at.is_none()), "{name}: {before:?}");
            let ran = rt.migrate().unwrap();
            assert_eq!(
                ran.iter().map(|s| (s.version, s.name.as_str())).collect::<Vec<_>>(),
                [(1, "tables"), (2, "premiers"), (3, "slugs"), (4, "vues"), (5, "trace"), (6, "seulement_sql")],
                "{name}"
            );
            // Each did its work on what the ones before it left.
            let (s, b) = get(rt, "/articles");
            assert_eq!((s, b.as_str()), (200, r#"[["Bonjour","a-venir",7],["Au revoir","au-revoir",7]]"#), "{name}");
            let trace = if sql { r#"["cinq, puis six"]"# } else { r#"["cinq"]"# };
            assert_eq!(get(rt, "/traces").1, trace, "{name}");
            let after = rt.migration_status().unwrap();
            assert!(after.iter().all(|s| s.applied_at.as_ref().is_some_and(|at| at.len() == 20)), "{name}: {after:?}");
            // Asked again: nothing to run.
            assert_eq!(rt.migrate().unwrap(), vec![], "{name}");
        });
        base.close();
        // The server starts again: the migrations are remembered, the seeds have not run.
        started("migrations.ry", &base.url, move |rt| {
            assert_eq!(get(rt, "/articles").1, r#"[["Bonjour","a-venir",7],["Au revoir","au-revoir",7]]"#, "{name}");
            // `facile db:seed`: the functions given to `seed`, in order.
            assert_eq!(rt.seed(), Ok(2), "{name}");
            assert!(get(rt, "/articles").1.ends_with(r#",["Exemple","exemple",0]]"#), "{name}");
            assert!(get(rt, "/traces").1.ends_with(r#","seconde graine"]"#), "{name}");
        });
    });
}

#[test]
fn a_migration_that_fails_keeps_nothing_and_stops_the_start() {
    on_each("failing", |base| {
        let name = base.name;
        fresh(&base.url);
        for attempt in 0..2 {
            loaded("echec.ry", &base.url, move |rt| {
                let e = rt.start(true).unwrap_err();
                assert!(e.contains("migration 3 (`casse`) failed, nothing of it was kept: non"), "{name}: {e}");
                // The ones before it ran, once; what the failed one wrote is gone; the next never ran.
                assert_eq!(get(rt, "/traces").1, r#"["reste"]"#, "{name}, attempt {attempt}");
                let status = rt.migration_status().unwrap();
                let applied: Vec<bool> = status.iter().map(|s| s.applied_at.is_some()).collect();
                assert_eq!(applied, [true, true, false, false], "{name}: {status:?}");
            });
            base.close();
        }
    });
}

/// A database remembers migrations the application no longer has: shown, not run.
#[test]
fn the_status_shows_what_the_database_remembers() {
    let base = Base::local("sqlite", "sqlite", "status", "base.db");
    started("migrations.ry", &base.url, |_| {});
    // Another version of the application: four migrations, the third one never run here.
    loaded("echec.ry", &base.url, |rt| {
        rt.start(true).expect("the four it has are remembered: nothing runs");
        let status = rt.migration_status().unwrap();
        let shown: Vec<(i64, &str, bool)> = status.iter().map(|s| (s.version, s.name.as_str(), s.applied_at.is_some())).collect();
        assert_eq!(
            shown,
            [
                (1, "tables", true),
                (2, "bonne", true),
                (3, "casse", true),
                (4, "jamais", true),
                (5, "trace", true),
                (6, "seulement_sql", true)
            ]
        );
        assert_eq!(get(rt, "/traces").1, r#"["cinq, puis six"]"#);
    });
}

#[test]
fn migrations_are_checked_when_the_application_loads() {
    let app = |body: &str| format!("t = model(\"t\" {{a: :text}})\n\napp(\"M\") |> migrations({body})\n");
    for (case, body, said) in [
        ("twice", r#"[migration(1 "a" t) migration(1 "b" t)]"#, "two migrations have the version 1 (`a` and `b`)"),
        ("zero", r#"[migration(0 "a" t)]"#, "the version is a number from 1"),
        ("name", r#"[migration(1 " " t)]"#, "give the migration a name"),
        ("step", r#"[migration(1 "a" 42)]"#, "a step is SQL in a text, a model"),
        ("empty", r#"[migration(1 "a" "")]"#, "a step is SQL in a text"),
        ("base", r#"[migration(1 "a" {oracle: "SELECT 1"})]"#, "`oracle` is not a database"),
        ("not one", r#"[t]"#, "give migrations made by `migration(version name steps)`"),
        ("folder", r#""nulle_part""#, "the folder of migrations"),
    ] {
        let e = support::load_error(&format!("migrations-{case}"), &[("app.ry", &app(body))]);
        assert!(e.contains(said), "{case}: {e}");
    }
    // A file of the folder that does not end with a migration.
    let e = support::load_error(
        "migrations-file",
        &[("app.ry", "app(\"M\") |> migrations(\"migrations\")\n"), ("migrations/0001_rien.ry", "x = 1\n")],
    );
    assert!(e.contains("must end with its migration"), "{e}");
    // A seed is a function.
    let e = support::load_error("seed", &[("app.ry", "app(\"M\") |> seed(42)\n")]);
    assert!(e.contains("seed"), "{e}");
    // `nuage` names a folder, not a server.
    let e = support::load_error("nuage", &[("app.ry", "app(\"M\") |> nuage(\"https://db.example.com\")\n")]);
    assert!(e.contains("NUAGE_URL and NUAGE_TOKEN"), "{e}");
}

/// Each file of the folder has its own top-level names: two migrations may
/// both define `up`, and each runs its own.
#[test]
fn the_files_of_a_folder_of_migrations_have_their_own_names() {
    const MODELS: &str = "posts = model(\"mig_scoped\" {title: :text slug: :text})\n";
    const APP: &str = "use models\n\ngreeting = \"from app.ry\"\n\nfn shout(text) = text.upper()\n\n\
        fn rows(req) = json(models.posts |> order_by(:id) |> db.all |> map(fn(p) = [p.title p.slug]))\n\n\
        app(\"Scoped\")\n  |> models([models.posts])\n  |> migrations(\"migrations\")\n  |> on_get(\"/\" rows)\n";
    // The same names in both: a value, a function the step calls later, the step itself.
    let file = |version: u8, title: &str| {
        format!(
            "use \"../models.ry\" as models\n\ntitle = \"{title}\"\n\nfn slug() = title.lower()\n\n\
             fn up() = db.insert(models.posts {{title: title slug: slug()}})\n\nmigration({version} \"{}\" [models.posts up])\n",
            title.to_lowercase()
        )
    };
    let (first, second) = (file(1, "First"), file(2, "Second"));
    // A file still sees the top-level names of app.ry, as it always did.
    let third = "use \"../models.ry\" as models\n\nfn up() = db.insert(models.posts {title: shout(greeting) slug: \"third\"})\n\nmigration(3 \"third\" up)\n";
    // On a database of its own: the tests of this program share the one in memory.
    let base = Base::local("sqlite", "sqlite", "scoped", "base.db");
    let dir = base.path.clone().unwrap().join("app");
    for (path, content) in [
        ("app.ry", APP),
        ("models.ry", MODELS),
        ("migrations/0001_first.ry", first.as_str()),
        ("migrations/0002_second.ry", second.as_str()),
        ("migrations/0003_third.ry", third),
    ] {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), content).unwrap();
    }
    let url = base.url.clone();
    support::on_worker(move || {
        let mut rt = Runtime::load(&dir.join("app.ry"), false).expect("the application loads");
        rt.settings.database = Some(url);
        rt.start(true).expect("it starts");
        // Each step ran its own `up`, which called its own `slug` and read its own `title`.
        assert_eq!(get(&mut rt, "/").1, r#"[["First","first"],["Second","second"],["FROM APP.RY","third"]]"#);
        let status = rt.migration_status().unwrap();
        assert_eq!(status.iter().map(|s| (s.version, s.name.as_str())).collect::<Vec<_>>(), [(1, "first"), (2, "second"), (3, "third")]);
        assert!(status.iter().all(|s| s.applied_at.is_some()), "{status:?}");
    });
    drop(base);
    // So a name of app.ry cannot be defined again by a file: said where both are.
    let again = "fn shout(text) = text\n\nmigration(1 \"again\" fn() = Ok(shout(\"x\")))\n";
    let e = support::load_error("migrations-scoped-again", &[("app.ry", APP), ("models.ry", MODELS), ("migrations/0001_again.ry", again)]);
    assert!(
        e.contains("E011") && e.contains("`shout` is already defined") && e.contains("0001_again.ry") && e.contains("has errors"),
        "{e}"
    );
    // A file with a mistake is named, with its line.
    let wrong = "fn up() = db.insert(nowhere {title: 1})\n\nmigration(1 \"wrong\" up)\n";
    let e = support::load_error("migrations-scoped-wrong", &[("app.ry", APP), ("models.ry", MODELS), ("migrations/0001_wrong.ry", wrong)]);
    assert!(e.contains("unknown name `nowhere`") && e.contains("0001_wrong.ry:1:") && e.contains("has errors"), "{e}");
    // A name Rythme cannot write in a `use`: said, with what to do.
    let e = support::load_error(
        "migrations-scoped-name",
        &[("app.ry", APP), ("models.ry", MODELS), ("migrations/0001_{x}.ry", "migration(1 \"x\" \"SELECT 1\")\n")],
    );
    assert!(e.contains("name the file with letters, digits"), "{e}");
}

// ----- the commands -------------------------------------------------------

/// `facile`, in English, without the variables that name a database.
fn facile(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_facile"));
    c.args(args).arg("--lang").arg("en");
    for v in ["NUAGE_URL", "NUAGE_TOKEN", "NUAGE_BRANCH", "NUAGE_ADMIN_TOKEN", "NUAGE_ENCRYPTION_KEY", "DATABASE_URL", "PORT"] {
        c.env_remove(v);
    }
    c
}

fn run(c: &mut Command) -> (bool, String) {
    let out = c.output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// A copy of `tests/apps/store` whose application is `migrations.ry`.
fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-store-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (from, to) in [
        ("migrations.ry", "app.ry"),
        ("modeles/tables.ry", "modeles/tables.ry"),
        ("migrations/0005_trace.ry", "migrations/0005_trace.ry"),
        ("migrations/0006_rien_pour_memoire.ry", "migrations/0006_rien_pour_memoire.ry"),
    ] {
        let target = dir.join(to);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(folder().join(from), target).unwrap();
    }
    dir
}

#[test]
fn the_commands_of_the_database() {
    let dir = project("db");
    let app = dir.to_str().unwrap();
    let url = format!("sqlite://{}", dir.join("base.db").display());
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("database: sqlite"), "{out}");
    assert!(out.contains("1  tables") && out.contains("pending") && !out.contains("applied"), "{out}");
    let (ok, out) = run(facile(&["db:migrate", app]).env("DATABASE_URL", &url));
    assert!(ok, "{out}");
    for line in ["✓ 1 tables", "✓ 6 seulement_sql", "6 migrations ran"] {
        assert!(out.contains(line), "{line}: {out}");
    }
    let (ok, out) = run(facile(&["db:migrate", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("nothing to migrate: the 6 migrations have run"), "{out}");
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("applied") && !out.contains("pending"), "{out}");
    let (ok, out) = run(facile(&["db:seed", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("2 seeds ran"), "{out}");
    // A database that does not open: said, and the command fails.
    let (ok, out) = run(facile(&["db:migrate", app]).env("DATABASE_URL", "redis://127.0.0.1:1"));
    assert!(!ok && out.contains("Redis:"), "{out}");
    // An application without migrations nor seeds says so.
    std::fs::write(dir.join("app.ry"), "app(\"Vide\")\n").unwrap();
    let (ok, out) = run(&mut facile(&["db:migrate", app]));
    assert!(ok && out.contains("no migrations"), "{out}");
    let (ok, out) = run(&mut facile(&["db:seed", app]));
    assert!(ok && out.contains("no seed"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `facile test --nuage`: each test runs on a branch of its own of the
/// Nuage DB server, a copy of what the main database holds; nothing a test
/// writes reaches the main database nor the next test, and no branch is left.
#[test]
fn the_tests_of_an_application_each_run_on_a_branch_of_the_server() {
    let dir = std::env::temp_dir().join(format!("facile-store-branches-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(
        dir.join("app.ry"),
        "visites = model(\"zz_tests_branches\" {nom: :text} {timestamps: false})\n\
         fn une() = db.insert(visites {nom: \"de la principale\"})\n\
         fn compte(req) = \"{db.count(visites)}\"\n\
         fn ajoute(req) = db.insert(visites {nom: req.query.nom}) |> map(fn(v) = v.nom)\n\
         app(\"Branches\") |> models([visites]) |> seed(une) |> on_get(\"/compte\" compte) |> on_get(\"/ajoute\" ajoute)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tests/branches_test.ry"),
        "test \"a test starts with what the main database holds\"\n\
         \x20 assert_eq(client.get(\"/compte\").body \"1\")\n\
         \x20 assert_eq(client.get(\"/ajoute?nom=un\").body \"un\")\n\
         \x20 assert_eq(client.get(\"/compte\").body \"2\")\n\
         end\n\n\
         test \"and so does the next one: what the first wrote stayed on its branch\"\n\
         \x20 assert_eq(client.get(\"/compte\").body \"1\")\n\
         \x20 assert_eq(client.get(\"/ajoute?nom=deux\").body \"deux\")\n\
         \x20 assert_eq(client.get(\"/ajoute?nom=trois\").body \"trois\")\n\
         \x20 assert_eq(client.get(\"/compte\").body \"3\")\n\
         end\n",
    )
    .unwrap();
    let app = dir.to_str().unwrap();
    // Without a server to branch: said, and no test runs.
    let (ok, out) = run(facile(&["test", app, "--nuage"]).env_remove("NUAGE_URL"));
    assert!(!ok && out.contains("give its address in NUAGE_URL") && out.contains("NUAGE_TOKEN"), "{out}");
    let (ok, out) = run(facile(&["test", app, "--nuage"]).env("NUAGE_URL", "data"));
    assert!(!ok && out.contains("give its address in NUAGE_URL"), "{out}");

    let Some(url) = std::env::var("FACILE_TEST_NUAGE").ok().filter(|u| !u.is_empty()) else {
        eprintln!("FACILE_TEST_NUAGE is not set: the tests on branches are not tested");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    // One test at a time on a server the others share.
    let _alone = alone();
    let token = std::env::var("NUAGE_TOKEN").ok();
    // The branches the tests of an application make: `facile-test-<process>-<number>`.
    let branches = || -> Vec<String> {
        use facile::orm::nuage::http::{Address, Client};
        let mut client = Client::new(Address::parse(&url).unwrap(), token.clone());
        let list: serde_json::Value = serde_json::from_slice(&client.request("GET", "/v1/branches", &[], b"").unwrap().body).unwrap();
        let names = list["branches"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str().map(String::from));
        names.filter(|n| n.strip_prefix("facile-test-").is_some_and(|rest| rest.split('-').count() == 2)).collect()
    };
    let token = token.clone().unwrap_or_default();
    let facile = |args: &[&str]| {
        let mut c = facile(args);
        c.env("NUAGE_URL", &url).env("NUAGE_TOKEN", &token);
        c
    };
    // One row in the main database.
    support::on_worker({
        let url = url.clone();
        move || {
            facile::orm::connect(&url).expect("the server").raw("DROP TABLE IF EXISTS zz_tests_branches", vec![]).unwrap();
        }
    });
    let (ok, out) = run(&mut facile(&["db:seed", app]));
    assert!(ok && out.contains("1 seed ran"), "{out}");
    let before = branches();
    let (ok, out) = run(&mut facile(&["test", app, "--nuage"]));
    assert!(ok && out.contains("2 test(s): 2 passed, 0 failed"), "{out}");
    // The main database is as it was, and the branches of the tests are gone.
    assert_eq!(branches(), before, "a branch of a test was left");
    let (ok, out) = run(&mut facile(&["test", app, "--nuage", "--filter", "starts with"]));
    assert!(ok && out.contains("1 passed"), "the main database still holds one row: {out}");
    // A test that fails leaves no branch either.
    std::fs::write(dir.join("tests/echec_test.ry"), "test \"this one fails\"\n  assert_eq(client.get(\"/compte\").body \"7\")\nend\n")
        .unwrap();
    let (ok, out) = run(&mut facile(&["test", app, "--nuage"]));
    assert!(!ok && out.contains("2 passed, 1 failed"), "{out}");
    assert_eq!(branches(), before, "a branch of a test was left");
    // Without the option, the tests are in memory: nothing of the server is read.
    let file = dir.join("tests/branches_test.ry");
    let (ok, out) = run(&mut facile(&["test", app, file.to_str().unwrap()]));
    assert!(!ok && out.contains("2 failed"), "{out}");
    support::on_worker(move || {
        facile::orm::connect(&url).expect("the server").raw("DROP TABLE IF EXISTS zz_tests_branches", vec![]).unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// `MEMORY_ENCRYPTION_KEY` encrypts the file of `memory://file`: nothing of
/// the tables is read in it, and it does not open without its key.
#[test]
fn the_file_of_the_database_in_memory_is_encrypted_by_a_key_of_the_environment() {
    let dir = project("sealed");
    let app = dir.to_str().unwrap();
    let file = dir.join("donnees").join("base.facile");
    let url = format!("memory://{}", file.display());
    let key = "0123456789abcdef".repeat(4);
    let with_key = |args: &[&str], key: &str| run(facile(args).env("DATABASE_URL", &url).env("MEMORY_ENCRYPTION_KEY", key));
    let (ok, out) = with_key(&["db:migrate", app], &key);
    assert!(ok && out.contains("6 migrations ran"), "{out}");
    let (ok, out) = with_key(&["db:seed", app], &key);
    assert!(ok && out.contains("2 seeds ran"), "{out}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("facile-memory 1 aes-256-gcm hkdf-sha256 "), "{text}");
    // `put` with its quotes: base64 has none, so three letters met by chance are not taken for the word.
    for word in ["facile_migrations", "tables", "mig_", "\"put\""] {
        assert!(!text.contains(word), "`{word}` is read in the file: {text}");
    }
    // The key again: what was written is there.
    let (ok, out) = with_key(&["db:status", app], &key);
    assert!(ok && out.contains("applied") && !out.contains("pending"), "{out}");
    // No key, another key, a passphrase too short: said, and the file is not touched.
    let before = std::fs::read(&file).unwrap();
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url));
    assert!(!ok && out.contains("is encrypted: give its key in MEMORY_ENCRYPTION_KEY"), "{out}");
    let (ok, out) = with_key(&["db:status", app], &"f".repeat(64));
    assert!(!ok && out.contains("another key than the one of MEMORY_ENCRYPTION_KEY"), "{out}");
    let (ok, out) = with_key(&["db:status", app], "court");
    assert!(!ok && out.contains("too short for a passphrase"), "{out}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `nuage(app "data")`, `DATABASE_URL` and `NUAGE_URL`: which one names the database.
#[cfg(feature = "nuage")]
#[test]
fn nuage_url_wins_over_database_url_which_wins_over_the_folder() {
    let dir = project("nuage");
    let app = dir.to_str().unwrap();
    let text = std::fs::read_to_string(dir.join("app.ry")).unwrap();
    std::fs::write(dir.join("app.ry"), text.replace("app(\"Migrations\")", "app(\"Migrations\")\n  |> nuage(\"donnees\")")).unwrap();
    // Nothing set: the folder of `nuage(app ...)`, in the application's folder.
    let (ok, out) = run(&mut facile(&["db:migrate", app]));
    assert!(ok && out.contains("database: nuage, local (donnees)") && out.contains("6 migrations ran"), "{out}");
    assert!(dir.join("donnees").is_dir(), "the folder is made");
    // `DATABASE_URL` wins over the folder.
    let url = format!("sqlite://{}", dir.join("base.db").display());
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("database: sqlite") && out.contains("pending"), "{out}");
    // `NUAGE_URL` wins over both: another folder, from a `.env` file as well.
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url).env("NUAGE_URL", "ailleurs"));
    assert!(ok && out.contains("database: nuage, local (ailleurs)") && out.contains("pending"), "{out}");
    std::fs::write(dir.join(".env"), "NUAGE_URL=donnees\n").unwrap();
    let (ok, out) = run(facile(&["db:status", app]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("database: nuage, local (donnees)") && out.contains("applied"), "{out}");
    // `NUAGE_ENCRYPTION_KEY` encrypts a folder: without it, the folder is not read.
    let key = "abcdef0123456789".repeat(4);
    let (ok, out) = run(facile(&["db:migrate", app]).env("NUAGE_URL", "chiffre").env("NUAGE_ENCRYPTION_KEY", &key));
    assert!(ok && out.contains("6 migrations ran"), "{out}");
    let (ok, out) = run(facile(&["db:status", app]).env("NUAGE_URL", "chiffre"));
    assert!(!ok && out.contains("is encrypted: set NUAGE_ENCRYPTION_KEY"), "{out}");
    let (ok, out) = run(facile(&["db:status", app]).env("NUAGE_URL", "chiffre").env("NUAGE_ENCRYPTION_KEY", &key));
    assert!(ok && out.contains("applied") && !out.contains("pending"), "{out}");
    let pages = std::fs::read(dir.join("chiffre/nuage.db")).unwrap();
    assert!(!pages.windows(7).any(|w| w == b"Bonjour"), "the rows are not readable in the file");
    // A server that is not there: the application does not start, and says why without the token.
    let (ok, out) = run(facile(&["db:status", app]).env("NUAGE_URL", "http://127.0.0.1:1").env("NUAGE_TOKEN", "secret-token"));
    assert!(!ok && out.contains("http://127.0.0.1:1") && out.contains("cannot be reached") && !out.contains("secret-token"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The folder of Nuage DB belongs to one process at a time: a command on a
/// folder a server holds says so instead of waiting or breaking it.
#[cfg(feature = "nuage")]
#[test]
fn a_folder_another_process_holds_is_refused() {
    let dir = project("held");
    let app = dir.to_str().unwrap();
    let data = dir.join("data");
    // This process holds the folder, as a server that runs on it would.
    support::on_worker({
        let url = format!("nuage://{}", data.display());
        move || drop(facile::orm::connect(&url).expect("the folder opens"))
    });
    let (ok, out) = run(facile(&["db:status", app]).env("NUAGE_URL", "data"));
    assert!(!ok && out.contains("is in use by another process") && out.contains("data"), "{out}");
    facile::orm::nuage::folder::close(&data);
    // Free again.
    let (ok, out) = run(facile(&["db:status", app]).env("NUAGE_URL", "data"));
    assert!(ok && out.contains("database: nuage, local (data)"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server of the management API that answers each connection in turn, and
/// gives back what it was asked.
fn management(answers: Vec<(&'static str, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in answers {
            let (stream, _) = listener.accept().unwrap();
            let mut r = BufReader::new(stream);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                head.push_str(&line);
            }
            let mut sent = vec![0; length];
            r.read_exact(&mut sent).unwrap();
            seen.push(format!("{head}{}", String::from_utf8_lossy(&sent)));
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            r.get_mut().write_all(answer.as_bytes()).unwrap();
        }
        seen
    });
    (url, handle)
}

#[test]
fn nuage_create_makes_the_application_and_writes_the_env_file() {
    let dir = std::env::temp_dir().join(format!("facile-store-Ma Boutique-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".env"), "# mine\nSITE_URL=https://example.com\nNUAGE_TOKEN=old\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "target\n").unwrap();
    let admin = "admin-0123456789abcdef0123456789abcdef";
    let name = format!("facile-store-ma-boutique-{}", std::process::id());
    let made = |token: &str, url: &str| {
        format!(
            r#"{{"application": {{"name": "{name}", "tokens": [{{"id": "t1"}}]}}, "token": "{token}", "env": {{"NUAGE_URL": "{url}", "NUAGE_TOKEN": "{token}"}}}}"#
        )
    };
    let (url, server) = management(vec![
        ("201 Created", made("nuage_secret1", "https://db.example.com")),
        ("201 Created", made("nuage_secret2", "https://db.example.com")),
        ("409 Conflict", r#"{"error": {"kind": "unique_violation", "message": "taken"}}"#.to_string()),
        ("401 Unauthorized", r#"{"error": {"kind": "unauthorized", "message": "no"}}"#.to_string()),
        (
            "200 OK",
            r#"{"applications": [{"name": "nuage", "description": "The first", "tokens": [], "env_token": true}, {"name": "shop", "description": "", "tokens": [{"id": "a"}, {"id": "b"}]}]}"#
                .to_string(),
        ),
    ]);
    let facile_in = |args: &[&str]| {
        let mut c = facile(args);
        c.current_dir(&dir).env("NUAGE_URL", &url).env("NUAGE_ADMIN_TOKEN", admin);
        c
    };
    // The name is the folder's; the two variables go in `.env`, which is listed in `.gitignore`.
    let (ok, out) = run(&mut facile_in(&["nuage", "create"]));
    assert!(ok, "{out}");
    assert!(out.contains(&format!("application `{name}` created on https://db.example.com")), "{out}");
    assert!(
        out.contains(".gitignore: .env added")
            && out.contains("on your host:\n  NUAGE_URL=https://db.example.com\n  NUAGE_TOKEN=nuage_secret1"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".env")).unwrap(),
        "# mine\nSITE_URL=https://example.com\nNUAGE_TOKEN=nuage_secret1\nNUAGE_URL=https://db.example.com\n"
    );
    assert_eq!(std::fs::read_to_string(dir.join(".gitignore")).unwrap(), "target\n.env\n");
    // `--print`: shown, nothing written. The `.env` file now names another server: the environment wins.
    let (ok, out) = run(&mut facile_in(&["nuage", "create", "shop", "The", "shop", "--print"]));
    assert!(ok && out.contains("NUAGE_URL=https://db.example.com\nNUAGE_TOKEN=nuage_secret2"), "{out}");
    assert!(std::fs::read_to_string(dir.join(".env")).unwrap().contains("nuage_secret1"));
    // A name already taken, a management token the server refuses.
    let (ok, out) = run(&mut facile_in(&["nuage", "create", "shop"]));
    assert!(!ok && out.contains("already has an application `shop`") && out.contains("facile nuage create shop-2"), "{out}");
    let (ok, out) = run(&mut facile_in(&["nuage", "create", "shop"]));
    assert!(!ok && out.contains("refused NUAGE_ADMIN_TOKEN") && !out.contains(admin), "{out}");
    let (ok, out) = run(&mut facile_in(&["nuage", "list"]));
    assert!(ok && out.contains("nuage\t1 token\tThe first") && out.contains("shop\t2 tokens"), "{out}");
    let seen = server.join().unwrap();
    assert!(seen[0].starts_with("POST /api/apps HTTP/1.1") && seen[0].contains(&format!("authorization: Bearer {admin}")), "{}", seen[0]);
    assert!(seen[0].ends_with(&format!(r#"{{"name":"{name}","description":""}}"#)), "{}", seen[0]);
    assert!(seen[1].ends_with(r#"{"name":"shop","description":"The shop"}"#), "{}", seen[1]);
    assert!(seen[4].starts_with("GET /api/apps HTTP/1.1"), "{}", seen[4]);

    // What is missing is said before anything is sent.
    let (ok, out) = run(facile(&["nuage", "create", "shop"]).current_dir(&dir).env("NUAGE_URL", &url));
    assert!(!ok && out.contains("set NUAGE_ADMIN_TOKEN") && out.contains("not in .env"), "{out}");
    // The management token of a `.env` file is not used: it does not belong there.
    std::fs::write(dir.join(".env"), format!("NUAGE_URL={url}\nNUAGE_ADMIN_TOKEN={admin}\n")).unwrap();
    let (ok, out) = run(facile(&["nuage", "list"]).current_dir(&dir));
    assert!(!ok && out.contains("set NUAGE_ADMIN_TOKEN"), "{out}");
    std::fs::write(dir.join(".env"), "NUAGE_URL=data\n").unwrap();
    let (ok, out) = run(facile(&["nuage", "list"]).current_dir(&dir).env("NUAGE_ADMIN_TOKEN", admin));
    assert!(!ok && out.contains("NUAGE_URL=data is a folder"), "{out}");
    std::fs::remove_file(dir.join(".env")).unwrap();
    let (ok, out) = run(facile(&["nuage", "list"]).current_dir(&dir).env("NUAGE_ADMIN_TOKEN", admin));
    assert!(!ok && out.contains("set NUAGE_URL to your Nuage DB server"), "{out}");
    let (ok, out) = run(facile(&["nuage", "drop"]).current_dir(&dir));
    assert!(!ok && out.contains("facile nuage create [NAME]") && out.contains("facile nuage list"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// On a real server (`FACILE_TEST_NUAGE`, its management token in
/// `FACILE_TEST_NUAGE_ADMIN`): the application `facile nuage create` makes
/// is the one the project then runs on.
#[test]
fn nuage_create_on_a_server() {
    let (Ok(url), Ok(admin)) = (std::env::var("FACILE_TEST_NUAGE"), std::env::var("FACILE_TEST_NUAGE_ADMIN")) else {
        eprintln!("FACILE_TEST_NUAGE and FACILE_TEST_NUAGE_ADMIN are not set: not tested");
        return;
    };
    let dir = project("create");
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    let name = format!("facile-test-{stamp}");
    let (ok, out) = run(facile(&["nuage", "create", &name, "made", "by", "a", "test"])
        .current_dir(&dir)
        .env("NUAGE_URL", &url)
        .env("NUAGE_ADMIN_TOKEN", &admin));
    assert!(ok && out.contains(&format!("application `{name}` created")), "{out}");
    let env = std::fs::read_to_string(dir.join(".env")).unwrap();
    assert!(env.contains("NUAGE_URL=http") && env.contains("NUAGE_TOKEN=nuage_"), "{env}");
    // The server may name itself by another address than the one of this test.
    std::fs::write(dir.join(".env"), facile_env(&env, &url)).unwrap();
    // The project runs on its new application: its own, empty database.
    let app = dir.to_str().unwrap();
    let (ok, out) = run(&mut facile(&["db:migrate", app]));
    assert!(ok && out.contains(&format!("database: nuage ({url})")) && out.contains("6 migrations ran"), "{out}");
    let (ok, out) = run(&mut facile(&["db:status", app]));
    assert!(ok && out.contains("applied") && !out.contains("pending"), "{out}");
    let (ok, out) = run(facile(&["nuage", "list"]).current_dir(&dir).env("NUAGE_ADMIN_TOKEN", &admin));
    assert!(ok && out.lines().any(|l| l.starts_with(&format!("{name}\t1 token\tmade by a test"))), "{out}");
    // The same name again is refused.
    let (ok, out) = run(facile(&["nuage", "create", &name, "--print"]).current_dir(&dir).env("NUAGE_ADMIN_TOKEN", &admin));
    assert!(!ok && out.contains(&format!("already has an application `{name}`")), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `.env` file with the address of the test's server in place of the one the server gave.
fn facile_env(env: &str, url: &str) -> String {
    env.lines().map(|l| if l.starts_with("NUAGE_URL=") { format!("NUAGE_URL={url}") } else { l.to_string() }).collect::<Vec<_>>().join("\n")
        + "\n"
}

/// `facile db:seed` makes the table of the accounts too: a seed may write the first users.
#[test]
fn a_seed_may_create_the_first_accounts() {
    let dir = std::env::temp_dir().join(format!("facile-store-seed-accounts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = "fn first() = auth.create_user({email: \"ada@example.com\" name: \"Ada\" password: \"long enough\"})\n\n\
               fn twice() = match auth.create_user({email: \"ada@example.com\" name: \"Ada\" password: \"long enough\"})\n  Ok(_) -> Ok(\"made twice\")\n  Err(e) -> Err(\"already there\")\nend\n\n\
               app(\"Comptes\")\n  |> auth.accounts({secret: \"a key of at least thirty-two bytes, for the tests\" hasher: :fast_for_tests})\n  |> seed(first)\n";
    std::fs::write(dir.join("app.ry"), app).unwrap();
    let url = format!("sqlite://{}", dir.join("base.db").display());
    let (ok, out) = run(facile(&["db:seed", dir.to_str().unwrap()]).env("DATABASE_URL", &url));
    assert!(ok && out.contains("1 seed ran"), "{out}");
    // A seed that returns `Err(...)` stops the command, with what it said.
    std::fs::write(dir.join("app.ry"), app.replace("seed(first)", "seed(twice)")).unwrap();
    let (ok, out) = run(facile(&["db:seed", dir.to_str().unwrap()]).env("DATABASE_URL", &url));
    assert!(!ok && out.contains("seed 1 failed: already there"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
