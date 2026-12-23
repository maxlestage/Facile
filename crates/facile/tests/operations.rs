//! Operations: the health check, the metrics, the API documentation and the
//! installable application, served by `tests/apps/operations`.

mod support;

use facile::testing::{parse_response, request};
use serde_json::Value as Json;
use support::{from, get, load_error, send, with_app, with_folder, with_service, Answer};

/// The counters of the metrics belong to the process: the tests whose
/// application counts its requests run one at a time.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn json(a: &Answer) -> Json {
    serde_json::from_str(&a.body).unwrap_or_else(|e| panic!("{e}: {}", a.body))
}

#[test]
fn the_health_check_answers_and_is_never_kept() {
    let _alone = alone();
    with_folder("operations", None, |rt| {
        let a = get(rt, "/health");
        assert_eq!(a.status, 200, "{}", a.body);
        assert_eq!(a.header("content-type"), Some("application/json"));
        assert_eq!(a.header("cache-control"), Some("no-store"));
        let j = json(&a);
        assert_eq!(j["status"], "ok");
        assert_eq!(j["database"], serde_json::json!({"kind": "memory", "ok": true}));
        assert_eq!(j["facile"], env!("CARGO_PKG_VERSION"));
        let before = j["uptime_seconds"].as_u64().expect("uptime");
        // Asked again, it looks again: the response of a moment ago is not given back.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let after = json(&get(rt, "/health"))["uptime_seconds"].as_u64().unwrap();
        assert!(after > before, "{after} > {before}");
        // `HEAD` for the probes that only read the status.
        let a = send(rt, "HEAD", "/health", &[], "");
        assert_eq!((a.status, a.body.as_str()), (200, ""));
        assert_eq!(send(rt, "POST", "/health", &[("sec-fetch-site", "same-origin")], "").status, 405);
    });
}

#[test]
fn the_health_check_names_the_database() {
    let file = std::env::temp_dir().join(format!("facile-health-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let _alone = alone();
    with_folder("operations", Some(format!("sqlite://{}", file.display())), |rt| {
        let j = json(&get(rt, "/health"));
        assert_eq!(j["database"], serde_json::json!({"kind": "sqlite", "ok": true}));
    });
    let _ = std::fs::remove_file(&file);
}

#[test]
fn the_health_check_fails_when_the_database_does_not_answer() {
    let Ok(url) = std::env::var("FACILE_TEST_POSTGRES") else {
        eprintln!("FACILE_TEST_POSTGRES is not set: the health check of a lost database is not tested");
        return;
    };
    let _alone = alone();
    with_folder("operations", Some(url), |rt| {
        let a = get(rt, "/health");
        assert_eq!(a.status, 200, "{}", a.body);
        assert_eq!(json(&a)["database"], serde_json::json!({"kind": "postgres", "ok": true}));
        // The server closes this worker's connection.
        let _ = get(rt, "/kill");
        let a = get(rt, "/health");
        assert_eq!(a.status, 503, "{}", a.body);
        let j = json(&a);
        assert_eq!(j["status"], "error");
        assert_eq!(j["database"], serde_json::json!({"kind": "postgres", "ok": false}));
        assert_eq!(a.header("cache-control"), Some("no-store"));
    });
}

/// The value of a line of the metrics (`name{labels} value`).
fn metric(text: &str, name: &str) -> f64 {
    text.lines()
        .find_map(|l| l.strip_prefix(name).and_then(|rest| rest.strip_prefix(' ')))
        .unwrap_or_else(|| panic!("{name} in {text}"))
        .parse()
        .unwrap()
}

#[test]
fn requests_are_counted_and_the_metrics_are_for_this_machine() {
    let _alone = alone();
    with_folder("operations", None, |rt| {
        let read = |rt: &mut facile::runtime::Runtime| {
            let a = from(rt, "127.0.0.1", "/metrics", &[]);
            assert_eq!(a.status, 200, "{}", a.body);
            assert_eq!(a.header("content-type"), Some("text/plain; version=0.0.4"));
            assert_eq!(a.header("cache-control"), Some("no-store"));
            a.body
        };
        let before = read(rt);
        for part in [
            "# TYPE facile_requests_total counter",
            "# TYPE facile_requests_in_flight gauge",
            "# TYPE facile_request_duration_seconds histogram",
            "# TYPE facile_uptime_seconds gauge",
        ] {
            assert!(before.contains(part), "{part} in {before}");
        }
        assert_eq!(get(rt, "/plain").status, 200);
        // The second one comes from the cache of pure responses: counted too.
        assert_eq!(get(rt, "/plain").status, 200);
        assert_eq!(get(rt, "/_facile/facile.css").status, 200);
        assert_eq!(get(rt, "/nowhere").status, 404);
        assert_eq!(get(rt, "/?q=%3Cscript%3E").status, 403);
        assert_eq!(get(rt, "/boom").status, 500);
        let after = read(rt);
        let grew = |name: &str| metric(&after, name) - metric(&before, name);
        assert_eq!(grew("facile_requests_total{status=\"2xx\"}"), 3.0, "{after}");
        assert_eq!(grew("facile_requests_total{status=\"4xx\"}"), 2.0, "{after}");
        assert_eq!(grew("facile_requests_total{status=\"5xx\"}"), 1.0, "{after}");
        assert_eq!(grew("facile_requests_total{status=\"3xx\"}"), 0.0);
        // Reading the metrics is not counted.
        assert_eq!(grew("facile_request_duration_seconds_count"), 6.0);
        assert_eq!(grew("facile_request_duration_seconds_bucket{le=\"+Inf\"}"), 6.0);
        assert!(grew("facile_request_duration_seconds_bucket{le=\"2.5\"}") <= 6.0);
        assert!(grew("facile_request_duration_seconds_bucket{le=\"0.005\"}") <= grew("facile_request_duration_seconds_bucket{le=\"0.5\"}"));
        assert!(grew("facile_request_duration_seconds_sum") > 0.0);
        assert_eq!(metric(&after, "facile_requests_in_flight"), 0.0);
        assert!(metric(&after, "facile_uptime_seconds") >= 0.0);

        // Only this machine reads them, and not through a proxy.
        for (address, headers) in [
            ("203.0.113.9", &[][..]),
            ("10.0.0.7", &[]),
            ("127.0.0.1", &[("x-forwarded-for", "203.0.113.9")]),
            ("127.0.0.1", &[("x-real-ip", "203.0.113.9")]),
        ] {
            let a = from(rt, address, "/metrics", headers);
            assert_eq!(a.status, 403, "{address} {headers:?}");
            assert!(a.body.contains("METRICS_TOKEN") && !a.body.contains("facile_requests_total"), "{}", a.body);
        }
        assert_eq!(get(rt, "/metrics").status, 403);
        assert_eq!(from(rt, "::1", "/metrics", &[]).status, 200);
    });
    const WITH_TOKEN: &str = r#"
fn home(req) = "ok"
app("Metrics") |> on_get("/" home) |> metrics("/internal/metrics" {token: "un-jeton-de-plus-de-seize"})
"#;
    with_app("metrics-token", &[("app.ry", WITH_TOKEN)], |rt| {
        let bearer = [("authorization", "Bearer un-jeton-de-plus-de-seize")];
        let a = from(rt, "203.0.113.9", "/internal/metrics", &bearer);
        assert_eq!(a.status, 200, "{}", a.body);
        let before = metric(&a.body, "facile_requests_total{status=\"2xx\"}");
        assert_eq!(get(rt, "/").status, 200);
        let a = from(rt, "203.0.113.9", "/internal/metrics", &bearer);
        assert_eq!(metric(&a.body, "facile_requests_total{status=\"2xx\"}"), before + 1.0);
        // With a token, this machine needs it too.
        assert_eq!(from(rt, "127.0.0.1", "/internal/metrics", &[]).status, 403);
        assert_eq!(from(rt, "127.0.0.1", "/internal/metrics", &[("authorization", "Bearer un-jeton-de-plus-de-seizf")]).status, 403);
        assert_eq!(from(rt, "127.0.0.1", "/internal/metrics", &[("authorization", "Bearer un-jeton")]).status, 403);
        assert_eq!(get(rt, "/metrics").status, 404);
    });
    // As the engine runs it: the same counters, whichever worker answers.
    with_service("metrics-service", &[("app.ry", WITH_TOKEN)], |service| {
        fn count(service: &mut dyn facile::server::Service) -> f64 {
            let mut out = Vec::new();
            service.handle(&request("GET", "/internal/metrics", &[("authorization", "Bearer un-jeton-de-plus-de-seize")], ""), &mut out);
            let (status, _, body) = parse_response(&out);
            assert_eq!(status, 200, "{body}");
            metric(&body, "facile_request_duration_seconds_count")
        }
        let before = count(service);
        // Two requests sent one after the other on a connection are two requests.
        let mut out = Vec::new();
        service.handle(&request("GET", "/", &[], ""), &mut out);
        service.handle(&request("GET", "/nowhere", &[], ""), &mut out);
        assert_eq!(count(service), before + 2.0);
    });
}

#[test]
fn the_api_is_documented_from_its_routes() {
    let _alone = alone();
    with_folder("operations", None, |rt| {
        let a = get(rt, "/openapi.json");
        assert_eq!((a.status, a.header("content-type")), (200, Some("application/json")));
        let d = json(&a);
        assert_eq!(d["openapi"], "3.1.0");
        assert_eq!(d["info"], serde_json::json!({"title": "Tasks API", "version": "2.0.0", "description": "The tasks, as JSON."}));
        let paths = d["paths"].as_object().unwrap();

        // The six routes of the resource, with the schema of its model.
        let list = &paths["/api/tasks"]["get"];
        assert_eq!(list["summary"], "List the tasks rows");
        assert_eq!(list["tags"], serde_json::json!(["tasks"]));
        let names: Vec<&str> = list["parameters"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["limit", "offset", "order", "q", "page", "per_page", "title", "done", "priority", "kind", "mail"]);
        assert_eq!(list["responses"]["200"]["content"]["application/json"]["schema"]["items"]["$ref"], "#/components/schemas/tasks");
        let create = &paths["/api/tasks"]["post"];
        assert_eq!(create["requestBody"]["content"]["application/json"]["schema"]["$ref"], "#/components/schemas/tasks");
        assert!(create["responses"]["201"].is_object() && create["responses"]["422"].is_object());
        let one = paths["/api/tasks/{id}"].as_object().unwrap();
        assert_eq!(one.keys().collect::<Vec<_>>(), ["get", "put", "patch", "delete"]);
        assert_eq!(
            one["get"]["parameters"],
            serde_json::json!([{"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}])
        );
        assert!(one["delete"]["responses"]["204"].is_object());
        // `describe` on a route of a resource changes what it says.
        assert_eq!(one["delete"]["summary"], "Forget a task");
        assert_eq!(one["delete"]["tags"], serde_json::json!(["tasks"]));

        // The schema: the types and the rules of the fields.
        let schema = &d["components"]["schemas"]["tasks"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], serde_json::json!(["title"]));
        let p = &schema["properties"];
        assert_eq!(p["id"], serde_json::json!({"type": "integer", "readOnly": true}));
        assert_eq!(p["title"], serde_json::json!({"type": "string", "minLength": 2, "maxLength": 120}));
        assert_eq!(p["done"], serde_json::json!({"type": "boolean", "default": false}));
        assert_eq!(p["priority"], serde_json::json!({"type": ["integer", "null"], "minimum": 1, "maximum": 5}));
        assert_eq!(p["kind"], serde_json::json!({"type": ["string", "null"], "enum": ["home", "work"]}));
        assert_eq!(p["mail"], serde_json::json!({"type": ["string", "null"], "format": "email", "description": "Unique"}));
        assert_eq!(p["created_at"], serde_json::json!({"type": "string", "format": "date-time", "readOnly": true}));

        // The other routes, with their path parameters and what `describe` says.
        assert_eq!(paths["/"]["get"], serde_json::json!({"responses": {"200": {"description": "OK"}}}));
        let stats = &paths["/stats"]["get"];
        assert_eq!(
            stats,
            &serde_json::json!({"summary": "Statistics", "tags": ["stats"], "responses": {"200": {"description": "How many tasks"}}})
        );
        let user = &paths["/users/{id}"]["get"];
        assert_eq!(user["summary"], "A user");
        assert_eq!(user["parameters"], serde_json::json!([{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}]));
        let search = &paths["/search"]["get"];
        assert_eq!(search["description"], "Every task that holds the words.");
        assert_eq!(search["tags"], serde_json::json!(["tasks"]));
        assert_eq!(search["deprecated"], true);
        assert_eq!(search["parameters"][0]["name"], "q");
        assert_eq!(search["parameters"][0]["description"], "The words to search");
        assert_eq!(
            search["responses"]["200"]["content"]["application/json"]["schema"],
            serde_json::json!({"type": "array", "items": {"$ref": "#/components/schemas/tasks"}})
        );
        // The health check and the metrics are documented.
        assert_eq!(paths["/health"]["get"]["summary"], "Health check");
        assert_eq!(paths["/health"]["get"]["tags"], serde_json::json!(["operations"]));
        assert!(paths["/health"]["get"]["responses"]["503"].is_object());
        assert_eq!(paths["/metrics"]["get"]["summary"], "Prometheus metrics");
        // Left out: hidden routes, the rest of a path, `:any` without a
        // description, the documentation itself, the manifest and the worker.
        for absent in ["/boom", "/files/{path}", "/anything", "/openapi.json", "/docs", "/manifest.webmanifest", "/sw.js"] {
            assert!(!paths.contains_key(absent), "{absent}");
        }

        // The document is the same each time: kept by the cache of pure responses.
        assert_eq!(get(rt, "/openapi.json").body, a.body);

        // Swagger UI, with its own policy in place of the shield's.
        let a = get(rt, "/docs");
        assert_eq!((a.status, a.header("content-type")), (200, Some("text/html; charset=utf-8")));
        assert!(a.body.contains("<title>Tasks API</title>"), "{}", a.body);
        assert!(a.body.contains("https://cdn.jsdelivr.net/npm/swagger-ui-dist@"));
        assert!(a.body.contains("url:\"/openapi.json\""));
        let policies = a.all("content-security-policy");
        assert_eq!(policies.len(), 1, "{policies:?}");
        let inline = facile::csp::inline_scripts(&a.body);
        assert_eq!(inline.len(), 1);
        assert!(
            policies[0].contains(&format!("script-src https://cdn.jsdelivr.net {}", facile::csp::hash_source(inline[0]))),
            "{}",
            policies[0]
        );
        assert!(policies[0].contains("style-src https://cdn.jsdelivr.net 'unsafe-inline'"));
        // The other headers of the shield stay.
        assert_eq!(a.header("x-content-type-options"), Some("nosniff"));
        // Given again from the cache, with the same policy.
        let again = get(rt, "/docs");
        assert_eq!(again.all("content-security-policy"), policies);
        // The policy of the other responses did not change.
        let other = get(rt, "/stats");
        assert_eq!(other.all("content-security-policy").len(), 1);
        assert!(other.header("content-security-policy").unwrap().contains("script-src 'self' 'wasm-unsafe-eval';"));
    });
}

#[test]
fn the_documentation_has_its_options() {
    const APP: &str = r#"
fn home(req) = "ok"
fn other(req) = "ok"

app("Notes")
  |> on_get("/" home)
  |> route(:any "/hook" other)
  |> route(:options "/" other)
  |> describe(:any "/hook" {summary: "A hook" responses: {"202": "Taken"}})
  |> api_docs({path: "/api/schema.json" docs: "/api/docs"})
"#;
    with_app("docs-options", &[("app.ry", APP)], |rt| {
        let a = get(rt, "/api/schema.json");
        let d = json(&a);
        // Without a title: the name of the application.
        assert_eq!(d["info"], serde_json::json!({"title": "Notes", "version": "1.0.0"}));
        assert!(d.get("components").is_none());
        let hook = d["paths"]["/hook"].as_object().unwrap();
        assert_eq!(hook.keys().collect::<Vec<_>>(), ["get", "post", "put", "patch", "delete"]);
        assert_eq!(hook["post"]["responses"], serde_json::json!({"202": {"description": "Taken"}}));
        assert_eq!(d["paths"]["/"].as_object().unwrap().keys().collect::<Vec<_>>(), ["get"]);
        let a = get(rt, "/api/docs");
        assert!(a.body.contains("url:\"/api/schema.json\""), "{}", a.body);
        // Without a security middleware, the page still restricts itself.
        assert_eq!(a.all("content-security-policy").len(), 1);
        assert_eq!(get(rt, "/openapi.json").status, 404);
        assert_eq!(get(rt, "/docs").status, 404);
    });
    const WITHOUT_PAGE: &str = r#"
fn home(req) = "ok"
app("Notes") |> on_get("/" home) |> api_docs("Notes API" {docs: false})
"#;
    with_app("docs-without-page", &[("app.ry", WITHOUT_PAGE)], |rt| {
        assert_eq!(json(&get(rt, "/openapi.json"))["info"]["title"], "Notes API");
        assert_eq!(get(rt, "/docs").status, 404);
    });
}

#[test]
fn what_is_asked_wrongly_says_what_to_write() {
    let app = |rest: &str| format!("fn home(req) = \"ok\"\napp(\"Wrong\") |> on_get(\"/\" home) |> {rest}\n");
    for (name, rest, expected) in [
        ("describe-missing", "describe(:get \"/stats\" {summary: \"Statistics\"})", "has no route `GET /stats` yet"),
        ("describe-method", "describe(:post \"/\" {summary: \"Home\"})", "has no route `POST /` yet"),
        ("describe-option", "describe(:get \"/\" {sumary: \"Home\"})", "`sumary` is not one of its options: summary, description, tags"),
        ("describe-type", "describe(:get \"/\" {summary: 3})", "`summary` must be a text, not 3"),
        ("describe-value", "describe(:get \"/\" 3)", "the description is a record"),
        ("health-path", "health(\"health\")", "the path is a text that starts with `/`"),
        ("health-param", "health(\"/health/:id\")", "without parameters"),
        ("metrics-option", "metrics(\"/metrics\" {secret: \"x\"})", "`secret` is not one of its options: token"),
        ("docs-option", "api_docs(\"API\" {route: \"/x\"})", "`route` is not one of its options: path, docs, version, description"),
        ("docs-path", "api_docs(\"API\" {docs: \"docs\"})", "`docs` must be a path or false"),
        ("docs-title", "api_docs(3)", "argument 2 must be a Text"),
        ("pwa-option", "pwa({nom: \"X\"})", "`nom` is not one of its options: name, short_name"),
        ("pwa-list", "pwa({icons: \"/icon.png\"})", "`icons` must be a list"),
        ("pwa-icon", "pwa({icons: [\"/icon.png\"]})", "an icon is a record with its address"),
        ("pwa-value", "pwa(\"Tasks\")", "the options are a record"),
        ("pwa-shortcut", "pwa({shortcuts: [{name: \"New\"}]})", "a shortcut is a record with its name and its page"),
        ("pwa-shortcut-icon", "pwa({shortcuts: [{name: \"New\" url: \"/new\" icons: [3]}]})", "an icon is a record with its address"),
        ("pwa-screenshot", "pwa({screenshots: [{src: \"/a.png\"}]})", "a screenshot is a record with its address and its size"),
        ("not-an-app", "settings({})\n{name: \"x\"} |> health()", "the first argument must be an application"),
    ] {
        let said = load_error(name, &[("app.ry", &app(rest))]);
        assert!(said.contains(expected), "{rest}: `{expected}` in:\n{said}");
    }
}

#[test]
fn an_application_is_installable_and_works_offline() {
    let _alone = alone();
    with_folder("operations", None, |rt| {
        // The manifest.
        let a = get(rt, "/manifest.webmanifest");
        assert_eq!((a.status, a.header("content-type")), (200, Some("application/manifest+json")));
        assert_eq!(a.header("cache-control"), Some("no-cache"));
        let m = json(&a);
        assert_eq!(m["name"], "My tasks");
        assert_eq!(m["short_name"], "Tasks");
        assert_eq!(m["description"], "Tasks, offline too.");
        assert_eq!(m["start_url"], "/");
        assert_eq!(m["display"], "standalone");
        assert_eq!(m["theme_color"], "#6d4aff");
        assert_eq!(m["background_color"], "#0b0b12");
        assert_eq!(m["categories"], serde_json::json!(["productivity"]));
        // Without icons: Facile's, which the server serves.
        let icons = m["icons"].as_array().unwrap();
        assert_eq!(icons.len(), 3);
        assert_eq!(
            icons[0],
            serde_json::json!({"src": "/_facile/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any"})
        );
        assert_eq!(icons[2]["purpose"], "maskable");
        for icon in icons.iter().map(|i| i["src"].as_str().unwrap()).chain(["/_facile/apple-touch-icon.png"]) {
            let a = get(rt, icon);
            assert_eq!((a.status, a.header("content-type")), (200, Some("image/png")), "{icon}");
        }

        // The service worker.
        let a = get(rt, "/sw.js");
        assert_eq!((a.status, a.header("content-type")), (200, Some("text/javascript; charset=utf-8")));
        assert_eq!(a.header("cache-control"), Some("no-cache"));
        let w = &a.body;
        assert!(w.contains("const PREFIX = \"my-tasks-\";"), "{w}");
        assert!(w.contains("const CACHE = \"my-tasks-"));
        assert!(w.contains("const OFFLINE = \"/\";"));
        let line = |name: &str| w.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("{name}")).to_string();
        let precache = line("const PRECACHE");
        assert!(precache.starts_with("const PRECACHE = [\"/\",\"/_facile/facile.css\",\"/_facile/theme."), "{precache}");
        assert!(
            precache
                .ends_with("\"/_facile/icon-192.png\",\"/_facile/icon-512.png\",\"/_facile/icon-maskable-512.png\",\"/static/site.css\"];"),
            "{precache}"
        );
        // Everything saved at installation exists: one missing file would cancel it.
        for url in precache.trim_start_matches("const PRECACHE = ").trim_end_matches(';').trim_matches(['[', ']']).split(',') {
            assert_eq!(get(rt, url.trim_matches('"')).status, 200, "{url}");
        }
        // The REST API, the health check and the metrics always come from the network.
        assert_eq!(line("const NETWORK_ONLY"), "const NETWORK_ONLY = [\"/api/tasks\",\"/health\",\"/metrics\",\"/stats\"];");
        // Without accounts, no page of theirs to keep out of the cache.
        assert_eq!(line("const ACCOUNT_PAGES"), "const ACCOUNT_PAGES = [];");
        assert!(w.contains("request.mode === \"navigate\"") && w.contains("caches.match(OFFLINE)"));
        assert!(!w.contains("__"), "every placeholder is replaced");

        // Every page links them, and the shield's policy allows the registration.
        let a = get(rt, "/plain");
        for part in [
            "<link rel=\"manifest\" href=\"/manifest.webmanifest\">",
            "<meta name=\"theme-color\" content=\"#6d4aff\">",
            "<meta name=\"mobile-web-app-capable\" content=\"yes\">",
            "<meta name=\"apple-mobile-web-app-title\" content=\"Tasks\">",
            "<link rel=\"apple-touch-icon\" href=\"/_facile/apple-touch-icon.png\">",
            "<script>if(\"serviceWorker\"in navigator)addEventListener(\"load\",()=>navigator.serviceWorker.register(\"/sw.js\"))</script>",
        ] {
            assert!(a.body.contains(part), "{part} in {}", a.body);
        }
        let policies = a.all("content-security-policy");
        assert_eq!(policies.len(), 1);
        let inline = facile::csp::inline_scripts(&a.body);
        assert_eq!(inline.len(), 1);
        assert!(
            policies[0].contains(&format!("script-src 'self' 'wasm-unsafe-eval' {};", facile::csp::hash_source(inline[0]))),
            "{}",
            policies[0]
        );
        assert!(!policies[0].contains("unsafe-inline' 'sha256"));
        assert!(a.header("x-facile-csp").is_none());
        // A page may stay out of it.
        let a = get(rt, "/press");
        assert!(!a.body.contains("manifest") && !a.body.contains("serviceWorker"), "{}", a.body);
    });
}

#[test]
fn the_icon_of_an_iphone_is_the_one_of_its_size() {
    const APP: &str = r##"
fn home(req) = page({title: "Home"} [h1("Hello")])

app("Icons")
  |> on_get("/" home)
  |> pwa({icons: [
    {src: "/icon-180.png" sizes: "180x180"}
    {src: "/icon-512.png" sizes: "512x512"}
  ]})
"##;
    with_app("pwa-iphone", &[("app.ry", APP)], |rt| {
        let a = get(rt, "/");
        assert!(a.body.contains("<link rel=\"apple-touch-icon\" href=\"/icon-180.png\">"), "{}", a.body);
    });
}

#[test]
fn an_installable_application_in_several_languages() {
    const APP: &str = r##"
fn home(req) = page({title: "Accueil" lang: req.params.lang theme_color: "#111111"} [h1("Bonjour")])
fn root(req) = page({title: "Home"}, [h1("Hello")])
fn other(req) = page({title: "Other" manifest: "/mine.webmanifest"} [h1("Other")])
fn odd(req) = page({title: "Odd" lang: "a/b"} [h1("Odd")])

app("Langues")
  |> on_get("/" root)
  |> on_get("/other" other)
  |> on_get("/odd" odd)
  |> on_get("/:lang/" home)
  |> pwa({
    start_url: "/:lang/"
    lang: "en"
    icons: [
      {src: "/icon-192.png" sizes: "192x192"}
      {src: "/icon-512.png" sizes: "512x512" type: "image/png"}
      {src: "/icon.svg" purpose: :maskable}
      {src: "https://cdn.example/icon.png" sizes: "64x64"}
    ]
    offline: "/offline"
    dir: "ltr"
    shortcuts: [{name: "Guide" url: "/:lang/guide" description: "The guide" icons: [{src: "/icon-192.png" sizes: "192x192"}]}]
    screenshots: [{src: "/phone.png" sizes: "780x1688" form_factor: :narrow label: "Home"} {src: "/wide.webp" sizes: "1280x800"}]
  })
"##;
    with_app("pwa-langs", &[("app.ry", APP)], |rt| {
        // Each language has its manifest: the application opens in the language it was installed from.
        let m = json(&get(rt, "/fr/manifest.webmanifest"));
        assert_eq!(m["start_url"], "/fr/");
        assert_eq!(m["name"], "Langues");
        assert_eq!(json(&get(rt, "/pt-BR/manifest.webmanifest"))["start_url"], "/pt-BR/");
        assert_eq!(json(&get(rt, "/manifest.webmanifest"))["start_url"], "/en/");
        assert_eq!(get(rt, "/a%22b/manifest.webmanifest").status, 404);
        assert_eq!(
            m["icons"],
            serde_json::json!([
                {"src": "/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any"},
                {"src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any"},
                {"src": "/icon.svg", "sizes": "any", "type": "image/svg+xml", "purpose": "maskable"},
                {"src": "https://cdn.example/icon.png", "sizes": "64x64", "type": "image/png", "purpose": "any"},
            ])
        );
        assert_eq!(m["dir"], "ltr");
        // A shortcut follows the language too.
        assert_eq!(
            m["shortcuts"],
            serde_json::json!([{
                "name": "Guide", "url": "/fr/guide", "description": "The guide",
                "icons": [{"src": "/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any"}],
            }])
        );
        assert_eq!(
            m["screenshots"],
            serde_json::json!([
                {"src": "/phone.png", "sizes": "780x1688", "type": "image/png", "form_factor": "narrow", "label": "Home"},
                {"src": "/wide.webp", "sizes": "1280x800", "type": "image/webp"},
            ])
        );
        let a = get(rt, "/fr/");
        assert!(a.body.contains("<link rel=\"manifest\" href=\"/fr/manifest.webmanifest\">"), "{}", a.body);
        // The largest icon that is not cut to a mask, for the home screen of an iPhone.
        assert!(a.body.contains("<link rel=\"apple-touch-icon\" href=\"/icon-512.png\">"));
        // The page's own colour stays.
        assert!(a.body.contains("<meta name=\"theme-color\" content=\"#111111\">") && !a.body.contains("#000000"));
        // Without a security middleware there is no policy, and nothing of it leaks.
        assert!(a.header("content-security-policy").is_none() && a.header("x-facile-csp").is_none(), "{:?}", a.headers);
        // A page without a language is in the language of the application.
        assert!(get(rt, "/").body.contains("<link rel=\"manifest\" href=\"/en/manifest.webmanifest\">"));
        // A page with its own manifest keeps it.
        let a = get(rt, "/other");
        assert!(
            a.body.contains("<link rel=\"manifest\" href=\"/mine.webmanifest\">") && !a.body.contains("/manifest.webmanifest\""),
            "{}",
            a.body
        );
        // A language that cannot be in an address: the manifest of the application's.
        assert!(get(rt, "/odd").body.contains("<link rel=\"manifest\" href=\"/manifest.webmanifest\">"));
        // The start page changes with the language: the worker saves the offline page instead.
        let w = get(rt, "/sw.js").body;
        assert!(w.contains("const OFFLINE = \"/offline\";"), "{w}");
        assert!(w.contains("const PRECACHE = [\"/offline\",\"/_facile/facile.css\""), "{w}");
        assert!(w.contains("\"/icon-192.png\",\"/icon-512.png\",\"/icon.svg\"];"), "{w}");
        assert!(w.contains("const PREFIX = \"langues-\";"));
    });
}

#[test]
fn a_mounted_application_keeps_its_operations_for_itself() {
    const APP: &str = r#"
fn home(req) = "ok"
api = app("API") |> on_get("/" home) |> health() |> metrics() |> api_docs("API") |> pwa()
app("Site") |> on_get("/" home) |> mount("/api" api) |> health("/healthz")
"#;
    with_app("ops-mounted", &[("app.ry", APP)], |rt| {
        assert_eq!(get(rt, "/healthz").status, 200);
        for path in ["/health", "/api/health", "/api/metrics", "/metrics", "/openapi.json", "/api/openapi.json", "/sw.js"] {
            assert_eq!(get(rt, path).status, 404, "{path}");
        }
        assert_eq!(
            rt.routes,
            [("GET".to_string(), "/".to_string()), ("GET".to_string(), "/api".to_string()), ("GET".to_string(), "/healthz".to_string())]
        );
    });
}
