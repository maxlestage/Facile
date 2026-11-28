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
                ("permissions-policy", "camera=(), microphone=(), geolocation=(), interest-cohort=()"),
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
            // What it leaves alone: the headers, the kinds of bodies, their size, plain HTTP.
            assert_eq!(send(rt, "GET", "/", &[("user-agent", "${jndi:ldap://x}")], "").status, 200);
            assert_eq!(send(rt, "POST", "/", &[("content-type", "text/plain")], &"x".repeat((1 << 20) + 1)).status, 200);
            assert_eq!(send(rt, "GET", "/", &[("x-forwarded-proto", "http")], "").status, 200);
            // 300 requests a minute for an address, not one more.
            for n in 0..292 {
                assert_eq!(from(rt, "192.0.2.77", "GET", "/", &[], "").status, 200, "{n}");
            }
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
        // The firewall and the robots, as usual; the headers are not read.
        assert_eq!(get(rt, "/?q=1%27%20UNION%20SELECT%20x").status, 403);
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "nikto")], "").status, 404);
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "${jndi:ldap://x/a}")], "").status, 200);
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

fn key(k: &str) -> [(&str, &str); 2] {
    [("idempotency-key", k), JSON]
}

#[test]
fn a_request_sent_again_gets_the_first_answer() {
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
