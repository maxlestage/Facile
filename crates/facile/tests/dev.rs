//! `facile dev`: the server starts again when a file of the application
//! changes, and the pages opened in a browser reload by themselves.
//! (In a test program of its own: a server that `facile dev` started is so
//! for the whole process.)

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use facile::runtime;
use support::{get, with_app};

const APP: &str = "fn home(req) = page({title: \"Home\"} h1(\"Hello\"))\n\napp(\"Dev\")\n  |> on_get(\"/\" home)\n  |> on_get(\"/text\" fn(req) = \"plain\")\n  |> middleware(mw.logger())\n  |> middleware(mw.shield())\n";

#[test]
fn pages_reload_by_themselves_under_facile_dev_only() {
    // As `facile serve` and the tests run it: nothing is added to the pages.
    with_app("dev-off", &[("app.ry", APP)], |rt| {
        assert!(!get(rt, "/").body.contains("live.js"));
        assert_eq!(get(rt, "/_facile/live").status, 404);
    });
    runtime::set_live_reload();
    let name = runtime::live_reload().expect("the name of this server").to_string();
    with_app("dev-on", &[("app.ry", APP)], move |rt| {
        let page = get(rt, "/");
        assert!(page.body.contains("<script src=\"/_facile/live.js\" defer></script>\n</body>"), "{}", page.body);
        // The policy of the shield lets the script of the site itself run, and ask the site.
        let policy = page.header("content-security-policy").unwrap();
        assert!(policy.contains("script-src 'self'") && policy.contains("connect-src 'self'"), "{policy}");
        // The page is still kept by the cache of pure responses: the script is the same for every request.
        assert_eq!(get(rt, "/").body, page.body);
        let script = get(rt, "/_facile/live.js");
        assert_eq!(script.status, 200);
        assert!(script.header("content-type").unwrap().starts_with("text/javascript"), "{:?}", script.headers);
        assert!(script.body.contains("fetch(\"/_facile/live\"") && script.body.contains("location.reload()"));
        // The name of the server: the same until it starts again, never kept by a browser.
        let live = get(rt, runtime::LIVE_PATH);
        assert_eq!((live.status, live.body.as_str()), (200, name.as_str()));
        assert_eq!(live.header("cache-control"), Some("no-store"));
        assert_eq!(get(rt, runtime::LIVE_PATH).body, name);
        // What the pages ask every second is not a line of the request log.
        rt.take_log();
        get(rt, "/text");
        get(rt, runtime::LIVE_PATH);
        let log = rt.take_log();
        assert!(log.contains("GET /text 200") && !log.contains("/_facile/live"), "{log}");
        // Other responses are as before.
        assert!(!get(rt, "/text").body.contains("live.js"));
    });
}

/// `GET path` on a local port: the body, or `None` while nothing answers.
fn fetch(port: u16, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_millis(300)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/1.1 200").then(|| body.to_string())
}

/// Waits for `f` to give a value, 20 seconds at most.
fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Stops `facile dev` and the server it started, when the test ends.
struct Dev {
    child: std::process::Child,
    dir: PathBuf,
}

impl Drop for Dev {
    fn drop(&mut self) {
        // The whole group: `facile dev` and the server it started.
        let _ = Command::new("kill").args(["-9", "--", &format!("-{}", self.child.id())]).status();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write(dir: &Path, path: &str, content: &str) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, content).unwrap();
}

#[cfg(unix)]
#[test]
fn facile_dev_starts_the_server_again_when_a_file_changes() {
    use std::os::unix::process::CommandExt;
    let dir = std::env::temp_dir().join(format!("facile-dev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(&dir, "app.ry", "guide = unwrap_or(read(\"guide.md\") \"\")\n\nfn home(req) = page({title: \"Home\"} [h1(\"One\") markdown(guide)])\n\napp(\"Dev\")\n  |> on_get(\"/\" home)\n  |> assets(\"/static\" \"public\")\n");
    write(&dir, "guide.md", "first guide\n");
    write(&dir, "public/style.css", "body { color: black; }\n");
    write(&dir, "data/nuage.db", "a database\n");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_facile"))
        .args(["dev", dir.to_str().unwrap(), "--port", &port.to_string(), "--workers", "1", "--lang", "en"])
        .env_remove("PORT")
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("facile dev starts");
    let dev = Dev { child, dir: dir.clone() };
    let live = || fetch(port, "/_facile/live");
    let first = wait("the server", live);
    assert!(fetch(port, "/").unwrap().contains("<script src=\"/_facile/live.js\" defer></script>"));
    // Each of these starts the server again: a page that asks sees another name.
    let mut name = first;
    let changes: [(&str, &str, &str); 5] = [
        ("app.ry", "guide = unwrap_or(read(\"guide.md\") \"\")\n\nfn home(req) = page({title: \"Home\"} [h1(\"Two\") markdown(guide)])\n\napp(\"Dev\")\n  |> on_get(\"/\" home)\n  |> assets(\"/static\" \"public\")\n", "<h1>Two</h1>"),
        ("guide.md", "second guide\n", "second guide"),
        ("public/style.css", "body { color: red; }\n", "<h1>Two</h1>"),
        ("public/img/new.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n", "<h1>Two</h1>"),
        (".env", "SITE_NAME=dev\n", "<h1>Two</h1>"),
    ];
    for (file, content, shown) in changes {
        // File times are read to the second on some disks: let the clock move.
        std::thread::sleep(Duration::from_millis(1100));
        write(&dir, file, content);
        name = wait(&format!("the server to start again after {file} changed"), || live().filter(|n| *n != name));
        assert!(fetch(port, "/").unwrap().contains(shown), "after {file} changed");
    }
    // What the application writes while it runs (its database, its own files) starts nothing again.
    std::thread::sleep(Duration::from_millis(1100));
    write(&dir, "data/nuage.db", "changed\n");
    write(&dir, "data/wal/000001", "a log\n");
    write(&dir, "app.db", "another database\n");
    write(&dir, "uploads/report.txt", "written by a handler\n");
    write(&dir, ".cache/page.md", "hidden\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(live().as_deref(), Some(name.as_str()));
    drop(dev);
}

/// The templates of `templates/` are compiled when the server starts:
/// `facile dev` starts it again when one changes, or when one is added.
#[cfg(all(unix, feature = "templates"))]
#[test]
fn facile_dev_reloads_the_templates_when_they_change() {
    use std::os::unix::process::CommandExt;
    let dir = std::env::temp_dir().join(format!("facile-dev-templates-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(&dir, "app.ry", "app(\"Dev\") |> on_get(\"/\" fn(req) = template(\"home.html\" {n: 1}))\n");
    write(&dir, "templates/home.html", "<p>first {{ n }}</p>\n");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_facile"))
        .args(["dev", dir.to_str().unwrap(), "--port", &port.to_string(), "--workers", "1", "--lang", "en"])
        .env_remove("PORT")
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("facile dev starts");
    let dev = Dev { child, dir: dir.clone() };
    wait("the first template", || fetch(port, "/").filter(|b| b.contains("<p>first 1</p>")));
    std::thread::sleep(Duration::from_millis(1100));
    write(&dir, "templates/home.html", "{% include \"parts/hello.html\" %}\n");
    write(&dir, "templates/parts/hello.html", "<p>second {{ n }}</p>\n");
    wait("the server to start again with the new templates", || fetch(port, "/").filter(|b| b.contains("<p>second 1</p>")));
    drop(dev);
}

/// `facile dev` stopped by a signal (`kill`, the terminal that closes), or
/// killed: the server it started stops too, and the port is free again.
#[cfg(unix)]
#[test]
fn facile_dev_stopped_stops_its_server() {
    use std::os::unix::process::CommandExt;
    for (i, signal) in ["TERM", "HUP", "KILL"].into_iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("facile-dev-stop-{i}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir, "app.ry", "app(\"Dev\") |> on_get(\"/\" fn(req) = \"up\")\n");
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = Command::new(env!("CARGO_BIN_EXE_facile"))
            .args(["dev", dir.to_str().unwrap(), "--port", &port.to_string(), "--workers", "1", "--lang", "en"])
            .env_remove("PORT")
            .env_remove("DATABASE_URL")
            .env_remove("NUAGE_URL")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("facile dev starts");
        let mut dev = Dev { child, dir: dir.clone() };
        assert_eq!(wait("the server", || fetch(port, "/")), "up");
        // To `facile dev` alone, not to its group: as `kill PID` and a closed terminal do.
        assert!(Command::new("kill").args([&format!("-{signal}"), &dev.child.id().to_string()]).status().unwrap().success());
        let gone = Instant::now();
        while dev.child.try_wait().unwrap().is_none() {
            assert!(gone.elapsed() < Duration::from_secs(20), "facile dev is still there after SIG{signal}");
            std::thread::sleep(Duration::from_millis(50));
        }
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            assert!(gone.elapsed() < Duration::from_secs(20), "the server still holds the port after SIG{signal}");
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(dev);
    }
}
