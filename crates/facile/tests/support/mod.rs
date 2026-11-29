//! What the tests of applications share: loading an application on a thread
//! like a worker's, and sending it requests without the network.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Once;

#[cfg(feature = "tls")]
pub mod secure;
pub mod sockets;

use facile::runtime::{self, Global, Runtime};
use facile::testing::{parse_response, request};

pub fn apps() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps")
}

static GLOBAL: Once = Once::new();

fn set_global(production: bool) {
    GLOBAL.call_once(|| {
        runtime::set_global(Global { root: apps(), entry: apps().join("operations/app.ry"), production, lang: "en".into() });
    });
}

fn global() {
    set_global(false);
}

/// Makes this test program run its applications as in production: called
/// first by each of its tests (the first call decides for the program).
pub fn in_production() {
    set_global(true);
    assert!(runtime::production(), "another test of this program started first, in development");
}

/// Runs `f` on a thread with a worker's stack.
pub fn on_worker(f: impl FnOnce() + Send + 'static) {
    global();
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            f()
        })
        .unwrap()
        .join()
        .unwrap();
}

fn write(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, content) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    dir
}

/// Writes `files` in a new folder, loads its `app.ry`, and runs `f` with it.
pub fn with_app(name: &str, files: &[(&str, &str)], f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let dir = write(name, files);
    let entry = dir.join("app.ry");
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.start(true).expect("it starts");
        f(&mut rt);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Like `with_app`, with the application as the engine runs it.
pub fn with_service(name: &str, files: &[(&str, &str)], f: impl FnOnce(&mut dyn facile::server::Service) + Send + 'static) {
    let dir = write(name, files);
    let entry = dir.join("app.ry");
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.start(true).expect("it starts");
        f(rt.into_service().as_mut());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Loads `tests/apps/<folder>/app.ry` on `database` (in memory without one), and runs `f` with it.
pub fn with_folder(folder: &str, database: Option<String>, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let entry = apps().join(folder).join("app.ry");
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.settings.database = Some(database.unwrap_or_else(|| "memory://".into()));
        rt.start(true).expect("it starts");
        f(&mut rt);
    });
}

/// What an application that must not load says.
pub fn load_error(name: &str, files: &[(&str, &str)]) -> String {
    let dir = write(name, files);
    let entry = dir.join("app.ry");
    let (send, receive) = std::sync::mpsc::channel();
    on_worker(move || {
        facile::rythme::io::capture();
        let loaded = Runtime::load(&entry, false);
        let shown = facile::rythme::io::take_captured();
        let _ = send.send(match loaded {
            Ok(_) => String::from("it loads"),
            Err(e) => format!("{}\n{shown}", e.0),
        });
    });
    let _ = std::fs::remove_dir_all(&dir);
    receive.recv().unwrap()
}

/// What loading the application of `files` showed, whether it loaded or not.
pub fn load_said(name: &str, files: &[(&str, &str)]) -> String {
    let dir = write(name, files);
    let entry = dir.join("app.ry");
    let (send, receive) = std::sync::mpsc::channel();
    on_worker(move || {
        facile::rythme::io::capture();
        let _ = Runtime::load(&entry, false);
        let _ = send.send(facile::rythme::io::take_captured());
    });
    let _ = std::fs::remove_dir_all(&dir);
    receive.recv().unwrap()
}

pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Every header of this name.
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.headers.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect()
    }
}

pub fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let (status, headers, body) = parse_response(&rt.respond(&request(method, target, headers, body)));
    Answer { status, headers, body }
}

pub fn get(rt: &mut Runtime, target: &str) -> Answer {
    send(rt, "GET", target, &[], "")
}

/// A request that comes from an address (`127.0.0.1`: this machine).
pub fn from(rt: &mut Runtime, address: &str, target: &str, headers: &[(&str, &str)]) -> Answer {
    let mut req = request("GET", target, headers, "");
    req.peer = Some(address.parse().unwrap());
    let (status, headers, body) = parse_response(&rt.respond(&req));
    Answer { status, headers, body }
}
