//! `facile test`: runs the tests written in Rythme (`test "name" ... end`)
//! of a project against its application, in memory.
//!
//! The tests are Rythme's own (`assert`, `assert_eq`, `check_all`...), run
//! with Rythme's test runner; Facile adds the application under them: before
//! each test it is started on an empty database in memory, and the functions
//! of `client` send it requests without a port (see [`crate::host::client`]).

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Instant;

use facile_core::util::tr;
use rythme::driver::Driver;
use rythme::interp::{Mode, TestCase};
use rythme::io::out_line;
use rythme::testing as rythme_tests;

use super::session::{self, Session};

/// How to run the tests.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Only the tests whose name contains one of these texts (ignoring
    /// case); all the tests when empty.
    pub filters: Vec<String>,
    /// Each test starts on an empty SQLite database in memory, not on
    /// Facile's own database in memory: for the applications that write SQL
    /// by hand (`db.sql`, migrations in SQL).
    pub sqlite: bool,
    /// Each test starts on a branch of its own of the Nuage DB server the
    /// project names (`NUAGE_URL`, `NUAGE_TOKEN`): a copy of its data, made
    /// in an instant and deleted after the test.
    pub nuage: bool,
}

/// What the tests did.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// The files that have tests.
    pub files: usize,
    /// The tests that ran.
    pub tests: usize,
    pub failed: usize,
    /// The files whose tests could not run: they have errors.
    pub broken: usize,
    /// The tests left out by the filter.
    pub left_out: usize,
    /// The names of the tests that failed, with where they are written.
    pub failures: Vec<String>,
}

impl Summary {
    /// Every test ran and passed, no file had errors, and a filter found something.
    pub fn ok(&self, options: &Options) -> bool {
        let nothing = self.tests == 0 && self.left_out > 0 && !options.filters.is_empty();
        self.failed == 0 && self.broken == 0 && !nothing
    }
}

fn colors() -> (&'static str, &'static str, &'static str) {
    if std::io::stdout().is_terminal() && rythme::diagnostic::terminal_supports_color() {
        ("\x1b[32m", "\x1b[31m", "\x1b[0m")
    } else {
        ("", "", "")
    }
}

/// A path as the report shows it: from the folder of the application.
fn shown(root: &Path, file: &Path) -> String {
    file.strip_prefix(root).unwrap_or(file).display().to_string()
}

/// Runs the tests of `paths` (files, and folders with their subfolders)
/// against the application `entry`. To call on a thread with a worker's
/// stack, once the global settings of the process are set. Prints a line
/// per test, the report of each failure, then a summary. `Err` when the
/// application itself does not load or start: no test ran.
pub fn run(entry: &Path, paths: &[PathBuf], options: &Options) -> Result<Summary, String> {
    let started = Instant::now();
    let root = entry.parent().map(Path::to_path_buf).unwrap_or_default();
    super::set_active(true);
    let mut first = Session::new(entry, options.sqlite);
    if options.nuage {
        if let Err(e) = first.on_branches() {
            super::set_active(false);
            return Err(e);
        }
    }
    // Loaded and started once before any test: its problems are shown once,
    // and what a test file computes when it is read has a database.
    let begun = first.begin_test(false).map_err(|e| {
        // The database of the tests does not read SQL: SQLite in memory does.
        let hint = if !options.sqlite && e.contains("`db.sql`") {
            tr(
                "\n  → `facile test --sqlite` runs each test on an empty SQLite database in memory",
                "\n  → `facile test --sqlite` lance chaque test sur une base SQLite vide en mémoire",
            )
        } else {
            String::new()
        };
        tr(
            &format!("the application does not start, so no test ran: {e}{hint}"),
            &format!("l'application ne démarre pas, aucun test n'a donc tourné : {e}{hint}"),
        )
    });
    if let Err(e) = begun {
        first.leave_branch();
        super::set_active(false);
        return Err(e);
    }
    session::open(first);
    let out = run_files(&root, paths, options, started);
    // The branch of the last test goes too.
    session::with_session(|s| s.leave_branch());
    session::close();
    super::set_active(false);
    out
}

fn run_files(root: &Path, paths: &[PathBuf], options: &Options, started: Instant) -> Result<Summary, String> {
    let files = rythme_tests::test_files(paths).map_err(|d| d.message.clone())?;
    let mut summary = Summary::default();
    if files.is_empty() {
        out_line(&tr(
            "No tests yet. Write one in tests/home_test.ry (or `facile make:test home`):\n  test \"the home page answers\" = assert_eq(client.get(\"/\").status 200)",
            "Pas encore de tests. Écrivez-en un dans tests/accueil_test.ry (ou `facile make:test accueil`) :\n  test \"la page d'accueil répond\" = assert_eq(client.get(\"/\").status 200)",
        ));
        return Ok(summary);
    }
    let (green, red, reset) = colors();
    let selects = rythme_tests::Options { filters: options.filters.clone(), ..Default::default() };
    for file in &files {
        let name = shown(root, file);
        summary.files += 1;
        let mut driver = Driver::new();
        crate::host::install(&mut driver.interp);
        crate::host::client::install(&mut driver.interp);
        let loaded = driver.load_file(file).filter(|module| driver.execute(module, Mode::Test).is_ok());
        if loaded.is_none() {
            summary.broken += 1;
            out_line(&tr(
                &format!("{red}✗{reset} {name}: the file has errors, so its tests could not run"),
                &format!("{red}✗{reset} {name} : le fichier a des erreurs, ses tests n'ont pas pu être lancés"),
            ));
            continue;
        }
        let all = std::mem::take(&mut driver.interp.tests);
        let total = all.len();
        let tests: Vec<TestCase> = all.into_iter().filter(|t| selects.selects(&t.name)).collect();
        summary.left_out += total - tests.len();
        if tests.is_empty() {
            continue;
        }
        out_line(&name);
        for test in &tests {
            let begun = session::with_session(|s| s.begin_test(true).map(|()| s.running = true)).unwrap_or(Ok(()));
            if let Err(e) = begun {
                return Err(tr(
                    &format!("the application no longer starts before the test `{}`: {e}", test.name),
                    &format!("l'application ne démarre plus avant le test `{}` : {e}", test.name),
                ));
            }
            let result = rythme_tests::run_test(&mut driver, test);
            session::with_session(|s| s.running = false);
            let time = if result.seconds >= 0.5 { format!(" ({})", rythme_tests::duration(result.seconds)) } else { String::new() };
            summary.tests += 1;
            match &result.failure {
                None => out_line(&format!("  {green}✓{reset} {}{time}", test.name)),
                Some(d) => {
                    summary.failed += 1;
                    out_line(&format!("  {red}✗{reset} {}{time}", test.name));
                    driver.report(d);
                    summary.failures.push(format!("{} ({})", test.name, rythme::source::location(result.span)));
                }
            }
        }
    }
    if summary.tests == 0 && summary.left_out > 0 {
        let filters: Vec<String> = options.filters.iter().map(|f| format!("`{f}`")).collect();
        out_line(&tr(
            &format!("No test name contains {}.", filters.join(" or ")),
            &format!("Aucun nom de test ne contient {}.", filters.join(" ou ")),
        ));
    }
    if summary.failed > 1 || (summary.failed > 0 && summary.files > 1) {
        out_line(&format!("{red}{}{reset}", tr("Failed tests:", "Tests échoués :")));
        for f in &summary.failures {
            out_line(&format!("  {red}✗{reset} {f}"));
        }
    }
    let (total, failed, passed) = (summary.tests, summary.failed, summary.tests - summary.failed);
    let mut line = tr(
        &format!("{} file(s), {total} test(s): {passed} passed, {failed} failed", summary.files),
        &format!("{} fichier(s), {total} test(s) : {passed} réussi(s), {failed} échoué(s)", summary.files),
    );
    if summary.left_out > 0 {
        line.push_str(&tr(
            &format!(", {} left out by the filter", summary.left_out),
            &format!(", {} écarté(s) par le filtre", summary.left_out),
        ));
    }
    if summary.broken > 0 {
        line.push_str(&tr(
            &format!(", {} file(s) with errors", summary.broken),
            &format!(", {} fichier(s) avec des erreurs", summary.broken),
        ));
    }
    line.push_str(&format!(" ({})", rythme_tests::duration(started.elapsed().as_secs_f64())));
    let color = if summary.ok(options) { green } else { red };
    out_line(&format!("{color}{line}{reset}"));
    Ok(summary)
}
