//! Accounts and sessions: `auth.accounts`, `req.user()`, `req.session()`,
//! `auth.login_required` and `auth.admin_required`, on each database:
//! memory://, a memory file, SQLite, and the servers whose address a
//! variable gives (`FACILE_TEST_POSTGRES`, `FACILE_TEST_MYSQL`,
//! `FACILE_TEST_REDIS`, `FACILE_TEST_NUAGE`, and `FACILE_TEST_MONGODB` with the
//! feature `mongodb`), and Nuage DB in a folder.

mod support;

use facile::runtime::Runtime;
use facile::secure::totp::Totp;
use facile::testing::{parse_response, request};
use support::{with_app, with_folder, Answer};

/// A browser: it keeps the cookies it is given, and sends them back.
#[derive(Default)]
struct Browser {
    cookies: Vec<(String, String)>,
    /// The address it connects from.
    address: Option<&'static str>,
}

impl Browser {
    fn from(address: &'static str) -> Browser {
        Browser { address: Some(address), ..Browser::default() }
    }

    fn send_with(&mut self, rt: &mut Runtime, method: &str, target: &str, more: &[(&str, &str)], body: &str) -> Answer {
        let cookie = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let mut headers: Vec<(&str, &str)> = vec![("accept", "text/html,application/xhtml+xml")];
        if method == "POST" {
            headers.push(("content-type", "application/x-www-form-urlencoded"));
        }
        if !cookie.is_empty() {
            headers.push(("cookie", &cookie));
        }
        // A header given again replaces ours.
        headers.retain(|(k, _)| !more.iter().any(|(m, _)| m == k));
        headers.extend_from_slice(more);
        let mut req = request(method, target, &headers, body);
        req.peer = self.address.map(|a| a.parse().unwrap());
        let (status, headers, body) = parse_response(&rt.respond(&req));
        let answer = Answer { status, headers, body };
        for line in answer.all("set-cookie") {
            let (pair, attributes) = line.split_once(';').unwrap_or((line, ""));
            let (name, value) = pair.split_once('=').unwrap();
            self.cookies.retain(|(k, _)| k != name);
            if !attributes.contains("Max-Age=0") {
                self.cookies.push((name.to_string(), value.to_string()));
            }
        }
        answer
    }

    fn get(&mut self, rt: &mut Runtime, target: &str) -> Answer {
        self.send_with(rt, "GET", target, &[], "")
    }

    fn post(&mut self, rt: &mut Runtime, target: &str, body: &str) -> Answer {
        self.send_with(rt, "POST", target, &[], body)
    }

    /// As a program that asks for JSON.
    fn api(&mut self, rt: &mut Runtime, target: &str) -> Answer {
        self.send_with(rt, "GET", target, &[("accept", "application/json")], "")
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect::<Vec<_>>().join("&")
}

/// An address no other test, and no earlier run on the same database, uses.
fn address(name: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("{name}-{}-{nanos}-{}@example.com", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn sign_up(b: &mut Browser, rt: &mut Runtime, name: &str, email: &str, password: &str) -> Answer {
    b.post(rt, "/register", &form(&[("name", name), ("email", email), ("password", password), ("password_confirmation", password)]))
}

fn log_in(b: &mut Browser, rt: &mut Runtime, email: &str, password: &str) -> Answer {
    b.post(rt, "/login", &form(&[("email", email), ("password", password)]))
}

/// The text between `before` and `after` in a page.
fn between<'a>(text: &'a str, before: &str, after: &str) -> &'a str {
    let start = text.find(before).unwrap_or_else(|| panic!("`{before}` in {text}")) + before.len();
    let end = text[start..].find(after).unwrap_or_else(|| panic!("`{after}` after `{before}` in {text}")) + start;
    &text[start..end]
}

fn json(a: &Answer) -> serde_json::Value {
    serde_json::from_str(&a.body).unwrap_or_else(|e| panic!("{e}: {}", a.body))
}

fn visitors_are_sent_to_the_login_page(rt: &mut Runtime) {
    let mut visitor = Browser::default();
    assert_eq!(visitor.get(rt, "/").body, "Hello stranger");
    let a = visitor.get(rt, "/dashboard?tab=1");
    assert_eq!((a.status, a.header("location")), (303, Some("/login?next=/dashboard%3Ftab%3D1")), "{}", a.body);
    // A program gets a status, not a page to fill.
    let a = visitor.api(rt, "/dashboard");
    assert_eq!((a.status, a.body.as_str()), (401, "{\"error\":\"log in first\"}"));
    let a = visitor.send_with(rt, "GET", "/dashboard", &[("accept", "*/*")], "");
    assert_eq!(a.status, 401);
    let a = visitor.get(rt, "/admin");
    assert_eq!((a.status, a.header("location")), (303, Some("/login?next=/admin")));
    assert_eq!(visitor.api(rt, "/admin").status, 401);
    // `req.user()` is `None`: a 404 for a handler that returns it.
    assert_eq!(visitor.get(rt, "/me").status, 404);
    let a = visitor.get(rt, "/account");
    assert_eq!((a.status, a.header("location")), (303, Some("/login?next=/account")));
}

fn the_pages_are_themed_and_have_their_policy(rt: &mut Runtime) {
    let mut b = Browser::default();
    for (path, title, action) in [
        ("/login", "Log in · My app", "/login"),
        ("/register", "Create an account · My app", "/register"),
        ("/forgot-password", "Forgotten password · My app", "/forgot-password"),
    ] {
        let a = b.get(rt, path);
        assert_eq!(a.status, 200, "{path}: {}", a.body);
        assert!(a.body.contains(&format!("<title>{title}</title>")), "{}", a.body);
        assert!(a.body.contains(&format!("<form method=\"post\" action=\"{action}\">")), "{}", a.body);
        assert!(a.body.contains("<meta name=\"robots\" content=\"noindex\">"), "{}", a.body);
        assert!(a.body.contains("<link rel=\"stylesheet\" href=\"/_facile/theme."), "{}", a.body);
        assert!(!a.body.contains("<script"), "{}", a.body);
        let policy = a.header("content-security-policy").expect("a policy");
        assert!(policy.starts_with("default-src 'none'; style-src 'self' 'sha256-"), "{policy}");
        assert_eq!(a.all("content-security-policy").len(), 1);
        assert_eq!(a.header("cache-control"), Some("no-store"));
        assert!(a.header("x-facile-csp").is_none());
    }
    // The page asked comes back in the form, as a hidden field.
    let a = b.get(rt, "/login?next=/dashboard%3Ftab%3D1");
    assert!(a.body.contains("<input type=\"hidden\" name=\"next\" value=\"/dashboard?tab=1\">"), "{}", a.body);
    // The theme the pages link is served.
    let theme = between(&a.body, "<link rel=\"stylesheet\" href=\"", "\"").to_string();
    assert_eq!(b.get(rt, &theme).status, 200);
}

fn signing_up(rt: &mut Runtime) -> (Browser, String) {
    let mut b = Browser::default();
    let email = address("ada");
    // Each field is checked, and says what is wrong under itself.
    let a = b.post(
        rt,
        "/register",
        &form(&[("name", " "), ("email", "not an address"), ("password", "short"), ("password_confirmation", "short")]),
    );
    assert_eq!(a.status, 422, "{}", a.body);
    for (field, message) in [("name", "Enter your name"), ("email", "This is not an e-mail address"), ("password", "At least 8 characters")]
    {
        let label = between(&a.body, &format!("<label for=\"{field}\">"), "</label>");
        assert!(label.contains(&format!("<p class=\"error\" role=\"alert\">{message}</p>")), "{field}: {label}");
    }
    assert!(a.body.contains("value=\"not an address\""), "what was typed comes back: {}", a.body);
    assert!(!a.body.contains("short\""), "but never a password: {}", a.body);
    let a = b.post(
        rt,
        "/register",
        &form(&[("name", "Ada"), ("email", &email), ("password", "long enough"), ("password_confirmation", "different")]),
    );
    assert_eq!(a.status, 422);
    assert!(
        between(&a.body, "<label for=\"password_confirmation\">", "</label>").contains("The two passwords are different"),
        "{}",
        a.body
    );
    assert!(b.cookies.is_empty());
    // A new account is logged in, and goes to the page it asked for.
    let a = b.post(
        rt,
        "/register",
        &form(&[
            ("name", " Ada "),
            ("email", &email.to_uppercase()),
            ("password", "long enough"),
            ("password_confirmation", "long enough"),
            ("next", "/dashboard"),
        ]),
    );
    assert_eq!((a.status, a.header("location")), (303, Some("/dashboard")), "{}", a.body);
    let cookie = a.all("set-cookie").into_iter().find(|c| c.starts_with("facile_user=")).expect("the cookie of the login").to_string();
    assert!(cookie.ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax"), "{cookie}");
    assert_eq!(b.get(rt, "/dashboard").body, format!("Dashboard of {email}"));
    assert_eq!(b.get(rt, "/").body, "Hello Ada");
    // What the application sees of a user.
    let me = json(&b.get(rt, "/me"));
    assert_eq!(me["email"], email);
    assert_eq!(me["name"], "Ada");
    assert_eq!((&me["admin"], &me["two_factor"]), (&serde_json::json!(false), &serde_json::json!(false)));
    let keys: Vec<&String> = me.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["id", "email", "name", "admin", "two_factor", "created_at", "updated_at"]);
    // The address is taken now, whatever its case.
    let a = Browser::default().post(
        rt,
        "/register",
        &form(&[("name", "Eve"), ("email", &email), ("password", "long enough"), ("password_confirmation", "long enough")]),
    );
    assert_eq!(a.status, 422);
    assert!(between(&a.body, "<label for=\"email\">", "</label>").contains("This address already has an account"), "{}", a.body);
    (b, email)
}

fn the_model_never_shows_a_secret(rt: &mut Runtime, email: &str) {
    let mut b = Browser::default();
    let a = b.api(rt, &format!("/api/users?email={}", encode(email)));
    assert_eq!(a.status, 200, "{}", a.body);
    let list = json(&a);
    assert_eq!(list.as_array().unwrap().len(), 1, "{}", a.body);
    assert_eq!(list[0]["email"], email);
    for hidden in ["password", "argon2", "secret", "session_version"] {
        assert!(!a.body.contains(hidden), "{hidden} in {}", a.body);
    }
    // The columns of the secrets are no fields of the model: no filter, no order, no search reads them.
    for query in ["password_hash=x", "order=password_hash", "session_version=0&two_factor_secret=x", "q=argon2"] {
        let a = b.api(rt, &format!("/api/users?email={}&{query}", encode(email)));
        assert_eq!(a.status, 200, "{query}: {}", a.body);
        assert!(!a.body.contains("argon2"), "{query}: {}", a.body);
        if query != "q=argon2" {
            assert_eq!(json(&a).as_array().unwrap().len(), 1, "{query}: {}", a.body);
        }
    }
    let id = list[0]["id"].as_i64().unwrap();
    let a = b.api(rt, &format!("/api/users/{id}"));
    assert!(a.status == 200 && !a.body.contains("argon2") && !a.body.contains("password"), "{}", a.body);
}

fn what_is_kept_in_the_database(rt: &mut Runtime, email: &str, two_factor_secret: Option<&str>) {
    let _ = rt;
    // Read with SQL, where the database speaks it.
    if !matches!(facile::orm::kind(), "sqlite" | "postgres" | "mysql") {
        return;
    }
    let (columns, rows) = facile::orm::raw(
        &format!("SELECT password_hash, two_factor_secret, session_version FROM users WHERE email = '{email}'"),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(columns, ["password_hash", "two_factor_secret", "session_version"]);
    assert_eq!(rows.len(), 1);
    let hash = rows[0][0].as_text();
    assert!(hash.starts_with("$argon2id$v=19$"), "{hash}");
    assert!(!hash.contains("long enough"));
    match two_factor_secret {
        // Encrypted: not the secret the authenticator app has, nor anything that holds it.
        Some(secret) => {
            let kept = rows[0][1].as_text();
            assert!(kept.len() > secret.len() && !kept.contains(secret), "{kept}");
        }
        None => assert_eq!(rows[0][1], facile::orm::Cell::Null),
    }
}

fn logging_out_and_in(rt: &mut Runtime, b: &mut Browser, email: &str) {
    // A link cannot log out: it takes a form of the site.
    assert_eq!(b.get(rt, "/logout").status, 405);
    let a = b.post(rt, "/logout", "");
    assert_eq!((a.status, a.header("location")), (303, Some("/login")));
    assert!(a.all("set-cookie").iter().any(|c| c.starts_with("facile_user=; Path=/; Max-Age=0")), "{:?}", a.all("set-cookie"));
    assert_eq!(b.cookie("facile_user"), None);
    assert_eq!(b.get(rt, "/dashboard").status, 303);
    // A wrong password and an unknown address get the same answer.
    let wrong = log_in(b, rt, email, "not the password");
    let unknown = log_in(b, rt, &address("nobody"), "not the password");
    assert_eq!((wrong.status, unknown.status), (422, 422));
    for a in [&wrong, &unknown] {
        assert!(a.body.contains("<p class=\"error\" role=\"alert\">These credentials do not match our records.</p>"), "{}", a.body);
        assert!(a.all("set-cookie").is_empty());
    }
    // The right one logs in, and goes back to the page asked: a path of the site only.
    let a = b.post(
        rt,
        "/login",
        &form(&[("email", &format!("  {} ", email.to_uppercase())), ("password", "long enough"), ("next", "/dashboard?tab=1")]),
    );
    assert_eq!((a.status, a.header("location")), (303, Some("/dashboard?tab=1")), "{}", a.body);
    assert_eq!(b.get(rt, "/dashboard").status, 200);
    for elsewhere in ["https://evil.example/", "//evil.example", "/\\evil.example", "javascript:alert(1)"] {
        let a = Browser::default().post(rt, "/login", &form(&[("email", email), ("password", "long enough"), ("next", elsewhere)]));
        assert_eq!((a.status, a.header("location")), (303, Some("/")), "{elsewhere}");
    }
    // A cookie that was changed, or made up, is nobody.
    let real = b.cookie("facile_user").unwrap().to_string();
    for forged in [format!("x{real}"), real.replacen('.', ".9", 1), "MTow..AAAA".to_string(), String::new()] {
        let mut other = Browser { cookies: vec![("facile_user".into(), forged.clone())], ..Browser::default() };
        assert_eq!(other.get(rt, "/").body, "Hello stranger", "{forged}");
        assert_eq!(other.get(rt, "/dashboard").status, 303, "{forged}");
    }
}

fn only_administrators_pass(rt: &mut Runtime, b: &mut Browser) {
    let a = b.get(rt, "/admin");
    assert_eq!(a.status, 403);
    assert!(a.body.contains("<h1>Administrators only</h1>") && a.header("content-security-policy").is_some(), "{}", a.body);
    let a = b.api(rt, "/admin");
    assert_eq!((a.status, a.body.as_str()), (403, "{\"error\":\"administrators only\"}"));
    // The administrator named by `admins`, made by code (once: the next runs find it there).
    let a = b.api(rt, "/make?email=Boss%40example.com&password=the+password+of+the+boss");
    assert!(a.status == 200 || (a.status == 422 && a.body.contains("already has an account")), "{}", a.body);
    let a = b.api(rt, "/change?email=boss%40example.com&password=the+password+of+the+boss");
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(json(&a)["admin"], true, "{}", a.body);
    let mut boss = Browser::default();
    assert_eq!(log_in(&mut boss, rt, "boss@example.com", "the password of the boss").status, 303);
    assert_eq!(boss.get(rt, "/admin").body, "Administration");
    assert_eq!(boss.api(rt, "/admin").status, 200);
    assert!(boss.get(rt, "/account").body.contains("<li>Role: administrator</li>"));
}

fn users_made_by_code(rt: &mut Runtime) {
    let mut b = Browser::default();
    let email = address("made");
    // The rules of the sign-up page.
    let a = b.api(rt, &format!("/make?email={}&password=short", encode(&email)));
    assert_eq!(a.status, 422, "{}", a.body);
    assert_eq!(json(&a)["fields"]["password"], "At least 8 characters");
    let a = b.api(rt, "/make?email=nothing&password=long+enough");
    assert_eq!(json(&a)["fields"]["email"], "This is not an e-mail address", "{}", a.body);
    let a = b.api(rt, &format!("/make?email={}&password=long+enough", encode(&email)));
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!((json(&a)["email"].as_str(), json(&a)["name"].as_str()), (Some(email.as_str()), Some("Made")));
    assert!(!a.body.contains("argon2") && !a.body.contains("password"), "{}", a.body);
    let a = b.api(rt, &format!("/make?email={}&password=long+enough", encode(&email)));
    assert_eq!((a.status, json(&a)["fields"]["email"].as_str()), (422, Some("This address already has an account")));
    assert_eq!(log_in(&mut b, rt, &email, "long enough").status, 303);
    assert_eq!(b.get(rt, "/dashboard").status, 200);
    // A password changed by code ends the sessions, and is the one to log in with.
    let a = Browser::default().api(rt, &format!("/change?email={}&password=another+password", encode(&email)));
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(b.get(rt, "/dashboard").status, 303);
    assert_eq!(log_in(&mut b, rt, &email, "long enough").status, 422);
    assert_eq!(log_in(&mut b, rt, &email, "another password").status, 303);
    assert_eq!(Browser::default().api(rt, &format!("/change?email={}&password=short", encode(&email))).status, 422);
}

fn failures_are_counted(rt: &mut Runtime) {
    let email = address("locked");
    assert_eq!(sign_up(&mut Browser::default(), rt, "Locked", &email, "long enough").status, 303);
    let mut attacker = Browser::from("203.0.113.7");
    for _ in 0..5 {
        assert_eq!(log_in(&mut attacker, rt, &email, "a guess").status, 422);
    }
    // The sixth try is refused, even with the right password.
    for password in ["a guess", "long enough"] {
        let a = log_in(&mut attacker, rt, &email, password);
        assert_eq!(a.status, 429, "{}", a.body);
        let wait: u64 = a.header("retry-after").unwrap().parse().unwrap();
        assert!((1..=900).contains(&wait), "{wait}");
        assert!(a.body.contains("Too many attempts. Try again in 15 minute(s)."), "{}", a.body);
        assert!(a.all("set-cookie").is_empty());
    }
    // From another address, the owner of the account still logs in; another account is not concerned.
    assert_eq!(log_in(&mut Browser::from("198.51.100.4"), rt, &email, "long enough").status, 303);
    assert_eq!(log_in(&mut attacker, rt, &address("someone"), "a guess").status, 422);
    // A success forgets the failures.
    let other = address("careless");
    assert_eq!(sign_up(&mut Browser::default(), rt, "Careless", &other, "long enough").status, 303);
    let mut b = Browser::from("203.0.113.8");
    for _ in 0..3 {
        for _ in 0..4 {
            assert_eq!(log_in(&mut b, rt, &other, "a typo").status, 422);
        }
        assert_eq!(log_in(&mut b, rt, &other, "long enough").status, 303);
    }
}

/// The reset link the application was given to send to `email`.
fn link_for(rt: &mut Runtime, email: &str) -> Option<String> {
    let a = Browser::default().api(rt, &format!("/mail?recipient={}", encode(email)));
    (a.status == 200).then(|| json(&a)["url"].as_str().unwrap().to_string())
}

fn a_forgotten_password(rt: &mut Runtime) {
    let email = address("forgetful");
    let mut b = Browser::default();
    assert_eq!(sign_up(&mut b, rt, "Forgetful", &email, "the first password").status, 303);
    let mut elsewhere = Browser::default();
    assert_eq!(log_in(&mut elsewhere, rt, &email, "the first password").status, 303);
    // The same answer whether the address has an account or not.
    let unknown = address("nobody");
    let known = Browser::default().post(rt, "/forgot-password", &form(&[("email", &email)]));
    let nobody = Browser::default().post(rt, "/forgot-password", &form(&[("email", &unknown)]));
    assert_eq!((known.status, nobody.status), (200, 200));
    assert_eq!(known.body, nobody.body);
    assert!(known.body.contains("<p class=\"notice\" role=\"status\">If an account exists for this address, a link is on its way.</p>"));
    // Only the account got a link, to the reset page.
    assert_eq!(link_for(rt, &unknown), None);
    let link = link_for(rt, &email).expect("a link");
    let path = link.strip_prefix("http://localhost").unwrap_or_else(|| panic!("{link}"));
    assert!(path.starts_with("/reset-password?token="), "{link}");
    let token = path.split_once("token=").unwrap().1.to_string();
    // A link that is not one.
    for bad in ["", "nothing", &token[..token.len() - 2], &format!("x{token}")] {
        let a = Browser::default().get(rt, &format!("/reset-password?token={bad}"));
        assert_eq!(a.status, 400, "{bad}");
        assert!(a.body.contains("This link is invalid, expired or already used."), "{}", a.body);
        let a = Browser::default().post(
            rt,
            "/reset-password",
            &form(&[("token", bad), ("password", "a new password"), ("password_confirmation", "a new password")]),
        );
        assert_eq!(a.status, 400, "{bad}");
    }
    let a = Browser::default().get(rt, path);
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains(&format!("<input type=\"hidden\" name=\"token\" value=\"{token}\">")), "{}", a.body);
    let a = Browser::default().post(
        rt,
        "/reset-password",
        &form(&[("token", &token), ("password", "tiny"), ("password_confirmation", "tiny")]),
    );
    assert_eq!(a.status, 422);
    assert!(a.body.contains("At least 8 characters"), "{}", a.body);
    // The new password: every session ends, the link too.
    let a = Browser::default().post(
        rt,
        "/reset-password",
        &form(&[("token", &token), ("password", "a new password"), ("password_confirmation", "a new password")]),
    );
    assert_eq!((a.status, a.header("location")), (303, Some("/login?reset=1")), "{}", a.body);
    assert!(Browser::default().get(rt, "/login?reset=1").body.contains("Your password was changed: log in with the new one."));
    assert_eq!(b.get(rt, "/dashboard").status, 303);
    assert_eq!(elsewhere.get(rt, "/dashboard").status, 303);
    assert_eq!(Browser::default().get(rt, path).status, 400, "a link works once");
    let a = Browser::default().post(
        rt,
        "/reset-password",
        &form(&[("token", &token), ("password", "yet another one"), ("password_confirmation", "yet another one")]),
    );
    assert_eq!(a.status, 400);
    assert_eq!(log_in(&mut b, rt, &email, "the first password").status, 422);
    assert_eq!(log_in(&mut b, rt, &email, "a new password").status, 303);
    // Requests for a link are counted too: the sixth from an address is refused.
    let mut hasty = Browser::from("203.0.113.20");
    for _ in 0..5 {
        assert_eq!(hasty.post(rt, "/forgot-password", &form(&[("email", &unknown)])).status, 200);
    }
    let a = hasty.post(rt, "/forgot-password", &form(&[("email", &unknown)]));
    assert_eq!(a.status, 429);
    assert!(a.header("retry-after").is_some() && a.body.contains("Too many attempts."), "{}", a.body);
}

fn two_factor_codes(rt: &mut Runtime) {
    let email = address("careful");
    let mut b = Browser::default();
    assert_eq!(sign_up(&mut b, rt, "Careful", &email, "long enough").status, 303);
    // The account page gives a secret, and its address for authenticator apps.
    let a = b.get(rt, "/account");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains(&format!("<li>E-mail: {email}</li>")) && a.body.contains("<li>Role: user</li>"), "{}", a.body);
    let secret = between(&a.body, "<code>", "</code>").to_string();
    assert_eq!(secret.len(), 32);
    assert!(
        a.body.contains(&format!("href=\"otpauth://totp/My%20app:{}?secret={secret}&amp;issuer=My%20app\"", email.replace('@', "%40"))),
        "{}",
        a.body
    );
    let signed = between(&a.body, "name=\"secret\" value=\"", "\"").to_string();
    let app = Totp::from_base32(&secret).unwrap();
    let wrong = |code: String| if code == "000000" { "000001".to_string() } else { "000000".to_string() };
    // A wrong code, or a secret that is not the one the page gave: nothing is turned on.
    let a = b.post(rt, "/two-factor/enable", &form(&[("secret", &signed), ("code", &wrong(app.current_code()))]));
    assert_eq!(a.status, 422);
    assert!(a.body.contains("This code is not right: try the next one."), "{}", a.body);
    let a = b.post(rt, "/two-factor/enable", &form(&[("secret", &secret), ("code", &app.current_code())]));
    assert_eq!(a.status, 422);
    assert_eq!(json(&b.get(rt, "/me"))["two_factor"], false);
    what_is_kept_in_the_database(rt, &email, None);
    let a = b.post(rt, "/two-factor/enable", &form(&[("secret", &signed), ("code", &app.current_code())]));
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains("Two-factor codes are on: you will be asked for one at each login."), "{}", a.body);
    assert!(!a.body.contains("<code>"), "no secret is shown any more: {}", a.body);
    assert_eq!(json(&b.get(rt, "/me"))["two_factor"], true);
    what_is_kept_in_the_database(rt, &email, Some(&secret));
    // From an API: the password is not enough, the code is asked by name.
    let typed = [("content-type", "application/json")];
    let body = |code: &str| serde_json::json!({"email": email, "password": "long enough", "code": code}).to_string();
    let mut program = Browser::default();
    for (code, reason) in [(String::new(), "code_required"), (wrong(app.current_code()), "code")] {
        let a = program.send_with(rt, "POST", "/api/login", &typed, &body(&code));
        assert_eq!((a.status, json(&a)["reason"].as_str()), (401, Some(reason)), "{}", a.body);
        assert_eq!(program.cookie("facile_user"), None);
    }
    let a = program.send_with(rt, "POST", "/api/login", &typed, &body(&app.current_code()));
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(program.get(rt, "/dashboard").status, 200);
    // The next login stops at the code.
    b.post(rt, "/logout", "");
    assert_eq!(Browser::default().get(rt, "/two-factor").header("location"), Some("/login"), "nobody typed a password");
    let a = b.post(rt, "/login", &form(&[("email", &email), ("password", "long enough"), ("next", "/dashboard?tab=2")]));
    assert_eq!((a.status, a.header("location")), (303, Some("/two-factor?next=/dashboard%3Ftab%3D2")), "{}", a.body);
    let pending =
        a.all("set-cookie").into_iter().find(|c| c.starts_with("facile_two_factor=")).expect("the cookie of the code").to_string();
    assert!(pending.ends_with("; Path=/; Max-Age=300; HttpOnly; SameSite=Lax"), "{pending}");
    assert_eq!(b.cookie("facile_user"), None);
    assert_eq!(b.get(rt, "/dashboard").status, 303, "not logged in yet");
    let a = b.get(rt, "/two-factor?next=/dashboard%3Ftab%3D2");
    assert_eq!(a.status, 200);
    assert!(a.body.contains("<h1>Two-factor code</h1>") && a.body.contains("name=\"next\" value=\"/dashboard?tab=2\""), "{}", a.body);
    let a = b.post(rt, "/two-factor", &form(&[("code", &wrong(app.current_code())), ("next", "/dashboard?tab=2")]));
    assert_eq!(a.status, 422);
    assert!(a.body.contains("This code is not right."), "{}", a.body);
    // The cookie of the code is not a login.
    let mut cheat =
        Browser { cookies: vec![("facile_user".into(), b.cookie("facile_two_factor").unwrap().to_string())], ..Browser::default() };
    assert_eq!(cheat.get(rt, "/dashboard").status, 303);
    let code = app.current_code();
    let spaced = format!("{} {}", &code[..3], &code[3..]);
    let a = b.post(rt, "/two-factor", &form(&[("code", &spaced), ("next", "/dashboard?tab=2")]));
    assert_eq!((a.status, a.header("location")), (303, Some("/dashboard?tab=2")), "{}", a.body);
    assert_eq!(b.cookie("facile_two_factor"), None);
    assert_eq!(b.get(rt, "/dashboard").status, 200);
    // Turning the codes off takes a code.
    let a = b.post(rt, "/two-factor/disable", &form(&[("code", &wrong(app.current_code()))]));
    assert_eq!(a.status, 422);
    assert_eq!(json(&b.get(rt, "/me"))["two_factor"], true);
    let a = b.post(rt, "/two-factor/disable", &form(&[("code", &app.current_code())]));
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains("Two-factor codes are off."), "{}", a.body);
    what_is_kept_in_the_database(rt, &email, None);
    b.post(rt, "/logout", "");
    assert_eq!(log_in(&mut b, rt, &email, "long enough").header("location"), Some("/"));
    // The pages of the account are for the one who is logged in.
    let mut visitor = Browser::default();
    assert_eq!(visitor.post(rt, "/two-factor/enable", &form(&[("secret", &signed), ("code", &app.current_code())])).status, 303);
    assert_eq!(visitor.post(rt, "/two-factor/disable", "code=000000").status, 303);
}

fn two_factor_codes_are_counted(rt: &mut Runtime) {
    let email = address("guessed");
    let mut b = Browser::default();
    assert_eq!(sign_up(&mut b, rt, "Guessed", &email, "long enough").status, 303);
    let a = b.get(rt, "/account");
    let app = Totp::from_base32(between(&a.body, "<code>", "</code>")).unwrap();
    let signed = between(&a.body, "name=\"secret\" value=\"", "\"").to_string();
    assert_eq!(b.post(rt, "/two-factor/enable", &form(&[("secret", &signed), ("code", &app.current_code())])).status, 200);
    // Someone who has the password, not the phone.
    let mut thief = Browser::default();
    assert_eq!(log_in(&mut thief, rt, &email, "long enough").status, 303);
    let wrong = if app.current_code() == "000000" { "000001" } else { "000000" };
    for _ in 0..5 {
        assert_eq!(thief.post(rt, "/two-factor", &form(&[("code", wrong)])).status, 422);
    }
    let a = thief.post(rt, "/two-factor", &form(&[("code", &app.current_code())]));
    assert_eq!(a.status, 429, "{}", a.body);
    assert!(a.header("retry-after").is_some() && a.body.contains("Too many attempts."), "{}", a.body);
    assert_eq!(thief.cookie("facile_user"), None);
}

fn rows_that_belong_to_a_user(rt: &mut Runtime, b: &mut Browser, email: &str) {
    assert_eq!(Browser::default().api(rt, "/notes").status, 401);
    assert_eq!(b.api(rt, "/note?text=Milk").status, 200);
    // `include(:author)` brings the user of each row, as `auth.users` shows it.
    let a = b.api(rt, "/notes");
    assert_eq!(a.status, 200, "{}", a.body);
    let notes = json(&a);
    assert_eq!(notes.as_array().unwrap().len(), 1, "{}", a.body);
    assert_eq!((notes[0]["text"].as_str(), notes[0]["author"]["email"].as_str()), (Some("Milk"), Some(email)), "{}", a.body);
    let author: Vec<&String> = notes[0]["author"].as_object().unwrap().keys().collect();
    assert_eq!(author, ["id", "email", "name", "admin", "two_factor", "created_at", "updated_at"]);
    assert!(!a.body.contains("argon2") && !a.body.contains("password"), "{}", a.body);
}

fn what_the_model_changes(rt: &mut Runtime) {
    let email = address("managed");
    let mut b = Browser::default();
    assert_eq!(sign_up(&mut b, rt, "Managed", &email, "long enough").status, 303);
    let a = b.get(rt, "/account");
    let app = Totp::from_base32(between(&a.body, "<code>", "</code>")).unwrap();
    let signed = between(&a.body, "name=\"secret\" value=\"", "\"").to_string();
    assert_eq!(b.post(rt, "/two-factor/enable", &form(&[("secret", &signed), ("code", &app.current_code())])).status, 200);
    assert_eq!(b.get(rt, "/admin").status, 403);
    // `db.update(auth.users id {admin: true two_factor: false})`: an administrator, whose codes are off.
    let a = Browser::default().api(rt, &format!("/alter?email={}&admin=true", encode(&email)));
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!((&json(&a)["admin"], &json(&a)["two_factor"]), (&serde_json::json!(true), &serde_json::json!(false)), "{}", a.body);
    assert!(!a.body.contains("argon2") && !a.body.contains("password"), "{}", a.body);
    assert_eq!(b.get(rt, "/admin").body, "Administration", "the login is still good: the password did not change");
    b.post(rt, "/logout", "");
    assert_eq!(log_in(&mut b, rt, &email, "long enough").header("location"), Some("/"), "no code is asked any more");
    // The account page offers to turn the codes on again, with a new secret.
    let a = b.get(rt, "/account");
    assert!(a.body.contains("<li>Role: administrator</li>") && a.body.contains("otpauth://"), "{}", a.body);
    // A row made with the model has no password: nothing logs in with it until one is chosen.
    let invited = address("invited");
    let a = Browser::default().api(rt, &format!("/invite?email={}", encode(&invited)));
    assert_eq!(a.status, 200, "{}", a.body);
    for password in ["", "long enough", "$argon2id$"] {
        assert_eq!(log_in(&mut Browser::default(), rt, &invited, password).status, 422, "{password}");
    }
    assert_eq!(Browser::default().post(rt, "/forgot-password", &form(&[("email", &invited)])).status, 200);
    let link = link_for(rt, &invited).expect("a link");
    let token = link.split_once("token=").unwrap().1;
    let a = Browser::default().post(
        rt,
        "/reset-password",
        &form(&[("token", token), ("password", "chosen at last"), ("password_confirmation", "chosen at last")]),
    );
    assert_eq!(a.status, 303, "{}", a.body);
    assert_eq!(log_in(&mut Browser::default(), rt, &invited, "chosen at last").status, 303);
    // The model checks what it is given, as for any table: an address twice is refused.
    let a = Browser::default().api(rt, &format!("/invite?email={}", encode(&invited)));
    assert_eq!(a.status, 409, "{}", a.body);
}

fn forms_of_another_site_are_refused(rt: &mut Runtime, email: &str) {
    let fields = form(&[("email", email), ("password", "long enough")]);
    for headers in [&[("sec-fetch-site", "cross-site")][..], &[("origin", "https://evil.example")], &[("origin", "null")]] {
        for path in [
            "/login",
            "/register",
            "/logout",
            "/forgot-password",
            "/reset-password",
            "/two-factor",
            "/two-factor/enable",
            "/two-factor/disable",
        ] {
            let mut b = Browser::default();
            let a = b.send_with(rt, "POST", path, headers, &fields);
            assert_eq!(a.status, 403, "{path} {headers:?}: {}", a.body);
            assert!(a.body.contains("This form was sent from another site"), "{}", a.body);
            assert!(b.cookies.is_empty());
        }
    }
    // The site's own forms pass.
    for headers in [&[("sec-fetch-site", "same-origin")][..], &[("origin", "http://localhost")]] {
        assert_eq!(Browser::default().send_with(rt, "POST", "/login", headers, &fields).status, 303, "{headers:?}");
    }
}

fn sessions(rt: &mut Runtime) {
    let mut b = Browser::default();
    let a = b.get(rt, "/visits");
    assert_eq!(a.body, "{\"visits\":1}");
    let cookie = a.header("set-cookie").unwrap().to_string();
    assert!(cookie.starts_with("facile_session=") && cookie.ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax"), "{cookie}");
    // Never a kept response: each visitor has its own count.
    assert_eq!(b.get(rt, "/visits").body, "{\"visits\":2}");
    assert_eq!(b.get(rt, "/visits").body, "{\"visits\":3}");
    assert_eq!(Browser::default().get(rt, "/visits").body, "{\"visits\":1}");
    // A session is read, not believed: changed, it is no session.
    let token = b.cookie("facile_session").unwrap().to_string();
    let payload = token.split('.').next().unwrap();
    assert_eq!(payload, "eyJ2aXNpdHMiOjN9", "the record, as JSON, in base64: {{\"visits\":3}}");
    let forged = token.replacen(payload, "eyJ2aXNpdHMiOjk5OX0", 1);
    let mut cheat = Browser { cookies: vec![("facile_session".into(), forged)], ..Browser::default() };
    assert_eq!(cheat.get(rt, "/visits").body, "{\"visits\":1}");
    // The session and the login are two cookies: one does not end the other.
    let email = address("visitor");
    assert_eq!(sign_up(&mut b, rt, "Visitor", &email, "long enough").status, 303);
    assert_eq!(b.get(rt, "/visits").body, "{\"visits\":4}");
    let a = b.get(rt, "/forget");
    assert_eq!(a.header("set-cookie"), Some("facile_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax"));
    assert_eq!(b.get(rt, "/visits").body, "{\"visits\":1}");
    assert_eq!(b.get(rt, "/dashboard").status, 200);
}

fn logging_in_from_an_api(rt: &mut Runtime) {
    let email = address("api");
    assert_eq!(sign_up(&mut Browser::default(), rt, "Api", &email, "long enough").status, 303);
    let typed = [("accept", "application/json"), ("content-type", "application/json")];
    let body = |password: &str| serde_json::json!({"email": email, "password": password}).to_string();
    let mut b = Browser::from("203.0.113.40");
    let a = b.send_with(rt, "POST", "/api/login", &typed, &body("a guess"));
    assert_eq!((a.status, json(&a)["reason"].as_str()), (401, Some("credentials")), "{}", a.body);
    assert!(a.all("set-cookie").is_empty());
    // The user, without a secret, and the cookie the login page gives.
    let a = b.send_with(rt, "POST", "/api/login", &typed, &body("long enough"));
    assert_eq!((a.status, json(&a)["email"].as_str()), (200, Some(email.as_str())), "{}", a.body);
    assert!(!a.body.contains("password") && !a.body.contains("argon2"), "{}", a.body);
    assert_eq!(b.get(rt, "/dashboard").body, format!("Dashboard of {email}"));
    // Another site cannot log anyone in or out.
    let foreign = [("content-type", "application/json"), ("sec-fetch-site", "cross-site")];
    let a = Browser::default().send_with(rt, "POST", "/api/login", &foreign, &body("long enough"));
    assert_eq!(a.status, 403, "{}", a.body);
    assert_eq!(b.send_with(rt, "POST", "/api/logout", &foreign, "").status, 403);
    assert_eq!(b.get(rt, "/dashboard").status, 200);
    assert_eq!(b.send_with(rt, "POST", "/api/logout", &typed, "").status, 204);
    assert_eq!(b.cookie("facile_user"), None);
    assert_eq!(b.get(rt, "/dashboard").status, 303);
    // The page and the API count the same failures.
    let mut attacker = Browser::from("203.0.113.41");
    for _ in 0..3 {
        assert_eq!(log_in(&mut attacker, rt, &email, "a guess").status, 422);
    }
    for _ in 0..2 {
        assert_eq!(attacker.send_with(rt, "POST", "/api/login", &typed, &body("a guess")).status, 401);
    }
    let a = attacker.send_with(rt, "POST", "/api/login", &typed, &body("long enough"));
    assert_eq!((a.status, json(&a)["reason"].as_str()), (429, Some("too_many")), "{}", a.body);
    assert!((1..=900).contains(&json(&a)["retry_after"].as_i64().unwrap()), "{}", a.body);
    assert_eq!(log_in(&mut attacker, rt, &email, "long enough").status, 429);
}

fn scenario(database: Option<String>) {
    with_folder("accounts", database, |rt| {
        logging_in_from_an_api(rt);
        visitors_are_sent_to_the_login_page(rt);
        the_pages_are_themed_and_have_their_policy(rt);
        let (mut b, email) = signing_up(rt);
        the_model_never_shows_a_secret(rt, &email);
        what_is_kept_in_the_database(rt, &email, None);
        logging_out_and_in(rt, &mut b, &email);
        rows_that_belong_to_a_user(rt, &mut b, &email);
        only_administrators_pass(rt, &mut b);
        users_made_by_code(rt);
        failures_are_counted(rt);
        a_forgotten_password(rt);
        two_factor_codes(rt);
        two_factor_codes_are_counted(rt);
        what_the_model_changes(rt);
        forms_of_another_site_are_refused(rt, &email);
        sessions(rt);
    });
}

#[test]
fn memory() {
    scenario(None);
}

#[test]
fn sqlite() {
    let file = std::env::temp_dir().join(format!("facile-accounts-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    scenario(Some(format!("sqlite://{}", file.display())));
    // A second start on the same file: the table is there, the accounts too.
    scenario(Some(format!("sqlite://{}", file.display())));
    let _ = std::fs::remove_file(&file);
}

/// `memory://file`: the accounts are there when the server starts again.
#[test]
fn memory_file() {
    let dir = std::env::temp_dir().join(format!("facile-accounts-memory-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("accounts.facile");
    let url = format!("memory://{}", file.display());
    scenario(Some(url.clone()));
    let email = address("kept");
    let (first, again) = (email.clone(), email);
    with_folder("accounts", Some(url.clone()), move |rt| {
        assert_eq!(sign_up(&mut Browser::default(), rt, "Kept", &first, "long enough").status, 303);
    });
    facile::orm::memory::close(&file);
    with_folder("accounts", Some(url), move |rt| {
        let mut b = Browser::default();
        assert_eq!(log_in(&mut b, rt, &again, "not the password").status, 422);
        assert_eq!(log_in(&mut b, rt, &again, "long enough").status, 303);
        assert_eq!(b.get(rt, "/").body, "Hello Kept");
    });
    facile::orm::memory::close(&file);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The address of a server to test on, when its variable gives one.
fn server(variable: &str) -> Option<String> {
    let url = std::env::var(variable).ok().filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("{variable} is not set: the accounts are not tested there");
    }
    url
}

#[test]
fn postgres() {
    let Some(url) = server("FACILE_TEST_POSTGRES") else { return };
    scenario(Some(url));
}

#[test]
fn mysql() {
    let Some(url) = server("FACILE_TEST_MYSQL") else { return };
    scenario(Some(url.clone()));
    // A second start finds the table and its unique index.
    scenario(Some(url));
}

#[test]
fn redis() {
    let Some(url) = server("FACILE_TEST_REDIS") else { return };
    scenario(Some(url));
}

#[cfg(feature = "mongodb")]
#[test]
fn mongodb() {
    let Some(url) = server("FACILE_TEST_MONGODB") else { return };
    scenario(Some(url));
}

/// Nuage DB in a folder: the accounts are there when the server starts again.
#[cfg(feature = "nuage")]
#[test]
fn nuage_in_a_folder() {
    let dir = std::env::temp_dir().join(format!("facile-accounts-nuage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let url = format!("nuage://{}", dir.display());
    scenario(Some(url.clone()));
    facile::orm::nuage::folder::close(&dir);
    scenario(Some(url));
    facile::orm::nuage::folder::close(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Nuage DB server (its token in `NUAGE_TOKEN`).
#[test]
fn nuage_on_a_server() {
    let Some(url) = server("FACILE_TEST_NUAGE") else { return };
    scenario(Some(url.clone()));
    scenario(Some(url));
}

const KEY: &str = "a key of at least thirty-two bytes, for the tests";

fn app_with(options: &str, rest: &str) -> String {
    format!(
        "fn home(req) = match req.user()\n  Some(u) -> \"Hello {{u.name}}\"\n  None -> \"Hello stranger\"\nend\n\nfn inside(req) = \"inside\"\n\n\
         app(\"Essai\")\n  |> auth.accounts({{secret: \"{KEY}\" hasher: :fast_for_tests {options}}})\n  |> on_get(\"/\" home)\n{rest}"
    )
}

#[test]
fn around_the_whole_application_the_login_pages_stay_open() {
    let app = app_with("", "  |> on_get(\"/inside\" inside)\n  |> middleware(auth.login_required)\n");
    with_app("accounts-whole", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        for closed in ["/", "/inside", "/account"] {
            let a = b.get(rt, closed);
            assert_eq!((a.status, a.header("location")), (303, Some(format!("/login?next={closed}").as_str())), "{closed}");
            assert_eq!(b.api(rt, closed).status, 401, "{closed}");
        }
        for open in ["/login", "/register", "/forgot-password"] {
            assert_eq!(b.get(rt, open).status, 200, "{open}");
        }
        assert_eq!(b.get(rt, "/reset-password?token=x").status, 400);
        let email = address("whole");
        assert_eq!(sign_up(&mut b, rt, "Whole", &email, "long enough").status, 303);
        assert_eq!(b.get(rt, "/inside").body, "inside");
        assert_eq!(b.get(rt, "/").body, "Hello Whole");
    });
}

#[test]
fn a_group_is_guarded_by_its_middleware() {
    let app = app_with(
        "admins: [\"chief-of-the-group@example.com\"]",
        "  |> mount(\"/members\" app(\"Members\") |> on_get(\"/\" inside) |> on_get(\"/more\" inside) |> middleware(auth.login_required))\n\
         \x20 |> mount(\"/back\" app(\"Back\") |> on_get(\"/\" inside) |> middleware(auth.admin_required))\n",
    );
    with_app("accounts-group", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        assert_eq!(b.get(rt, "/").body, "Hello stranger");
        for closed in ["/members", "/members/more", "/back"] {
            assert_eq!(b.get(rt, closed).header("location"), Some(format!("/login?next={closed}").as_str()));
        }
        let email = address("member");
        assert_eq!(sign_up(&mut b, rt, "Member", &email, "long enough").status, 303);
        assert_eq!(b.get(rt, "/members").body, "inside");
        assert_eq!(b.get(rt, "/members/more").body, "inside");
        assert_eq!(b.get(rt, "/back").status, 403);
        // The address named by `admins` is an administrator as soon as it signs up.
        let mut chief = Browser::default();
        let a = sign_up(&mut chief, rt, "Chief", "Chief-of-the-group@example.com", "long enough");
        if a.status == 422 {
            assert_eq!(log_in(&mut chief, rt, "chief-of-the-group@example.com", "long enough").status, 303);
        }
        assert_eq!(chief.get(rt, "/back").body, "inside");
    });
}

#[test]
fn the_options_of_the_accounts() {
    let app = app_with(
        "prefix: \"/auth\" home: \"/inside\" name: \"Chez <Ada>\" registration: false two_factor: false session_ttl: 3600 throttle: {attempts: 2 minutes: 1}",
        "  |> on_get(\"/inside\" inside [auth.login_required])\n  |> on_get(\"/new\" fn(req) = auth.create_user({email: req.query.email name: \"New\" password: \"long enough\"}))\n",
    );
    with_app("accounts-options", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        // The pages are under the prefix; without registration nor two-factor codes, theirs do not exist.
        for (path, status) in
            [("/auth/login", 200), ("/auth/forgot-password", 200), ("/login", 404), ("/auth/register", 404), ("/auth/two-factor", 404)]
        {
            assert_eq!(b.get(rt, path).status, status, "{path}");
        }
        let a = b.get(rt, "/auth/login");
        assert!(a.body.contains("<title>Log in · Chez &lt;Ada&gt;</title>"), "{}", a.body);
        assert!(a.body.contains("action=\"/auth/login\"") && a.body.contains("href=\"/auth/forgot-password\""), "{}", a.body);
        assert!(!a.body.contains("/register"), "{}", a.body);
        assert_eq!(b.get(rt, "/inside").header("location"), Some("/auth/login?next=/inside"));
        // Accounts are made by code then.
        let email = address("option");
        assert_eq!(b.api(rt, &format!("/new?email={}", encode(&email))).status, 200);
        let a = b.post(rt, "/auth/login", &form(&[("email", &email), ("password", "long enough")]));
        assert_eq!((a.status, a.header("location")), (303, Some("/inside")), "{}", a.body);
        assert!(
            a.all("set-cookie").iter().any(|c| c.starts_with("facile_user=") && c.contains("; Max-Age=3600;")),
            "{:?}",
            a.all("set-cookie")
        );
        let account = b.get(rt, "/auth/account");
        assert!(account.status == 200 && !account.body.contains("two-factor") && !account.body.contains("otpauth"), "{}", account.body);
        assert_eq!(b.post(rt, "/auth/logout", "").header("location"), Some("/auth/login"));
        // Two failures, then a minute.
        for _ in 0..2 {
            assert_eq!(b.post(rt, "/auth/login", &form(&[("email", &email), ("password", "a guess")])).status, 422);
        }
        let a = b.post(rt, "/auth/login", &form(&[("email", &email), ("password", "long enough")]));
        assert_eq!(a.status, 429);
        assert!((1..=60).contains(&a.header("retry-after").unwrap().parse::<u64>().unwrap()));
        assert!(a.body.contains("Try again in 1 minute(s)."), "{}", a.body);
    });
}

#[test]
fn the_pages_follow_the_language_of_the_application() {
    let app = app_with("", "  |> settings({lang: \"fr\"})\n");
    with_app("accounts-french", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        let a = b.get(rt, "/login");
        assert!(a.body.starts_with("<!doctype html>\n<html lang=\"fr\""), "{}", a.body);
        assert!(a.body.contains("<title>Connexion · Essai</title>") && a.body.contains("Mot de passe oublié ?"), "{}", a.body);
        let a =
            b.post(rt, "/register", &form(&[("name", "Ada"), ("email", "ada"), ("password", "court"), ("password_confirmation", "court")]));
        assert!(a.body.contains("Ce n&#39;est pas une adresse e-mail") && a.body.contains("Au moins 8 caractères"), "{}", a.body);
        let a = b.post(rt, "/login", &form(&[("email", "personne@example.com"), ("password", "rien du tout")]));
        assert!(a.body.contains("Ces identifiants ne correspondent à aucun compte."), "{}", a.body);
        let a = b.post(rt, "/forgot-password", &form(&[("email", "personne@example.com")]));
        assert!(a.body.contains("Si un compte existe pour cette adresse, un lien est en route."), "{}", a.body);
    });
}

#[test]
fn old_keys_are_accepted_after_a_rotation() {
    let old = "the key the application had before, long enough";
    let app = |keys: &str| {
        format!(
            "fn home(req) = match req.user()\n  Some(u) -> \"Hello {{u.name}}\"\n  None -> \"Hello stranger\"\nend\n\n\
             fn visits(req) = json(req.session())\n\nfn visit(req) = \"ok\" |> with_session({{n: 7}})\n\n\
             app(\"Essai\")\n  |> auth.accounts({{{keys} hasher: :fast_for_tests}})\n  |> on_get(\"/\" home)\n  |> on_get(\"/visit\" visit)\n  |> on_get(\"/visits\" visits)\n"
        )
    };
    let email = address("rotated");
    let (send, receive) = std::sync::mpsc::channel();
    let address = email.clone();
    with_app("accounts-key-before", &[("app.ry", &app(&format!("secret: \"{old}\"")))], move |rt| {
        let mut b = Browser::default();
        assert_eq!(sign_up(&mut b, rt, "Rotated", &address, "long enough").status, 303);
        b.get(rt, "/visit");
        assert_eq!(b.get(rt, "/visits").body, "{\"n\":7}");
        send.send(b.cookies).unwrap();
    });
    let cookies = receive.recv().unwrap();
    // Another key: the login and the session of before are no longer read.
    let kept = cookies.clone();
    with_app("accounts-key-other", &[("app.ry", &app(&format!("secret: \"{KEY}\"")))], move |rt| {
        let mut b = Browser { cookies: kept, ..Browser::default() };
        assert_eq!(b.get(rt, "/").body, "Hello stranger");
        assert_eq!(b.get(rt, "/visits").body, "{}");
    });
    // The old key named: they are read again, and what is signed now is signed with the new one.
    with_app("accounts-key-after", &[("app.ry", &app(&format!("secret: \"{KEY}\" previous_secret: [\"{old}\"]")))], move |rt| {
        let mut b = Browser { cookies, ..Browser::default() };
        assert_eq!(b.get(rt, "/").body, "Hello Rotated");
        assert_eq!(b.get(rt, "/visits").body, "{\"n\":7}");
        let before = b.cookie("facile_session").unwrap().to_string();
        b.get(rt, "/visit");
        assert_ne!(b.cookie("facile_session").unwrap(), before);
    });
}

#[test]
fn the_pages_of_the_accounts_are_not_in_the_api_documentation() {
    let app = app_with("", "  |> resource(\"/api/users\" auth.users [:list :show])\n  |> api_docs(\"Essai\")\n");
    with_app("accounts-openapi", &[("app.ry", &app)], |rt| {
        let a = Browser::default().api(rt, "/openapi.json");
        assert_eq!(a.status, 200);
        let doc = json(&a);
        let paths: Vec<&String> = doc["paths"].as_object().unwrap().keys().collect();
        assert_eq!(paths, ["/", "/api/users", "/api/users/{id}"], "{}", a.body);
        // The model of the users, as the API gives it.
        let fields: Vec<&String> = doc["components"]["schemas"]["users"]["properties"].as_object().unwrap().keys().collect();
        assert_eq!(fields, ["id", "email", "name", "admin", "two_factor", "created_at", "updated_at"], "{}", a.body);
    });
}

#[test]
fn what_is_refused_when_the_application_is_written() {
    let wrong =
        |options: &str| support::load_error("accounts-wrong", &[("app.ry", &format!("app(\"Essai\") |> auth.accounts({options})\n"))]);
    for (options, said) in [
        ("{color: \"red\"}", "`color` is not one of its options: prefix, home, name"),
        ("{prefix: \"auth\"}", "`prefix` is where the pages go"),
        ("{prefix: \"/users/:id\"}", "`prefix` is where the pages go"),
        ("{home: \"https://elsewhere.example\"}", "`home` is the page shown after logging in"),
        ("{url: \"example.com\"}", "`url` is the public address of the site"),
        ("{secret: \"too short\"}", "`secret` must be at least 32 bytes long"),
        ("{previous_secret: [\"too short\"]}", "each key of `previous_secret` must be at least 32 bytes long"),
        ("{registration: \"no\"}", "`registration` must be true or false"),
        ("{admins: [\"me\"]}", "`admins` is the list of the administrators' e-mail addresses"),
        ("{session_ttl: 0}", "`session_ttl` is how long a login lasts"),
        ("{throttle: 5}", "`throttle` is how many failures are allowed"),
        ("{throttle: {tries: 5}}", "`throttle` is how many failures are allowed"),
        ("{mailer: \"smtp\"}", "`mailer` is a function that sends a reset link"),
        ("{hasher: :md5}", "`hasher` is :argon2id (the default) or :fast_for_tests"),
        ("\"Essai\"", "the options are a record"),
    ] {
        let e = wrong(options);
        assert!(e.contains(said), "{options}: {e}");
    }
    let e = support::load_error("accounts-twice", &[("app.ry", "app(\"Essai\") |> auth.accounts() |> auth.accounts()\n")]);
    assert!(e.contains("this application has accounts already"), "{e}");
    let e = support::load_error("accounts-settings", &[("app.ry", "app(\"Essai\") |> settings({secret: \"short\"})\n")]);
    assert!(e.contains("`secret` must be at least 32 bytes long"), "{e}");
    let e = support::load_error("accounts-ttl", &[("app.ry", "app(\"Essai\") |> settings({session_ttl: \"long\"})\n")]);
    assert!(e.contains("`session_ttl` is how long a session lasts"), "{e}");
}

#[test]
fn without_accounts_a_user_cannot_be_asked() {
    let app = "fn home(req) = match req.user()\n  Some(u) -> u.name\n  None -> \"nobody\"\nend\n\nfn inside(req) = \"inside\"\n\n\
               app(\"Essai\")\n  |> on_get(\"/\" home)\n  |> on_get(\"/inside\" inside [auth.login_required])\n";
    with_app("accounts-none", &[("app.ry", app)], |rt| {
        for path in ["/", "/inside"] {
            let a = Browser::default().api(rt, path);
            assert_eq!(a.status, 500, "{path}");
            assert!(a.body.contains("this needs accounts: add them to the application that is served"), "{}", a.body);
        }
    });
}

#[test]
fn a_session_too_large_or_not_a_record_is_refused() {
    let app = "fn big(req) = \"ok\" |> with_session({text: repeat(\"x\" 5000)})\n\nfn list(req) = \"ok\" |> with_session([1 2])\n\n\
               fn kept(req) = \"ok\" |> with_session({user: 42 roles: [:admin :editor] since: None})\n\nfn read(req) = json(req.session())\n\n\
               app(\"Essai\")\n  |> settings({secret: \"a key of at least thirty-two bytes, for the tests\" session_ttl: 600})\n\
               \x20 |> on_get(\"/big\" big)\n  |> on_get(\"/list\" list)\n  |> on_get(\"/kept\" kept)\n  |> on_get(\"/read\" read)\n";
    with_app("sessions-limits", &[("app.ry", app)], |rt| {
        let mut b = Browser::default();
        let a = b.api(rt, "/big");
        assert!(a.status == 500 && a.body.contains("a cookie holds 3800 at most"), "{}", a.body);
        let a = b.api(rt, "/list");
        assert!(a.status == 500 && a.body.contains("the session is a record"), "{}", a.body);
        assert_eq!(b.api(rt, "/read").body, "{}");
        // Records, lists, numbers, texts: what JSON holds comes back; a symbol comes back as a text.
        let a = b.api(rt, "/kept");
        assert!(a.header("set-cookie").unwrap().contains("; Max-Age=600;"), "{:?}", a.header("set-cookie"));
        assert_eq!(b.api(rt, "/read").body, "{\"user\":42,\"roles\":[\"admin\",\"editor\"],\"since\":null}");
    });
}

#[test]
fn the_workers_count_failures_together() {
    let app = app_with("", "");
    let email = address("shared");
    let files = [("app.ry", app.as_str())];
    // One worker sees five failures...
    let first = email.clone();
    with_app("accounts-workers", &files, move |rt| {
        assert_eq!(sign_up(&mut Browser::default(), rt, "Shared", &first, "long enough").status, 303);
        let mut b = Browser::from("203.0.113.30");
        for _ in 0..5 {
            assert_eq!(log_in(&mut b, rt, &first, "a guess").status, 422);
        }
    });
    // ... another one, on its own thread with its own copy of the application, refuses the sixth.
    with_app("accounts-workers", &files, move |rt| {
        let mut b = Browser::from("203.0.113.30");
        assert_eq!(log_in(&mut b, rt, &email, "long enough").status, 429);
        assert_eq!(log_in(&mut Browser::from("203.0.113.31"), rt, &email, "long enough").status, 303);
    });
}

/// The service worker of `pwa` saves the pages it sees, for when the
/// network is down: never the pages of the accounts, which show who is
/// logged in or work once.
#[test]
fn an_installed_application_keeps_no_copy_of_the_pages_of_the_accounts() {
    let pages = |body: &str| -> Vec<String> {
        between(body, "const ACCOUNT_PAGES = [", "];").split(',').map(|p| p.trim_matches('"').to_string()).collect()
    };
    let app = app_with("", "  |> on_get(\"/accounting\" inside)\n  |> pwa({name: \"Essai\"})\n");
    with_app("accounts-pwa", &[("app.ry", &app)], move |rt| {
        let mut b = Browser::default();
        let worker = b.get(rt, "/sw.js");
        assert_eq!(worker.status, 200);
        let never = pages(&worker.body);
        assert_eq!(
            never,
            [
                "/register",
                "/login",
                "/logout",
                "/forgot-password",
                "/reset-password",
                "/account",
                "/two-factor",
                "/two-factor/enable",
                "/two-factor/disable"
            ]
        );
        // Each is a route `auth.accounts` mounted, and every route it mounted is there.
        for path in &never {
            let statuses = [b.get(rt, path).status, b.post(rt, path, "").status];
            assert!(statuses.iter().any(|s| *s != 404 && *s != 405), "{path}: {statuses:?}");
        }
        // They leave the worker before it answers anything from its cache or
        // keeps a copy: by their own paths, so `/accounting` stays a page that is saved.
        let w = &worker.body;
        let skip = "if (ACCOUNT_PAGES.some((page) => url.pathname === page || url.pathname.startsWith(page + \"/\"))) return;";
        let (leaves, answers) = (w.find(skip).expect("the pages leave the worker"), w.find("event.respondWith").unwrap());
        assert!(leaves < answers, "{w}");
        assert!(!between(w, "const NETWORK_ONLY = ", ";").contains("account"), "{w}");
        assert!(!w.contains("__"), "every placeholder is replaced");
        // The pages themselves do not register the worker: they have no script at all.
        let a = b.get(rt, "/login");
        assert!(a.status == 200 && !a.body.contains("<script") && !a.body.contains("manifest"), "{}", a.body);
        assert_eq!(a.header("cache-control"), Some("no-store"));
    });
    // The pages follow the options: their prefix, and those that are turned off.
    let app = app_with("prefix: \"/auth/\" registration: false two_factor: false", "  |> pwa()\n");
    with_app("accounts-pwa-options", &[("app.ry", &app)], move |rt| {
        let worker = Browser::default().get(rt, "/sw.js");
        assert_eq!(pages(&worker.body), ["/auth/login", "/auth/logout", "/auth/forgot-password", "/auth/reset-password", "/auth/account"]);
    });
    // Whichever of `pwa` and `auth.accounts` is written first.
    let app = format!(
        "fn home(req) = \"Hello\"\n\napp(\"Essai\")\n  |> pwa()\n  |> on_get(\"/\" home)\n  |> auth.accounts({{secret: \"{KEY}\" hasher: :fast_for_tests}})\n"
    );
    with_app("accounts-pwa-order", &[("app.ry", &app)], move |rt| {
        let worker = Browser::default().get(rt, "/sw.js");
        assert!(pages(&worker.body).contains(&"/account".to_string()), "{}", worker.body);
    });
}

/// A server of its own process, stopped when the test ends.
struct Instance {
    child: std::process::Child,
    port: u16,
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Instance {
    /// `facile serve` on the application of `dir`, with `database`.
    fn start(dir: &std::path::Path, database: &str) -> Instance {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_facile"))
            .args(["serve", dir.to_str().unwrap(), "--port", &port.to_string(), "--workers", "1", "--lang", "en"])
            .env("DATABASE_URL", database)
            .env_remove("PORT")
            .env_remove("NUAGE_URL")
            .env_remove("FACILE_ENV")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("facile serve starts");
        let instance = Instance { child, port };
        let start = std::time::Instant::now();
        while instance.send("GET", "/login", "").is_none() {
            assert!(start.elapsed() < std::time::Duration::from_secs(30), "the server did not start");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        instance
    }

    /// The status of a request, a form when it has a body; `None` while nothing answers.
    fn send(&self, method: &str, path: &str, body: &str) -> Option<u16> {
        use std::io::{Read, Write};
        let address = format!("127.0.0.1:{}", self.port).parse().unwrap();
        let mut stream = std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(500)).ok()?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).ok()?;
        let request = format!(
            "{method} {path} HTTP/1.1\r\nhost: localhost\r\naccept: text/html\r\nconnection: close\r\ncontent-type: application/x-www-form-urlencoded\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        answer.split(' ').nth(1)?.parse().ok()
    }

    fn log_in(&self, email: &str, password: &str) -> Option<u16> {
        self.send("POST", "/login", &form(&[("email", email), ("password", password)]))
    }
}

/// Two servers behind a load balancer are two processes that share their
/// database and nothing else: the failures one counts refuse the next try
/// on the other.
#[test]
fn the_instances_that_share_a_database_count_failures_together() {
    let dir = std::env::temp_dir().join(format!("facile-accounts-instances-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // `facile serve` is production: passwords are hashed with Argon2id, as on a real server.
    let app = format!("fn home(req) = \"Hello\"\n\napp(\"Essai\")\n  |> auth.accounts({{secret: \"{KEY}\"}})\n  |> on_get(\"/\" home)\n");
    std::fs::write(dir.join("app.ry"), app).unwrap();
    let database = format!("sqlite://{}", dir.join("shared.db").display());
    let one = Instance::start(&dir, &database);
    let two = Instance::start(&dir, &database);
    let email = address("balanced");
    let sign_up = form(&[("name", "Balanced"), ("email", &email), ("password", "long enough"), ("password_confirmation", "long enough")]);
    assert_eq!(one.send("POST", "/register", &sign_up), Some(303));
    // Five failures, on whichever instance the balancer picked.
    for instance in [&one, &two, &one, &two, &one] {
        assert_eq!(instance.log_in(&email, "a guess"), Some(422));
    }
    // The sixth try is refused by both, even with the right password.
    assert_eq!(two.log_in(&email, "long enough"), Some(429));
    assert_eq!(one.log_in(&email, "long enough"), Some(429));
    // Another account is not concerned; and a success on one instance
    // forgets the failures counted by the other.
    let other = address("careless");
    let sign_up = form(&[("name", "Careless"), ("email", &other), ("password", "long enough"), ("password_confirmation", "long enough")]);
    assert_eq!(two.send("POST", "/register", &sign_up), Some(303));
    for _ in 0..2 {
        for instance in [&one, &two, &one, &two] {
            assert_eq!(instance.log_in(&other, "a typo"), Some(422));
        }
        assert_eq!(two.log_in(&other, "long enough"), Some(303));
    }
    drop((one, two));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where the counts are: in the key-value store of a database that can be
/// shared, under a digest; in the memory of the server with `memory://`,
/// where the store of the application keeps nothing of them.
#[test]
fn the_failures_are_counted_in_the_store_of_a_shared_database() {
    let file = std::env::temp_dir().join(format!("facile-accounts-store-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let email = address("counted");
    let known = email.clone();
    with_folder("accounts", Some(format!("sqlite://{}", file.display())), move |rt| {
        assert_eq!(sign_up(&mut Browser::default(), rt, "Counted", &known, "long enough").status, 303);
        let mut b = Browser::from("203.0.113.40");
        assert!(facile::kv::keys("").unwrap().is_empty());
        for n in 1..=5 {
            assert_eq!(log_in(&mut b, rt, &known, "a guess").status, 422);
            let keys = facile::kv::keys("facile:throttle:").unwrap();
            assert_eq!(keys.len(), 1, "{keys:?}");
            assert!(!keys[0].contains("counted") && !keys[0].contains("203.0.113"), "{keys:?}");
            assert_eq!(facile::kv::get(&keys[0]), Ok(Some(n.to_string())));
        }
        // The counter ends with the 15 minutes its first failure started.
        let keys = facile::kv::keys("").unwrap();
        assert!(matches!(facile::kv::ttl(&keys[0]), Ok(Some(ms)) if ms > 890_000 && ms <= 900_000));
    });
    // Another server on that database (a runtime loaded again: another scope in
    // the memory of the process). What this process remembers is not wiped:
    // the tests that count in memory run beside this one, and
    // `the_instances_that_share_a_database_count_failures_together` shows two processes.
    with_folder("accounts", Some(format!("sqlite://{}", file.display())), move |rt| {
        let mut b = Browser::from("203.0.113.40");
        let a = log_in(&mut b, rt, &email, "long enough");
        assert_eq!(a.status, 429, "{}", a.body);
        let wait: u64 = a.header("retry-after").unwrap().parse().unwrap();
        assert!((1..=900).contains(&wait), "{wait}");
        // From another address the owner logs in: a login without failures writes nothing in the store.
        assert_eq!(log_in(&mut Browser::from("203.0.113.41"), rt, &email, "long enough").status, 303);
        assert_eq!(facile::kv::keys("").unwrap().len(), 1);
    });
    let _ = std::fs::remove_file(&file);
    // In memory: counted as before, and the store of the application is left alone.
    let email = address("in-memory");
    with_folder("accounts", None, move |rt| {
        assert_eq!(sign_up(&mut Browser::default(), rt, "Memory", &email, "long enough").status, 303);
        let before = facile::kv::keys("").unwrap();
        let mut b = Browser::from("203.0.113.42");
        for _ in 0..5 {
            assert_eq!(log_in(&mut b, rt, &email, "a guess").status, 422);
        }
        assert_eq!(log_in(&mut b, rt, &email, "long enough").status, 429);
        assert_eq!(facile::kv::keys("").unwrap(), before);
    });
}

#[test]
fn a_login_is_read_by_every_worker() {
    let app = app_with("", "");
    let files = [("app.ry", app.as_str())];
    let email = address("everywhere");
    let (send, receive) = std::sync::mpsc::channel();
    with_app("accounts-everywhere", &files, move |rt| {
        let mut b = Browser::default();
        assert_eq!(sign_up(&mut b, rt, "Everywhere", &email, "long enough").status, 303);
        send.send(b.cookies).unwrap();
    });
    let cookies = receive.recv().unwrap();
    with_app("accounts-everywhere", &files, move |rt| {
        let mut b = Browser { cookies, ..Browser::default() };
        assert_eq!(b.get(rt, "/").body, "Hello Everywhere");
    });
}

#[test]
fn without_a_mailer_the_link_is_printed_while_developing() {
    let app = app_with("url: \"https://shop.example/\"", "");
    with_app("accounts-printed", &[("app.ry", &app)], |rt| {
        let email = address("printed");
        assert_eq!(sign_up(&mut Browser::default(), rt, "Printed", &email, "long enough").status, 303);
        facile::rythme::io::capture();
        let known = Browser::default().post(rt, "/forgot-password", &form(&[("email", &email)]));
        let unknown = Browser::default().post(rt, "/forgot-password", &form(&[("email", &address("nobody"))]));
        let shown = facile::rythme::io::take_captured();
        assert_eq!((known.status, &known.body), (200, &unknown.body));
        // One line, for the account only, with the address the application gave.
        assert_eq!(shown.lines().count(), 1, "{shown}");
        let link = shown.trim().strip_prefix(&format!("Password reset for {email}: ")).unwrap_or_else(|| panic!("{shown}"));
        let path = link.strip_prefix("https://shop.example").unwrap_or_else(|| panic!("{link}"));
        assert_eq!(Browser::default().get(rt, path).status, 200);
    });
}

#[test]
fn a_mailer_that_fails_tells_nothing_to_the_visitor() {
    let app = app_with("mailer: fn(link) = fail(\"the mail server is down\")", "");
    with_app("accounts-mailer-down", &[("app.ry", &app)], |rt| {
        let email = address("unlucky");
        assert_eq!(sign_up(&mut Browser::default(), rt, "Unlucky", &email, "long enough").status, 303);
        facile::rythme::io::capture();
        let known = Browser::default().post(rt, "/forgot-password", &form(&[("email", &email)]));
        let unknown = Browser::default().post(rt, "/forgot-password", &form(&[("email", &address("nobody"))]));
        let shown = facile::rythme::io::take_captured();
        assert_eq!((known.status, &known.body), (200, &unknown.body));
        assert!(shown.contains("the mailer of `auth.accounts` failed") && shown.contains("the mail server is down"), "{shown}");
    });
}

#[test]
fn the_host_of_the_request_is_in_the_link_only_when_nothing_else_says() {
    let app = "links = model(\"accounts_links\" {url: :text})\n\nfn last(req) = links |> order_by(:id :desc) |> db.first\n\n\
               app(\"Essai\")\n  |> auth.accounts({secret: \"a key of at least thirty-two bytes, for the tests\" hasher: :fast_for_tests mailer: fn(link) = db.insert(links {url: link.url})})\n\
               \x20 |> models([links])\n  |> on_get(\"/last\" last)\n";
    with_app("accounts-host", &[("app.ry", app)], |rt| {
        let email = address("hosted");
        assert_eq!(sign_up(&mut Browser::default(), rt, "Hosted", &email, "long enough").status, 303);
        let mut ask = |headers: &[(&str, &str)]| {
            let mut b = Browser::default();
            assert_eq!(b.send_with(rt, "POST", "/forgot-password", headers, &form(&[("email", &email)])).status, 200);
            json(&b.api(rt, "/last"))["url"].as_str().unwrap().to_string()
        };
        assert!(ask(&[]).starts_with("http://localhost/reset-password?token="));
        assert!(ask(&[("host", "shop.example:8443"), ("x-forwarded-proto", "https")])
            .starts_with("https://shop.example:8443/reset-password?token="));
        // A `Host` that is not a host is not written in a link.
        assert!(ask(&[("host", "evil.example/path?x=")]).starts_with("http://localhost/reset-password?token="));
    });
}

#[test]
fn under_the_strict_shield_the_cookies_are_strict() {
    let app =
        app_with("", "  |> on_get(\"/visit\" fn(req) = \"ok\" |> with_session({n: 1}))\n  |> middleware(mw.shield({preset: :strict}))\n");
    with_app("accounts-strict", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        let a = b.get(rt, "/visit");
        assert!(a.header("set-cookie").unwrap().ends_with("; HttpOnly; SameSite=Strict"), "{:?}", a.header("set-cookie"));
        let a = sign_up(&mut b, rt, "Strict", &address("strict"), "long enough");
        assert_eq!(a.status, 303, "{}", a.body);
        assert!(a.all("set-cookie").iter().all(|c| c.contains("; SameSite=Strict")), "{:?}", a.all("set-cookie"));
        // The pages keep their own policy under the shield: one header, theirs.
        let a = b.get(rt, "/login");
        assert_eq!(a.all("content-security-policy").len(), 1);
        assert!(a.header("content-security-policy").unwrap().starts_with("default-src 'none'; style-src 'self' 'sha256-"));
        assert!(a.header("x-frame-options").is_some(), "the other headers of the shield are there");
        // The shield refuses the forms of another site before the pages do.
        let a = b.send_with(rt, "POST", "/login", &[("sec-fetch-site", "cross-site")], "email=a%40b.c&password=x");
        assert_eq!(a.status, 403);
    });
}

#[test]
fn only_what_reads_the_visitor_is_computed_again() {
    let app = app_with(
        "",
        "  |> on_get(\"/plain\" fn(req) = \"plain {random(1 1000000000)}\")\n  |> on_get(\"/pure\" fn(req) = \"the same for everyone\")\n\
         \x20 |> on_get(\"/session\" fn(req) = \"{random(1 1000000000)} {req.session()}\")\n  |> on_get(\"/guarded\" inside [auth.login_required])\n",
    );
    with_app("accounts-cache", &[("app.ry", &app)], |rt| {
        let mut b = Browser::default();
        // A page that reads the session, the user, or is behind `auth.login_required`: computed for each request.
        assert_ne!(b.get(rt, "/session").body, b.get(rt, "/session").body);
        assert_eq!(b.get(rt, "/").body, "Hello stranger");
        assert_eq!(b.get(rt, "/guarded").status, 303);
        let email = address("cached");
        assert_eq!(sign_up(&mut b, rt, "Cached", &email, "long enough").status, 303);
        assert_eq!(b.get(rt, "/").body, "Hello Cached");
        assert_eq!(b.get(rt, "/guarded").body, "inside");
        assert_eq!(b.get(rt, "/guarded").body, "inside");
        // The answer given to a user is never given to a visitor.
        assert_eq!(Browser::default().get(rt, "/").body, "Hello stranger");
        assert_eq!(Browser::default().get(rt, "/guarded").status, 303);
        // The login page, which reads nothing of the visitor, is the same for all.
        assert_eq!(b.get(rt, "/login").body, Browser::default().get(rt, "/login").body);
    });
}

#[test]
fn an_administrator_made_when_the_server_starts() {
    let email = address("founder");
    let app = app_with(
        "registration: false",
        &format!(
            "  |> on_get(\"/back\" inside [auth.admin_required])\n  |> on_start(fn() = auth.create_user({{email: \"{email}\" name: \"Founder\" password: \"the first password\" admin: true}}))\n"
        ),
    );
    with_app("accounts-seed", &[("app.ry", &app)], move |rt| {
        let mut b = Browser::default();
        assert_eq!(b.get(rt, "/register").status, 404);
        assert_eq!(log_in(&mut b, rt, &email, "the first password").status, 303);
        assert_eq!(b.get(rt, "/back").body, "inside");
    });
    // While the file of the application is read, no server has started: said, not guessed.
    let early = "made = auth.create_user({email: \"early@example.com\" name: \"Early\" password: \"long enough\"})\n\n\
                 fn home(req) = text(made)\n\napp(\"Essai\")\n  |> auth.accounts({hasher: :fast_for_tests})\n  |> on_get(\"/\" home)\n";
    with_app("accounts-early", &[("app.ry", early)], |rt| {
        let a = Browser::default().api(rt, "/");
        assert!(a.body.contains("this needs accounts") || a.body.contains("once the server has started"), "{}", a.body);
        assert!(!a.body.contains("early@example.com"), "{}", a.body);
    });
}
