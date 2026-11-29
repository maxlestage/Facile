//! Routes, requests and settings: every method, middlewares given to one
//! route or to a group, the responses, the REST API of `resource`, the
//! settings of the application and its `.env` file.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Once;
use std::time::{Duration, Instant};

use facile::runtime::{self, Global, Runtime};
use facile::testing::{parse_response, request};

fn apps() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps")
}

fn global() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        runtime::set_global(Global { root: apps(), entry: apps().join("routes/app.ry"), production: false, lang: "en".into() });
    });
}

/// Loads an application of `tests/apps` and runs `f` with it, on a large stack.
fn with_app(file: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    global();
    let entry = apps().join(file);
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            let mut rt = Runtime::load(&entry, false).expect("the application loads");
            rt.start(true).expect("it starts");
            f(&mut rt);
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A folder of its own for an application written by the test.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-routes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, content) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    dir
}

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let (status, headers, body) = parse_response(&rt.respond(&request(method, target, headers, body)));
    Answer { status, headers, body }
}

fn get(rt: &mut Runtime, target: &str) -> Answer {
    send(rt, "GET", target, &[], "")
}

/// ada:lovelace
const ADA: (&str, &str) = ("authorization", "Basic YWRhOmxvdmVsYWNl");
const TOKEN: (&str, &str) = ("authorization", "Bearer 0123456789abcdef0123");

#[test]
fn every_method_has_its_shortcut() {
    with_app("routes/app.ry", |rt| {
        // `on_head`: its own answer; without it, HEAD takes the GET route.
        let a = send(rt, "HEAD", "/tete", &[], "");
        assert_eq!((a.status, a.header("x-tete"), a.body.as_str()), (200, Some("oui"), ""));
        assert_eq!(get(rt, "/tete").body, "ok");
        let a = send(rt, "HEAD", "/", &[], "");
        assert_eq!((a.status, a.header("content-length"), a.body.as_str()), (200, Some("2"), ""));
        // `on_options`.
        let a = send(rt, "OPTIONS", "/options", &[], "");
        assert_eq!((a.status, a.header("allow")), (204, Some("GET, OPTIONS")));
        // `on_any`: every method.
        for (method, name) in
            [("GET", ":get"), ("POST", ":post"), ("PUT", ":put"), ("PATCH", ":patch"), ("DELETE", ":delete"), ("OPTIONS", ":options")]
        {
            assert_eq!(send(rt, method, "/tout", &[], "").body, format!("méthode {name}"));
        }
        // A path that exists for other methods: 405 and `Allow`; `OPTIONS` asks for the list.
        let a = send(rt, "DELETE", "/ecrire", &[], "");
        assert_eq!((a.status, a.header("allow")), (405, Some("POST, GET")));
        let a = send(rt, "OPTIONS", "/ecrire", &[], "");
        assert_eq!((a.status, a.header("allow"), a.body.as_str()), (204, Some("POST, GET"), ""));
        assert_eq!(send(rt, "OPTIONS", "/nulle-part", &[], "").status, 404);
    });
}

#[test]
fn middlewares_of_one_route() {
    with_app("routes/app.ry", |rt| {
        // A Rythme middleware on one route: the others do not go through it.
        assert_eq!(get(rt, "/prive").status, 403);
        assert_eq!(get(rt, "/prive?mot=sesame").body, "ok");
        assert_eq!(get(rt, "/prive?mot=sesame").body, "ok");
        assert_eq!(get(rt, "/prive").status, 403);
        assert_eq!(get(rt, "/").body, "ok");
        // One that reads a header runs at each request: its response is never kept.
        assert_eq!(send(rt, "GET", "/cle", &[("x-cle", "1")], "").body, "ok");
        assert_eq!(get(rt, "/cle").status, 401);
        assert_eq!(send(rt, "GET", "/cle", &[("x-cle", "1")], "").body, "ok");
        assert_eq!(send(rt, "GET", "/cle", &[("x-cle", "2")], "").status, 401);
        // Several, in their order, after the middlewares of the application; one alone, without a list.
        let a = get(rt, "/deux");
        assert_eq!((a.body.as_str(), a.header("x-signe"), a.header("x-global")), ("oui", Some("oui"), Some("oui")));
        let a = get(rt, "/un");
        assert_eq!((a.body.as_str(), a.header("x-signe")), ("non", Some("oui")));
        let a = get(rt, "/");
        assert_eq!((a.header("x-signe"), a.header("x-global")), (None, Some("oui")));
    });
}

#[test]
fn native_middlewares_of_one_route() {
    with_app("routes/app.ry", |rt| {
        // `mw.bearer` on the POST route only: the GET route of the same path is open.
        assert_eq!(get(rt, "/ecrire").body, "ok");
        let a = send(rt, "POST", "/ecrire", &[], "");
        assert_eq!((a.status, a.header("www-authenticate")), (401, Some("Bearer")));
        assert_eq!(send(rt, "POST", "/ecrire", &[("authorization", "Bearer faux-jeton-faux-jeton")], "").status, 401);
        assert_eq!(send(rt, "POST", "/ecrire", &[TOKEN], "").body, "ok");
        // `mw.basic_auth` with a Rythme middleware on the same route.
        let a = get(rt, "/coffre");
        assert_eq!(a.status, 401);
        assert!(a.header("www-authenticate").is_some_and(|w| w.starts_with("Basic realm=")), "{:?}", a.headers);
        let a = send(rt, "GET", "/coffre", &[ADA], "");
        assert_eq!((a.status, a.body.as_str(), a.header("x-signe")), (200, "ok", Some("oui")));
        // Its response is pure and kept: the password is still asked from the next visitor.
        assert_eq!(send(rt, "GET", "/coffre", &[ADA], "").status, 200);
        assert_eq!(get(rt, "/coffre").status, 401);
        assert_eq!(send(rt, "GET", "/coffre", &[("authorization", "Basic YWRhOmZhdXg=")], "").status, 401);
        assert_eq!(send(rt, "HEAD", "/coffre", &[], "").status, 401);
        // The route found is the one guarded: `/coffre/ouvert` is not `/coffre/:id`.
        assert_eq!(get(rt, "/coffre/ouvert").body, "ok");
        assert_eq!(get(rt, "/coffre/7").status, 401);
        assert_eq!(send(rt, "GET", "/coffre/7", &[TOKEN], "").body, "ok");
        // A rate limit for one route.
        assert_eq!(get(rt, "/limite").status, 200);
        assert_eq!(get(rt, "/limite").status, 200);
        let a = get(rt, "/limite");
        assert_eq!(a.status, 429);
        assert!(a.header("retry-after").is_some());
        assert_eq!(get(rt, "/").status, 200);
        // Headers for one route, on kept responses too.
        for _ in 0..2 {
            let a = get(rt, "/entetes");
            assert_eq!((a.header("x-route"), a.header("content-security-policy")), (Some("oui"), Some("default-src 'none'")));
            assert_eq!(a.header("x-frame-options"), Some("SAMEORIGIN"));
        }
        let a = get(rt, "/");
        assert_eq!((a.header("x-route"), a.header("content-security-policy")), (None, None));
        // CORS for one route, its preflight request included.
        let a = send(rt, "OPTIONS", "/ouvert", &[("origin", "https://ami.fr"), ("access-control-request-method", "PUT")], "");
        assert_eq!((a.status, a.header("access-control-allow-origin")), (204, Some("https://ami.fr")));
        assert_eq!(a.headers.iter().filter(|(k, _)| k == "access-control-allow-origin").count(), 1, "{:?}", a.headers);
        let a = send(rt, "PUT", "/ouvert", &[("origin", "https://ami.fr")], "");
        assert_eq!((a.body.as_str(), a.header("access-control-allow-origin")), ("ok", Some("https://ami.fr")));
        assert_eq!(send(rt, "GET", "/", &[("origin", "https://ami.fr")], "").header("access-control-allow-origin"), None);
    });
}

#[test]
fn a_group_behind_a_password() {
    with_app("routes/app.ry", |rt| {
        // `mount`: every route of the group, and only them.
        for path in ["/admin", "/admin/", "/admin/comptes", "/admin/inconnu"] {
            assert_eq!(get(rt, path).status, 401, "{path}");
        }
        assert_eq!(send(rt, "GET", "/admin", &[ADA], "").body, "ok");
        assert_eq!(send(rt, "GET", "/admin/comptes", &[ADA], "").body, "ok");
        assert_eq!(send(rt, "GET", "/admin/inconnu", &[ADA], "").status, 404);
        // A path that only starts with the same letters is not in the group.
        assert_eq!(get(rt, "/administrateurs").body, "ok");
        assert_eq!(get(rt, "/").body, "ok");
        // A route of a group keeps its own middlewares under the prefix.
        assert_eq!(get(rt, "/club").body, "ok");
        assert_eq!(get(rt, "/club/salon").status, 401);
        let a = send(rt, "GET", "/club/salon", &[ADA], "");
        assert_eq!((a.status, a.header("x-signe")), (200, Some("oui")));
        assert_eq!(get(rt, "/club").header("x-signe"), None);
        // A token for an API, with its own CORS.
        let a = get(rt, "/api");
        assert_eq!((a.status, a.header("www-authenticate")), (401, Some("Bearer")));
        assert_eq!(send(rt, "POST", "/api", &[], "").status, 401);
        let a = send(rt, "POST", "/api", &[TOKEN, ("origin", "https://ami.fr")], "");
        assert_eq!((a.status, a.header("access-control-allow-origin")), (200, Some("https://ami.fr")));
    });
}

#[test]
fn every_kind_of_response() {
    with_app("routes/app.ry", |rt| {
        let a = get(rt, "/texte");
        assert_eq!((a.status, a.header("content-type"), a.body.as_str()), (202, Some("text/plain; charset=utf-8"), "en attente"));
        let a = get(rt, "/html");
        assert_eq!((a.status, a.header("content-type"), a.body.as_str()), (200, Some("text/html; charset=utf-8"), "<p>Bonjour</p>"));
        let a = get(rt, "/json");
        assert_eq!((a.status, a.header("content-type"), a.body.as_str()), (201, Some("application/json"), "{\"ok\":true}"));
        for code in [301, 302, 303, 307, 308] {
            let a = get(rt, &format!("/vers/{code}"));
            assert_eq!((a.status, a.header("location"), a.body.as_str()), (code, Some("/ailleurs"), ""));
        }
        assert_eq!(get(rt, "/vers").status, 303);
        // A redirection is one of the five: the others are refused.
        assert_eq!(get(rt, "/vers/200").status, 500);
        let a = get(rt, "/rapport");
        assert_eq!(
            (a.status, a.header("content-type"), a.body.as_str()),
            (200, Some("text/plain; charset=utf-8"), "Le rapport de mars.\n")
        );
        assert_eq!(a.header("content-disposition"), None);
        // A download, under a name.
        let a = get(rt, "/facture");
        assert_eq!((a.status, a.body.as_str()), (200, "Le rapport de mars.\n"));
        assert_eq!(a.header("content-disposition"), Some("attachment; filename=\"facture.txt\""));
        let a = get(rt, "/recu");
        assert_eq!(
            a.header("content-disposition"),
            Some("attachment; filename=\"re_u _t_.txt\"; filename*=UTF-8''re%C3%A7u%20%C3%A9t%C3%A9.txt")
        );
        assert_eq!((a.header("cache-control"), a.body.as_str()), (Some("no-store"), "Le rapport de mars.\n"));
        assert_eq!(get(rt, "/piece").header("content-disposition"), Some("attachment"));
        // A name is not a path.
        let a = get(rt, "/mauvais-nom");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("`download` is the name the browser saves the file under"), "{}", a.body);
        // Cookies: set, then deleted.
        let a = get(rt, "/entre");
        assert_eq!(a.header("set-cookie"), Some("session=abc; Path=/; Max-Age=3600; HttpOnly; SameSite=Lax"));
        let a = get(rt, "/sort");
        assert_eq!(a.header("set-cookie"), Some("session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax"));
        let a = get(rt, "/rien");
        assert_eq!((a.status, a.body.as_str(), a.header("content-length")), (204, "", None));
        let a = get(rt, "/refus");
        assert_eq!((a.status, a.body.as_str()), (422, "{\"error\":\"le titre manque\"}"));
    });
}

#[test]
fn the_rest_api_counts_its_rows_and_tells_what_is_wrong() {
    with_app("rest/app.ry", |rt| {
        let json = [("content-type", "application/json")];
        let rows = |a: &Answer| serde_json::from_str::<serde_json::Value>(&a.body).unwrap().as_array().map(|r| r.len());
        // The list, and how many rows there are in all.
        let a = get(rt, "/api/membres");
        assert_eq!((a.status, a.header("x-total-count"), rows(&a)), (200, Some("7"), Some(7)));
        let a = get(rt, "/api/membres?limit=3");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("7"), Some(3)));
        let a = get(rt, "/api/membres?limit=3&offset=6");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("7"), Some(1)));
        let a = get(rt, "/api/membres?limit=7");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("7"), Some(7)));
        let a = get(rt, "/api/membres?limit=3&offset=40");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("7"), Some(0)));
        let a = get(rt, "/api/membres?limit=0");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("7"), Some(0)));
        // Of the rows the filters keep.
        let a = get(rt, "/api/membres?actif=true&limit=2");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("3"), Some(2)));
        let a = get(rt, "/api/membres?q=Membre%207");
        assert_eq!((a.header("x-total-count"), rows(&a)), (Some("1"), Some(1)));
        let a = get(rt, "/api/membres?page=2&per_page=3");
        assert_eq!(a.header("x-total-count"), Some("7"));
        assert!(a.body.contains("\"total\":7") && a.body.contains("\"pages\":3"), "{}", a.body);
        assert_eq!(get(rt, "/api/lecture?limit=1").header("x-total-count"), Some("7"));
        // 201 with the row; 400 for a body that is not a JSON object.
        let a = send(rt, "POST", "/api/membres", &json, r#"{"nom": "Ada", "courriel": "ada@exemple.fr"}"#);
        assert_eq!(a.status, 201, "{}", a.body);
        assert!(a.body.contains("\"id\":8") && a.body.contains("\"actif\":true"), "{}", a.body);
        for body in ["{", "", "[1, 2]", "\"texte\"", "12"] {
            let a = send(rt, "POST", "/api/membres", &json, body);
            assert_eq!(a.status, 400, "{body}: {}", a.body);
            assert!(a.body.starts_with("{\"error\":"), "{}", a.body);
            assert_eq!(send(rt, "PATCH", "/api/membres/1", &json, body).status, 400, "{body}");
            assert_eq!(send(rt, "PUT", "/api/membres/1", &json, body).status, 400, "{body}");
        }
        // 422 for a row the rules of the fields refuse, with each field.
        let a = send(rt, "POST", "/api/membres", &json, r#"{"nom": "A", "courriel": "pas-un-courriel"}"#);
        assert_eq!(a.status, 422, "{}", a.body);
        assert!(a.body.contains("\"fields\":{") && a.body.contains("\"nom\":") && a.body.contains("\"courriel\":"), "{}", a.body);
        assert_eq!(send(rt, "POST", "/api/membres", &json, r#"{"nom": "Grace"}"#).status, 422);
        assert_eq!(send(rt, "POST", "/api/membres", &json, r#"{"nom": "Grace", "courriel": "g@exemple.fr", "inconnu": 1}"#).status, 422);
        assert_eq!(send(rt, "PATCH", "/api/membres/1", &json, r#"{"nom": "A"}"#).status, 422);
        assert_eq!(send(rt, "PUT", "/api/membres/1", &json, r#"{"nom": "Seulement le nom"}"#).status, 422);
        // 409 for a unique value another row has.
        let a = send(rt, "POST", "/api/membres", &json, r#"{"nom": "Autre Ada", "courriel": "ada@exemple.fr"}"#);
        assert_eq!(a.status, 409, "{}", a.body);
        assert!(a.body.contains("\"courriel\":\"is already taken\""), "{}", a.body);
        assert_eq!(send(rt, "PATCH", "/api/membres/1", &json, r#"{"courriel": "ada@exemple.fr"}"#).status, 409);
        assert_eq!(send(rt, "PUT", "/api/membres/1", &json, r#"{"nom": "Membre 1", "courriel": "ada@exemple.fr"}"#).status, 409);
        // Its own value is not a conflict; a conflict with something else wrong is 422.
        assert_eq!(send(rt, "PATCH", "/api/membres/8", &json, r#"{"courriel": "ada@exemple.fr", "nom": "Ada L."}"#).status, 200);
        assert_eq!(send(rt, "POST", "/api/membres", &json, r#"{"nom": "A", "courriel": "ada@exemple.fr"}"#).status, 422);
        // 404 for a row that is not there, whatever the method.
        for (method, body) in [
            ("GET", ""),
            ("PATCH", r#"{"nom": "Personne"}"#),
            ("PUT", r#"{"nom": "Personne", "courriel": "p@exemple.fr"}"#),
            ("DELETE", ""),
        ] {
            for id in ["99", "abc"] {
                let a = send(rt, method, &format!("/api/membres/{id}"), &json, body);
                assert_eq!(a.status, 404, "{method} {id}: {}", a.body);
            }
        }
        assert_eq!(send(rt, "DELETE", "/api/membres/8", &[], "").status, 204);
        assert_eq!(get(rt, "/api/membres/8").status, 404);
        assert_eq!(get(rt, "/api/membres").header("x-total-count"), Some("7"));
        // 405 for the actions a resource does not have.
        let a = send(rt, "POST", "/api/lecture", &json, "{}");
        assert_eq!((a.status, a.header("allow")), (405, Some("GET")));

        // A window that cannot be read is refused, not guessed.
        for (query, said) in [
            ("limit=abc", "`limit` must be a whole number, zero or more (got `abc`)"),
            ("limit=-3", "`limit` must be a whole number"),
            ("limit=1.5", "`limit` must be a whole number"),
            ("limit=", "`limit` must be a whole number"),
            ("offset=-1", "`offset` must be a whole number, zero or more (got `-1`)"),
            ("limit=2&offset=deux", "`offset` must be a whole number"),
        ] {
            let a = get(rt, &format!("/api/membres?{query}"));
            assert!(a.status == 400 && a.body.starts_with("{\"error\":") && a.body.contains(said), "{query}: {} {}", a.status, a.body);
        }
        assert_eq!(get(rt, "/api/membres?limit=2&offset=0").status, 200);
        // `PUT` gives a field it leaves out its `default`, not an empty value.
        let a = send(rt, "POST", "/api/membres", &json, r#"{"nom": "Lin", "courriel": "lin@exemple.fr", "actif": false}"#);
        assert!(a.status == 201 && a.body.contains("\"actif\":false"), "{}", a.body);
        let id = serde_json::from_str::<serde_json::Value>(&a.body).unwrap()["id"].as_i64().unwrap();
        let a = send(rt, "PUT", &format!("/api/membres/{id}"), &json, r#"{"nom": "Lin Chen", "courriel": "lin@exemple.fr"}"#);
        assert!(a.status == 200 && a.body.contains("\"nom\":\"Lin Chen\"") && a.body.contains("\"actif\":true"), "{}", a.body);
        // What is given wins over the default.
        let a = send(rt, "PUT", &format!("/api/membres/{id}"), &json, r#"{"nom": "Lin", "courriel": "lin@exemple.fr", "actif": false}"#);
        assert!(a.status == 200 && a.body.contains("\"actif\":false"), "{}", a.body);
        assert_eq!(send(rt, "DELETE", &format!("/api/membres/{id}"), &[], "").status, 204);
    });
}

// ----- what an application may not write ---------------------------------

/// The message of `facile check` for an application that does not load.
fn refused(name: &str, app: &str) -> String {
    let dir = folder(&format!("refused-{name}"), &[("app.ry", app)]);
    let out = Command::new(env!("CARGO_BIN_EXE_facile")).args(["check", "--lang", "en"]).arg(&dir).env_remove("PORT").output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!out.status.success(), "{app} was accepted");
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
fn mistakes_are_told_when_the_application_loads() {
    let app = |line: &str| format!("fn ok(req) = \"ok\"\n\napp(\"Erreurs\") |> {line}\n");
    for (name, line, message) in [
        ("logger", "on_get(\"/\" ok [mw.logger()])", "`mw.logger()` works for the whole application"),
        ("shield", "on_get(\"/\" ok [mw.shield()])", "give it to `middleware(app mw.shield())`"),
        ("not-mw", "on_get(\"/\" ok [42])", "the last argument is a list of middlewares"),
        ("method", "route(:fetch \"/\" ok)", "`fetch` is not an HTTP method"),
        ("port", "settings({port: 70000})", "`port` is a number between 1 and 65535"),
        ("quiet", "settings({quiet: \"oui\"})", "`quiet` is `true` or `false`"),
        ("ip", "settings({client_ip: :proxy})", "`client_ip` says where the client's address is read"),
        ("preset", "middleware(mw.shield({preset: :paranoid}))", "`preset` is :recommended (the default), :strict or :api"),
        ("without", "middleware(mw.shield({without: [:firewall]}))", "`firewall` is not a protection of the shield"),
        ("option", "middleware(mw.shield({rate: 3}))", "`rate` is not an option of the shield"),
        ("limit", "middleware(mw.shield({rate_limit: 0}))", "`rate_limit` is a number of requests per minute"),
        ("ttl", "middleware(mw.idempotency({ttl: 0}))", "`ttl` is how long an answer is kept"),
    ] {
        let said = refused(name, &app(line));
        assert!(said.contains(message), "{line}: {said}");
    }
}

// ----- the settings, with the real command ------------------------------

fn facile(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_facile"));
    c.current_dir(dir).env_remove("PORT").env_remove("DYNO").env_remove("FACILE_TEST_MOT").env("WEB_CONCURRENCY", "1");
    c
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// `GET path` on a server of this machine, waiting for it to listen: the
/// status and the body. `headers` are more header lines, each ended by `\r\n`.
fn fetch(port: u16, path: &str, headers: &str) -> Option<(u16, String)> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
            s.write_all(format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n{headers}\r\n").as_bytes()).ok()?;
            let mut text = String::new();
            s.read_to_string(&mut text).ok()?;
            let (status, _, body) = parse_response(text.as_bytes());
            return Some((status, body));
        }
        if Instant::now() > until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Serves the folder with these arguments and variables, asks for `/` on
/// `port`, stops the server: the answer, and what the server printed.
fn served(dir: &Path, args: &[&str], env: &[(&str, &str)], port: u16) -> (Option<(u16, String)>, String) {
    served_with(dir, args, env, port, "")
}

fn served_with(dir: &Path, args: &[&str], env: &[(&str, &str)], port: u16, headers: &str) -> (Option<(u16, String)>, String) {
    let mut c = facile(dir);
    c.arg("serve").args(args).envs(env.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().unwrap();
    let answer = fetch(port, "/", headers);
    // SIGTERM: the server stops by itself, and what it printed is whole.
    unsafe { kill(child.id() as i32, 15) };
    let mut printed = String::new();
    BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).for_each(|l| printed.push_str(&format!("{l}\n")));
    let _ = child.wait();
    (answer, printed)
}

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

const SERVED: &str = "fn accueil(req) = unwrap_or(env(\"FACILE_TEST_MOT\") \"rien\")\n\napp(\"Réglages\") |> on_get(\"/\" accueil) |> middleware(mw.logger())";

#[test]
fn the_port_comes_from_the_option_then_the_environment_then_the_settings() {
    let (in_settings, in_env, in_option) = (free_port(), free_port(), free_port());
    let dir = folder("port", &[("app.ry", &format!("{SERVED} |> settings({{port: {in_settings}}})\n"))]);
    // The settings of the application, when nothing else says.
    let (answer, printed) = served(&dir, &[], &[], in_settings);
    assert_eq!(answer, Some((200, "rien".into())), "{printed}");
    assert!(printed.contains(&format!("http://localhost:{in_settings}")), "{printed}");
    assert!(printed.contains("GET / 200"), "{printed}");
    // `PORT` wins over the settings, `--port` over both.
    let port = in_env.to_string();
    let (answer, printed) = served(&dir, &[], &[("PORT", &port)], in_env);
    assert_eq!(answer.map(|a| a.0), Some(200), "{printed}");
    assert!(printed.contains(&format!("http://localhost:{in_env}")), "{printed}");
    let (answer, printed) = served(&dir, &["--port", &in_option.to_string()], &[("PORT", &port)], in_option);
    assert_eq!(answer.map(|a| a.0), Some(200), "{printed}");
    assert!(printed.contains(&format!("http://localhost:{in_option}")), "{printed}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_env_file_is_read_and_the_environment_wins() {
    let (in_file, in_env) = (free_port(), free_port());
    let env_file = format!("# Read at startup.\nexport PORT={in_file}\nFACILE_TEST_MOT=\"du fichier\" # the word\n\nMAL FORMÉ\n");
    let dir = folder("env", &[("app.ry", &format!("{SERVED}\n")), (".env", &env_file)]);
    let (answer, printed) = served(&dir, &[], &[], in_file);
    assert_eq!(answer, Some((200, "du fichier".into())), "{printed}");
    // A variable the environment has keeps its value.
    let port = in_env.to_string();
    let (answer, printed) = served(&dir, &[], &[("PORT", &port), ("FACILE_TEST_MOT", "de l'environnement")], in_env);
    assert_eq!(answer, Some((200, "de l'environnement".into())), "{printed}");
    // `check` and `routes` read it too: these routes are named after a variable.
    let named = "fn ok(req) = \"ok\"\n\napp(\"Nommée\") |> on_get(\"/{unwrap_or(env(\"FACILE_TEST_MOT\") \"rien\")}\" ok)\n";
    let dir2 = folder("env-routes", &[("app.ry", named), (".env", "FACILE_TEST_MOT='chemin'\n")]);
    let out = facile(&dir2).arg("routes").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "GET     /chemin", "{}", String::from_utf8_lossy(&out.stderr));
    let out = facile(&dir2).arg("routes").env("FACILE_TEST_MOT", "ailleurs").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "GET     /ailleurs");
    assert!(facile(&dir2).arg("check").status().unwrap().success());
    for d in [dir, dir2] {
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[test]
fn a_quiet_application_prints_nothing() {
    let port = free_port();
    let dir = folder("quiet", &[("app.ry", &format!("{SERVED} |> settings({{quiet: true port: {port}}})\n"))]);
    let (answer, printed) = served(&dir, &[], &[], port);
    assert_eq!(answer.map(|a| a.0), Some(200));
    assert_eq!(printed, "");
    let _ = std::fs::remove_dir_all(&dir);
}

// ----- the request, by the names of its functions --------------------------

/// `req.ip()` is also `ip(req)`, as any `value.name()` of Rythme: the
/// functions exist, read the request being answered like the fields of the
/// record, and their responses are never kept.
#[test]
fn the_functions_of_the_request_are_also_called_by_name() {
    let app = "fn told(req) = json({ip: ip(req) body: body(req) cookie: cookie(req \"sid\") none: cookie(req \"other\")})\n\n\
               fn dotted(req) = \"{req.ip()} sent {req.body()} with {req.cookie(\"sid\")}\"\n\n\
               fn pure(req) = \"always the same\"\n\n\
               app(\"Named\") |> on_post(\"/\" told) |> on_get(\"/\" told) |> on_post(\"/dotted\" dotted) |> on_get(\"/pure\" pure)\n";
    with_folder(folder("request-by-name", &[("app.ry", app)]), |rt| {
        let mut ask = |method: &str, target: &str, peer: &str, sid: &str, body: &str| {
            let cookie = format!("sid={sid}");
            let mut req = request(method, target, &[("cookie", cookie.as_str())], body);
            req.peer = Some(peer.parse().unwrap());
            let (status, _, body) = parse_response(&rt.respond(&req));
            (status, body)
        };
        assert_eq!(
            ask("POST", "/", "203.0.113.1", "abc", "hello"),
            (200, r#"{"ip":"203.0.113.1","body":"hello","cookie":"abc","none":null}"#.to_string())
        );
        assert_eq!(ask("POST", "/dotted", "203.0.113.1", "abc", "hello"), (200, "203.0.113.1 sent hello with Some(\"abc\")".to_string()));
        // The same path asked again by another client, with another cookie: never the answer kept for the first.
        assert_eq!(
            ask("GET", "/", "203.0.113.1", "abc", ""),
            (200, r#"{"ip":"203.0.113.1","body":"","cookie":"abc","none":null}"#.to_string())
        );
        assert_eq!(
            ask("GET", "/", "203.0.113.2", "xyz", ""),
            (200, r#"{"ip":"203.0.113.2","body":"","cookie":"xyz","none":null}"#.to_string())
        );
        assert_eq!(ask("GET", "/pure", "203.0.113.2", "xyz", ""), (200, "always the same".to_string()));
    });
}

// ----- the client's address ----------------------------------------------

/// An application that tells the client's address and counts two requests
/// a minute for each, with `client_ip` set as given (or not at all).
fn address_app(name: &str, client_ip: Option<&str>) -> PathBuf {
    let setting = client_ip.map(|c| format!(" |> settings({{client_ip: {c}}})")).unwrap_or_default();
    let app =
        format!("fn adresse(req) = req.ip()\n\napp(\"Adresses\") |> on_get(\"/\" adresse) |> middleware(mw.rate_limit(2)){setting}\n");
    folder(&format!("address-{name}"), &[("app.ry", &app)])
}

/// The address the application sees for a request from `peer` with these headers.
fn seen(rt: &mut Runtime, peer: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut req = request("GET", "/", headers, "");
    req.peer = Some(peer.parse().unwrap());
    let (status, _, body) = parse_response(&rt.respond(&req));
    (status, body)
}

fn with_folder(dir: PathBuf, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    global();
    let entry = dir.join("app.ry");
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            let mut rt = Runtime::load(&entry, false).expect("the application loads");
            rt.start(true).expect("it starts");
            f(&mut rt);
        })
        .unwrap()
        .join()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_address_of_the_connection_unless_a_proxy_is_named() {
    // Nothing said (and not on Heroku): the connection. What a client writes in a header is not read.
    for (name, setting) in [("default", None), ("direct", Some(":direct"))] {
        with_folder(address_app(name, setting), |rt| {
            let forged = [("x-forwarded-for", "6.6.6.6"), ("cf-connecting-ip", "6.6.6.6"), ("x-real-ip", "6.6.6.6")];
            assert_eq!(seen(rt, "203.0.113.1", &forged), (200, "203.0.113.1".into()));
            // Never kept: the next client is told its own address.
            assert_eq!(seen(rt, "203.0.113.2", &[]), (200, "203.0.113.2".into()));
            assert_eq!(seen(rt, "2001:db8::2", &[]), (200, "2001:db8::2".into()));
            // The limit counts the real address, whatever the header says.
            assert_eq!(seen(rt, "203.0.113.1", &[("x-forwarded-for", "7.7.7.7")]).0, 200);
            assert_eq!(seen(rt, "203.0.113.1", &[("x-forwarded-for", "8.8.8.8")]).0, 429);
            assert_eq!(seen(rt, "203.0.113.2", &[]).0, 200);
        });
    }
}

#[test]
fn the_address_a_proxy_gives() {
    // Behind a proxy that adds to `X-Forwarded-For`: the last address is its word.
    for (name, setting) in [("forwarded", ":forwarded"), ("heroku", ":heroku")] {
        with_folder(address_app(name, Some(setting)), |rt| {
            let proxy = "10.1.2.3";
            assert_eq!(seen(rt, proxy, &[("x-forwarded-for", "203.0.113.1")]), (200, "203.0.113.1".into()));
            // An address written by the client comes first: it is not believed.
            assert_eq!(seen(rt, proxy, &[("x-forwarded-for", "6.6.6.6, 203.0.113.1")]), (200, "203.0.113.1".into()));
            assert_eq!(seen(rt, proxy, &[("x-forwarded-for", "7.7.7.7, 203.0.113.1")]).0, 429);
            // Another visitor behind the same proxy has its own count.
            assert_eq!(seen(rt, proxy, &[("x-forwarded-for", "6.6.6.6, 203.0.113.2")]), (200, "203.0.113.2".into()));
            // Without the header: the connection.
            assert_eq!(seen(rt, "203.0.113.3", &[("cf-connecting-ip", "6.6.6.6")]), (200, "203.0.113.3".into()));
        });
    }
    // A header with one address, set by the platform.
    for (name, setting, header) in
        [("cloudflare", ":cloudflare", "cf-connecting-ip"), ("fly", ":fly", "fly-client-ip"), ("real-ip", "\"X-Real-IP\"", "x-real-ip")]
    {
        with_folder(address_app(name, Some(setting)), move |rt| {
            let proxy = "10.1.2.3";
            assert_eq!(seen(rt, proxy, &[(header, "203.0.113.1"), ("x-forwarded-for", "6.6.6.6")]), (200, "203.0.113.1".into()));
            assert_eq!(seen(rt, proxy, &[(header, "203.0.113.1")]).0, 200);
            assert_eq!(seen(rt, proxy, &[(header, "203.0.113.1")]).0, 429);
            assert_eq!(seen(rt, proxy, &[(header, "203.0.113.2")]), (200, "203.0.113.2".into()));
            // Missing, or not an address: the connection.
            assert_eq!(seen(rt, "203.0.113.4", &[("x-forwarded-for", "6.6.6.6")]), (200, "203.0.113.4".into()));
            assert_eq!(seen(rt, "203.0.113.5", &[(header, "<script>")]), (200, "203.0.113.5".into()));
        });
    }
}

#[test]
fn on_heroku_the_router_gives_the_address() {
    // `DYNO` is set on Heroku: without `client_ip`, the address its router adds is read.
    let port = free_port();
    let dir = address_app("dyno", None);
    let forwarded = "x-forwarded-for: 6.6.6.6, 203.0.113.9\r\n";
    let port_text = port.to_string();
    let (answer, _) = served_with(&dir, &[], &[("PORT", &port_text), ("DYNO", "web.1")], port, forwarded);
    assert_eq!(answer, Some((200, "203.0.113.9".into())));
    // Elsewhere, the same request is seen from where it really comes.
    let (answer, _) = served_with(&dir, &[], &[("PORT", &port_text)], port, forwarded);
    assert_eq!(answer, Some((200, "127.0.0.1".into())));
    let _ = std::fs::remove_dir_all(&dir);
}

// ----- what stops the start ---------------------------------------------

#[test]
fn a_wildcard_also_takes_an_empty_rest() {
    let app = "fn file(req) = \"[{req.params.path}]\"\n\napp(\"Files\") |> on_get(\"/files/*path\" file)\n";
    with_folder(folder("wildcard", &[("app.ry", app)]), |rt| {
        for (target, body) in [("/files", "[]"), ("/files/", "[]"), ("/files/a/b.txt", "[a/b.txt]")] {
            let a = get(rt, target);
            assert_eq!((a.status, a.body.as_str()), (200, body), "{target}");
        }
        assert_eq!(get(rt, "/filesx").status, 404);
    });
}

#[test]
fn two_routes_for_one_method_and_one_path_stop_the_loading() {
    let lines = |routes: &str| format!("fn ok(req) = \"ok\"\n\nfn other(req) = \"other\"\n\napp(\"Twice\")\n{routes}");
    // The names of the parameters change nothing: `/users/:id` is `/users/:name`.
    let said =
        refused("twice", &lines("  |> on_get(\"/users/:id\" ok)\n  |> on_post(\"/users/:id\" ok)\n  |> on_get(\"/users/:name\" other)\n"));
    assert!(said.contains("two routes answer GET /users/:name"), "{said}");
    assert!(said.contains("app.ry:6") && said.contains("app.ry:8"), "both places are told: {said}");
    // A trailing slash neither; a route of `resource` counts as one written by hand.
    let said = refused("slash", &lines("  |> on_get(\"/a/\" ok)\n  |> on_get(\"/a\" other)\n"));
    assert!(said.contains("two routes answer GET /a"), "{said}");
    let said = refused(
        "resource",
        "tasks = model(\"twice_tasks\" {title: :text})\n\nfn mine(req) = []\n\napp(\"Twice\")\n  |> on_get(\"/api/tasks\" mine)\n  |> resource(\"/api/tasks\" tasks)\n",
    );
    assert!(said.contains("two routes answer GET /api/tasks") && said.contains("app.ry:6") && said.contains("app.ry:7"), "{said}");
    // Under a prefix too.
    let said = refused("mounted", &lines("  |> on_get(\"/admin\" ok)\n  |> mount(\"/admin\" app(\"Inner\") |> on_get(\"/\" other))\n"));
    assert!(said.contains("two routes answer GET /admin"), "{said}");
    // Other methods, other paths, `on_any` beside `on_get` and `HEAD` beside `GET` are other routes.
    let fine = lines("  |> on_get(\"/\" ok)\n  |> on_post(\"/\" ok)\n  |> on_head(\"/\" ok)\n  |> on_any(\"/\" other)\n  |> on_get(\"/users/:id\" ok)\n  |> on_get(\"/users/:id/tasks\" ok)\n  |> on_get(\"/files/*path\" ok)\n");
    let dir = folder("twice-fine", &[("app.ry", &fine)]);
    let out = facile(&dir).args(["check", "--lang", "en"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("no problems found, 7 route(s)"), "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_on_start_that_returns_err_stops_the_server() {
    let port = free_port();
    let app = format!(
        "fn fill() = Err(\"the file of the first rows is missing\")\n\napp(\"Start\") |> on_get(\"/\" fn(req) = \"ok\") |> on_start(fill) |> settings({{port: {port}}})\n"
    );
    let dir = folder("on-start-err", &[("app.ry", &app)]);
    // `facile check` does not run it.
    assert!(facile(&dir).args(["check", "--lang", "en"]).status().unwrap().success());
    let out = facile(&dir).args(["serve", "--lang", "en"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it served");
    assert!(err.contains("`on_start` returned `Err`: the file of the first rows is missing. The server does not start"), "{err}");
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "nothing listens");
    // An error in it, as before, and `Ok(...)` starts.
    let app =
        format!("fn fill() = Ok([])\n\napp(\"Start\") |> on_get(\"/\" fn(req) = \"ok\") |> on_start(fill) |> settings({{port: {port}}})\n");
    std::fs::write(dir.join("app.ry"), app).unwrap();
    let (answer, _) = served(&dir, &[], &[], port);
    assert_eq!(answer, Some((200, "ok".into())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_port_another_program_holds_is_refused() {
    // Another program listens on the port.
    let taken = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let app = format!("fn fill() = Err(\"on_start ran\")\n\napp(\"Taken\") |> on_get(\"/\" fn(req) = \"ok\") |> on_start(fill) |> settings({{port: {port}}})\n");
    let dir = folder("taken", &[("app.ry", &app)]);
    let out = facile(&dir).args(["serve", "--lang", "en"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it served");
    assert!(err.contains(&format!("the port {port} is already in use")) && err.contains("--port 8080"), "{err}");
    // Said before anything is started: `on_start` did not run.
    assert!(!err.contains("on_start ran"), "{err}");
    drop(taken);
    // Two servers of Facile on one port: the second is refused, the workers of the first share it.
    let app = format!("app(\"Twice\") |> on_get(\"/\" fn(req) = \"first\") |> settings({{port: {port}}})\n");
    std::fs::write(dir.join("app.ry"), app).unwrap();
    let mut first = facile(&dir).args(["serve", "--workers", "3"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    assert_eq!(fetch(port, "/", ""), Some((200, "first".into())));
    let out = facile(&dir).args(["serve", "--lang", "en"]).output().unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("is already in use"));
    for _ in 0..6 {
        assert_eq!(fetch(port, "/", ""), Some((200, "first".into())));
    }
    unsafe { kill(first.id() as i32, 15) };
    let _ = first.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_language_every_text_of_facile_is_in_english() {
    let port = free_port();
    let app = format!("app(\"Lang\") |> on_get(\"/\" fn(req) = page({{title: \"Home\"}} h1(\"Home\"))) |> auth.accounts() |> settings({{port: {port}}})\n");
    let dir = folder("lang", &[("app.ry", &app)]);
    let html = "accept: text/html\r\n";
    for (locale, lang, missing, login) in [
        (None, "en", "<title>404 · Not found</title>", "<title>Log in · Lang</title>"),
        (Some("fr_FR.UTF-8"), "fr", "<title>404 · Introuvable</title>", "<title>Connexion · Lang</title>"),
    ] {
        let mut c = facile(&dir);
        c.arg("serve").env("APP_KEY", "0123456789abcdef0123456789abcdef").stdout(Stdio::null()).stderr(Stdio::null());
        for var in ["LANG", "LC_ALL", "LC_MESSAGES", "LANGUAGE", "RYTHME_LANG"] {
            c.env_remove(var);
        }
        if let Some(l) = locale {
            c.env("LANG", l);
        }
        let mut child = c.spawn().unwrap();
        let (status, body) = fetch(port, "/nowhere", html).unwrap();
        assert_eq!(status, 404);
        assert!(body.contains(&format!("<html lang=\"{lang}\">")) && body.contains(missing), "{locale:?}: {body}");
        let (_, body) = fetch(port, "/login", html).unwrap();
        assert!(body.contains(&format!("<html lang=\"{lang}\"")) && body.contains(login), "{locale:?}: {body}");
        let (_, body) = fetch(port, "/", html).unwrap();
        assert!(body.contains(&format!("<html lang=\"{lang}\"")), "{locale:?}: {body}");
        let (_, body) = fetch(port, "/nowhere", "").unwrap();
        assert_eq!(body, if lang == "en" { "{\"error\":\"not found\"}" } else { "{\"error\":\"introuvable\"}" });
        unsafe { kill(child.id() as i32, 15) };
        let _ = child.wait();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
