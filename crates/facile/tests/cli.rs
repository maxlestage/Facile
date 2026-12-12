//! The command line, run as a user runs it: `facile new`, the generators
//! `facile make:*`, `facile test` and its tests written in Rythme,
//! `facile routes`, `facile doctor`.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn ok(&self) -> &Ran {
        assert_eq!(self.code, 0, "it failed:\n{}\n{}", self.out, self.err);
        self
    }

    fn fails(&self) -> &Ran {
        assert_ne!(self.code, 0, "it should have failed:\n{}\n{}", self.out, self.err);
        self
    }

    fn says(&self, text: &str) -> &Ran {
        assert!(self.out.contains(text) || self.err.contains(text), "`{text}` is not in:\n{}\n{}", self.out, self.err);
        self
    }

    fn does_not_say(&self, text: &str) -> &Ran {
        assert!(!self.out.contains(text) && !self.err.contains(text), "`{text}` is in:\n{}\n{}", self.out, self.err);
        self
    }
}

/// Runs `facile` in `dir`, in English, with nothing of this machine's settings.
fn facile_with(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Ran {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_facile"));
    cmd.current_dir(dir).args(args).args(["--lang", "en"]);
    for name in ["APP_KEY", "NUAGE_URL", "NUAGE_TOKEN", "DATABASE_URL", "PORT", "FACILE_ENV", "NO_COLOR", "TLS_CERT", "TLS_KEY"] {
        cmd.env_remove(name);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("facile runs");
    Ran {
        code: out.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&out.stdout).into_owned(),
        err: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn facile(dir: &Path, args: &[&str]) -> Ran {
    facile_with(dir, args, &[])
}

/// A new, empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Every `.ry` file of a folder, with its path from it.
fn rythme_files(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "ry") {
                out.push((p.strip_prefix(dir).unwrap().display().to_string(), std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// Every Rythme file of the folder is written as `rythme fmt` writes it.
fn assert_formatted(dir: &Path) {
    for (path, text) in rythme_files(dir) {
        let formatted = facile::rythme::format::format(&text).unwrap_or_else(|_| panic!("{path} cannot be read by the formatter"));
        assert_eq!(formatted, text, "{path} is not formatted as `rythme fmt` formats it");
    }
}

fn client_app() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps/client")
}

// ----- facile test ----------------------------------------------------------

#[test]
fn the_tests_written_in_rythme_run_against_the_application_in_memory() {
    let app = client_app();
    let elsewhere = folder("elsewhere");
    // The databases the environment names are never opened.
    let sqlite = elsewhere.join("never.db");
    let nuage = elsewhere.join("never-nuage");
    let env = [("DATABASE_URL", format!("sqlite://{}", sqlite.display())), ("NUAGE_URL", nuage.display().to_string())];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let ran = facile_with(&elsewhere, &["test", app.to_str().unwrap()], &env);
    ran.ok()
        .says("tests/requests_test.ry\n  ✓ a page: its status, its headers, its body\n")
        .says("  ✓ client.login makes the user and logs it in\n")
        .says("  ✓ on_start runs once per test for each application\n")
        .says("models/note.ry\n  ✓ the application starts with three notes\n")
        .says("6 file(s), 32 test(s): 32 passed, 0 failed")
        // The key of the tests is made for them: nothing says one is missing.
        .does_not_say("APP_KEY");
    assert!(!sqlite.exists() && !nuage.exists(), "the tests opened a database of the environment");
    assert!(!app.join("data").exists(), "the tests wrote in the project");
    // In the folder of the application, without naming it; and on SQLite in memory.
    facile(&app, &["test"]).ok().says("32 passed, 0 failed");
    facile(&app, &["test", "--sqlite"]).ok().says("32 passed, 0 failed");
    assert!(!app.join(":memory:").exists());
    // Some tests only, by a part of their name, or by their file.
    facile(&app, &["test", "--filter", "LOGIN"])
        .ok()
        .says("2 test(s): 2 passed, 0 failed, 30 left out by the filter")
        .does_not_say("a page: its status");
    facile(&app, &["test", "tests/state_test.ry"]).ok().says("1 file(s), 9 test(s): 9 passed, 0 failed");
    facile(&elsewhere, &["test", app.to_str().unwrap(), app.join("tests/accounts_test.ry").to_str().unwrap()])
        .ok()
        .says("1 file(s), 6 test(s)");
    facile(&app, &["test", "--filter", "no such test"]).fails().says("No test name contains `no such test`.");
}

/// `client.login` with the sessions kept on the server: the login is in the
/// key-value store, and what ends it there ends it for the test too.
#[test]
fn client_login_with_the_sessions_kept_on_the_server() {
    let dir = folder("login-kv");
    write(
        &dir,
        &[
            (
                "app.ry",
                "fn hello(req) = \"Hello {unwrap(req.user()).name}\"\n\nfn visits(req)\n  n = unwrap_or(get(req.session() \"n\") 0) + 1\n  json({n: n}) |> with_session({..req.session() n: n})\nend\n\napp(\"Kept\")\n  |> settings({session: {store: :kv}})\n  |> auth.accounts()\n  |> on_get(\"/hello\" hello [auth.login_required])\n  |> on_get(\"/visits\" visits)\n",
            ),
            (
                "tests/login_test.ry",
                "test \"client.login keeps the login in the store\"\n  user = client.login({email: \"ada@example.com\" name: \"Ada\"})\n  assert_eq(client.get(\"/hello\").body \"Hello Ada\")\n  assert_eq(len(kv.keys(\"facile:login:\")) 1)\n  # The cookie holds an id, not the user.\n  assert(not client.cookies()[\"facile_user\"].contains(\"ada\") \"an id only\")\n  auth.logout_everywhere(user)\n  assert_eq(len(kv.keys(\"facile:login:\")) 0)\n  assert_eq(client.get(\"/hello\").status 401)\nend\n\ntest \"client.logout, then the page of logout\"\n  client.login(\"grace@example.com\")\n  assert_eq(client.get(\"/hello\").body \"Hello grace\")\n  client.logout()\n  assert_eq(client.get(\"/hello\").status 401)\n  assert_eq(len(kv.keys(\"facile:login:\")) 0)\n  client.login(\"grace@example.com\")\n  assert_eq(client.post(\"/logout\").status 303)\n  assert_eq(len(kv.keys(\"facile:login:\")) 0)\n  assert_eq(client.get(\"/hello\").status 401)\nend\n\ntest \"the session of the store, beside the login\"\n  client.login(\"linus@example.com\")\n  assert_eq(client.get(\"/visits\").json.n 1)\n  assert_eq(client.get(\"/visits\").json.n 2)\n  assert_eq(client.get(\"/hello\").body \"Hello linus\")\nend\n",
            ),
        ],
    );
    facile(&dir, &["test"]).ok().says("1 file(s), 3 test(s): 3 passed, 0 failed");
    facile(&dir, &["test", "--sqlite"]).ok().says("3 passed, 0 failed");
}

const SMALL_APP: &str = "fn home(req) = \"Hello\"\n\napp(\"Small\")\n  |> on_get(\"/\" home)\n";

#[test]
fn a_failed_test_is_reported_and_the_command_fails() {
    let dir = folder("failures");
    write(
        &dir,
        &[
            ("app.ry", SMALL_APP),
            (
                "tests/home_test.ry",
                "test \"it answers\" = assert_eq(client.get(\"/\").body \"Hello\")\n\ntest \"it says goodbye\"\n  assert_eq(client.get(\"/\").body \"Goodbye\")\nend\n\ntest \"it has another page\"\n  assert_eq(client.get(\"/other\").status 200)\nend\n",
            ),
            ("tests/broken_test.ry", "test \"never runs\" = assert_eq(1 +\n"),
        ],
    );
    let ran = facile(&dir, &["test"]);
    ran.fails()
        .says("  ✓ it answers\n")
        .says("  ✗ it says goodbye\n")
        .says("got:      \"Hello\"")
        .says("expected: \"Goodbye\"")
        .says("tests/home_test.ry:4:3")
        .says("✗ tests/broken_test.ry: the file has errors, so its tests could not run")
        .says("Failed tests:\n  ✗ it says goodbye (")
        .says("2 file(s), 3 test(s): 1 passed, 2 failed, 1 file(s) with errors");
    // One file with errors is enough to fail, even when every test passes.
    facile(&dir, &["test", "--filter", "answers"])
        .fails()
        .says("1 test(s): 1 passed, 0 failed, 2 left out by the filter, 1 file(s) with errors");
    std::fs::remove_file(dir.join("tests/broken_test.ry")).unwrap();
    facile(&dir, &["test", "--filter", "answers"]).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_client_refuses_says_what_to_write() {
    let dir = folder("misuse");
    write(
        &dir,
        &[
            ("app.ry", SMALL_APP),
            (
                "tests/misuse_test.ry",
                "inner = app(\"Inner\") |> on_get(\"/\" fn(req) = client.get(\"/\").body)\nfolder = app(\"Folder\") |> migrations(\"migrations\")\n\ntest \"an option\" = client.get(\"/\" {jsn: 1})\ntest \"a path\" = client.get(\"home page\")\ntest \"two bodies\" = client.post(\"/\" {json: 1 form: {a: 1}})\ntest \"a header\" = client.get(\"/\" {headers: {\"bad name\": \"x\"}})\ntest \"a method\" = client.request(\"\" \"/\")\ntest \"accounts\" = client.login(\"ada@example.com\")\ntest \"a user\" = client.login(42)\ntest \"from a handler\" = assert_eq(client.get(inner \"/\").status 500)\ntest \"migrations of a folder\" = client.get(folder \"/\")\ntest \"not an application\" = client.get({name: \"x\"} \"/\")\n",
            ),
        ],
    );
    // Read when the file is: no test runs yet, the file has an error.
    write(&dir, &[("tests/too_early_test.ry", "home = client.get(\"/\")\n\ntest \"never runs\" = assert_eq(home.status 200)\n")]);
    let ran = facile(&dir, &["test"]);
    ran.fails()
        .says("✗ tests/too_early_test.ry: the file has errors, so its tests could not run")
        .says("client.get: `jsn` is not one of its options: {json: value}")
        .says("client.get: the path starts with `/` and has no space")
        .says("client.post: a request has one body: `json`, `form`, `body` or `multipart`, not several")
        .says("client.get: the header `bad name` cannot be sent")
        .says("client.request: the method comes first")
        .says("client.login: this needs accounts: add them to the application that is served")
        .says("client.login: give the user to log in: `client.login({email: \"ada@example.com\"})`")
        .says("the functions of `client` send requests from a test")
        .says("  ✓ from a handler\n")
        .says("client.get: an application built in a test lists its migrations")
        .says("2 file(s), 10 test(s): 1 passed, 9 failed, 1 file(s) with errors");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_tests_or_without_an_application() {
    let dir = folder("none");
    write(&dir, &[("app.ry", SMALL_APP)]);
    facile(&dir, &["test"]).ok().says("No tests yet. Write one in tests/home_test.ry (or `facile make:test home`)");
    // An application that does not load, or does not start: no test runs, and the command fails.
    write(&dir, &[("tests/home_test.ry", "test \"it answers\" = assert_eq(client.get(\"/\").status 200)\n")]);
    facile(&dir, &["test"]).ok();
    write(&dir, &[("app.ry", "app(\"Broken\") |> on_get(\"/\" nothing)\n")]);
    facile(&dir, &["test"]).fails().says("unknown name `nothing`").says("the application does not start, so no test ran").does_not_say("✓");
    write(&dir, &[("app.ry", "app(\"Stops\") |> on_get(\"/\" fn(req) = \"x\") |> on_start(fn() = fail(\"no way\"))\n")]);
    facile(&dir, &["test"]).fails().says("no way").says("so no test ran");
    let empty = folder("no-app");
    facile(&empty, &["test"]).fails().says("no application here");
    // `client` is for the tests: the application itself does not know it.
    write(&dir, &[("app.ry", "app(\"Uses\") |> on_get(\"/\" fn(req) = client.get(\"/\"))\n")]);
    facile(&dir, &["check"]).fails().says("unknown name `client`");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn an_application_that_writes_sql_is_tested_on_sqlite_in_memory() {
    let dir = folder("sql");
    write(
        &dir,
        &[
            (
                "app.ry",
                "posts = model(\"posts\" {title: field(:text {required: true})})\n\nfn titles(req) = db.sql(\"SELECT title FROM posts ORDER BY title\")\n\napp(\"Sql\")\n  |> models([posts])\n  |> migrations([migration(1 \"index_titles\" [posts \"CREATE INDEX posts_title ON posts (title)\"])])\n  |> on_get(\"/titles\" titles)\n",
            ),
            (
                "tests/sql_test.ry",
                "use \"../app.ry\" as main\n\ntest \"titles come from SQL\"\n  db.insert(main.posts {title: \"B\"})?\n  db.insert(main.posts {title: \"A\"})?\n  assert_eq(client.get(\"/titles\").json [{title: \"A\"} {title: \"B\"}])\nend\n\ntest \"and the next test starts empty\" = assert_eq(db.count(main.posts) 0)\n",
            ),
        ],
    );
    // The database in memory does not read SQL: the migration stops the start, and the command says what to do.
    facile(&dir, &["test"])
        .fails()
        .says("the application does not start, so no test ran: migration 1 (`index_titles`) failed")
        .says("→ `facile test --sqlite` runs each test on an empty SQLite database in memory");
    facile(&dir, &["test", "--sqlite"]).ok().says("1 file(s), 2 test(s): 2 passed, 0 failed");
    // Nothing is written: neither a database file nor a folder.
    let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ----- facile new -----------------------------------------------------------

#[test]
fn a_full_application_is_checked_tested_and_formatted() {
    let dir = folder("new");
    facile(&dir, &["new", "my-app", "--full"]).ok().says("✓ my-app created (14 files).").says("Database: Nuage DB, in data/");
    let app = dir.join("my-app");
    for file in [
        "app.ry",
        "models/task.ry",
        "client/counter.ry",
        "tests/app_test.ry",
        "public/style.css",
        ".env.example",
        ".gitignore",
        ".dockerignore",
        "README.md",
        "Dockerfile",
        "heroku.yml",
        "app.json",
        ".github/workflows/ci.yml",
        ".github/workflows/heroku.yml",
    ] {
        assert!(app.join(file).is_file(), "{file} is missing");
    }
    assert_formatted(&app);
    let main = read(&app, "app.ry");
    assert!(main.contains("app(\"my-app\")\n  |> nuage(\"data\")\n"), "{main}");
    assert!(main.contains("|> health()") && main.contains("theme: true"));
    assert!(read(&app, ".gitignore").lines().any(|l| l == "/data") && read(&app, ".gitignore").lines().any(|l| l == ".env"));
    assert!(read(&app, ".env.example").contains("# NUAGE_URL=") && read(&app, ".env.example").contains("# APP_KEY="));
    assert!(read(&app, "app.json").contains("\"NUAGE_TOKEN\"") && read(&app, "app.json").contains("\"name\": \"my-app\""));
    let ci = read(&app, ".github/workflows/ci.yml");
    assert!(ci.contains("- run: facile check .") && ci.contains("- run: facile test ."));
    // A green branch is brought into the default branch, but `wip/...`; then the deployment starts.
    for line in [
        "needs: test",
        "github.event_name == 'push' &&",
        "github.ref_name != github.event.repository.default_branch &&",
        "!startsWith(github.ref_name, 'wip/')",
        "git merge --ff-only \"$SHA\"",
        "git push origin \"HEAD:$TARGET\"",
        "gh workflow run heroku.yml --ref \"$TARGET\"",
    ] {
        assert!(ci.contains(line), "ci.yml has no `{line}`:\n{ci}");
    }
    let deploy = read(&app, ".github/workflows/heroku.yml");
    for line in [
        "secrets.HEROKU_API_KEY",
        "vars.HEROKU_APP_NAME",
        "vars.HEROKU_REGION || 'us'",
        "workflow_dispatch:",
        "https://api.heroku.com/apps/$APP/builds",
        r#"\"stack\":\"container\""#,
    ] {
        assert!(deploy.contains(line), "heroku.yml has no `{line}`:\n{deploy}");
    }
    // The image runs as a user that is not root, who owns the folder of the database.
    let docker = read(&app, "Dockerfile");
    assert!(
        docker.contains("useradd --system --uid 10001") && docker.contains("RUN mkdir -p data && chown app data\nUSER app\n"),
        "{docker}"
    );
    // Facile comes from Rythme, as a ready-to-use program: no Rust in the image or the CI.
    assert!(docker.contains("rythme install facile") && !docker.contains("cargo"), "{docker}");
    let ci = read(&app, ".github/workflows/ci.yml");
    assert!(ci.contains("rythme install facile") && !ci.contains("cargo install"), "{ci}");
    assert!(read(&app, "README.md").contains("HEROKU_API_KEY"));
    assert!(!read(&app, "README.md").contains("{{"));
    // English all through: the names of the code as well as its comments and what the page says.
    for (file, words) in [
        ("app.ry", &["fn home(req)", "fn first_tasks()", "lang: \"en\"", "island(counter.component {start: 0})", "db.all(task.tasks)"][..]),
        ("models/task.ry", &["tasks = model(\"tasks\"", "title: field(", "done: field("][..]),
        ("client/counter.ry", &["fn update(state message)", ":minus ->", "component = {name: \"counter\" init update view}"][..]),
        ("tests/app_test.ry", &["test \"the home page answers\"", "client.post(\"/api/tasks\""][..]),
        ("public/style.css", &[".counter {"][..]),
    ] {
        let text = read(&app, file);
        for word in words {
            assert!(text.contains(word), "{file} has no `{word}`:\n{text}");
        }
        for french in ["accueil", "tache", "tâche", "compteur", "remplir", "titre", "etat", "moins", "depart", "reponse", "Une ", "Les "] {
            assert!(!text.contains(french), "{file} still says `{french}`:\n{text}");
        }
    }
    // Not one warning on what `facile new` wrote: its component defines `update`, as every component does.
    facile(&dir, &["check", "my-app"]).ok().says("✓ my-app: no problems found, 8 route(s)").does_not_say("warning");
    facile(&dir, &["test", "my-app"]).ok().says("1 file(s), 4 test(s): 4 passed, 0 failed");
    // Neither the checker nor the tests make the folder of the database.
    assert!(!app.join("data").exists());
    facile(&app, &["routes"])
        .ok()
        .says("GET     /api/tasks      List the tasks rows\n")
        .says("GET     /health         Health check\n")
        .says("GET     /\n");
    // Not over an application that exists, nor under a name that is none.
    facile(&dir, &["new", "my-app"]).fails().says("`my-app` already exists and is not empty");
    // A name is ASCII letters, digits, `-` and `_`, starting with a letter: the last part of a path.
    for wrong in ["a\"b", "My App", "2fast", "-x", "café", "a.b", "_hidden"] {
        facile(&dir, &["new", wrong])
            .fails()
            .says(&format!("`{wrong}` is not a valid name: use letters, digits, `-` and `_`, starting with a letter"));
        assert!(!dir.join(wrong).exists(), "{wrong} was made");
    }
    facile(&dir, &["new", "sites/Blog_2", "--minimal"]).ok().says("✓ Blog_2 created (4 files).");
    assert!(read(&dir.join("sites/Blog_2"), "app.ry").contains("app(\"Blog_2\")"));
    facile(&dir, &["new"]).fails().says("give the name of the application");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The checker of the language knows what Facile gives: the functions of the
/// request written after a dot, in a text too, and the `update` a component
/// must define. What is really unknown is still told.
#[test]
fn the_checker_does_not_warn_about_what_facile_gives() {
    let dir = folder("check-quiet");
    let component = "fn init(props) = {n: 0}\n\nfn update(state message) = {..state n: state.n + 1}\n\nfn view(state) = button({on_click: :more} state.n)\n\ncomponent = {name: \"counter\" init update view}\n";
    let app = "use client/counter\n\n\
        counts = update({apples: 3} \"pears\" 1 fn(n) = n + 1)\n\n\
        fn who(req) = \"You are {req.ip()}: {req.body()}, {req.cookie(\"sid\")}, {req.header(\"accept\")}, {req.session()}, {req.user()}\"\n\n\
        fn plain(req) = json({ip: req.ip() body: req.body() cookie: req.cookie(\"sid\") form: req.form() json: req.json() pears: counts.pears})\n\n\
        fn home(req) = page({title: \"Home\"} island(counter.component {}))\n\n\
        app(\"Quiet\")\n  |> on_get(\"/\" home)\n  |> on_post(\"/who\" who)\n  |> on_post(\"/plain\" plain)\n";
    write(&dir, &[("app.ry", app), ("client/counter.ry", component)]);
    facile(&dir, &["check"]).ok().says("✓ Quiet: no problems found, 3 route(s)").does_not_say("warning").does_not_say("W00");
    // A function of the request that does not exist, and Rythme's `update` given too few values: both said.
    let wrong = format!("{app}\nfn typo(req) = req.cokie(\"sid\")\n\nfn short() = update({{a: 1}} \"a\")\n\napp(\"Wrong\")\n");
    write(&dir, &[("app.ry", &wrong)]);
    let ran = facile(&dir, &["check"]);
    ran.says("W005").says("there is no function named `cokie`").says("did you mean `cookie`?");
    ran.says("`update` takes 4 arguments, but 2 were given");
    ran.fails();
    let _ = std::fs::remove_dir_all(&dir);
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// `facile new` makes the repository of the application, unless the folder
/// is in one already; without `git`, the application is made all the same.
#[test]
fn a_new_application_gets_its_git_repository() {
    let dir = folder("new-git");
    let said = "Git: a new repository, on the branch `main`; nothing is committed yet.";
    // Without `git` on this machine (nothing in PATH): no repository, no word of it, no failure.
    let nowhere = dir.join("empty-path");
    std::fs::create_dir_all(&nowhere).unwrap();
    facile_with(&dir, &["new", "plain"], &[("PATH", nowhere.to_str().unwrap())])
        .ok()
        .says("✓ plain created (4 files).")
        .does_not_say("Git");
    assert!(dir.join("plain/app.ry").is_file() && !dir.join("plain/.git").exists());
    if !has_git() {
        eprintln!("git is not installed: the repository of a new application is not tested");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    // Where the temporary folder is itself in a repository (a checkout's own), nothing below can be told.
    let inside =
        Command::new("git").args(["rev-parse", "--is-inside-work-tree"]).current_dir(&dir).output().is_ok_and(|o| o.status.success());
    if inside {
        eprintln!("{} is inside a git repository: the repository of a new application is not tested", dir.display());
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    facile(&dir, &["new", "my-app"]).ok().says("✓ my-app created (4 files).").says(said);
    let app = dir.join("my-app");
    assert!(app.join(".git").is_dir());
    assert_eq!(read(&app, ".git/HEAD").trim(), "ref: refs/heads/main");
    // Nothing is committed, nothing is staged: the files are there to be added.
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
    };
    assert!(!git(&app, &["rev-parse", "--verify", "--quiet", "HEAD"]).0);
    let status = git(&app, &["status", "--porcelain"]).1;
    assert!(status.contains("?? app.ry") && !status.lines().any(|l| !l.starts_with("??")), "{status}");
    // What must never be committed is ignored from the start.
    std::fs::write(app.join(".env"), "APP_KEY=secret\n").unwrap();
    std::fs::create_dir_all(app.join("data")).unwrap();
    std::fs::write(app.join("data/nuage.db"), "rows").unwrap();
    let status = git(&app, &["status", "--porcelain", "--untracked-files=all"]).1;
    assert!(!status.contains(".env\n") && !status.contains("data/"), "{status}");
    // The application is checked and tested as before, repository or not.
    facile(&app, &["check"]).ok().does_not_say("warning");
    facile(&app, &["test"]).ok().says("2 passed, 0 failed");
    // In a folder of a repository, the application belongs to that repository: no second one inside.
    facile(&app, &["new", "inner", "--full"]).ok().says("✓ inner created (14 files).").does_not_say("Git");
    assert!(app.join("inner/app.ry").is_file() && !app.join("inner/.git").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// What `facile new` writes by default: one page with a route that takes a
/// parameter, its tests, a README and a .gitignore; nothing else. The rest
/// is one command each, and the application stays checked and tested.
#[test]
fn a_new_application_is_small_and_grows_one_command_at_a_time() {
    let dir = folder("start");
    facile(&dir, &["new", "petite"])
        .ok()
        .says("✓ petite created (4 files).")
        .says("facile add page about")
        .says("facile deploy heroku")
        .does_not_say("Database");
    let app = dir.join("petite");
    let mut files: Vec<String> = rythme_files(&app).into_iter().map(|(p, _)| p).collect();
    for other in ["README.md", ".gitignore"] {
        assert!(app.join(other).is_file(), "{other} is missing");
        files.push(other.to_string());
    }
    files.sort();
    assert_eq!(files, [".gitignore", "README.md", "app.ry", "tests/app_test.ry"]);
    for absent in ["client", "public", "models", ".env.example", "Dockerfile", "heroku.yml", "app.json", ".github", ".dockerignore"] {
        assert!(!app.join(absent).exists(), "{absent} should not be there");
    }
    assert_formatted(&app);
    let main = read(&app, "app.ry");
    assert!(main.lines().count() <= 25, "app.ry is short:\n{main}");
    assert!(main.contains("app(\"petite\")\n  |> on_get(\"/\" home)\n  |> on_get(\"/hello/:name\" hello)\n"), "{main}");
    assert!(!main.contains("nuage(") && !main.contains("models("), "no database before a model:\n{main}");
    let readme = read(&app, "README.md");
    for line in ["facile dev", "facile test", "facile deploy heroku"] {
        assert!(readme.contains(line), "the README has no `{line}`:\n{readme}");
    }
    assert!(readme.lines().count() <= 12 && !readme.contains("{{"), "{readme}");
    facile(&app, &["check"]).ok().says("✓ petite: no problems found, 2 route(s)").does_not_say("warning");
    facile(&app, &["test"]).ok().says("1 file(s), 2 test(s): 2 passed, 0 failed");

    // `facile add KIND` is `facile make:KIND`; the first model gives the application its database.
    facile(&app, &["add", "page", "about"]).ok().says("✓ pages/about.ry").says("|> on_get(\"/about\" about.show)");
    facile(&app, &["add", "api", "Post", "title:string"])
        .ok()
        .says("    use models/post\n    |> nuage(\"data\")\n    |> models([post.posts])\n")
        .says("the data is kept by Nuage DB in the folder data/");
    facile(&app, &["add", "model", "Tag", "name:string"]).ok().does_not_say("nuage(");
    facile(&app, &["add", "island", "counter"])
        .ok()
        .says("✓ client/counter.ry")
        .says("✓ tests/counter_test.ry")
        .says("    use client/counter\n")
        .says("http://localhost:3000/counter");
    assert!(read(&app, "client/counter.ry").ends_with("component = {name: \"counter\" init update view}\n"));
    facile(&app, &["add", "auth"]).ok().says("|> auth.accounts()");
    facile(&app, &["add", "admin", "Post"]).ok().says("admin_panel");
    facile(&app, &["add", "nothing"]).fails().says("unknown generator `make:nothing`");
    facile(&app, &["add"]).ok().says("facile make:island counter");
    let main = read(&app, "app.ry");
    assert!(
        main.contains("app(\"petite\")\n  |> nuage(\"data\")\n  |> models([post.posts tag.tags])\n  |> resource(\"/api/posts\" post.posts)\n  |> auth.accounts()\n  |> admin_panel({models: [post.posts]})\n  |> on_get(\"/\" home)\n  |> on_get(\"/hello/:name\" hello)\n  |> on_get(\"/about\" about.show)\n  |> on_get(\"/counter\" "),
        "{main}"
    );
    assert_formatted(&app);
    facile(&app, &["check"]).ok().does_not_say("warning");
    facile(&app, &["test"]).ok().says("5 file(s), 8 test(s): 8 passed, 0 failed");
    assert!(!app.join("data").exists());

    // The files of a deployment, when they are wanted; those that exist are kept.
    facile(&app, &["deploy"]).ok().says("facile deploy heroku");
    facile(&app, &["deploy", "docker"]).ok().says("✓ Dockerfile\n✓ .dockerignore\n✓ .env.example\n").says("docker build -t petite .");
    facile(&app, &["deploy", "heroku"])
        .ok()
        .says("= Dockerfile (already there, kept)")
        .says("✓ heroku.yml\n✓ app.json\n")
        .says("heroku addons:create heroku-postgresql")
        .says("git push heroku main");
    assert!(read(&app, "app.json").contains("\"name\": \"petite\"") && read(&app, "app.json").contains("heroku-postgresql"));
    facile(&app, &["make:deploy", "github"])
        .ok()
        .says("✓ .github/workflows/ci.yml\n✓ .github/workflows/heroku.yml\n")
        .says("HEROKU_API_KEY");
    assert!(read(&app, ".github/workflows/ci.yml").contains("- run: facile test ."));
    facile(&app, &["deploy", "mars"]).fails().says("`mars` is not a place `facile deploy` knows");
    facile(&dir, &["deploy", "heroku"]).fails().says("no app.ry here");
    facile(&app, &["check"]).ok();
    facile(&app, &["test"]).ok().says("8 passed, 0 failed");
    assert!(!app.join("data").exists());

    // An application without data gets no database on Heroku.
    facile(&dir, &["new", "plain"]).ok();
    facile(&dir.join("plain"), &["deploy", "heroku"]).ok().does_not_say("addons");
    let json = read(&dir.join("plain"), "app.json");
    assert!(!json.contains("addons") && json.contains("\"stack\": \"container\",\n  \"env\""), "{json}");

    // `--lang fr`: the comments and the texts in French, checked and tested the same.
    let french = |dir: &Path, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_facile")).current_dir(dir).args(args).args(["--lang", "fr"]).output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert!(french(&dir, &["new", "francaise"]).contains("✓ francaise est créée (4 fichiers)."));
    let fr = dir.join("francaise");
    let main = read(&fr, "app.ry");
    assert!(main.contains("# L'application : une route par ligne.") && main.contains("lang: \"fr\""), "{main}");
    assert!(read(&fr, "README.md").contains("rechargée à chaque changement"));
    assert_formatted(&fr);
    assert!(french(&fr, &["check"]).contains("2 route(s)"));
    assert!(french(&fr, &["test"]).contains("2 réussi(s), 0 échoué(s)"));
    // The language of the messages alone (`LANG`) does not change what is written: English unless `--lang` says so.
    facile_with(&dir, &["new", "english"], &[("LANG", "fr_FR.UTF-8")]).ok();
    assert!(read(&dir.join("english"), "app.ry").contains("fn home(req)"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ----- facile make:* --------------------------------------------------------

/// The kinds that have a shape: a UUID, bytes, a time of the day. The API a
/// generator writes for them passes the test it writes with it.
#[test]
fn the_generators_know_uuids_bytes_and_times() {
    let dir = folder("make-kinds");
    facile(&dir, &["new", "agenda", "--minimal"]).ok();
    let app = dir.join("agenda");
    facile(&app, &["make:api", "Visit", "token:uuid", "photo:binary", "opens:time", "closes:time?", "badge:bytes?"]).ok();
    assert!(
        read(&app, "models/visit.ry").contains(
            "visits = model(\"visits\" {\n  token: field(:uuid {required: true})\n  photo: field(:binary {required: true})\n  opens: field(:time {required: true})\n  closes: :time\n  badge: :binary\n})\n"
        ),
        "{}",
        read(&app, "models/visit.ry")
    );
    facile(&app, &["check"]).ok();
    facile(&app, &["test"]).ok().says("0 failed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_generators_write_rythme_and_add_it_to_the_application() {
    let dir = folder("make");
    facile(&dir, &["new", "blog", "--full"]).ok();
    let app = dir.join("blog");
    let make = |args: &[&str]| facile(&app, args);

    make(&["make:api", "Post", "title:string", "body:text", "published:bool", "views:int?", "slug:string:unique", "--admin"])
        .ok()
        .says("✓ models/post.ry\n")
        .says("✓ tests/posts_api_test.ry\n")
        .says("✓ app.ry\n    use models/post\n    models: post.posts\n    |> resource(\"/api/posts\" post.posts)\n    |> admin_panel({models: [post.posts]})\n");
    assert_eq!(
        read(&app, "models/post.ry"),
        "## The posts: a table of the database (`posts`), also sent and received as JSON.\nposts = model(\"posts\" {\n  title: field(:text {required: true max: 255})\n  body: field(:text {required: true})\n  published: field(:bool {default: false})\n  views: :int\n  slug: field(:text {required: true unique: true max: 255})\n})\n"
    );
    make(&["make:model", "BlogComment", "body:text", "post:belongs_to", "rating:float?:index"]).ok().says("✓ models/blog_comment.ry\n");
    assert!(read(&app, "models/blog_comment.ry").contains("blog_comments = model(\"blog_comments\" {\n  body: field(:text {required: true})\n  post: belongs_to(\"posts\")\n  rating: field(:float {index: true})\n})\n"));
    make(&["make:model", "Tag"]).ok().says("add its fields in models/tag.ry");
    assert!(read(&app, "models/tag.ry").ends_with("tags = model(\"tags\" {})\n"));
    make(&["make:page", "about"]).ok().says("✓ pages/about.ry\n").says("✓ tests/about_test.ry\n").says("|> on_get(\"/about\" about.show)");
    make(&["make:page", "PricingPlans"]).ok().says("|> on_get(\"/pricing-plans\" pricing_plans.show)");
    make(&["make:migration", "add_slug"]).ok().says("✓ migrations/0001_add_slug.ry\n").says("|> migrations(\"migrations\")");
    make(&["make:migration", "fill views"]).ok().says("✓ migrations/0002_fill_views.ry\n").does_not_say("app.ry");
    assert!(read(&app, "migrations/0002_fill_views.ry").ends_with("migration(2 \"fill_views\" migrate_fill_views)\n"));
    make(&["make:test", "checkout"]).ok().says("✓ tests/checkout_test.ry\n");
    make(&["make:auth"]).ok().says("✓ tests/accounts_test.ry\n").says("|> auth.accounts()").says("APP_KEY");
    make(&["make:admin", "Task", "BlogComment", "auth.users"])
        .ok()
        .says("admin_panel: task.tasks\n    admin_panel: blog_comment.blog_comments\n    admin_panel: auth.users\n");

    let main = read(&app, "app.ry");
    assert!(
        main.contains("use client/counter\nuse models/task\nuse models/post\nuse models/blog_comment\nuse models/tag\nuse pages/about\nuse pages/pricing_plans\n"),
        "{main}"
    );
    assert!(
        main.ends_with(
            "app(\"blog\")\n  |> nuage(\"data\")\n  |> models([task.tasks post.posts blog_comment.blog_comments tag.tags])\n  |> migrations(\"migrations\")\n  |> resource(\"/api/tasks\" task.tasks)\n  |> resource(\"/api/posts\" post.posts)\n  |> auth.accounts()\n  |> admin_panel({models: [post.posts task.tasks blog_comment.blog_comments auth.users]})\n  |> on_get(\"/\" home)\n  |> on_get(\"/about\" about.show)\n  |> on_get(\"/pricing-plans\" pricing_plans.show)\n  |> assets(\"/static\" \"public\")\n  |> health()\n  |> middleware(mw.shield())\n  |> on_start(first_tasks)\n"
        ),
        "{main}"
    );
    // What they wrote is formatted, checked, and its tests pass.
    assert_formatted(&app);
    facile(&app, &["check"]).ok();
    facile(&app, &["test"]).ok().says("6 file(s), 11 test(s): 11 passed, 0 failed");
    facile(&app, &["db:status"]).ok().says("1  add_slug    pending\n  2  fill_views  pending\n");
    facile(&app, &["routes"]).ok().says("GET     /about").says("GET     /admin/posts").says("POST    /login");
    let _ = std::fs::remove_dir_all(app.join("data"));

    // A generator finishes its work even when nobody reads what it says.
    #[cfg(unix)]
    {
        let status = Command::new("sh")
            .current_dir(&app)
            .args(["-c", &format!("'{}' make:page legal --lang en | head -n 1", env!("CARGO_BIN_EXE_facile"))])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&status.stdout), "✓ pages/legal.ry\n");
        assert!(read(&app, "app.ry").contains("|> on_get(\"/legal\" legal.show)") && app.join("tests/legal_test.ry").is_file());
        std::fs::remove_file(app.join("pages/legal.ry")).unwrap();
        std::fs::remove_file(app.join("tests/legal_test.ry")).unwrap();
        let without = read(&app, "app.ry").replace("use pages/legal\n", "").replace("  |> on_get(\"/legal\" legal.show)\n", "");
        write(&app, &[("app.ry", &without)]);
    }
    // Never over a file that exists: nothing is written, the application stays as it was.
    let before = read(&app, "app.ry");
    make(&["make:page", "about"]).fails().says("`pages/about.ry` already exists: a generator never overwrites a file");
    make(&["make:model", "Post", "title:string"]).fails().says("`models/post.ry` already exists");
    make(&["make:api", "Task"]).fails().says("`models/task.ry` already exists");
    make(&["make:migration", "add_slug"]).fails().says("the migration `add_slug` already exists (migrations/0001_add_slug.ry)");
    make(&["make:test", "checkout"]).fails().says("`tests/checkout_test.ry` already exists");
    make(&["make:auth"]).fails().says("the application already has accounts");
    // A test that exists stops the page it would test, before anything is written.
    make(&["make:test", "contact"]).ok();
    make(&["make:page", "contact"]).fails().says("`tests/contact_test.ry` already exists");
    assert!(!app.join("pages/contact.ry").exists());
    // What cannot be a name, a field, a model.
    make(&["make:model"]).fails().says("give a name: `facile make:model Post title:string`");
    make(&["make:model", "123"]).fails().says("`123` is not a name");
    make(&["make:model", "Thing", "title"]).fails().says("`title` is not a field: write `name:kind`");
    make(&["make:model", "Thing", "title:varchar"]).fails().says("`varchar` is not a kind of field");
    make(&["make:model", "Thing", "title:string:primary"]).fails().says("`primary` is not a rule");
    make(&["make:model", "Thing", "id:int"]).fails().says("`id` is a field every model already has");
    make(&["make:model", "Thing", "a:int", "a:text"]).fails().says("the field `a` is given twice");
    make(&["make:model", "User", "name:string"]).fails().says("the table `users` is the one of the accounts");
    make(&["make:model", "Model"]).fails().says("`models`, the name of the model, is already a function of Facile");
    make(&["make:admin"]).fails().says("give the models to manage");
    make(&["make:admin", "Nothing"]).fails().says("no model `nothing` (models/nothing.ry does not exist)");
    make(&["make:page", "post"]).fails().says("app.ry already uses a file under the name `post` (`use models/post`)");
    make(&["make:nothing"]).fails().says("unknown generator `make:nothing`");
    assert!(!app.join("models/thing.ry").exists() && !app.join("pages/post.ry").exists());
    assert_eq!(read(&app, "app.ry"), before);
    facile(&dir, &["make:page", "about"]).fails().says("no app.ry here");
    // The list of the generators.
    facile(&dir, &["make"]).ok().says("facile make:model Post title:string").says("facile make:admin Post Comment");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_application_written_by_hand_gets_the_lines_or_is_told_them() {
    let dir = folder("by-hand");
    // On one line, without `use`, with its own layout: the lines are added, and nothing else changes.
    let by_hand = "# Mine.\n\nfn home(req)   =   \"Hello\"\n\napp(\"Mine\") |> on_get(\"/\" home)\n";
    write(&dir, &[("app.ry", by_hand)]);
    facile(&dir, &["make:page", "about"]).ok();
    assert_eq!(
        read(&dir, "app.ry"),
        "# Mine.\n\nuse pages/about\n\nfn home(req)   =   \"Hello\"\n\napp(\"Mine\") |> on_get(\"/\" home)\n  |> on_get(\"/about\" about.show)\n"
    );
    facile(&dir, &["make:api", "Post", "title:string"]).ok();
    facile(&dir, &["make:admin", "Post"]).ok();
    facile(&dir, &["test"]).ok().says("2 file(s), 3 test(s): 3 passed, 0 failed");
    assert!(read(&dir, "app.ry").contains("fn home(req)   =   \"Hello\"\n"), "the layout of a file that was not formatted is kept");

    // Built by a function, or chosen by a `match`: the lines follow the expression the file ends with.
    let wrapped = "fn home(req) = \"Hello\"\n\nfn build()\n  app(\"Wrapped\") |> on_get(\"/\" home)\nend\n\nbuild()\n";
    let other = folder("wrapped");
    write(&other, &[("app.ry", wrapped)]);
    facile(&other, &["make:page", "about"]).ok();
    facile(&other, &["check"]).ok().says("2 route(s)");
    let chosen = "fn home(req) = \"Hello\"\n\nmatch env(\"NOTHING\")\n  Some(_) -> app(\"A\") |> on_get(\"/\" home)\n  None -> app(\"B\") |> on_get(\"/\" home)\nend\n";
    let second = folder("chosen");
    write(&second, &[("app.ry", chosen)]);
    facile(&second, &["make:page", "contact"]).ok();
    facile(&second, &["test"]).ok().says("1 test(s): 1 passed, 0 failed");
    // An application whose end the lines do not reach: it is left as it was, and the lines are told.
    let closed = "fn home(req) = \"Hello\"\n\nfirst = app(\"A\") |> on_get(\"/\" home)\n\nif true then first else first\n";
    let third = folder("closed");
    write(&third, &[("app.ry", closed)]);
    facile(&third, &["make:page", "about"])
        .fails()
        .says("✓ pages/about.ry")
        .says("app.ry could not take their lines (it is left as it was)")
        .says("    use pages/about\n    |> on_get(\"/about\" about.show)");
    assert_eq!(read(&third, "app.ry"), closed);
    assert!(third.join("pages/about.ry").is_file());
    // An application that already has errors gets the lines, and is told to check.
    let broken = "app(\"Broken\")\n  |> on_get(\"/\" nothing)\n";
    let fourth = folder("had-errors");
    write(&fourth, &[("app.ry", broken)]);
    facile(&fourth, &["make:page", "about"]).ok().says("app.ry had errors before (see `facile check`)");
    assert_eq!(
        read(&fourth, "app.ry"),
        "use pages/about\n\napp(\"Broken\")\n  |> on_get(\"/\" nothing)\n  |> on_get(\"/about\" about.show)\n"
    );
    for d in [dir, other, second, third, fourth] {
        let _ = std::fs::remove_dir_all(d);
    }
}

// ----- facile routes, doctor, build -----------------------------------------

#[test]
fn routes_say_what_they_do() {
    let dir = folder("routes");
    write(
        &dir,
        &[(
            "app.ry",
            "notes = model(\"notes\" {title: :text})\n\napp(\"Routes\")\n  |> resource(\"/api/notes\" notes [:list :create])\n  |> on_get(\"/stats\" fn(req) = \"x\")\n  |> on_post(\"/a/rather/long/path/:id\" fn(req) = \"x\")\n  |> describe(:get \"/stats\" {summary: \"Statistics\" tags: [\"stats\"]})\n  |> health(\"/healthz\")\n  |> metrics()\n  |> api_docs(\"Notes\")\n",
        )],
    );
    let ran = facile(&dir, &["routes"]);
    ran.ok();
    assert_eq!(
        ran.out,
        "GET     /api/notes               List the notes rows\nPOST    /api/notes               Create a row of notes\nGET     /stats                   Statistics\nPOST    /a/rather/long/path/:id\nGET     /healthz                 Health check\nGET     /metrics                 Prometheus metrics\nGET     /openapi.json            The OpenAPI document\nGET     /docs                    The API documentation\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_doctor_checks_what_a_project_needs() {
    let dir = folder("doctor");
    facile(&dir, &["new", "shop", "--full"]).ok();
    let app = dir.join("shop");
    // A port nobody listens on (taken, then given back).
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let ran = facile(&app, &["doctor", "--port", &free]);
    ran.ok()
        .says("facile ")
        .says("  ✓ the application loads: shop, 8 route(s)\n")
        .says("  ✓ the database answers: nuage, local (data)\n")
        .says("  ! APP_KEY is not set: needed by sessions and accounts only\n      → in production, set it on your host")
        .says("  ✓ islands: 1 component(s) in client/, the WebAssembly runtime is inside facile")
        .says("  ✓ 1 file(s) of tests in tests/: `facile test` runs them\n")
        .says(&format!("  ✓ the port {free} is free\n"))
        .says("Ready: `facile dev` to develop")
        .does_not_say("✗");
    // A port that is taken is something to know, not a problem.
    let taken = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    facile(&app, &["doctor", "--port", &port]).ok().says(&format!("  ! the port {port} is taken"));
    facile_with(&app, &["doctor"], &[("PORT", &port)]).ok().says(&format!("  ! the port {port} is taken"));
    drop(taken);
    // A key: long enough, too short, missing in production.
    let key = "0123456789abcdef0123456789abcdef0123456789abcdef";
    facile_with(&app, &["doctor", "--port", &free], &[("APP_KEY", key)]).ok().says("  ✓ APP_KEY is set");
    facile_with(&app, &["doctor", "--port", &free], &[("APP_KEY", "short")])
        .fails()
        .says("  ✗ APP_KEY is too short")
        .says("1 problem(s) to fix.");
    facile_with(&app, &["doctor", "--port", &free], &[("FACILE_ENV", "production")]).fails().says("  ✗ APP_KEY is not set, in production");
    facile_with(&app, &["doctor", "--port", &free], &[("FACILE_ENV", "production"), ("APP_KEY", key)]).ok();
    // `.env` is read; it holds secrets.
    write(&app, &[(".env", &format!("APP_KEY={key}\n"))]);
    facile(&app, &["doctor", "--port", &free])
        .ok()
        .says("  ✓ APP_KEY is set")
        .says("  ✓ `.env` is read, and kept out of Git by .gitignore");
    write(&app, &[(".gitignore", "/data\n")]);
    facile(&app, &["doctor", "--port", &free]).ok().says("  ! `.env` is read, but .gitignore does not list it");
    std::fs::remove_file(app.join(".env")).unwrap();
    // A folder of static files that is not there is a problem: its files would be missing.
    std::fs::rename(app.join("public"), app.join("elsewhere")).unwrap();
    facile(&app, &["doctor", "--port", &free]).fails().says("/public`, served at `/static`, does not exist").says("1 problem(s) to fix.");
    std::fs::rename(app.join("elsewhere"), app.join("public")).unwrap();
    // Migrations that have not run, accounts, no tests.
    facile(&app, &["make:migration", "first"]).ok();
    facile(&app, &["make:auth"]).ok();
    std::fs::remove_dir_all(app.join("tests")).unwrap();
    facile(&app, &["doctor", "--port", &free])
        .ok()
        .says("  ! 1 migration(s) have not run yet\n      → `facile db:migrate` runs them")
        .says("  ! APP_KEY is not set: fine while you develop")
        .says("  ! no tests in tests/\n      → `facile make:test home` writes a first one");
    // The folder of Nuage DB belongs to the server that runs on it: something to know, not a problem.
    {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut server = Command::new(env!("CARGO_BIN_EXE_facile"))
            .current_dir(&app)
            .args(["serve", ".", "--port", &port.to_string(), "--workers", "1"])
            .env_remove("DATABASE_URL")
            .env_remove("NUAGE_URL")
            .env("APP_KEY", key)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(start.elapsed() < std::time::Duration::from_secs(20), "the server did not start");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let ran = facile(&app, &["doctor", "--port", &free]);
        let _ = server.kill();
        let _ = server.wait();
        ran.ok().says("  ! the database (nuage, local (data)) is held by a server that runs: it was not asked\n      → stop `facile dev` to check it too");
    }
    // What production refuses stops the application from loading there, and only there.
    let fast = read(&app, "app.ry").replace("auth.accounts()", "auth.accounts({hasher: :fast_for_tests})");
    write(&app, &[("app.ry", &fast)]);
    facile(&app, &["doctor", "--port", &free]).ok();
    facile_with(&app, &["doctor", "--port", &free], &[("FACILE_ENV", "production"), ("APP_KEY", key)])
        .fails()
        .says("  ✗ the application does not load")
        .says("it is refused in production");
    // A database that does not answer, an application that does not load: problems.
    facile_with(&app, &["doctor", "--port", &free], &[("DATABASE_URL", "postgres://nobody:nothing@127.0.0.1:1/none")])
        .fails()
        .says("  ✗ the database does not answer (postgres)")
        .does_not_say("nothing@");
    write(&app, &[("app.ry", "app(\"Broken\") |> on_get(\"/\" nothing)\n")]);
    facile(&app, &["doctor", "--port", &free]).fails().says("  ✗ the application does not load").says("`facile check` shows where and why");
    // Outside a project: nothing to check, nothing wrong.
    facile(&dir, &["doctor"]).ok().says("no application here (no app.ry)");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A new certificate for `localhost`, in `<name>.pem` and `<name>-key.pem`.
#[cfg(feature = "tls")]
fn certificate(dir: &Path, name: &str) {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    std::fs::write(dir.join(format!("{name}.pem")), made.cert.pem()).unwrap();
    std::fs::write(dir.join(format!("{name}-key.pem")), made.signing_key.serialize_pem()).unwrap();
}

#[test]
#[cfg(feature = "tls")]
fn the_doctor_reads_the_certificate_as_the_server_does() {
    let dir = folder("doctor-tls");
    certificate(&dir, "good");
    certificate(&dir, "other");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let doctor = |env: &[(&str, &str)]| facile_with(&dir, &["doctor", "--port", &free], env);
    let shown = |name: &str| dir.join(name).display().to_string();
    // Without a certificate, HTTPS is not spoken of.
    write(&dir, &[("app.ry", "app(\"Plain\") |> on_get(\"/\" fn(req) = \"x\")\n")]);
    doctor(&[]).ok().does_not_say("HTTPS");

    // In the settings: paths from the application's folder, as the server reads them.
    let app = |tls: &str| format!("app(\"Secure\") |> on_get(\"/\" fn(req) = \"x\") |> settings({{tls: {{{tls}}}}})\n");
    write(&dir, &[("app.ry", &app("cert: \"good.pem\" key: \"good-key.pem\""))]);
    doctor(&[])
        .ok()
        .says(&format!(
            "  ✓ HTTPS: the certificate `{}` and its private key `{}` go together (HTTP/1.1, HTTP/2)\n",
            shown("good.pem"),
            shown("good-key.pem")
        ))
        .says(&format!("  ✓ the port {free} is free\n"));
    write(&dir, &[("app.ry", &app("cert: \"good.pem\" key: \"good-key.pem\" http2: false"))]);
    doctor(&[]).ok().says("go together (HTTP/1.1)\n");
    // The key of another certificate, the two files swapped, a file that is not there: what the server would say.
    write(&dir, &[("app.ry", &app("cert: \"good.pem\" key: \"other-key.pem\""))]);
    doctor(&[])
        .fails()
        .says(&format!("  ✗ HTTPS: the private key `{}` is not the key of the certificate `{}`", shown("other-key.pem"), shown("good.pem")))
        .says("      → the server would stop before it listens: check `settings(app {tls: {cert key}})` in the application\n")
        .says("1 problem(s) to fix.");
    write(&dir, &[("app.ry", &app("cert: \"good-key.pem\" key: \"good.pem\""))]);
    doctor(&[]).fails().says("  ✗ HTTPS: `").says("good-key.pem` holds no certificate").says("BEGIN CERTIFICATE");
    write(&dir, &[("app.ry", &app("cert: \"nowhere.pem\" key: \"good-key.pem\""))]);
    doctor(&[]).fails().says(&format!("  ✗ HTTPS: the certificate `{}` cannot be read", shown("nowhere.pem")));
    // The same server that `facile serve` would be: it stops with the same words.
    let served = facile_with(&dir, &["serve", ".", "--port", &free], &[]);
    served.fails().says(&format!("the certificate `{}` cannot be read", shown("nowhere.pem")));
    // In French too.
    let mut french = Command::new(env!("CARGO_BIN_EXE_facile"));
    french.current_dir(&dir).args(["doctor", "--port", &free, "--lang", "fr"]).env_remove("TLS_CERT").env_remove("TLS_KEY");
    let said = String::from_utf8_lossy(&french.output().unwrap().stdout).into_owned();
    assert!(said.contains("  ✗ HTTPS : le certificat `") && said.contains("est illisible"), "{said}");
    assert!(said.contains("le serveur s'arrêterait avant d'écouter"), "{said}");

    // `TLS_CERT` and `TLS_KEY` win over the settings, from the environment or from `.env`.
    doctor(&[("TLS_CERT", "good.pem"), ("TLS_KEY", "good-key.pem")]).ok().says("  ✓ HTTPS: the certificate `").says("go together");
    doctor(&[("TLS_CERT", "good.pem"), ("TLS_KEY", "other-key.pem")])
        .fails()
        .says("is not the key of the certificate")
        .says("      → the server would stop before it listens: check TLS_CERT and TLS_KEY (the environment, then the `.env` file)\n");
    doctor(&[("TLS_CERT", "good.pem")]).fails().says("  ✗ HTTPS: `TLS_CERT` is set without `TLS_KEY`");
    write(
        &dir,
        &[("app.ry", "app(\"Plain\") |> on_get(\"/\" fn(req) = \"x\")\n"), (".env", "TLS_CERT=other.pem\nTLS_KEY=other-key.pem\n")],
    );
    doctor(&[]).ok().says(&format!("  ✓ HTTPS: the certificate `{}`", shown("other.pem")));
    write(&dir, &[(".env", "TLS_CERT=other.pem\nTLS_KEY=good-key.pem\n")]);
    doctor(&[]).fails().says("is not the key of the certificate").says("check TLS_CERT and TLS_KEY");
    std::fs::remove_file(dir.join(".env")).unwrap();

    // The plain port that redirects, and the folder of the certificate tool.
    let plain = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let taken = plain.local_addr().unwrap().port();
    write(&dir, &[("app.ry", &app(&format!("cert: \"good.pem\" key: \"good-key.pem\" redirect: {taken} challenges: \"acme\"")))]);
    doctor(&[])
        .ok()
        .says(&format!("  ! the port {taken}, which sends plain HTTP to HTTPS (port {free}), is taken"))
        .says(&format!("  ! the folder `{}` of `challenges` does not exist", shown("acme")))
        .says("certbot certonly --webroot -w ");
    drop(plain);
    std::fs::create_dir_all(dir.join("acme")).unwrap();
    doctor(&[])
        .ok()
        .says(&format!("  ✓ the port {taken}, which sends plain HTTP to HTTPS (port {free}), is free\n"))
        .does_not_say("challenges");

    // HTTP/3 is only in a `facile` built with it.
    write(&dir, &[("app.ry", &app("cert: \"good.pem\" key: \"good-key.pem\" http3: true"))]);
    let ran = doctor(&[]);
    if cfg!(feature = "http3") {
        ran.ok().says("go together (HTTP/1.1, HTTP/2, HTTP/3)\n");
    } else {
        ran.fails()
            .says("go together (HTTP/1.1, HTTP/2)\n")
            .says("  ✗ HTTP/3: this `facile` was built without HTTP/3: build it with `--features http3`")
            .says("`rythme install facile` gives the ready-made program, which has it");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn there_is_nothing_to_build() {
    let dir = folder("build");
    facile(&dir, &["build"]).fails().says("there is nothing to build").says("`facile check`").says("`facile test`");
    facile(&dir, &["help", "all"])
        .ok()
        .says("facile test [APP]")
        .says("facile doctor [APP]")
        .says("facile make:model")
        .does_not_say("facile build");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn help_lists_every_command() {
    let dir = folder("help");
    // First the few commands of a first application, one line each.
    for short in [facile(&dir, &["help"]).ok().out.clone(), facile(&dir, &["--help"]).ok().out.clone(), facile(&dir, &[]).ok().out.clone()]
    {
        for command in
            ["facile new NAME", "facile dev", "facile test", "facile check", "facile add page", "facile deploy heroku", "facile help all"]
        {
            assert!(short.contains(command), "`facile help` does not list `{command}`:\n{short}");
        }
        assert!(short.lines().count() <= 12 && !short.contains("db:migrate"), "`facile help` is short:\n{short}");
    }
    facile(&dir, &["nothing"]).fails().says("unknown command `nothing`").says("facile help all");
    facile(&dir, &["help", "make"]).ok().says("facile make:island counter");
    facile(&dir, &["help", "deploy"]).ok().says("facile deploy github");
    let help = facile(&dir, &["help", "all"]).ok().out.clone();
    for command in [
        "facile new",
        "--full",
        "facile add",
        "make:island",
        "facile deploy docker|heroku|github",
        "facile dev",
        "facile serve",
        "facile check",
        "facile test",
        "facile routes",
        "facile doctor",
        "make:model",
        "facile db:migrate",
        "facile nuage create",
        "facile reference",
        "facile version",
    ] {
        assert!(help.contains(command), "`facile help` does not list `{command}`:\n{help}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
