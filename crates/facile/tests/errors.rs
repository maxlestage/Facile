//! `on_error`: one place for every error response of an application, and
//! the handler of failures it was before.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;

use support::{get, send, with_app};

const APP: &str = r#"tasks = model("errors_tasks" {title: field(:text {required: true})})

fn errors(req status message) = json({error: {status: status message: message path: req.path}})

fn read(req) = Ok(req.json()?)

fn guard(req next) = if req.path == "/guarded" then problem(403 "members only") else next(req) |> with_header("x-seen" "yes")

app("Errors")
  |> on_get("/none" fn(req) = None)
  |> on_get("/err" fn(req) = Err(:forbidden))
  |> on_get("/text" fn(req) = Err("that is not a date"))
  |> on_get("/record" fn(req) = Err({status: 409 error: "taken" fields: {slug: "taken"}}))
  |> on_get("/problem" fn(req) = problem(422 "the title is missing"))
  |> on_post("/read" read)
  |> on_get("/fail" fn(req) = unwrap(None))
  |> on_get("/built" fn(req) = json({mine: true} 404))
  |> on_get("/guarded" fn(req) = "never")
  |> on_post("/only-post" fn(req) = "posted")
  |> resource("/api/tasks" tasks)
  |> middleware(guard)
  |> on_error(errors)
"#;

#[test]
fn on_error_sees_every_error_response() {
    with_app("errors-every", &[("app.ry", APP)], |rt| {
        let said = |rt: &mut _, method: &str, target: &str, body: &str| {
            let a = send(rt, method, target, &[("content-type", "application/json")], body);
            (a.status, a.body, a.headers)
        };
        for (method, target, body, status, message) in [
            ("GET", "/nowhere", "", 404, "not found"),
            ("GET", "/none", "", 404, "not found"),
            ("GET", "/err", "", 403, "forbidden"),
            ("GET", "/text", "", 400, "that is not a date"),
            ("GET", "/record", "", 409, "taken"),
            ("GET", "/problem", "", 422, "the title is missing"),
            ("POST", "/read", "{not json", 400, ""),
            ("GET", "/only-post", "", 405, "method not allowed"),
            ("GET", "/api/tasks/99", "", 404, "not found"),
            ("POST", "/api/tasks", "{}", 422, ""),
            ("POST", "/api/tasks", "[1]", 400, "the body must be a JSON object"),
            ("GET", "/api/tasks?limit=many", "", 400, "`limit` must be a whole number"),
            ("GET", "/guarded", "", 403, "members only"),
        ] {
            let (got, text, headers) = said(rt, method, target, body);
            assert_eq!(got, status, "{method} {target}: {text}");
            let path = target.split('?').next().unwrap();
            assert!(text.starts_with(&format!("{{\"error\":{{\"status\":{status},\"message\":\"")), "{method} {target}: {text}");
            assert!(text.contains(message) && text.ends_with(&format!("\"path\":\"{path}\"}}}}")), "{method} {target}: {text}");
            // Its mark is Facile's own: never sent.
            assert!(!headers.iter().any(|(k, _)| k == "x-facile-error"), "{headers:?}");
            assert_eq!(headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str()), Some("application/json"));
        }
        // The headers of the error stay: those of the middlewares, `Allow` of a 405.
        let a = get(rt, "/none");
        assert_eq!(a.header("x-seen"), Some("yes"));
        let a = get(rt, "/only-post");
        assert_eq!((a.status, a.header("allow")), (405, Some("POST")));
        // A handler that fails: 500, with Rythme's message.
        let a = get(rt, "/fail");
        assert_eq!(a.status, 500);
        assert!(a.body.starts_with("{\"error\":{\"status\":500,\"message\":\"") && a.body.contains("unwrap"), "{}", a.body);
        // What is not an error, and what was built by hand, is as it was.
        let a = get(rt, "/built");
        assert_eq!((a.status, a.body.as_str()), (404, "{\"mine\":true}"));
        let a = send(rt, "OPTIONS", "/only-post", &[], "");
        assert_eq!((a.status, a.header("allow")), (204, Some("POST")));
        let a = send(rt, "POST", "/api/tasks", &[("content-type", "application/json")], "{\"title\": \"Milk\"}");
        assert_eq!(a.status, 201, "{}", a.body);
        assert_eq!(get(rt, "/api/tasks").status, 200);
    });
}

#[test]
fn on_error_writes_pages_for_browsers_and_keeps_the_status() {
    let app = "fn errors(req status message) = match req.header(\"accept\")\n  Some(a) if a.contains(\"text/html\") -> page(\"Error {status}\" h1(\"{status}\") p(message))\n  _ -> {error: message}\nend\n\napp(\"Pages\")\n  |> on_get(\"/\" fn(req) = \"home\")\n  |> on_get(\"/teapot\" fn(req) = problem(418 \"short and stout\"))\n  |> on_error(errors)\n";
    with_app("errors-pages", &[("app.ry", app)], |rt| {
        let html = [("accept", "text/html")];
        let a = send(rt, "GET", "/nowhere", &html, "");
        assert_eq!(a.status, 404, "the status of the error, when the page says none");
        assert!(a.header("content-type").unwrap().starts_with("text/html"));
        assert!(a.body.contains("<title>Error 404</title>") && a.body.contains("<h1>404</h1><p>not found</p>"), "{}", a.body);
        let a = send(rt, "GET", "/teapot", &html, "");
        assert_eq!(a.status, 418);
        assert!(a.body.contains("<p>short and stout</p>"), "{}", a.body);
        let a = get(rt, "/teapot");
        assert_eq!((a.status, a.body.as_str()), (418, "{\"error\":\"short and stout\"}"));
        assert_eq!(get(rt, "/").body, "home");
    });
}

#[test]
fn the_handler_of_failures_works_as_before() {
    let app = "fn failed(req message) = page(\"Oops\" h1(\"Something went wrong on {req.path}\"))\n\napp(\"Before\")\n  |> on_get(\"/fail\" fn(req) = unwrap(None))\n  |> on_get(\"/none\" fn(req) = None)\n  |> on_error(failed)\n";
    with_app("errors-before", &[("app.ry", app)], |rt| {
        let a = get(rt, "/fail");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("<h1>Something went wrong on /fail</h1>"), "{}", a.body);
        // `fn(req message)` only sees failures: the other errors are Facile's.
        let a = get(rt, "/none");
        assert_eq!((a.status, a.body.as_str()), (404, "{\"error\":\"not found\"}"));
        assert_eq!(get(rt, "/nowhere").body, "{\"error\":\"not found\"}");
    });
    // An `on_error` that fails itself: the error as Facile writes it, and the server goes on.
    let app = "fn errors(req status message) = unwrap(None)\n\napp(\"Broken\") |> on_get(\"/\" fn(req) = \"home\") |> on_error(errors)\n";
    with_app("errors-broken", &[("app.ry", app)], |rt| {
        let a = get(rt, "/nowhere");
        assert_eq!((a.status, a.body.as_str()), (404, "{\"error\":\"not found\"}"));
        assert_eq!(get(rt, "/").body, "home");
    });
    // Another number of arguments is refused when the application loads.
    let said = support::load_error("errors-arity", &[("app.ry", "app(\"A\") |> on_error(fn(req) = \"x\")\n")]);
    assert!(said.contains("the handler of errors is `fn(req status message)`"), "{said}");
}

/// The `413` of a body larger than the limit is written by the engine: it
/// asks the application's `on_error` first.
#[test]
fn on_error_sees_a_body_too_large() {
    let app = "fn errors(req status message) = json({status: status message: message method: req.method})\n\napp(\"Large\") |> on_post(\"/\" fn(req) = \"ok\") |> on_error(errors)\n";
    let entry = support::sockets::write_app("errors-large", app);
    let server = support::sockets::serve_config(entry, facile::server::Config { workers: 1, max_body: 1000, ..Default::default() });
    let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    s.write_all(b"POST / HTTP/1.1\r\nhost: localhost\r\ncontent-length: 5000\r\n\r\n").unwrap();
    let mut text = String::new();
    let _ = s.read_to_string(&mut text);
    let (status, headers, body) = facile::testing::parse_response(text.as_bytes());
    assert_eq!(status, 413, "{text}");
    assert_eq!(body, "{\"status\":413,\"message\":\"the body of the request is too large\",\"method\":\"post\"}");
    assert!(headers.iter().any(|(k, v)| k == "connection" && v == "close"), "{headers:?}");
    // Without `on_error`, the engine's own answer, as before.
    let entry = support::sockets::write_app("errors-large-plain", "app(\"Large\") |> on_post(\"/\" fn(req) = \"ok\")\n");
    let server = support::sockets::serve_config(entry, facile::server::Config { workers: 1, max_body: 1000, ..Default::default() });
    let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    s.write_all(b"POST / HTTP/1.1\r\nhost: localhost\r\ncontent-length: 5000\r\n\r\n").unwrap();
    let mut text = String::new();
    let _ = s.read_to_string(&mut text);
    assert!(text.starts_with("HTTP/1.1 413 Content Too Large") && text.ends_with("Content Too Large"), "{text}");
}

/// The same over HTTP/2: the `413` said by the length of a request, or seen
/// when its body arrives, is answered by `on_error`, and the connection goes on.
#[cfg(feature = "tls")]
#[test]
fn on_error_sees_a_body_too_large_over_http_2() {
    use support::secure::{self, H2};
    let app = "fn errors(req status message) = json({status: status message: message method: req.method})\n\napp(\"Large\") |> on_post(\"/\" fn(req) = \"ok\") |> on_error(errors)\n";
    let (server, certificate) = secure::serve_with("errors-large-h2", app, 1, true, |c| c.max_body = 1000);
    let mut h2 = H2::connect(server.port, &certificate);
    let said = "{\"status\":413,\"message\":\"the body of the request is too large\",\"method\":\"post\"}";
    h2.request(1, "POST", "/", &[("content-length", "5000")]);
    let a = h2.response(1);
    assert_eq!((a.status, a.body.as_str()), (413, said));
    assert_eq!(a.header("content-type"), Some("application/json"));
    h2.request_with_body(3, "POST", "/", &[], &[b'x'; 3000]);
    let a = h2.response(3);
    assert_eq!((a.status, a.body.as_str()), (413, said));
    h2.request_with_body(5, "POST", "/", &[], b"small");
    assert_eq!(h2.response(5).body, "ok");
    // Without `on_error`, the engine's own answer, as before: no body.
    let (server, certificate) =
        secure::serve_with("errors-large-h2-plain", "app(\"Large\") |> on_post(\"/\" fn(req) = \"ok\")\n", 1, true, |c| c.max_body = 1000);
    let mut h2 = H2::connect(server.port, &certificate);
    h2.request(1, "POST", "/", &[("content-length", "5000")]);
    let a = h2.response(1);
    assert_eq!((a.status, a.body.as_str(), a.header("content-length")), (413, "", Some("0")));
}
