//! The admin panel in production: without accounts nobody gets in, not
//! even this machine, and the server says so when it starts; with accounts
//! the administrators do; `allow` decides as it does while developing. A
//! program of its own: production is decided once per program.

mod support;

use facile::runtime::Runtime;
use facile::testing::{parse_response, request};
use support::{in_production, with_app, Answer};

const KEY: &str = "a key of at least thirty-two bytes, for the tests";

/// A request of a browser on `address`.
fn browse(rt: &mut Runtime, address: &str, method: &str, target: &str, cookie: &str, body: &str) -> Answer {
    let mut headers = vec![("accept", "text/html"), ("content-type", "application/x-www-form-urlencoded")];
    if !cookie.is_empty() {
        headers.push(("cookie", cookie));
    }
    let mut req = request(method, target, &headers, body);
    req.peer = Some(address.parse().unwrap());
    let (status, headers, body) = parse_response(&rt.respond(&req));
    Answer { status, headers, body }
}

#[test]
fn without_accounts_nobody_gets_in() {
    in_production();
    let app = "items = model(\"adm_prod_closed\" {name: :text})\n\napp(\"Closed\") |> admin_panel({models: [items]})\n";
    with_app("admin-production-closed", &[("app.ry", app)], |rt| {
        for address in ["127.0.0.1", "::1", "10.0.0.7"] {
            for path in ["/admin", "/admin/adm_prod_closed", "/admin/adm_prod_closed/new"] {
                let a = browse(rt, address, "GET", path, "", "");
                assert_eq!(a.status, 403, "{address} {path}: {}", a.body);
                assert!(a.body.contains("<h1>Administrators only</h1>"), "{}", a.body);
            }
            assert_eq!(browse(rt, address, "POST", "/admin/adm_prod_closed/new", "", "name=Forced").status, 403);
        }
        // The server says it when it starts, with what to write.
        facile::rythme::io::capture();
        rt.start(true).unwrap();
        let shown = facile::rythme::io::take_captured();
        assert!(shown.contains("the admin panel answers 403 to everyone in production"), "{shown}");
        assert!(shown.contains("`auth.accounts(app)`") && shown.contains("`admin_panel(app {allow: fn(req) ...})`"), "{shown}");
        // Once, not by each worker.
        facile::rythme::io::capture();
        rt.start(false).unwrap();
        assert_eq!(facile::rythme::io::take_captured(), "");
    });
}

#[test]
fn allow_decides_in_production_too() {
    in_production();
    let app = "items = model(\"adm_prod_allow\" {name: :text})\n\n\
               app(\"Allowed\") |> admin_panel({models: [items] allow: fn(req) = req.header(\"x-office\") == Some(\"yes\")})\n";
    with_app("admin-production-allow", &[("app.ry", app)], |rt| {
        let mut req = request("GET", "/admin", &[("accept", "text/html"), ("x-office", "yes")], "");
        req.peer = Some("10.0.0.7".parse().unwrap());
        assert_eq!(parse_response(&rt.respond(&req)).0, 200);
        assert_eq!(browse(rt, "127.0.0.1", "GET", "/admin", "", "").status, 403);
        facile::rythme::io::capture();
        rt.start(true).unwrap();
        assert!(!facile::rythme::io::take_captured().contains("admin panel"));
    });
}

#[test]
fn with_accounts_the_administrators_get_in() {
    in_production();
    let email = format!(
        "admin-prod-{}-{}@example.com",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    );
    let app = format!(
        "fn seed() = auth.create_user({{email: \"{email}\" name: \"Boss\" password: \"the password of the boss\" admin: true}})\n\n\
         app(\"Open\")\n  |> auth.accounts({{secret: \"{KEY}\"}})\n  |> admin_panel({{models: [auth.users]}})\n  |> on_start(seed)\n"
    );
    with_app("admin-production-accounts", &[("app.ry", &app)], move |rt| {
        // A visitor, even on this machine, is sent to the login page.
        let a = browse(rt, "127.0.0.1", "GET", "/admin", "", "");
        assert_eq!((a.status, a.header("location")), (303, Some("/login?next=/admin")), "{}", a.body);
        let a = browse(rt, "203.0.113.9", "POST", "/login", "", &format!("email={email}&password=the+password+of+the+boss"));
        assert_eq!(a.status, 303, "{}", a.body);
        let line = a.all("set-cookie").into_iter().find(|c| c.starts_with("facile_user=")).expect("a login").to_string();
        let login = line.split(';').next().unwrap();
        let a = browse(rt, "203.0.113.9", "GET", "/admin/users", login, "");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.contains(&email) && !a.body.contains("argon2"), "{}", a.body);
    });
}
