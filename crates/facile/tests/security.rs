//! Security, as in production: the shield and its presets, the automatic
//! bans, and `mw.idempotency`.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Once;

use facile::runtime::{self, Global, Runtime};
use facile::testing::{parse_response, request};

fn apps() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps")
}

fn global() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        runtime::set_global(Global { root: apps(), entry: apps().join("shield/strict.ry"), production: true, lang: "en".into() });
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

/// A request from the address `peer`.
fn from(rt: &mut Runtime, peer: &str, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut req = request(method, target, headers, body);
    req.peer = Some(peer.parse::<IpAddr>().unwrap());
    let (status, headers, body) = parse_response(&rt.respond(&req));
    Answer { status, headers, body }
}

fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    from(rt, "192.0.2.1", method, target, headers, body)
}

fn get(rt: &mut Runtime, target: &str) -> Answer {
    send(rt, "GET", target, &[], "")
}

const JSON: (&str, &str) = ("content-type", "application/json");
const CROSS_SITE: (&str, &str) = ("sec-fetch-site", "cross-site");
const DEFAULT_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data: https:; connect-src 'self'; media-src 'self' blob: https:; worker-src 'self' blob:; object-src 'none'; frame-ancestors 'self'; base-uri 'self'; form-action 'self'";

#[test]
fn the_shield_without_options_is_the_one_it_was() {
    for app in ["shield/defaut.ry", "shield/vide.ry", "shield/recommande.ry"] {
        with_app(app, |rt| {
            let a = get(rt, "/");
            assert_eq!((a.status, a.body.as_str()), (200, "ok"));
            // Its headers, in their order, with their values.
            let expected = [
                ("content-type", "text/plain; charset=utf-8"),
                ("content-security-policy", DEFAULT_CSP),
                ("x-content-type-options", "nosniff"),
                ("x-frame-options", "SAMEORIGIN"),
                ("referrer-policy", "strict-origin-when-cross-origin"),
                ("permissions-policy", "camera=(), microphone=(), geolocation=()"),
                ("cross-origin-opener-policy", "same-origin"),
                ("strict-transport-security", "max-age=31536000; includeSubDomains"),
            ];
            let got: Vec<(&str, &str)> = a.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            assert_eq!(&got[..expected.len()], &expected[..]);
            let rest: Vec<&str> = got[expected.len()..].iter().map(|(k, _)| *k).collect();
            assert_eq!(rest, ["x-request-id", "date", "content-length"]);
            // Its refusals.
            assert_eq!(get(rt, "/?q=1%27%20UNION%20SELECT%20x").status, 403);
            assert_eq!(get(rt, "/.env").status, 404);
            assert_eq!(send(rt, "GET", "/", &[("user-agent", "sqlmap/1.7")], "").status, 404);
            assert_eq!(send(rt, "POST", "/", &[CROSS_SITE], "").status, 403);
            // The firewall reads the headers too (Log4Shell came in a `User-Agent`), but not the secrets.
            assert_eq!(send(rt, "GET", "/", &[("user-agent", "${jndi:ldap://x}")], "").status, 403);
            assert_eq!(send(rt, "GET", "/", &[("referer", "https://x.example/?q=<script>")], "").status, 403);
            assert_eq!(send(rt, "GET", "/", &[("cookie", "note=<script>"), ("authorization", "Bearer ../x")], "").status, 200);
            assert_eq!(
                send(rt, "GET", "/", &[("user-agent", "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0")], "")
                    .status,
                200
            );
            // What it leaves alone: the kinds of bodies, their size, plain HTTP.
            assert_eq!(send(rt, "POST", "/", &[("content-type", "text/plain")], &"x".repeat((1 << 20) + 1)).status, 200);
            assert_eq!(send(rt, "GET", "/", &[("x-forwarded-proto", "http")], "").status, 200);
            // 300 requests a minute for an address, not one more.
            for n in 0..292 {
                assert_eq!(from(rt, "192.0.2.77", "GET", "/", &[], "").status, 200, "{n}");
            }
            // The refusals as they always were: `{"error": ...}`, and a robot is told nothing.
            let a = get(rt, "/?q=%3Cscript%3E");
            assert_eq!(
                (a.status, a.header("content-type"), a.body.as_str()),
                (403, Some("application/json"), "{\"error\":\"request refused by the firewall\"}")
            );
            let a = from(rt, "192.0.2.80", "POST", "/", &[CROSS_SITE], "");
            assert_eq!(a.body, "{\"error\":\"cross-site request refused\"}");
            let a = from(rt, "192.0.2.80", "GET", "/wp-admin", &[], "");
            assert_eq!((a.status, a.header("content-type"), a.body.as_str()), (404, Some("text/plain; charset=utf-8"), "Not Found"));
            for _ in 0..8 {
                assert_eq!(from(rt, "192.0.2.78", "GET", "/", &[], "").status, 200);
            }
            for _ in 0..8 {
                assert_eq!(from(rt, "192.0.2.77", "GET", "/", &[], "").status, 200);
            }
            let a = from(rt, "192.0.2.77", "GET", "/", &[], "");
            assert_eq!(a.status, 429);
            // Refused requests are not banned for it, and nothing is printed.
            for _ in 0..30 {
                assert_eq!(from(rt, "192.0.2.79", "GET", "/?q=%3Cscript%3E", &[], "").status, 403);
            }
            assert_eq!(from(rt, "192.0.2.79", "GET", "/", &[], "").status, 200);
            assert_eq!(rt.take_log(), "");
        });
    }
}

#[test]
fn the_strict_shield() {
    with_app("shield/strict.ry", |rt| {
        let a = get(rt, "/");
        assert_eq!((a.status, a.body.as_str()), (200, "ok"));
        assert_eq!(a.header("x-frame-options"), Some("DENY"));
        assert_eq!(a.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(a.header("cross-origin-embedder-policy"), Some("require-corp"));
        assert_eq!(a.header("strict-transport-security"), Some("max-age=31536000; includeSubDomains"));
        let csp = a.header("content-security-policy").unwrap();
        assert!(csp.contains("frame-ancestors 'none'") && csp.contains("'wasm-unsafe-eval'"), "{csp}");
        assert!(a.header("x-request-id").is_some());
        // Plain HTTP is sent to HTTPS.
        let a = send(rt, "GET", "/entre?x=1", &[("x-forwarded-proto", "http")], "");
        assert_eq!((a.status, a.header("location")), (308, Some("https://localhost/entre?x=1")));
        // The firewall reads the headers too, but not the secrets.
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "${jndi:ldap://x/a}")], "").status, 403);
        assert_eq!(send(rt, "GET", "/", &[("x-api-version", "1 UNION SELECT 2")], "").status, 403);
        assert_eq!(send(rt, "GET", "/", &[("cookie", "note=<script>"), ("authorization", "Bearer ../x")], "").status, 200);
        assert_eq!(
            send(rt, "GET", "/", &[("user-agent", "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0")], "").status,
            200
        );
        assert_eq!(get(rt, "/?q=1%27%20UNION%20SELECT%20x").status, 403);
        assert_eq!(get(rt, "/.env").status, 404);
        // Forms sent by another site.
        assert_eq!(send(rt, "POST", "/ecrire", &[CROSS_SITE, JSON], "{}").status, 403);
        // Bodies: JSON or a form, of 1 MiB at most.
        assert_eq!(send(rt, "POST", "/ecrire", &[JSON], "{}").status, 200);
        assert_eq!(send(rt, "POST", "/ecrire", &[("content-type", "application/vnd.api+json; charset=utf-8")], "{}").status, 200);
        assert_eq!(send(rt, "POST", "/ecrire", &[("content-type", "application/x-www-form-urlencoded")], "a=1").status, 200);
        assert_eq!(send(rt, "POST", "/ecrire", &[("content-type", "multipart/form-data; boundary=x")], "--x--").status, 200);
        assert_eq!(send(rt, "POST", "/ecrire", &[], "").status, 200);
        let a = send(rt, "POST", "/ecrire", &[("content-type", "text/plain")], "bonjour");
        assert_eq!((a.status, a.body.as_str()), (415, "{\"error\":\"unsupported content type\"}"));
        assert_eq!(send(rt, "POST", "/ecrire", &[], "sans type").status, 415);
        assert_eq!(send(rt, "POST", "/ecrire", &[("content-type", "application/jsonx")], "{}").status, 415);
        assert_eq!(send(rt, "POST", "/ecrire", &[JSON], &format!("\"{}\"", "x".repeat(1 << 20))).status, 413);
        assert_eq!(send(rt, "POST", "/ecrire", &[JSON], &format!("\"{}\"", "x".repeat((1 << 20) - 2))).status, 200);
        // Cookies stay on the site unless they say otherwise.
        assert_eq!(get(rt, "/entre").header("set-cookie"), Some("session=abc; Path=/; HttpOnly; SameSite=Strict; Secure"));
        assert_eq!(get(rt, "/souple").header("set-cookie"), Some("theme=sombre; Path=/; HttpOnly; SameSite=Lax; Secure"));
        // A line for each refusal, with who was refused.
        let log = rt.take_log();
        for line in [
            "shield: waf refused GET / (403) from 192.0.2.1\n",
            "shield: waf refused GET /?q=1%27%20UNION%20SELECT%20x (403) from 192.0.2.1\n",
            "shield: block_bots refused GET /.env (404) from 192.0.2.1\n",
            "shield: csrf refused POST /ecrire (403) from 192.0.2.1\n",
            "shield: content_type refused POST /ecrire (415) from 192.0.2.1\n",
            "shield: body_limit refused POST /ecrire (413) from 192.0.2.1\n",
        ] {
            assert!(log.contains(line), "{line} in {log}");
        }
        assert_eq!(log.lines().count(), 9, "{log}");
    });
}

#[test]
fn the_strict_shield_limits_and_bans() {
    with_app("shield/strict.ry", |rt| {
        // 150 requests a minute for an address.
        for n in 0..150 {
            assert_eq!(from(rt, "198.51.100.1", "GET", "/", &[], "").status, 200, "{n}");
        }
        let a = from(rt, "198.51.100.1", "GET", "/", &[], "");
        assert_eq!(a.status, 429);
        assert!(a.header("retry-after").is_some());
        assert_eq!(from(rt, "198.51.100.2", "GET", "/", &[], "").status, 200);
        // Twenty refusals within a minute: the address is refused for a quarter of an hour.
        for n in 0..20 {
            assert_eq!(from(rt, "198.51.100.3", "GET", "/?q=%3Cscript%3E", &[], "").status, 403, "{n}");
        }
        let a = from(rt, "198.51.100.3", "GET", "/", &[], "");
        assert_eq!((a.status, a.body.as_str()), (403, "{\"error\":\"too many refused requests: try again later\"}"));
        assert!(a.header("retry-after").is_some_and(|s| s.parse::<u64>().is_ok_and(|s| (890..=900).contains(&s))), "{:?}", a.headers);
        assert_eq!(a.header("x-frame-options"), Some("DENY"));
        assert_eq!(from(rt, "198.51.100.4", "GET", "/", &[], "").status, 200);
        // What the handlers refuse counts too (wrong passwords, say).
        for _ in 0..19 {
            assert_eq!(from(rt, "198.51.100.5", "GET", "/interdit", &[], "").body, "{\"error\":\"non\"}");
        }
        assert_eq!(from(rt, "198.51.100.5", "GET", "/", &[], "").status, 200);
        assert_eq!(from(rt, "198.51.100.5", "GET", "/interdit", &[], "").body, "{\"error\":\"non\"}");
        assert_eq!(from(rt, "198.51.100.5", "GET", "/", &[], "").status, 403);
        let log = rt.take_log();
        assert!(log.contains("shield: rate_limit refused GET / (429) from 198.51.100.1\n"), "{log}");
        assert!(log.contains("shield: auto_ban refused GET / (403) from 198.51.100.3\n"), "{log}");
        assert!(log.contains("shield: auto_ban refused GET / (403) from 198.51.100.5\n"), "{log}");
    });
}

#[test]
fn the_shield_of_an_api() {
    with_app("shield/api.ry", |rt| {
        let a = get(rt, "/");
        assert_eq!((a.status, a.body.as_str()), (200, "{\"ok\":true}"));
        assert_eq!(
            a.header("content-security-policy"),
            Some("default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        );
        assert_eq!(a.header("cache-control"), Some("no-store"));
        assert_eq!(a.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(a.header("x-frame-options"), Some("DENY"));
        assert_eq!(a.header("cross-origin-embedder-policy"), None);
        assert!(a.header("x-request-id").is_some());
        // Tokens, not cookies: no check of the site a request comes from, and no redirection.
        assert_eq!(send(rt, "POST", "/", &[CROSS_SITE, JSON], "{}").status, 200);
        assert_eq!(send(rt, "GET", "/", &[("x-forwarded-proto", "http")], "").status, 200);
        // JSON only, of 1 MiB at most.
        assert_eq!(send(rt, "POST", "/", &[("content-type", "application/x-www-form-urlencoded")], "a=1").status, 415);
        assert_eq!(send(rt, "POST", "/", &[("content-type", "text/plain")], "{}").status, 415);
        assert_eq!(send(rt, "POST", "/", &[JSON], "").status, 200);
        assert_eq!(send(rt, "POST", "/", &[JSON], &format!("\"{}\"", "x".repeat(1 << 20))).status, 413);
        // The firewall (the headers too) and the robots, as usual.
        assert_eq!(get(rt, "/?q=1%27%20UNION%20SELECT%20x").status, 403);
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "nikto")], "").status, 404);
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "${jndi:ldap://x/a}")], "").status, 403);
        assert_eq!(rt.take_log(), "");
    });
}

#[test]
fn the_shield_changed_by_its_options() {
    with_app("shield/options.ry", |rt| {
        // Without the robots' check, the cross-site check and the request ids.
        let a = from(rt, "203.0.113.1", "GET", "/", &[("user-agent", "sqlmap/1.7")], "");
        assert_eq!((a.status, a.body.as_str()), (200, "ok"));
        assert_eq!(a.header("x-request-id"), None);
        assert_eq!(from(rt, "203.0.113.1", "POST", "/ecrire", &[CROSS_SITE], "").status, 200);
        // The policy given, the other headers as they are.
        assert_eq!(a.header("content-security-policy"), Some("default-src 'self'"));
        assert_eq!(a.header("x-frame-options"), Some("SAMEORIGIN"));
        // The firewall stays.
        assert_eq!(from(rt, "203.0.113.2", "GET", "/?q=%3Cscript%3E", &[], "").status, 403);
        // A body limit, and a limit of 3 requests a minute.
        assert_eq!(from(rt, "203.0.113.3", "POST", "/ecrire", &[], "0123456789").status, 200);
        assert_eq!(from(rt, "203.0.113.3", "POST", "/ecrire", &[], "0123456789a").status, 413);
        assert_eq!(from(rt, "203.0.113.3", "GET", "/", &[], "").status, 200);
        assert_eq!(from(rt, "203.0.113.3", "GET", "/", &[], "").status, 429);
        assert_eq!(
            rt.take_log(),
            "shield: waf refused GET /?q=%3Cscript%3E (403) from 203.0.113.2\n\
             shield: body_limit refused POST /ecrire (413) from 203.0.113.3\n\
             shield: rate_limit refused GET / (429) from 203.0.113.3\n"
        );
    });
}

#[test]
fn limits_are_counted_by_all_the_workers() {
    // Two workers of the same application, three requests a minute for an
    // address: the fourth is refused, whichever worker it reaches.
    let visit = |rt: &mut Runtime| from(rt, "203.0.113.40", "GET", "/", &[], "").status;
    with_app("shield/options.ry", move |rt| assert_eq!((visit(rt), visit(rt)), (200, 200)));
    with_app("shield/options.ry", move |rt| assert_eq!((visit(rt), visit(rt)), (200, 429)));
}

// ----- mw.idempotency ----------------------------------------------------

/// The answers kept belong to the whole process, and some tests forget them
/// all: the tests that use them run one after the other.
fn answers_alone() -> std::sync::MutexGuard<'static, ()> {
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(k: &str) -> [(&str, &str); 2] {
    [("idempotency-key", k), JSON]
}

#[test]
fn a_request_sent_again_gets_the_first_answer() {
    let _alone = answers_alone();
    with_app("idempotency/app.ry", |rt| {
        let first = send(rt, "POST", "/payer", &key("commande-1"), r#"{"montant": 10}"#);
        assert_eq!((first.status, first.header("x-caisse"), first.header("idempotent-replayed")), (201, Some("1"), None));
        // Sent again: not run, the same answer, marked.
        for _ in 0..2 {
            let again = send(rt, "POST", "/payer", &key("commande-1"), r#"{"montant": 10}"#);
            assert_eq!((again.status, again.body.as_str()), (201, first.body.as_str()));
            assert_eq!((again.header("x-caisse"), again.header("idempotent-replayed")), (Some("1"), Some("true")));
            assert_eq!(again.header("content-type"), Some("application/json"));
        }
        // Another key, or none: another run.
        let other = send(rt, "POST", "/payer", &key("commande-2"), r#"{"montant": 10}"#);
        assert_ne!(other.body, first.body);
        let a = send(rt, "POST", "/payer", &[JSON], r#"{"montant": 10}"#);
        let b = send(rt, "POST", "/payer", &[JSON], r#"{"montant": 10}"#);
        assert_ne!(a.body, b.body);
        // The same key for another request is a mistake of the client: 422.
        let a = send(rt, "POST", "/payer", &key("commande-1"), r#"{"montant": 99}"#);
        assert_eq!(a.status, 422);
        assert_eq!(a.body, "{\"error\":\"this idempotency key was already used for a different request\"}");
        assert_eq!(a.header("cache-control"), Some("no-store"));
        assert_eq!(send(rt, "POST", "/refuse", &key("commande-1"), r#"{"montant": 10}"#).status, 422);
        assert_eq!(send(rt, "PATCH", "/payer", &key("commande-1"), r#"{"montant": 10}"#).status, 422);
        // Each client has its own keys.
        let hers = [("idempotency-key", "commande-1"), ("authorization", "Bearer celle-d-une-autre"), JSON];
        let a = send(rt, "POST", "/payer", &hers, r#"{"montant": 10}"#);
        assert_eq!((a.status, a.header("idempotent-replayed")), (201, None));
        assert_ne!(a.body, first.body);
        // PATCH too; PUT and the others are not concerned.
        let a = send(rt, "PATCH", "/payer", &key("modif-1"), "{}");
        let b = send(rt, "PATCH", "/payer", &key("modif-1"), "{}");
        assert_eq!((a.body.as_str(), b.header("idempotent-replayed")), (b.body.as_str(), Some("true")));
        let a = send(rt, "PUT", "/payer", &key("remplace-1"), "{}");
        let b = send(rt, "PUT", "/payer", &key("remplace-1"), "{}");
        assert_ne!(a.body, b.body);
        // An error of the server is not an answer: the retry runs.
        for _ in 0..2 {
            let a = send(rt, "POST", "/echoue", &key("plus-tard"), "{}");
            assert_eq!((a.status, a.header("idempotent-replayed")), (503, None));
        }
        // A refusal of the application is one.
        let a = send(rt, "POST", "/refuse", &key("refus-1"), "{}");
        let b = send(rt, "POST", "/refuse", &key("refus-1"), "{}");
        assert_eq!((a.status, b.status, a.body.as_str(), b.header("idempotent-replayed")), (422, 422, b.body.as_str(), Some("true")));
        // A key is 1 to 255 visible characters.
        let long = "k".repeat(256);
        for bad in ["deux mots", long.as_str()] {
            let a = send(rt, "POST", "/payer", &key(bad), "{}");
            assert_eq!(a.status, 400, "{bad}");
            assert!(a.body.contains("Idempotency-Key"), "{}", a.body);
        }
        // A route that does not exist is answered once, like the others.
        assert_eq!(send(rt, "POST", "/nulle-part", &key("perdu"), "{}").status, 404);
        assert_eq!(send(rt, "POST", "/nulle-part", &key("perdu"), "{}").header("idempotent-replayed"), Some("true"));
    });
}

#[test]
fn the_answers_are_shared_by_the_workers() {
    let _alone = answers_alone();
    // Two workers: each loads the application, both know the answers.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    with_app("idempotency/app.ry", move |rt| {
        let a = send(rt, "POST", "/payer", &key("partage-1"), "{}");
        assert_eq!(a.status, 201);
        tx.send(a.body).unwrap();
    });
    let first = rx.recv().unwrap();
    with_app("idempotency/app.ry", move |rt| {
        let a = send(rt, "POST", "/payer", &key("partage-1"), "{}");
        assert_eq!((a.body.as_str(), a.header("idempotent-replayed")), (first.as_str(), Some("true")));
    });
}

#[test]
fn on_one_route_and_for_a_time() {
    let _alone = answers_alone();
    with_app("idempotency/route.ry", |rt| {
        let a = send(rt, "POST", "/court", &key("bref-1"), "{}");
        let b = send(rt, "POST", "/court", &key("bref-1"), "{}");
        assert_eq!((a.status, a.body.as_str(), b.header("idempotent-replayed")), (201, b.body.as_str(), Some("true")));
        // The other routes are not concerned.
        let c = send(rt, "POST", "/libre", &key("bref-1"), "{}");
        let d = send(rt, "POST", "/libre", &key("bref-1"), "{}");
        assert_ne!(c.body, d.body);
        assert_eq!(d.header("idempotent-replayed"), None);
        // Kept one second (`{ttl: 1}`): then the request runs again.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let e = send(rt, "POST", "/court", &key("bref-1"), "{}");
        assert_eq!((e.status, e.header("idempotent-replayed")), (201, None));
        assert_ne!(e.body, a.body);
    });
}

// ----- the other options of the shield -------------------------------------

fn problem(a: &Answer) -> serde_json::Value {
    assert_eq!(a.header("content-type"), Some("application/problem+json"), "{}", a.body);
    assert_eq!(a.header("cache-control"), Some("no-store"));
    serde_json::from_str(&a.body).unwrap_or_else(|e| panic!("{e}: {}", a.body))
}

#[test]
fn refusals_as_problem_json_with_their_code_and_the_request_id() {
    with_app("shield/formats.ry", |rt| {
        // The firewall: the code, a sentence that tells nothing, and the id the response carries.
        let a = from(rt, "203.0.113.50", "GET", "/?q=%3Cscript%3E", &[], "");
        let p = problem(&a);
        assert_eq!(a.status, 403);
        assert_eq!((p["type"].as_str(), p["title"].as_str(), p["status"].as_u64()), (Some("about:blank"), Some("Forbidden"), Some(403)));
        assert_eq!(
            (p["code"].as_str(), p["detail"].as_str()),
            (Some("waf_blocked"), Some("Request blocked by the web application firewall."))
        );
        let id = a.header("x-request-id").expect("an id");
        assert_eq!((id.len(), p["request_id"].as_str()), (16, Some(id)));
        assert_eq!(a.headers.iter().filter(|(k, _)| k == "x-request-id").count(), 1);
        // The id the client sent is the one given back, in both places.
        let a = from(rt, "203.0.113.50", "GET", "/?q=%3Cscript%3E", &[("x-request-id", "commande-42")], "");
        assert_eq!((a.header("x-request-id"), problem(&a)["request_id"].as_str()), (Some("commande-42"), Some("commande-42")));
        // One that could not be written back as it is, is replaced.
        let a = from(rt, "203.0.113.50", "GET", "/?q=%3Cscript%3E", &[("x-request-id", "a\"b")], "");
        let p = problem(&a);
        assert_eq!(p["request_id"].as_str(), a.header("x-request-id"));
        assert_ne!(p["request_id"].as_str(), Some("a\"b"));
        // Each refusal has its code; the security headers are on them too.
        let a = from(rt, "203.0.113.50", "POST", "/ecrire", &[CROSS_SITE], "");
        assert_eq!((a.status, problem(&a)["code"].as_str()), (403, Some("csrf_rejected")));
        assert_eq!(a.header("x-content-type-options"), Some("nosniff"));
        // A robot still gets what a missing page gets.
        let a = from(rt, "203.0.113.50", "GET", "/wp-admin", &[], "");
        let p = problem(&a);
        assert_eq!((a.status, p["code"].as_str(), p["title"].as_str()), (404, Some("not_found"), Some("Not Found")));
        // What is let through is answered as usual.
        let a = from(rt, "203.0.113.50", "GET", "/", &[], "");
        assert_eq!((a.status, a.body.as_str(), a.header("content-type")), (200, "ok", Some("text/plain; charset=utf-8")));
    });
}

#[test]
fn refusals_as_text_or_without_a_body() {
    with_app("shield/texte.ry", |rt| {
        let a = from(rt, "203.0.113.51", "GET", "/?q=%3Cscript%3E", &[], "");
        assert_eq!(
            (a.status, a.header("content-type"), a.body.as_str()),
            (403, Some("text/plain; charset=utf-8"), "403 Forbidden: Request blocked by the web application firewall.")
        );
        assert_eq!(from(rt, "203.0.113.52", "GET", "/", &[], "").status, 200);
        assert_eq!(from(rt, "203.0.113.52", "GET", "/", &[], "").status, 200);
        let a = from(rt, "203.0.113.52", "GET", "/", &[], "");
        assert_eq!((a.status, a.body.as_str()), (429, "429 Too Many Requests: Too many requests, slow down."));
        assert!(a.header("retry-after").is_some());
    });
    with_app("shield/muet.ry", |rt| {
        let a = from(rt, "203.0.113.53", "POST", "/", &[CROSS_SITE], "");
        assert_eq!((a.status, a.body.as_str(), a.header("content-type"), a.header("content-length")), (403, "", None, Some("0")));
        assert_eq!((a.header("cache-control"), a.header("x-request-id")), (Some("no-store"), None));
        assert_eq!(from(rt, "203.0.113.53", "GET", "/", &[], "").body, "ok");
    });
}

#[test]
fn the_cross_site_check_trusts_origins_and_exempts_paths() {
    with_app("shield/formats.ry", |rt| {
        // Each from its own address: the limit of this shield is not what is looked at here.
        let n = std::cell::Cell::new(0);
        let post = |rt: &mut Runtime, path: &str, headers: &[(&str, &str)]| {
            n.set(n.get() + 1);
            from(rt, &format!("198.18.1.{}", n.get()), "POST", path, headers, "{}").status
        };
        // The front end served elsewhere is trusted: a browser writes its origin itself.
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE, ("origin", "https://app.exemple.fr")]), 200);
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE, ("origin", "HTTPS://APP.exemple.fr")]), 200);
        assert_eq!(post(rt, "/ecrire", &[("origin", "https://app.exemple.fr"), ("host", "api.exemple.fr")]), 200);
        // An origin that `mw.cors` allows is not trusted for all that: it may read, not write.
        let a = from(rt, "203.0.113.60", "POST", "/ecrire", &[CROSS_SITE, ("origin", "https://autre.exemple.fr")], "{}");
        assert_eq!((a.status, a.header("access-control-allow-origin")), (403, Some("https://autre.exemple.fr")));
        assert_eq!(post(rt, "/ecrire", &[("origin", "https://autre.exemple.fr"), ("host", "api.exemple.fr")]), 403);
        // The others, a trusted origin with something after it, no origin at all from another site.
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE, ("origin", "https://pirate.exemple")]), 403);
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE, ("origin", "https://app.exemple.fr.pirate.exemple")]), 403);
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE, ("origin", "http://app.exemple.fr")]), 403);
        assert_eq!(post(rt, "/ecrire", &[CROSS_SITE]), 403);
        assert_eq!(post(rt, "/ecrire", &[("origin", "null")]), 403);
        // The site itself, and programs that are not browsers, as before.
        assert_eq!(post(rt, "/ecrire", &[("sec-fetch-site", "same-origin")]), 200);
        assert_eq!(post(rt, "/ecrire", &[]), 200);
        // A path that is not checked, with what is below it, and nothing beside it.
        assert_eq!(post(rt, "/webhooks/paiement", &[CROSS_SITE, ("origin", "https://pirate.exemple")]), 200);
        assert_eq!(post(rt, "/webhooksuite", &[CROSS_SITE, ("origin", "https://pirate.exemple")]), 403);
    });
}

#[test]
fn a_limit_per_second_with_a_burst() {
    with_app("shield/formats.ry", |rt| {
        let visit = |rt: &mut Runtime, ip: &str| from(rt, ip, "GET", "/", &[], "");
        // Five at once, not one more; another address has its own.
        for n in 0..5 {
            assert_eq!(visit(rt, "203.0.113.70").status, 200, "{n}");
        }
        let a = visit(rt, "203.0.113.70");
        assert_eq!((a.status, a.header("retry-after"), problem(&a)["code"].as_str()), (429, Some("1"), Some("rate_limited")));
        assert_eq!(visit(rt, "203.0.113.71").status, 200);
        // Then one a second: a refused request costs nothing.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(visit(rt, "203.0.113.70").status, 200);
        assert_eq!(visit(rt, "203.0.113.70").status, 429);
        std::thread::sleep(std::time::Duration::from_millis(2100));
        assert_eq!((visit(rt, "203.0.113.70").status, visit(rt, "203.0.113.70").status, visit(rt, "203.0.113.70").status), (200, 200, 429));
    });
}

#[test]
fn the_application_is_told_of_each_refusal() {
    with_app("shield/formats.ry", |rt| {
        // What the function was last told about an address (asked from another one each time).
        let n = std::cell::Cell::new(0);
        let told = |rt: &mut Runtime, ip: &str| {
            n.set(n.get() + 1);
            from(rt, &format!("198.18.2.{}", n.get()), "GET", &format!("/dit/{ip}"), &[], "").body
        };
        assert_eq!(told(rt, "203.0.113.80"), "rien");
        // The protection, the code, the status, whether it was refused, the method, the path, the id.
        let a = from(rt, "203.0.113.80", "GET", "/chemin?q=%3Cscript%3E", &[("x-request-id", "req-7")], "");
        assert_eq!(a.status, 403);
        assert_eq!(told(rt, "203.0.113.80"), ":waf waf_blocked 403 true :get /chemin Some(\"req-7\")");
        assert_eq!(from(rt, "203.0.113.81", "POST", "/ecrire", &[CROSS_SITE], "").status, 403);
        let line = told(rt, "203.0.113.81");
        assert!(line.starts_with(":csrf csrf_rejected 403 true :post /ecrire Some(\""), "{line}");
        assert_eq!(from(rt, "203.0.113.82", "GET", "/.env", &[], "").status, 404);
        assert!(told(rt, "203.0.113.82").starts_with(":block_bots bot_blocked 404 true :get /.env"), "{}", told(rt, "203.0.113.82"));
        // The id told is the one the response carries.
        let a = from(rt, "203.0.113.83", "GET", "/?q=%3Ciframe", &[], "");
        let id = a.header("x-request-id").unwrap().to_string();
        assert_eq!(told(rt, "203.0.113.83"), format!(":waf waf_blocked 403 true :get / Some(\"{id}\")"));
        // The limit too, once it refuses; what goes through is not an event.
        for _ in 0..5 {
            assert_eq!(from(rt, "203.0.113.84", "GET", "/", &[], "").status, 200);
        }
        assert_eq!(told(rt, "203.0.113.84"), "rien");
        assert_eq!(from(rt, "203.0.113.84", "GET", "/", &[], "").status, 429);
        assert!(told(rt, "203.0.113.84").starts_with(":rate_limit rate_limited 429 true :get / "), "{}", told(rt, "203.0.113.84"));
    });
}

#[test]
fn a_shield_that_only_watches_refuses_nothing() {
    with_app("shield/observe.ry", |rt| {
        // What every protection would refuse goes on to the handler.
        assert_eq!(from(rt, "203.0.113.90", "GET", "/?q=%3Cscript%3E", &[], "").body, "ok");
        assert_eq!(from(rt, "203.0.113.91", "GET", "/", &[("user-agent", "sqlmap/1.7")], "").body, "ok");
        assert_eq!(from(rt, "203.0.113.92", "POST", "/ecrire", &[CROSS_SITE], "").body, "ok");
        assert_eq!(from(rt, "203.0.113.93", "POST", "/ecrire", &[], "01234567890").body, "ok");
        for n in 0..6 {
            assert_eq!(from(rt, "203.0.113.94", "GET", "/", &[], "").body, "ok", "{n}");
        }
        // It still writes its headers, and gives ids.
        let a = from(rt, "203.0.113.95", "GET", "/", &[], "");
        assert!(a.header("content-security-policy").is_some() && a.header("x-request-id").is_some());
        // Each one is printed, as what it would have been...
        let log = rt.take_log();
        for line in [
            "shield: waf would refuse GET /?q=%3Cscript%3E (403) from 203.0.113.90\n",
            "shield: block_bots would refuse GET / (404) from 203.0.113.91\n",
            "shield: csrf would refuse POST /ecrire (403) from 203.0.113.92\n",
            "shield: body_limit would refuse POST /ecrire (413) from 203.0.113.93\n",
            "shield: rate_limit would refuse GET / (429) from 203.0.113.94\n",
        ] {
            assert!(log.contains(line), "{line} in {log}");
        }
        assert_eq!(log.matches("rate_limit would refuse").count(), 3, "{log}");
        assert!(!log.contains(" refused "), "{log}");
        // ... told to the application, with `enforced` false...
        let a = from(rt, "203.0.113.96", "GET", "/vus", &[], "");
        for key in
            ["vu:waf_blocked:false", "vu:bot_blocked:false", "vu:csrf_rejected:false", "vu:body_too_large:false", "vu:rate_limited:false"]
        {
            assert!(a.body.contains(key), "{key} in {}", a.body);
        }
        assert!(!a.body.contains(":true"), "{}", a.body);
        // ... and counted.
        let counted = facile::natives::refusals();
        let watched = |guard: &str| counted.iter().find(|(g, _, _)| *g == guard).map_or(0, |(_, _, watched)| *watched);
        assert!(watched("waf") >= 1 && watched("csrf") >= 1 && watched("rate_limit") >= 3, "{counted:?}");
    });
}

#[test]
fn one_protection_watches_while_the_others_refuse() {
    with_app("shield/observe_waf.ry", |rt| {
        // The firewall lets through what it sees, and its findings ban no one...
        for n in 0..30 {
            assert_eq!(from(rt, "203.0.113.100", "GET", "/?q=%3Cscript%3E", &[], "").body, "ok", "{n}");
        }
        assert_eq!(from(rt, "203.0.113.100", "GET", "/", &[], "").body, "ok");
        // ... the others refuse as they do.
        assert_eq!(from(rt, "203.0.113.101", "POST", "/ecrire", &[CROSS_SITE, JSON], "{}").status, 403);
        assert_eq!(from(rt, "203.0.113.101", "GET", "/.env", &[], "").status, 404);
        let log = rt.take_log();
        assert!(log.contains("shield: waf would refuse GET /?q=%3Cscript%3E (403) from 203.0.113.100\n"), "{log}");
        assert!(log.contains("shield: csrf refused POST /ecrire (403) from 203.0.113.101\n"), "{log}");
    });
}

// ----- served folders --------------------------------------------------------

#[test]
fn hidden_files_are_never_served() {
    for app in ["statics/app.ry", "statics/nu.ry"] {
        with_app(app, move |rt| {
            for path in ["/static/.env", "/static/docs/.htpasswd", "/static/%2eenv", "/static/.well-known/../.env"] {
                let a = get(rt, path);
                assert!(a.status == 404 || a.status == 403, "{app} {path}: {}", a.status);
                assert!(!a.body.contains("SECRET") && !a.body.contains("ada:x"), "{app} {path}: {}", a.body);
            }
            let a = get(rt, "/static/a.txt");
            assert_eq!((a.status, a.body.as_str()), (200, "bonjour\n"), "{app}");
            // What sites are meant to serve from a folder with a dot.
            let a = get(rt, "/static/.well-known/security.txt");
            assert_eq!((a.status, a.body.as_str()), (200, "Contact: mailto:securite@exemple.fr\n"), "{app}");
        });
    }
}

#[test]
fn a_path_from_the_request_stays_in_its_folder() {
    with_app("statics/app.ry", |rt| {
        let a = get(rt, "/pieces/facture.txt");
        assert_eq!((a.status, a.header("content-type"), a.body.as_str()), (200, Some("text/plain; charset=utf-8"), "facture de mars\n"));
        assert_eq!(get(rt, "/pieces/2026/janvier.txt").body, "janvier\n");
        // Hidden files, the way out of the folder, what is not there: all the same answer.
        for path in ["/pieces/.env", "/pieces/absent.txt", "/pieces/2026"] {
            let a = get(rt, path);
            assert_eq!(a.status, 404, "{path}: {}", a.body);
            assert!(!a.body.contains("CLE"), "{path}: {}", a.body);
        }
    });
    // `..` never leaves the folder (the firewall is not what stops it).
    with_app("statics/nu_pieces.ry", |rt| {
        for path in ["/pieces/..%2fapp.ry", "/pieces/2026/..%2f..%2fapp.ry", "/pieces/%2e%2e/app.ry", "/pieces/.env"] {
            let a = get(rt, path);
            assert_eq!(a.status, 404, "{path}: {}", a.body);
        }
        assert_eq!(get(rt, "/pieces/facture.txt").body, "facture de mars\n");
    });
}

#[test]
fn a_static_html_file_may_run_its_own_scripts() {
    with_app("statics/app.ry", |rt| {
        let hash = "'sha256-5VBuAvch/qA4Qxjh53Z5gwKeqpSmH2sKBCHklACVze0='";
        let with_hash = DEFAULT_CSP.replace("'wasm-unsafe-eval'", &format!("'wasm-unsafe-eval' {hash}"));
        // Twice: the head is written once for the file.
        for _ in 0..2 {
            let a = get(rt, "/static/page.html");
            assert_eq!((a.status, a.header("content-type")), (200, Some("text/html; charset=utf-8")));
            assert_eq!(a.header("content-security-policy"), Some(with_hash.as_str()));
            assert_eq!(a.headers.iter().filter(|(k, _)| k == "content-security-policy").count(), 1);
            assert_eq!(a.header("x-facile-csp"), None);
            assert!(a.header("etag").is_some() && a.header("x-frame-options").is_some() && a.body.contains("window.answer = 42"));
        }
        // A file without a script of its own, and the other files: the policy as it is.
        assert_eq!(get(rt, "/static/plain.html").header("content-security-policy"), Some(DEFAULT_CSP));
        assert_eq!(get(rt, "/static/app.js").header("content-security-policy"), Some(DEFAULT_CSP));
        assert_eq!(get(rt, "/").header("content-security-policy"), Some(DEFAULT_CSP));
        // The browser has this version already.
        let etag = get(rt, "/static/page.html").header("etag").unwrap().to_string();
        assert_eq!(send(rt, "GET", "/static/page.html", &[("if-none-match", &etag)], "").status, 304);
    });
    // Without a policy, nothing to complete.
    with_app("statics/nu.ry", |rt| {
        let a = get(rt, "/static/page.html");
        assert_eq!((a.status, a.header("content-security-policy"), a.header("x-facile-csp")), (200, None, None));
    });
}

// ----- mw.idempotency({store: :kv}) -------------------------------------------

#[test]
fn answers_kept_in_the_store_of_the_application() {
    let _alone = answers_alone();
    with_app("idempotency/partage.ry", |rt| {
        let first = send(rt, "POST", "/payer", &key("kv-1"), r#"{"montant": 10}"#);
        assert_eq!((first.status, first.header("x-caisse"), first.header("idempotent-replayed")), (201, Some("1"), None));
        // The memory of this server holds nothing of it: the answer comes from the store.
        facile::idempotency::forget();
        let again = send(rt, "POST", "/payer", &key("kv-1"), r#"{"montant": 10}"#);
        assert_eq!((again.status, again.body.as_str()), (201, first.body.as_str()));
        assert_eq!((again.header("x-caisse"), again.header("idempotent-replayed")), (Some("1"), Some("true")));
        assert_eq!(again.header("content-type"), Some("application/json"));
        // The same rules as in memory.
        assert_eq!(send(rt, "POST", "/payer", &key("kv-1"), r#"{"montant": 99}"#).status, 422);
        assert_ne!(send(rt, "POST", "/payer", &key("kv-2"), r#"{"montant": 10}"#).body, first.body);
        let hers = [("idempotency-key", "kv-1"), ("authorization", "Bearer celle-d-une-autre"), JSON];
        let a = send(rt, "POST", "/payer", &hers, r#"{"montant": 10}"#);
        assert_eq!((a.status, a.header("idempotent-replayed")), (201, None));
        for _ in 0..2 {
            let a = send(rt, "POST", "/echoue", &key("kv-plus-tard"), "{}");
            assert_eq!((a.status, a.header("idempotent-replayed")), (503, None));
        }
        // Kept two seconds (`{ttl: 2}`): then the request runs again.
        std::thread::sleep(std::time::Duration::from_millis(2200));
        let later = send(rt, "POST", "/payer", &key("kv-1"), r#"{"montant": 10}"#);
        assert_eq!((later.status, later.header("idempotent-replayed")), (201, None));
        assert_ne!(later.body, first.body);
    });
}

#[test]
fn an_answer_that_is_not_text_is_kept_as_it_is() {
    let _alone = answers_alone();
    with_app("idempotency/partage.ry", |rt| {
        let image = std::fs::read(apps().join("idempotency/octets.bin")).unwrap();
        let ask = |rt: &mut Runtime| rt.respond(&request("POST", "/image", &key("kv-image"), ""));
        let first = ask(rt);
        assert!(first.ends_with(&image), "{first:?}");
        facile::idempotency::forget();
        let again = ask(rt);
        assert!(again.ends_with(&image), "{again:?}");
        assert!(String::from_utf8_lossy(&again).contains("idempotent-replayed: true"));
    });
}

#[test]
fn another_server_of_the_same_database_gets_the_answer() {
    let _alone = answers_alone();
    // Two servers (two loads of the application) on one database: the
    // second knows the answer of the first, whose memory it never saw.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    with_app("idempotency/partage.ry", move |rt| {
        let a = send(rt, "POST", "/payer", &key("kv-partage"), "{}");
        assert_eq!(a.status, 201);
        tx.send(a.body).unwrap();
    });
    let first = rx.recv().unwrap();
    facile::idempotency::forget();
    with_app("idempotency/partage.ry", move |rt| {
        let a = send(rt, "POST", "/payer", &key("kv-partage"), "{}");
        assert_eq!((a.body.as_str(), a.header("idempotent-replayed")), (first.as_str(), Some("true")));
    });
}
