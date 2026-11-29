//! What the tests of one application share while `facile test` runs them:
//! the application of the project, loaded as the server loads it, the
//! application a test made itself, and the cookies kept between requests.
//!
//! Each test starts from nothing: an empty database in memory, no cookie, no
//! request counted by a rate limit, and the application of the project
//! started on it (its migrations, its tables, `on_start`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use facile_core::util::{field, name_of, tr};
use rythme::interp::Interp;
use rythme::value::Value;

use crate::http::Request;
use crate::runtime::Runtime;

/// The database of every test: in memory, whatever the project uses.
const MEMORY: &str = "memory://";

pub(crate) struct Session {
    /// The `app.ry` of the project.
    entry: PathBuf,
    /// The database each test starts on, empty: `memory://`, or SQLite in memory.
    database: String,
    /// The application of the project, in its own interpreter.
    project: Option<Runtime>,
    /// The application a test gave to `client`, and its runtime: its
    /// functions live in the interpreter of the test.
    given: Option<(Value, Runtime)>,
    /// The thread's settings (accounts, sessions, admin panel, pages) are
    /// those of `given`, or were: the project must be loaded again.
    project_stale: bool,
    /// The applications given that started during this test: asked again
    /// after another one, they are loaded again but not started a second
    /// time (their migrations and `on_start` ran).
    started: Vec<Value>,
    /// The cookies the responses set, sent back with the next requests.
    pub jar: Vec<(String, String)>,
    /// A test is running: `client` only sends requests then, not while a
    /// file of tests is read (it would see what the test before left).
    pub running: bool,
    /// `facile test --nuage`: each test on a branch of its own of the server.
    branches: bool,
    /// The branch of the test that runs, and how many were made.
    branch: Option<String>,
    made: usize,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Runs `f` with the session of the tests of this thread; `None` when no
/// test runs (the functions of `client` are for `facile test`), or when a
/// request of a test is being answered (a handler cannot send requests).
pub(crate) fn with_session<T>(f: impl FnOnce(&mut Session) -> T) -> Option<T> {
    let mut session = SESSION.with(|s| s.borrow_mut().take())?;
    let out = f(&mut session);
    SESSION.with(|s| *s.borrow_mut() = Some(session));
    Some(out)
}

pub(crate) fn open(session: Session) {
    SESSION.with(|s| *s.borrow_mut() = Some(session));
}

pub(crate) fn close() {
    SESSION.with(|s| *s.borrow_mut() = None);
}

/// Forgets what the tests share through the process: the tables in memory
/// and their key-value store, the requests counted by rate limits, the
/// addresses banned, the failed logins, the answers kept by `mw.idempotency`.
fn forget_everything() {
    crate::orm::memory::forget();
    crate::natives::forget();
    crate::secure::throttle::forget();
    crate::idempotency::forget();
}

impl Session {
    pub fn new(entry: &Path, sqlite: bool) -> Session {
        let database = if sqlite { format!("sqlite://{}", super::SQLITE_IN_MEMORY) } else { MEMORY.to_string() };
        Session {
            entry: entry.to_path_buf(),
            database,
            project: None,
            given: None,
            project_stale: false,
            started: Vec::new(),
            jar: Vec::new(),
            running: false,
            branches: false,
            branch: None,
            made: 0,
        }
    }

    /// `facile test --nuage`: the tests run on the Nuage DB server the
    /// project names, each on a branch of its own.
    pub fn on_branches(&mut self) -> Result<(), String> {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        match var("NUAGE_URL").filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            Some(url) => {
                self.database = url;
                self.branches = true;
                Ok(())
            }
            None => Err(tr(
                "`facile test --nuage` runs each test on a branch of a Nuage DB server: give its address in NUAGE_URL (https://...) and the token of the application in NUAGE_TOKEN",
                "`facile test --nuage` lance chaque test sur une branche d'un serveur Nuage DB : donnez son adresse dans NUAGE_URL (https://...) et le jeton de l'application dans NUAGE_TOKEN",
            )),
        }
    }

    /// Deletes the branch of the test that ended, from the main database.
    pub fn leave_branch(&mut self) {
        crate::orm::nuage::use_branch(None);
        let Some(name) = self.branch.take() else { return };
        let deleted = crate::orm::open_other(&self.database, None, None)
            .and_then(|main| crate::orm::on_other(&main, || crate::orm::branch(&name, true)))
            .and_then(|done| done);
        if let Err(e) = deleted {
            eprintln!(
                "{}",
                tr(
                    &format!("facile: the branch `{name}` of the test could not be deleted: {e}"),
                    &format!("facile : la branche `{name}` du test n'a pas pu être supprimée : {e}"),
                )
            );
        }
    }

    /// A new branch for the test that starts: what the main database holds now.
    fn enter_branch(&mut self) {
        self.leave_branch();
        self.made += 1;
        let name = format!("facile-test-{}-{}", std::process::id(), self.made);
        crate::orm::nuage::use_branch(Some(name.clone()));
        self.branch = Some(name);
    }

    /// Loads the application of the project; `quiet` keeps the checker's
    /// messages (they were shown the first time).
    fn load_project(&mut self, quiet: bool) -> Result<(), String> {
        self.given = None;
        let mut rt = Runtime::load(&self.entry, quiet).map_err(|e| e.0)?;
        rt.force_database(&self.database);
        self.project = Some(rt);
        self.project_stale = false;
        Ok(())
    }

    /// Starts a test: everything is forgotten, and the application of the
    /// project is started on an empty database.
    pub fn begin_test(&mut self, quiet: bool) -> Result<(), String> {
        self.jar.clear();
        self.given = None;
        self.started.clear();
        forget_everything();
        if self.project.is_none() || self.project_stale {
            self.load_project(quiet)?;
        }
        if self.branches {
            self.enter_branch();
        }
        // One database for the test: every application it asks starts on it.
        crate::orm::open(&self.database)?;
        let rt = self.project.as_mut().expect("the project");
        rt.forget();
        rt.start_opened(true)
    }

    /// Makes the application of the project the one that answers.
    fn use_project(&mut self) -> Result<&mut Runtime, String> {
        if self.project.is_none() || self.project_stale {
            // The database keeps what the test wrote, and the application
            // started on it when the test began: as a worker, it only opens it.
            self.load_project(true)?;
            self.project.as_mut().expect("the project").start_opened(false)?;
        }
        Ok(self.project.as_mut().expect("the project"))
    }

    /// Makes `app`, an application built by the test, the one that answers:
    /// started on the database of the test, which keeps its rows.
    fn use_given(&mut self, it: &mut Interp, app: &Value) -> Result<&mut Runtime, String> {
        let same = match (&self.given, app) {
            (Some((Value::Record(a), _)), Value::Record(b)) => std::rc::Rc::ptr_eq(a, b),
            _ => false,
        };
        if !same {
            let migrations = match field(app, "migrations") {
                Some(Value::List(l)) => l.iter().cloned().collect(),
                _ => Vec::new(),
            };
            if migrations.iter().any(|m| field(m, "facile").and_then(name_of).as_deref() == Some("migrations_folder")) {
                return Err(tr(
                    "an application built in a test lists its migrations (`migrations(app [migration(1 \"name\" ...)])`): those of a folder run with the application of the project, which `client.get(\"/\")` asks",
                    "une application construite dans un test liste ses migrations (`migrations(app [migration(1 \"nom\" ...)])`) : celles d'un dossier passent avec l'application du projet, que `client.get(\"/\")` interroge",
                ));
            }
            // The settings of the thread become those of this application.
            self.project_stale = true;
            self.given = None;
            let mut rt = Runtime::of_value(app, &self.entry, migrations).map_err(|e| e.0)?;
            rt.force_database(&self.database);
            let again = self.started.iter().any(|a| matches!((a, app), (Value::Record(a), Value::Record(b)) if std::rc::Rc::ptr_eq(a, b)));
            rt.with_interp(it, |rt| rt.start_opened(!again))?;
            if !again {
                self.started.push(app.clone());
            }
            self.given = Some((app.clone(), rt));
        }
        Ok(&mut self.given.as_mut().expect("the application").1)
    }

    /// Makes the application of a call the one that answers: the one given,
    /// or the project's.
    pub fn select(&mut self, it: &mut Interp, app: Option<&Value>) -> Result<(), String> {
        match app {
            Some(app) => self.use_given(it, app).map(|_| ()),
            None => self.use_project().map(|_| ()),
        }
    }

    /// Sends a request to the application given, or to the project's.
    pub fn send(&mut self, it: &mut Interp, app: Option<&Value>, req: &Request) -> Result<Vec<u8>, String> {
        let out = match app {
            Some(app) => {
                let rt = self.use_given(it, app)?;
                let out = rt.with_interp(it, |rt| rt.respond(req));
                rt.forget_log();
                out
            }
            None => {
                let rt = self.use_project()?;
                let out = rt.respond(req);
                rt.forget_log();
                out
            }
        };
        Ok(out)
    }
}
