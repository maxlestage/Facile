//! The ORM on each database: memory://, a memory file, SQLite, and the
//! servers whose address a variable gives:
//!
//! | Variable | Address |
//! |---|---|
//! | `FACILE_TEST_POSTGRES` | `postgres://user:pass@localhost/db` |
//! | `FACILE_TEST_MYSQL` | `mysql://user:pass@localhost/db` (MySQL or MariaDB) |
//! | `FACILE_TEST_REDIS` | `redis://localhost/5` |
//! | `FACILE_TEST_MONGODB` | `mongodb://localhost/db` (with the feature `mongodb`) |
//! | `FACILE_TEST_NUAGE` | `http://localhost:8080`, a Nuage DB server whose token is in `NUAGE_TOKEN` |
//!
//! Nuage DB in a folder is always tested (feature `nuage`).

use std::path::PathBuf;
use std::sync::Once;

use facile::runtime::{self, Global, Runtime};
use facile::testing::{parse_response, request};

fn app() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps/orm/app.ry")
}

fn global() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let file = app();
        runtime::set_global(Global { root: file.parent().unwrap().into(), entry: file, production: false, lang: "en".into() });
    });
}

/// Runs `f` with the application on the database `url`, on a large stack.
fn with_app(url: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    global();
    let url = url.to_string();
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            let mut rt = Runtime::load(&app(), false).expect("the application loads");
            rt.settings.database = Some(url);
            rt.start(true).expect("the database opens");
            f(&mut rt);
        })
        .unwrap()
        .join()
        .unwrap();
}

fn get(rt: &mut Runtime, target: &str) -> (u16, String) {
    let (s, _, b) = parse_response(&rt.respond(&request("GET", target, &[], "")));
    (s, b)
}

fn send(rt: &mut Runtime, method: &str, target: &str, body: &str) -> (u16, String) {
    let (s, _, b) = parse_response(&rt.respond(&request(method, target, &[("content-type", "application/json")], body)));
    (s, b)
}

fn scenario(url: &str) {
    with_app(url, |rt| {
        let (status, body) = get(rt, "/scenario");
        assert_eq!((status, body.as_str()), (200, "ok"), "{body}");
        // What a database must do the same as the others, one part at a time.
        for part in ["/references", "/ensemble", "/ecritures", "/sortes", "/cles", "/plusieurs", "/mots"] {
            let (status, body) = get(rt, part);
            assert_eq!((status, body.as_str()), (200, "ok"), "{part}: {body}");
        }
        // The REST API of `resource`.
        let (s, b) = send(rt, "POST", "/api/taches", r#"{"titre": "Par l'API", "priorite": 2}"#);
        assert_eq!(s, 201, "{b}");
        let id: i64 = serde_json::from_str::<serde_json::Value>(&b).unwrap()["id"].as_i64().unwrap();
        let (s, b) = get(rt, &format!("/api/taches/{id}"));
        assert!(s == 200 && b.contains("Par l'API"), "{s} {b}");
        let (s, b) = send(rt, "PATCH", &format!("/api/taches/{id}"), r#"{"fait": true}"#);
        assert!(s == 200 && b.contains("\"fait\":true"), "{s} {b}");
        let (s, b) = send(rt, "POST", "/api/taches", r#"{"titre": ""}"#);
        assert!(s == 422 && b.contains("titre"), "{s} {b}");
        let (s, b) = get(rt, "/api/taches?fait=true&order=-id&limit=1");
        assert!(s == 200 && b.contains("Par l'API"), "{s} {b}");
        let (s, b) = get(rt, "/api/taches?page=1&per_page=2");
        assert!(s == 200 && b.contains("\"per_page\":2"), "{s} {b}");
        let (s, _) = send(rt, "DELETE", &format!("/api/taches/{id}"), "");
        assert_eq!(s, 204);
        let (s, _) = get(rt, &format!("/api/taches/{id}"));
        assert_eq!(s, 404);
        kinds_in_json(rt);
        other_ids(rt);
    });
    // Another database next to this one, whatever this one is: the in-memory database kept in a file.
    // One file per call: the tests run at the same time, each writes in its own.
    static OTHERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nth = OTHERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let other = std::env::temp_dir().join(format!("facile-orm-autre-{}", std::process::id())).join(format!("autre-{nth}.facile"));
    with_app(url, move |rt| {
        let (s, b) = get(rt, &format!("/ailleurs?url=memory://{}", other.display()));
        assert_eq!((s, b.as_str()), (200, "ok"), "{b}");
        // Only a Nuage DB server has branches: the others say so.
        if !rt.database_url().starts_with("http") {
            let (s, b) = get(rt, "/branche?quoi=reset&nom=apercu");
            assert!(s == 400 && b.contains("has no branches") && b.contains("Nuage DB server"), "{s} {b}");
        }
    });
    counted(url);
}

/// `resource` on models whose ids are texts and UUIDs: the id of the path is one of theirs.
fn other_ids(rt: &mut Runtime) {
    let (s, b) = send(rt, "POST", "/api/pays", r#"{"id": "be", "nom": "Belgique"}"#);
    assert!(s == 201 && b.contains(r#""id":"be""#), "{s} {b}");
    let (s, b) = send(rt, "POST", "/api/pays", r#"{"nom": "Sans nom"}"#);
    assert!(s == 422 && b.contains(r#""id":"#), "{s} {b}");
    let (s, b) = send(rt, "POST", "/api/pays", r#"{"id": "be", "nom": "Encore"}"#);
    assert!(s == 409 && b.contains(r#""id":"#), "{s} {b}");
    let (s, b) = get(rt, "/api/pays/be");
    assert!(s == 200 && b.contains("Belgique"), "{s} {b}");
    assert_eq!(get(rt, "/api/pays/zz").0, 404);
    let (s, b) = send(rt, "PATCH", "/api/pays/be", r#"{"nom": "België"}"#);
    assert!(s == 200 && b.contains("België"), "{s} {b}");
    let (s, b) = send(rt, "PUT", "/api/pays/be", r#"{"nom": "Belgien"}"#);
    assert!(s == 200 && b.contains("Belgien") && b.contains(r#""id":"be""#), "{s} {b}");
    // An id that is not plain letters: written as paths write it.
    let (s, b) = send(rt, "POST", "/api/pays", r#"{"id": "côte d'ivoire", "nom": "Côte d'Ivoire"}"#);
    assert_eq!(s, 201, "{b}");
    let (s, b) = get(rt, "/api/pays/c%C3%B4te%20d'ivoire");
    assert!(s == 200 && b.contains("Ivoire"), "{s} {b}");
    assert_eq!(send(rt, "DELETE", "/api/pays/c%C3%B4te%20d'ivoire", "").0, 204);
    let (s, b) = get(rt, "/api/pays?order=-id&limit=1");
    assert!(s == 200 && b.contains(r#""id":"fr""#), "{s} {b}");

    let (s, b) = send(rt, "POST", "/api/villes", r#"{"nom": "Bruges", "pays_id": "be"}"#);
    assert_eq!(s, 201, "{b}");
    let row: serde_json::Value = serde_json::from_str(&b).unwrap();
    let id = row["id"].as_str().expect("a UUID").to_string();
    assert_eq!((id.len(), row["pays_id"].as_str()), (36, Some("be")), "{b}");
    let (s, b) = get(rt, &format!("/api/villes/{}", id.to_uppercase()));
    assert!(s == 200 && b.contains("Bruges"), "{s} {b}");
    assert_eq!(get(rt, "/api/villes/bruges").0, 404);
    assert_eq!(get(rt, "/api/villes/12").0, 404);
    let (s, b) = send(rt, "POST", "/api/villes", r#"{"nom": "Nulle part", "pays_id": "nulle-part"}"#);
    assert!(s == 409 && b.contains("pays_id"), "{s} {b}");
    // The country goes, and its cities with it.
    assert_eq!(send(rt, "DELETE", "/api/pays/be", "").0, 204);
    assert_eq!(get(rt, &format!("/api/villes/{id}")).0, 404);
    assert_eq!(send(rt, "DELETE", "/api/pays/be", "").0, 404);
}

/// The kinds that have a shape, through `resource`: JSON in, JSON out.
fn kinds_in_json(rt: &mut Runtime) {
    let (s, b) = send(rt, "POST", "/api/rendez-vous", r#"{"heure": "07:15", "piece": "3q2+7w==", "fin": null}"#);
    assert_eq!(s, 201, "{b}");
    let row: serde_json::Value = serde_json::from_str(&b).unwrap();
    assert_eq!((row["heure"].as_str(), row["piece"].as_str(), row["fin"].is_null()), (Some("07:15:00"), Some("3q2+7w=="), true), "{b}");
    assert_eq!(row["jeton"].as_str().map(str::len), Some(36), "{b}");
    let (s, b) = send(rt, "POST", "/api/rendez-vous", r#"{"heure": "7h", "piece": "@@", "suivi": "non"}"#);
    assert!(s == 422 && b.contains("\"heure\":") && b.contains("\"piece\":") && b.contains("\"suivi\":"), "{s} {b}");
    let (s, b) = get(rt, "/api/rendez-vous?heure=07:15");
    assert!(s == 200 && b.contains("3q2+7w=="), "{s} {b}");
}

/// Several workers add 1 to the same number at once: none is lost.
fn counted(url: &str) {
    const WORKERS: usize = 4;
    const EACH: usize = 20;
    let ready = std::sync::Arc::new(std::sync::Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (url, ready) = (url.to_string(), ready.clone());
            std::thread::spawn(move || {
                with_app(&url, move |rt| {
                    ready.wait();
                    for _ in 0..EACH {
                        let (s, b) = get(rt, "/compte");
                        assert_eq!((s, b.as_str()), (200, "1"), "one row, counted once more");
                    }
                })
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    with_app(url, |rt| assert_eq!(get(rt, "/vues").1, (WORKERS * EACH).to_string()));
}

/// `db.sql` says how many rows a statement that writes changed, and still gives the rows of one that reads.
fn sql_counts(url: &str) {
    with_app(url, |rt| {
        assert_eq!(get(rt, "/depart").0, 200);
        assert_eq!(get(rt, "/ecrit"), (200, "2".to_string()));
        assert_eq!(get(rt, "/vite").0, 200);
        assert_eq!(get(rt, "/ecrit"), (200, "2".to_string()));
        assert_eq!(get(rt, "/soldes").1, "[2,2,-1]");
        let (s, b) = get(rt, "/sql");
        assert!(s == 200 && b.starts_with("[{\"n\":"), "{s} {b}");
    });
}

#[test]
fn memory() {
    scenario("memory://");
}

#[test]
fn sqlite() {
    let file = std::env::temp_dir().join(format!("facile-orm-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    scenario(&format!("sqlite://{}", file.display()));
    // A second start finds the tables and keeps them.
    scenario(&format!("sqlite://{}", file.display()));
    with_app(&format!("sqlite://{}", file.display()), |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 200 && b.contains("\"n\":"), "{s} {b}");
        // A field kept under another name is a column of that name.
        let (s, b) = get(rt, "/colonnes");
        assert_eq!((s, b.as_str()), (200, r#"[{"fonction":"membre","e_mail":"a@exemple.fr","annee":2020}]"#));
    });
    sql_counts(&format!("sqlite://{}", file.display()));
    let _ = std::fs::remove_file(&file);
}

/// Nuage DB in a folder: the whole scenario, a second start on what the
/// first one wrote, SQL written by hand, and transactions that get in each
/// other's way.
#[cfg(feature = "nuage")]
#[test]
fn nuage_in_a_folder() {
    let folder = std::env::temp_dir().join(format!("facile-orm-nuage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let url = format!("nuage://{}", folder.display());
    scenario(&url);
    // The server stops, and starts again on the folder.
    facile::orm::nuage::folder::close(&folder);
    scenario(&url);
    with_app(&url, |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 200 && b.contains("\"n\":"), "{s} {b}");
        // Rows written before the stop are read after it.
        let (s, b) = get(rt, "/api/taches?order=id");
        assert!(s == 200 && b.contains("Maquette v2") && b.contains("Nouvelle") && !b.contains("Fantôme"), "{s} {b}");
    });
    refusals(&url);
    never_kept(&url);
    sql_counts(&url);
    health(&url, "nuage");
    // Two transactions on the same table: the one that ends second runs again.
    lost_race(&url);
    deadlock(&url);
    evolves(&url, "zz_evolue", true);
    facile::orm::nuage::folder::close(&folder);
    let _ = std::fs::remove_dir_all(&folder);
    // A folder that cannot be made: said, with its path.
    let e = facile::orm::connect("nuage:///proc/facile/nowhere").err().expect("not a place for a database");
    assert!(e.contains("Nuage DB cannot open the folder `/proc/facile/nowhere`"), "{e}");
}

/// A Nuage DB server (`FACILE_TEST_NUAGE`, its token in `NUAGE_TOKEN`): the
/// same scenario over HTTP, its transactions, and a branch.
#[test]
fn nuage_on_a_server() {
    let Some(url) = server("FACILE_TEST_NUAGE") else { return };
    let _alone = alone();
    scenario(&url);
    scenario(&url);
    with_app(&url, |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 200 && b.contains("\"n\":"), "{s} {b}");
    });
    refusals(&url);
    never_kept(&url);
    sql_counts(&url);
    health(&url, "nuage");
    lost_race(&url);
    deadlock(&url);
    evolves(&url, "zz_evolue", true);
    nuage_branch(&url);
    nuage_branches_from_code(&url);
    nuage_sql_in_a_transaction(&url);
    // A token the server does not know: the application does not start, and the token is not shown.
    global();
    let e = facile::orm::nuage::server::Server::open(&url, Some("not-the-token".into()), None).err().expect("refused");
    assert!(e.contains("refuses the token") && e.contains("NUAGE_TOKEN") && !e.contains("not-the-token"), "{e}");
    // Something that is not a Nuage DB server.
    let e = facile::orm::connect("http://127.0.0.1:1").err().expect("nothing listens there");
    assert!(e.contains("http://127.0.0.1:1") && e.contains("cannot be reached"), "{e}");
}

/// A branch (`NUAGE_BRANCH`) is made from the main database when it is
/// missing; what is written on it stays on it.
fn nuage_branch(url: &str) {
    use facile::orm::nuage::{server::Server, Nuage};
    use facile::orm::Backend;
    global();
    let token = std::env::var("NUAGE_TOKEN").ok();
    let m = Model {
        table: "zz_branche".into(),
        fields: vec![field("nom", Kind::Text, false)],
        has_many: vec![],
        timestamps: false,
        ..Default::default()
    };
    let cols = vec!["nom".to_string()];
    let mut main = facile::orm::connect(url).expect("the server");
    main.raw("DROP TABLE IF EXISTS zz_branche", vec![]).unwrap();
    main.migrate(&m).unwrap();
    main.insert(&m, &cols, vec![Cell::Text("avant".into())]).unwrap();
    let name = format!("facile-test-{}", std::process::id());
    let open = |name: &str| Nuage::over(Box::new(Server::open(url, token.clone(), Some(name.to_string())).expect("the branch")));
    let mut branch = open(&name);
    // The branch starts with what the main database held.
    assert_eq!(branch.aggregate(&m, &Query::default(), "count", "*").unwrap(), Cell::Int(1));
    branch.insert(&m, &cols, vec![Cell::Text("sur la branche".into())]).unwrap();
    main.insert(&m, &cols, vec![Cell::Text("sur la principale".into())]).unwrap();
    main.insert(&m, &cols, vec![Cell::Text("encore".into())]).unwrap();
    let names = |db: &mut dyn Backend| db.select(&m, &Query::default()).unwrap().into_iter().map(|r| r[1].as_text()).collect::<Vec<_>>();
    assert_eq!(names(&mut branch), ["avant", "sur la branche"]);
    assert_eq!(names(main.as_mut()), ["avant", "sur la principale", "encore"]);
    // A transaction on the branch stays on it too.
    branch.begin(0).unwrap();
    branch.insert(&m, &cols, vec![Cell::Text("en transaction".into())]).unwrap();
    branch.finish(0, true).unwrap();
    // Opened again (another worker, another start): found, not made again.
    assert_eq!(names(&mut open(&name)), ["avant", "sur la branche", "en transaction"]);
    assert_eq!(names(main.as_mut()).len(), 3);
    main.raw("DROP TABLE IF EXISTS zz_branche", vec![]).unwrap();
}

/// A branch is reset to what the main database holds, and deleted, from the application.
fn nuage_branches_from_code(url: &str) {
    use facile::orm::nuage::{server::Server, Nuage};
    use facile::orm::Backend;
    global();
    let token = std::env::var("NUAGE_TOKEN").ok();
    let m = Model { table: "zz_remise".into(), fields: vec![field("nom", Kind::Text, false)], ..Model::default() };
    let cols = vec!["nom".to_string()];
    let mut main = facile::orm::connect(url).expect("the server");
    main.raw("DROP TABLE IF EXISTS zz_remise", vec![]).unwrap();
    main.migrate(&m).unwrap();
    main.insert(&m, &cols, vec![Cell::Text("de la principale".into())]).unwrap();
    let name = format!("facile-remise-{}", std::process::id());
    let open = |name: &str| Nuage::over(Box::new(Server::open(url, token.clone(), Some(name.to_string())).expect("the branch")));
    let count = |db: &mut dyn Backend| db.aggregate(&m, &Query::default(), "count", "*").unwrap();
    let mut branch = open(&name);
    branch.insert(&m, &cols, vec![Cell::Text("sur la branche".into())]).unwrap();
    assert_eq!((count(&mut branch), count(main.as_mut())), (Cell::Int(2), Cell::Int(1)));
    // Reset, through the application: the branch holds again what the main database holds.
    with_app(url, {
        let name = name.clone();
        move |rt| {
            assert_eq!(get(rt, &format!("/branche?quoi=reset&nom={name}")), (200, "true".to_string()));
            assert_eq!(get(rt, "/branche?quoi=reset&nom=jamais-faite"), (200, "false".to_string()));
            let (s, b) = get(rt, "/branche?quoi=delete&nom=main");
            assert!(s == 400 && b.contains("not a branch to reset or delete"), "{s} {b}");
        }
    });
    assert_eq!(count(&mut open(&name)), Cell::Int(1));
    // Deleted; asked for again, it is made again from the main database.
    assert_eq!(main.branch(&name, true), Ok(true));
    assert_eq!(main.branch(&name, true), Ok(false));
    main.insert(&m, &cols, vec![Cell::Text("encore".into())]).unwrap();
    let mut again = open(&name);
    assert_eq!(count(&mut again), Cell::Int(2));
    // The branch a connection is on is not deleted from it.
    assert!(again.branch(&name, true).is_err_and(|e| e.contains("runs on")));
    assert_eq!(main.branch(&name, true), Ok(true));
    main.raw("DROP TABLE IF EXISTS zz_remise", vec![]).unwrap();
}

/// On a server, `db.sql` inside a transaction names its columns as outside.
fn nuage_sql_in_a_transaction(url: &str) {
    global();
    let mut db = facile::orm::connect(url).expect("the server");
    let m = Model {
        table: "zz_noms".into(),
        fields: vec![field("nom", Kind::Text, false)],
        has_many: vec![],
        timestamps: false,
        ..Default::default()
    };
    db.raw("DROP TABLE IF EXISTS zz_noms", vec![]).unwrap();
    db.migrate(&m).unwrap();
    db.begin(0).unwrap();
    db.raw("INSERT INTO zz_noms (nom) VALUES (?)", vec![Cell::Text("Ada".into())]).unwrap();
    let (names, rows) =
        db.raw("SELECT id AS numero, upper(nom) AS grand FROM zz_noms WHERE nom = ?", vec![Cell::Text("Ada".into())]).unwrap();
    assert_eq!(names, ["numero", "grand"]);
    assert_eq!(rows.iter().map(|r| r[1].as_text()).collect::<Vec<_>>(), ["ADA"]);
    // A model whose table is made inside the transaction.
    let n = Model {
        table: "zz_dedans".into(),
        fields: vec![field("a", Kind::Int, false)],
        has_many: vec![],
        timestamps: false,
        ..Default::default()
    };
    db.migrate(&n).unwrap();
    db.insert(&n, &["a".to_string()], vec![Cell::Int(7)]).unwrap();
    assert_eq!(db.aggregate(&n, &Query::default(), "sum", "a").unwrap(), Cell::Int(7));
    db.finish(0, false).unwrap();
    // Undone: neither the row nor the table.
    assert_eq!(db.aggregate(&m, &Query::default(), "count", "*").unwrap(), Cell::Int(0));
    assert!(db.select(&n, &Query::default()).is_err());
    db.raw("DROP TABLE IF EXISTS zz_noms", vec![]).unwrap();
}

/// The address a variable gives, or a word about the database not being tested.
fn server(variable: &str) -> Option<String> {
    let url = std::env::var(variable).ok().filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("{variable} is not set: not tested");
    }
    url
}

/// The tests of one server use the same tables: one at a time.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the conditions refuse, said when the query is written.
fn refusals(url: &str) {
    with_app(url, |rt| {
        for (case, said) in [
            ("between", "two bounds in a list"),
            ("in", "take a list of values"),
            ("operateur", "unknown operator `environ`"),
            ("champ", "has no field `inconnu`"),
            ("liste", "each condition is a list"),
        ] {
            let (s, b) = get(rt, &format!("/refus?cas={case}"));
            assert!(s == 500 && b.contains(said), "{case}: {s} {b}");
        }
    });
}

/// An application written by the test, started on a database: what its start said.
fn started(name: &str, source: String, url: &str, then: impl FnOnce(&mut Runtime) + Send + 'static) -> Result<(), String> {
    global();
    let dir = std::env::temp_dir().join(format!("facile-orm-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("app.ry");
    std::fs::write(&entry, source).unwrap();
    let url = url.to_string();
    let out = std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            let mut rt = Runtime::load(&entry, false).expect("the application loads");
            rt.settings.database = Some(url);
            rt.start(true)?;
            then(&mut rt);
            Ok(())
        })
        .unwrap()
        .join()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// A model that gets a new field while its table has rows: a field the
/// rows cannot fill (required, without a default) stops the start, before
/// anything changes; the others are added.
fn grows(url: &str) {
    let table = format!("zz_grandit_{}", std::process::id());
    let app = |fields: &str, more: &str| {
        format!(
            "t = model(\"{table}\" {{nom: :text {fields}}} {{timestamps: false}})\n\
             fn vide(req)\n  db.delete_where(t)\n  \"vide\"\nend\n\
             fn une(req) = db.insert(t {{nom: \"Ada\"}}) |> map(fn(r) = \"une\")\n\
             fn toutes(req) = db.all(t)\n\
             app(\"Grandit\") |> models([t]) |> on_get(\"/vide\" vide) |> on_get(\"/une\" une) |> on_get(\"/toutes\" toutes){more}\n"
        )
    };
    let start = |fields: &str, more: &str, then: fn(&mut Runtime)| started("grandit-app", app(fields, more), url, then);
    // A table with one row.
    start("", "", |rt| {
        assert_eq!(get(rt, "/vide").1, "vide");
        assert_eq!(get(rt, "/une").1, "une");
    })
    .expect("the first version starts");
    // A required field without a default: the row has nothing to put in it.
    let e = start("code: field(:text {required: true})", "", |_| ()).expect_err("the rows cannot fill the field");
    assert!(e.contains(&format!("cannot add the field `{table}.code`")) && e.contains("existing rows would have no value for it"), "{e}");
    assert!(e.contains("`default`") && e.contains("migration"), "{e}");
    // Refused again at the next start: nothing was changed by the first.
    start("code: field(:text {required: true})", "", |_| ()).expect_err("still refused");
    // Optional, or with a default: added. The rows that were there hold nothing for it.
    start("code: :text rang: field(:int {required: true default: 1})", "", |rt| {
        let (s, b) = get(rt, "/toutes");
        assert!(s == 200 && b.contains("\"nom\":\"Ada\"") && b.contains("\"code\":null"), "{s} {b}");
    })
    .expect("fields the rows can do without are added");
    // Required and filled by a migration that has the model as a step: added, then filled.
    // (A version of its own: the servers of the tests remember the migrations of other tests.)
    let version = 7_000_000 + std::process::id() as u64;
    let fills = &format!(
        " |> migrations([migration({version} \"remplir_ville\" [t fn() = db.update_where(t |> where(:ville None) {{ville: \"Paris\"}})])])"
    );
    start("code: :text rang: field(:int {default: 1}) ville: field(:text {required: true})", fills, |rt| {
        let (s, b) = get(rt, "/toutes");
        assert!(s == 200 && b.contains("\"ville\":\"Paris\""), "{s} {b}");
        assert_eq!(get(rt, "/vide").1, "vide");
    })
    .expect("a migration filled the field");
    // An empty table takes any field.
    start(
        "code: :text rang: field(:int {default: 1}) ville: field(:text {required: true}) pays: field(:text {required: true})",
        fills,
        |_| (),
    )
    .expect("no row to fill");
}

#[test]
fn a_new_required_field_on_a_table_that_has_rows() {
    let dir = std::env::temp_dir().join(format!("facile-orm-grandit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    grows(&format!("sqlite://{}", dir.join("base.db").display()));
    let file = dir.join("base.facile");
    grows(&format!("memory://{}", file.display()));
    facile::orm::memory::close(&file);
    #[cfg(feature = "nuage")]
    {
        let folder = dir.join("nuage");
        grows(&format!("nuage://{}", folder.display()));
        facile::orm::nuage::folder::close(&folder);
    }
    for variable in ["FACILE_TEST_POSTGRES", "FACILE_TEST_MYSQL", "FACILE_TEST_REDIS", "FACILE_TEST_NUAGE"] {
        if let Some(url) = server(variable) {
            let _alone = alone();
            grows(&url);
        }
    }
    #[cfg(feature = "mongodb")]
    if let Some(url) = server("FACILE_TEST_MONGODB") {
        let _alone = alone();
        grows(&url);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the functions added to `db` read or write is never kept as the
/// answer of a path: asked again, the handler runs again.
#[test]
fn what_the_new_functions_do_is_not_kept() {
    let other = std::env::temp_dir().join(format!("facile-orm-garde-{}", std::process::id())).join("autre.facile");
    let app = format!(
        "c = model(\"zz_garde\" {{cle: field(:text {{unique: true}}) n: field(:int {{default: 0}})}} {{timestamps: false}})\n\
         autre = db.open(\"memory://{}\" {{models: [c]}})\n\
         fn pose(req) = db.upsert(c {{cle: \"a\" n: 5}} {{on: :cle}}) |> map(fn(r) = \"pose\")\n\
         fn monte(req) = db.update_where(c {{n: db.increment()}}) |> map(fn(n) = \"monte\")\n\
         fn valeur(req) = c |> db.first |> map(fn(r) = \"{{r.n}}\")\n\
         fn la_bas(req) = \"{{db.on(autre fn() = db.count(c))}}\"\n\
         fn ecrit_la_bas(req) = db.on(autre fn() = db.insert(c {{n: 1}})) |> map(fn(r) = \"ecrit\")\n\
         app(\"Garde\") |> models([c]) |> on_get(\"/pose\" pose) |> on_get(\"/monte\" monte) |> on_get(\"/valeur\" valeur) |> on_get(\"/la-bas\" la_bas) |> on_get(\"/ecrit-la-bas\" ecrit_la_bas)\n",
        other.display()
    );
    started("garde", app, "memory://", |rt| {
        let body = |rt: &mut Runtime, path: &str| get(rt, path).1;
        // Inserted, counted up, then put back by the same request asked again.
        assert_eq!([body(rt, "/pose"), body(rt, "/monte"), body(rt, "/valeur")], ["pose", "monte", "6"]);
        assert_eq!([body(rt, "/pose"), body(rt, "/valeur")], ["pose", "5"]);
        assert_eq!([body(rt, "/monte"), body(rt, "/monte"), body(rt, "/valeur")], ["monte", "monte", "7"]);
        // Another database: read again each time, written again each time.
        assert_eq!([body(rt, "/la-bas"), body(rt, "/ecrit-la-bas"), body(rt, "/la-bas")], ["0", "ecrit", "1"]);
        assert_eq!([body(rt, "/ecrit-la-bas"), body(rt, "/la-bas"), body(rt, "/la-bas")], ["ecrit", "2", "2"]);
    })
    .expect("the application starts");
    facile::orm::memory::close(&other);
    let _ = std::fs::remove_dir_all(other.parent().unwrap());
}

/// `db.to_sql`: the SQL of a query, of the database in use or of the one named.
#[test]
fn the_sql_of_a_query() {
    const POSTGRES: &str = r#"{"sql":"SELECT \"id\", \"membre_id\", \"equipe\", \"fonction\", \"e_mail\", \"annee\", \"created_at\", \"updated_at\" FROM \"adhesions\" WHERE \"fonction\" = $1 AND \"annee\" > $2 AND (\"equipe\" IN ($3, $4) OR \"e_mail\" IS NULL) ORDER BY \"annee\" DESC NULLS LAST LIMIT 3 OFFSET 6","params":["chef",2020,"rouge","bleue"]}"#;
    with_app("memory://", |rt| {
        // A database that does not read SQL says which ones do.
        let (s, b) = get(rt, "/vers-sql");
        assert!(s == 500 && b.contains("memory does not read SQL") && b.contains("db.to_sql(query :postgres)"), "{s} {b}");
        assert_eq!(get(rt, "/vers-sql?base=postgres"), (200, POSTGRES.to_string()));
        let (s, b) = get(rt, "/vers-sql?base=mysql");
        assert!(
            s == 200
                && b.contains("FROM `adhesions` WHERE `fonction` = ? AND `annee` > ?")
                && b.ends_with(r#""params":["chef",2020,"rouge","bleue"]}"#),
            "{s} {b}"
        );
        let (s, b) = get(rt, "/vers-sql?base=oracle");
        assert!(s == 500 && b.contains(":sqlite, :postgres, :mysql or :nuage"), "{s} {b}");
    });
    let file = std::env::temp_dir().join(format!("facile-orm-sql-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    with_app(&format!("sqlite://{}", file.display()), |rt| {
        // The database in use: SQLite's own way of writing it.
        let (s, b) = get(rt, "/vers-sql");
        assert!(
            s == 200
                && b.contains(r#"WHERE \"fonction\" = ? AND \"annee\" > ? AND"#)
                && b.contains(r#"ORDER BY \"annee\" DESC LIMIT 3 OFFSET 6"#),
            "{s} {b}"
        );
        assert_eq!(get(rt, "/vers-sql?base=postgres"), (200, POSTGRES.to_string()));
    });
    let _ = std::fs::remove_file(&file);
}

/// A relation through a table that does not link the two models is said when it is followed.
#[test]
fn a_table_between_that_links_nothing_is_said() {
    with_app("memory://", |rt| {
        let (s, b) = get(rt, "/egare");
        assert!(
            s == 500 && b.contains("`suivis` needs a field that refers to `egares`") && b.contains("from: :field to: :field"),
            "{s} {b}"
        );
    });
}

#[test]
fn memory_refuses_what_it_cannot_run() {
    refusals("memory://");
    with_app("memory://", |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 400 && b.contains("needs an SQL database") && b.contains("memory"), "{s} {b}");
    });
}

/// `memory://file`: what was written is there when the server starts again,
/// and what a transaction undid is not.
#[test]
fn memory_kept_in_a_file() {
    let file = std::env::temp_dir().join(format!("facile-orm-{}", std::process::id())).join("base.facile");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    let url = format!("memory://{}", file.display());
    scenario(&url);
    let expected = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen = expected.clone();
    with_app(&url, move |rt| {
        // Another worker of the same server: the same tables.
        let (s, b) = get(rt, "/api/taches?order=id");
        assert!(s == 200 && b.contains("Maquette v2") && b.contains("Nouvelle"), "{s} {b}");
        assert!(!b.contains("Fantôme") && !b.contains("Par l'API"), "undone or deleted rows: {b}");
        *seen.lock().unwrap() = b;
        // Written outside any transaction, then changed and removed.
        let (_, b) = send(rt, "POST", "/api/taches", r#"{"titre": "Reste"}"#);
        let id = serde_json::from_str::<serde_json::Value>(&b).unwrap()["id"].as_i64().unwrap();
        let (s, _) = send(rt, "PATCH", &format!("/api/taches/{id}"), r#"{"priorite": 5}"#);
        assert_eq!(s, 200);
        let (_, b) = send(rt, "POST", "/api/taches", r#"{"titre": "Part"}"#);
        let gone = serde_json::from_str::<serde_json::Value>(&b).unwrap()["id"].as_i64().unwrap();
        assert_eq!(send(rt, "DELETE", &format!("/api/taches/{gone}"), "").0, 204);
    });
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("facile-memory 1\n") && text.ends_with('\n'), "{text}");

    // The server stops, and starts again: the file is all it has.
    facile::orm::memory::close(&file);
    let before = expected.lock().unwrap().clone();
    with_app(&url, move |rt| {
        let (s, b) = get(rt, "/api/taches?order=id");
        assert_eq!(s, 200);
        let rows: serde_json::Value = serde_json::from_str(&b).unwrap();
        let was: serde_json::Value = serde_json::from_str(&before).unwrap();
        let rows = rows.as_array().unwrap();
        // Every row of before the stop, as it was, then the one added since.
        assert_eq!(&rows[..rows.len() - 1], was.as_array().unwrap().as_slice());
        let last = rows.last().unwrap();
        assert_eq!((last["titre"].as_str(), last["priorite"].as_i64()), (Some("Reste"), Some(5)));
        assert!(!b.contains("Part"), "{b}");
        // Ids go on from where they were: the id of the deleted row is not given again.
        let (_, b) = send(rt, "POST", "/api/taches", r#"{"titre": "Suite"}"#);
        let id = serde_json::from_str::<serde_json::Value>(&b).unwrap()["id"].as_i64().unwrap();
        assert_eq!(id, last["id"].as_i64().unwrap() + 2, "{b}");
        // Relations and unique fields work on what was read back.
        let (s, b) = send(rt, "GET", "/scenario", "");
        assert_eq!((s, b.as_str()), (200, "ok"));
    });
    facile::orm::memory::close(&file);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

/// What a route reads from the database is never kept as the answer of its
/// path: the same request answers what the tables hold now.
fn never_kept(url: &str) {
    with_app(url, |rt| {
        assert_eq!(get(rt, "/depart").0, 200);
        assert_eq!(get(rt, "/soldes").1, "[0,0]");
        assert_eq!(get(rt, "/soldes").1, "[0,0]");
        assert_eq!(get(rt, "/vite").0, 200);
        assert_eq!(get(rt, "/soldes").1, "[0,0,-1]");
        // Conditions written with the new functions, run by `db.count`.
        assert_eq!(get(rt, "/positifs").1, "2");
        assert_eq!(get(rt, "/vite").0, 200);
        assert_eq!(get(rt, "/positifs").1, "2");
        assert_eq!(get(rt, "/soldes").1, "[0,0,-1,-1]");
    });
}

#[test]
fn what_is_read_from_the_database_is_not_kept() {
    let file = std::env::temp_dir().join(format!("facile-orm-kept-{}", std::process::id())).join("base.facile");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    never_kept(&format!("memory://{}", file.display()));
    facile::orm::memory::close(&file);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    if let Some(url) = server("FACILE_TEST_REDIS") {
        let _alone = alone();
        never_kept(&url);
    }
    if let Some(url) = server("FACILE_TEST_MYSQL") {
        let _alone = alone();
        never_kept(&url);
    }
}

/// The health check asks each database in its own way, and names it.
fn health(url: &str, kind: &str) {
    let kind = kind.to_string();
    with_app(url, move |rt| {
        let (s, b) = get(rt, "/health");
        let j: serde_json::Value = serde_json::from_str(&b).unwrap();
        assert_eq!((s, &j["database"]), (200, &serde_json::json!({"kind": kind, "ok": true})), "{b}");
    });
}

#[test]
fn the_health_check_names_each_database() {
    health("memory://", "memory");
    let file = std::env::temp_dir().join(format!("facile-orm-health-{}", std::process::id())).join("base.facile");
    health(&format!("memory://{}", file.display()), "memory");
    facile::orm::memory::close(&file);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    if let Some(url) = server("FACILE_TEST_REDIS") {
        let _alone = alone();
        health(&url, "redis");
    }
    #[cfg(feature = "mongodb")]
    if let Some(url) = server("FACILE_TEST_MONGODB") {
        let _alone = alone();
        health(&url, "mongodb");
    }
    let Some(url) = server("FACILE_TEST_MYSQL") else { return };
    let _alone = alone();
    health(&url, "mysql");
    // A connection the server closed: said once, then a new one is opened.
    with_app(&url, |rt| {
        assert_eq!(get(rt, "/health").0, 200);
        let _ = get(rt, "/coupe");
        let (s, b) = get(rt, "/health");
        assert!(s == 503 && b.contains(r#""database":{"kind":"mysql","ok":false}"#), "{s} {b}");
        let (s, b) = get(rt, "/health");
        assert_eq!(s, 200, "{b}");
        let (s, b) = get(rt, "/soldes");
        assert_eq!(s, 200, "{b}");
    });
}

#[test]
fn a_file_of_something_else_is_refused() {
    let file = std::env::temp_dir().join(format!("facile-orm-other-{}.txt", std::process::id()));
    std::fs::write(&file, "notes\n").unwrap();
    let e = facile::orm::connect(&format!("memory://{}", file.display())).err().expect("refused");
    assert!(e.contains("is not a database file of Facile"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "notes\n");
    let _ = std::fs::remove_file(&file);
}

#[test]
fn addresses_of_databases() {
    global();
    let e = facile::orm::connect("oracle://x").err().expect("unknown");
    assert!(e.contains("unknown database") && e.contains("mysql://") && e.contains("redis://") && e.contains("mongodb://"), "{e}");
    assert!(e.contains("nuage://folder") && e.contains("Nuage DB server"), "{e}");
    let e = facile::orm::connect("nuage://").err().expect("no folder");
    assert!(e.contains("`nuage://` needs the folder"), "{e}");
    let e = facile::orm::connect("https://jeton@db.example.com").err().expect("a token in the address");
    assert!(e.contains("NUAGE_TOKEN") && !e.contains("jeton@"), "{e}");
    // A server that is not there: said, with the name of the database.
    let e = facile::orm::connect("redis://127.0.0.1:1").err().expect("nothing listens there");
    assert!(e.starts_with("Redis:"), "{e}");
    let e = facile::orm::connect("redis://").err().expect("no host");
    assert!(e.contains("is not a Redis address"), "{e}");
    #[cfg(feature = "mysql")]
    {
        let e = facile::orm::connect("mysql://root@127.0.0.1:1/x").err().expect("nothing listens there");
        assert!(e.starts_with("MySQL:"), "{e}");
    }
    #[cfg(feature = "mongodb")]
    {
        let e = facile::orm::connect("mongodb://127.0.0.1:1/x?serverSelectionTimeoutMS=300").err().expect("nothing listens there");
        assert!(e.starts_with("MongoDB:"), "{e}");
    }
    #[cfg(not(feature = "mongodb"))]
    {
        let e = facile::orm::connect("mongodb://localhost/x").err().expect("not compiled in");
        assert!(e.contains("has no MongoDB") && e.contains("rythme install facile"), "{e}");
    }
}

/// Two requests take two rows in opposite orders: the database stops one of
/// them (a deadlock), which `db.transaction` runs again. Both end well.
fn deadlock(url: &str) {
    let ids = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen = ids.clone();
    with_app(url, move |rt| {
        let (s, b) = get(rt, "/depart");
        assert_eq!(s, 200, "{b}");
        *seen.lock().unwrap() = b;
    });
    let ids = ids.lock().unwrap().clone();
    let (a, b) = ids.split_once(' ').expect("two ids");
    let (a, b) = (a.to_string(), b.to_string());
    let url2 = url.to_string();
    let (a2, b2) = (a.clone(), b.clone());
    // Both applications loaded before either request starts.
    let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
    let ready2 = ready.clone();
    let other = std::thread::spawn(move || {
        with_app(&url2, move |rt| {
            ready2.wait();
            let (s, body) = get(rt, &format!("/croise?a={b2}&b={a2}"));
            assert_eq!((s, body.as_str()), (200, "fait"));
        })
    });
    with_app(url, move |rt| {
        ready.wait();
        let (s, body) = get(rt, &format!("/croise?a={a}&b={b}"));
        assert_eq!((s, body.as_str()), (200, "fait"));
    });
    other.join().unwrap();
    with_app(url, |rt| {
        let (_, b) = get(rt, "/soldes");
        assert_eq!(b, "[2,2]", "each request added one to each row");
    });
}

/// A transaction reads, waits, and writes; another request writes
/// meanwhile. The database notices it when the first one writes (SQLite)
/// or ends (Redis): the transaction runs again, and sees the other's row.
fn lost_race(url: &str) {
    with_app(url, |rt| {
        assert_eq!(get(rt, "/depart").0, 200);
    });
    let url2 = url.to_string();
    // Both applications loaded before either request starts.
    let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
    let ready2 = ready.clone();
    let other = std::thread::spawn(move || {
        with_app(&url2, move |rt| {
            ready2.wait();
            std::thread::sleep(std::time::Duration::from_millis(150));
            assert_eq!(get(rt, "/vite").0, 200);
        })
    });
    with_app(url, move |rt| {
        ready.wait();
        let (s, b) = get(rt, "/lent");
        // 2 rows at first; 3 when it ran again, after the other request.
        assert_eq!((s, b.as_str()), (200, "3"));
    });
    other.join().unwrap();
    with_app(url, |rt| {
        let (_, b) = get(rt, "/soldes");
        assert_eq!(b, "[0,0,-1,3]");
    });
}

#[test]
fn sqlite_runs_a_transaction_again_when_another_wrote() {
    let file = std::env::temp_dir().join(format!("facile-orm-race-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    lost_race(&format!("sqlite://{}", file.display()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
}

#[test]
fn postgres() {
    let Some(url) = server("FACILE_TEST_POSTGRES") else { return };
    let _alone = alone();
    scenario(&url);
    scenario(&url);
    refusals(&url);
    sql_counts(&url);
    deadlock(&url);
}

#[test]
fn mysql() {
    let Some(url) = server("FACILE_TEST_MYSQL") else { return };
    let _alone = alone();
    scenario(&url);
    // A second start finds the tables and their indexes, and keeps them.
    scenario(&url);
    // The same server by its other name.
    scenario(&url.replacen("mysql://", "mariadb://", 1));
    refusals(&url);
    with_app(&url, |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 200 && b.contains("\"n\":"), "{s} {b}");
    });
    sql_counts(&url);
    deadlock(&url);
}

#[test]
fn redis() {
    let Some(url) = server("FACILE_TEST_REDIS") else { return };
    let _alone = alone();
    scenario(&url);
    scenario(&url);
    refusals(&url);
    lost_race(&url);
    with_app(&url, |rt| {
        let (s, b) = get(rt, "/sql");
        assert!(s == 400 && b.contains("needs an SQL database") && b.contains("redis"), "{s} {b}");
    });
}

#[cfg(feature = "mongodb")]
#[test]
fn mongodb() {
    let Some(url) = server("FACILE_TEST_MONGODB") else { return };
    let _alone = alone();
    scenario(&url);
    scenario(&url);
    refusals(&url);
}

// ----- a model that changes ---------------------------------------------

use facile::orm::model::{Field, Kind, Model};
use facile::orm::query::Query;
use facile::orm::Cell;

fn field(name: &str, kind: Kind, unique: bool) -> Field {
    Field {
        name: name.into(),
        kind,
        required: false,
        unique,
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

/// A table made for a first model gets the columns of the next one, and a
/// field that becomes unique is then kept unique by the database itself.
fn evolves(url: &str, table: &str, sql: bool) {
    global();
    let mut db = facile::orm::connect(url).expect("the database opens");
    if sql {
        db.raw(&format!("DROP TABLE IF EXISTS {table}"), vec![]).expect("the table is dropped");
    }
    let v1 = Model {
        table: table.into(),
        fields: vec![field("nom", Kind::Text, false), field("code", Kind::Text, false)],
        has_many: vec![],
        timestamps: false,
        ..Default::default()
    };
    db.migrate(&v1).unwrap();
    let cols = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let text = |t: &str| Cell::Text(t.into());
    let ada = db.insert(&v1, &cols(&["nom", "code"]), vec![text("Ada"), text("a1")]).unwrap();
    assert_eq!(ada[1..], [text("Ada"), text("a1")]);

    // The model grows: two fields more, timestamps, and `code` is now unique.
    let v2 = Model {
        table: table.into(),
        fields: vec![
            field("nom", Kind::Text, false),
            field("code", Kind::Text, true),
            field("age", Kind::Int, false),
            field("actif", Kind::Bool, false),
        ],
        has_many: vec![],
        timestamps: true,
        ..Default::default()
    };
    db.migrate(&v2).unwrap();
    // Twice: what is there is left alone.
    db.migrate(&v2).unwrap();
    let all = db.select(&v2, &Query::default()).unwrap();
    assert_eq!(all, vec![vec![ada[0].clone(), text("Ada"), text("a1"), Cell::Null, Cell::Null, Cell::Null, Cell::Null]]);
    let bob =
        db.insert(&v2, &cols(&["nom", "code", "age", "actif"]), vec![text("Bob"), text("b2"), Cell::Int(41), Cell::Bool(true)]).unwrap();
    assert_eq!(bob[1..5], [text("Bob"), text("b2"), Cell::Int(41), Cell::Bool(true)]);
    // The database refuses a second `a1`, whoever asks: written, and changed into.
    let e = db.insert(&v2, &cols(&["nom", "code"]), vec![text("Eve"), text("a1")]).unwrap_err();
    assert!(e.contains("unique"), "{e}");
    let Cell::Int(bob_id) = bob[0] else { panic!("an id") };
    let e = db.update(&v2, &Query::eq("id", Cell::Int(bob_id)), &cols(&["code"]), vec![text("a1")]).unwrap_err();
    assert!(e.contains("unique"), "{e}");
    // Several rows may have no code at all, and a code given up is free again.
    db.insert(&v2, &cols(&["nom"]), vec![text("Cy")]).unwrap();
    db.insert(&v2, &cols(&["nom"]), vec![text("Di")]).unwrap();
    assert_eq!(db.update(&v2, &Query::eq("id", ada[0].clone()), &cols(&["code"]), vec![Cell::Null]).unwrap(), 1);
    assert_eq!(db.update(&v2, &Query::eq("id", Cell::Int(bob_id)), &cols(&["code"]), vec![text("a1")]).unwrap(), 1);
    // A change that changes nothing still finds its row.
    assert_eq!(db.update(&v2, &Query::eq("id", Cell::Int(bob_id)), &cols(&["code"]), vec![text("a1")]).unwrap(), 1);
    assert_eq!(db.aggregate(&v2, &Query::default(), "count", "*").unwrap(), Cell::Int(4));
    assert_eq!(db.aggregate(&v2, &Query::default(), "sum", "age").unwrap(), Cell::Int(41));
    assert_eq!(db.aggregate(&v2, &Query::default(), "avg", "age").unwrap(), Cell::Float(41.0));
    assert_eq!(db.aggregate(&v2, &Query::eq("nom", text("Nobody")), "max", "age").unwrap(), Cell::Null);
    db.ping().unwrap();
    // Left empty for the next run.
    assert_eq!(db.delete(&v2, &Query::default()).unwrap(), 4);
    assert_eq!(db.select(&v2, &Query::default()).unwrap(), Vec::<Vec<Cell>>::new());
}

#[test]
fn a_model_that_changes_on_sqlite() {
    let file = std::env::temp_dir().join(format!("facile-orm-evolves-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    evolves(&format!("sqlite://{}", file.display()), "zz_evolue", true);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
}

#[test]
fn a_model_that_changes_on_the_servers() {
    if let Some(url) = server("FACILE_TEST_POSTGRES") {
        evolves(&url, "zz_evolue", true);
    }
    if let Some(url) = server("FACILE_TEST_MYSQL") {
        evolves(&url, "zz_evolue", true);
    }
    if let Some(url) = server("FACILE_TEST_REDIS") {
        // Redis has no table to drop: a table of its own each time.
        let table = format!("zz_evolue_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros());
        evolves(&url, &table, false);
    }
    #[cfg(feature = "mongodb")]
    if let Some(url) = server("FACILE_TEST_MONGODB") {
        let table = format!("zz_evolue_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros());
        evolves(&url, &table, false);
    }
}
