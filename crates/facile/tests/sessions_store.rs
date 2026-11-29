//! Sessions kept on the server: `settings(app {session: {store: :kv}})`.
//! The cookie holds a random id, signed; the record is in the key-value
//! store of the application, where `clear_session` deletes it; logins of
//! `auth.accounts` are kept there too, and `auth.logout_everywhere` ends
//! them all. On each database: memory://, SQLite, and the servers whose
//! address a variable gives (`FACILE_TEST_POSTGRES`, `FACILE_TEST_MYSQL`,
//! `FACILE_TEST_REDIS`).

mod support;

use facile::runtime::Runtime;
use facile::testing::{parse_response, request};
use support::{load_error, on_worker, Answer};

const KEY: &str = "a key of at least thirty-two bytes, for the tests";

/// A browser: it keeps the cookies it is given, and sends them back.
#[derive(Default, Clone)]
struct Browser {
    cookies: Vec<(String, String)>,
}

impl Browser {
    fn send(&mut self, rt: &mut Runtime, method: &str, target: &str, body: &str) -> Answer {
        let cookie = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let mut headers: Vec<(&str, &str)> = vec![("accept", "text/html")];
        if method == "POST" {
            headers.push(("content-type", "application/x-www-form-urlencoded"));
        }
        if !cookie.is_empty() {
            headers.push(("cookie", &cookie));
        }
        let (status, headers, body) = parse_response(&rt.respond(&request(method, target, &headers, body)));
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
        self.send(rt, "GET", target, "")
    }

    fn post(&mut self, rt: &mut Runtime, target: &str, body: &str) -> Answer {
        self.send(rt, "POST", target, body)
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// What a signed cookie holds: the text before its expiry and its signature.
fn held(token: &str) -> String {
    let payload = token.split('.').next().unwrap();
    String::from_utf8(facile::secure::b64url_decode(payload).unwrap()).unwrap()
}

fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn app_source() -> String {
    format!(
        r#"
fn counter(req)
  n = unwrap_or(get(req.session() "n") 0) + 1
  json({{n: n}}) |> with_session({{..req.session() n: n}})
end

fn show(req) = json(req.session())

fn big(req) = "kept" |> with_session({{text: "x".repeat(20000)}})

fn renew(req) = "renewed" |> with_session({{user: 7}} {{renew: true}})

fn out(req) = "bye" |> clear_session()

fn me(req) = match req.user()
  Some(u) -> "Hello {{u.name}}"
  None -> "Hello stranger"
end

fn everywhere(req) = match auth.logout_everywhere(unwrap(req.user()))
  Ok(u) -> "logged out everywhere, {{u.name}}"
  Err(e) -> problem(500 e.error)
end

app("Kept")
  |> settings({{secret: "{KEY}" session: {{store: :kv ttl: 3600}}}})
  |> auth.accounts({{hasher: :fast_for_tests}})
  |> on_get("/count" counter)
  |> on_get("/show" show)
  |> on_get("/big" big)
  |> on_get("/renew" renew)
  |> on_get("/out" out)
  |> on_get("/me" me)
  |> on_post("/everywhere" everywhere)
"#
    )
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("facile-sessions-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ry"), app_source()).unwrap();
    dir
}

/// Loads the application on `url`, as a new server would, and runs `f` with it.
fn server(dir: &std::path::Path, url: &str, f: impl FnOnce(&mut Runtime) + Send + 'static) {
    let entry = dir.join("app.ry");
    let url = url.to_string();
    on_worker(move || {
        let mut rt = Runtime::load(&entry, false).expect("the application loads");
        rt.settings.database = Some(url);
        rt.start(true).expect("it starts");
        f(&mut rt);
    });
}

fn n(a: &Answer) -> i64 {
    let v: serde_json::Value = serde_json::from_str(&a.body).unwrap_or_else(|e| panic!("{e}: {}", a.body));
    v["n"].as_i64().unwrap_or(0)
}

fn form(fields: &[(&str, &str)]) -> String {
    let encode = |s: &str| {
        s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()
    };
    fields.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect::<Vec<_>>().join("&")
}

/// An address no other test, and no earlier run on the same database, uses.
fn address(name: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("{name}-{}-{nanos}@example.com", std::process::id())
}

fn scenario(name: &str, url: &str) {
    let dir = folder(name);
    let (ada, before) = (Browser::default(), std::sync::Arc::new(std::sync::Mutex::new(Browser::default())));
    let kept = before.clone();
    let email = address("ada");
    let email_again = email.clone();
    server(&dir, url, move |rt| {
        let mut ada = ada;
        assert_eq!(n(&ada.get(rt, "/count")), 1);
        // The cookie holds an id, signed: not the record.
        let token = ada.cookie("facile_session").expect("a session cookie").to_string();
        let id = held(&token);
        assert!(is_id(&id), "{id}");
        assert!(!token.contains("eyJ"), "{token}");
        // The record is in the store, under the id.
        let key = format!("facile:session:{id}");
        assert_eq!(facile::kv::get(&key).unwrap().as_deref(), Some("{\"n\":1}"));
        assert!(matches!(facile::kv::ttl(&key), Ok(Some(ms)) if ms > 3_500_000 && ms <= 3_600_000));
        // The next request finds it, under the same id.
        assert_eq!(n(&ada.get(rt, "/count")), 2);
        assert_eq!(held(ada.cookie("facile_session").unwrap()), id);
        // Larger than a cookie holds: kept all the same, and the cookie stays small.
        let a = ada.get(rt, "/big");
        assert_eq!((a.status, a.body.as_str()), (200, "kept"));
        assert!(ada.cookie("facile_session").unwrap().len() < 200);
        assert_eq!(facile::kv::get(&key).unwrap().map(|v| v.len()), Some(20_000 + "{\"text\":\"\"}".len()));
        // A changed cookie, or another id, is no session.
        let mut forger = Browser::default();
        forger.cookies.push(("facile_session".into(), format!("x{token}")));
        assert_eq!(forger.get(rt, "/show").body, "{}");
        // Each visitor has its own: the response is computed for each request, never kept.
        assert_eq!(n(&Browser::default().get(rt, "/count")), 1);
        assert_eq!(ada.get(rt, "/show").body.len(), 20_000 + "{\"text\":\"\"}".len());
        *kept.lock().unwrap() = ada;
        // Logins of the accounts are kept there too.
        let mut b = Browser::default();
        let a = b.post(
            rt,
            "/register",
            &form(&[("name", "Ada"), ("email", &email), ("password", "long enough"), ("password_confirmation", "long enough")]),
        );
        assert_eq!(a.status, 303, "{}", a.body);
        let login = held(b.cookie("facile_user").unwrap());
        assert!(is_id(&login), "{login}");
        assert!(facile::kv::get(&format!("facile:login:{login}")).unwrap().is_some());
        assert_eq!(b.get(rt, "/me").body, "Hello Ada");
        // Logging out deletes the login: its cookie, copied before, opens nothing.
        let copy = b.clone();
        assert_eq!(b.post(rt, "/logout", "").status, 303);
        assert_eq!(facile::kv::get(&format!("facile:login:{login}")).unwrap(), None);
        assert_eq!(copy.clone().get(rt, "/me").body, "Hello stranger");
    });
    // Another server on the same database: it reads the same sessions.
    let kept = before.clone();
    server(&dir, url, move |rt| {
        let mut ada = kept.lock().unwrap().clone();
        assert_eq!(ada.get(rt, "/show").body.len(), 20_000 + "{\"text\":\"\"}".len());
        let id = held(ada.cookie("facile_session").unwrap());
        // `{renew: true}`: a new id, and the old one opens nothing.
        let old = ada.clone();
        assert_eq!(ada.get(rt, "/renew").body, "renewed");
        let new = held(ada.cookie("facile_session").unwrap());
        assert!(is_id(&new) && new != id, "{new}");
        assert_eq!(facile::kv::get(&format!("facile:session:{id}")).unwrap(), None);
        assert_eq!(old.clone().get(rt, "/show").body, "{}");
        assert_eq!(ada.get(rt, "/show").body, "{\"user\":7}");
        // `clear_session` deletes the record.
        let copy = ada.clone();
        assert_eq!(ada.get(rt, "/out").body, "bye");
        assert_eq!(ada.cookie("facile_session"), None);
        assert_eq!(facile::kv::get(&format!("facile:session:{new}")).unwrap(), None);
        assert_eq!(copy.clone().get(rt, "/show").body, "{}");
        // Logged in on two devices, then out of both at once.
        let mut phone = Browser::default();
        let mut laptop = Browser::default();
        for b in [&mut phone, &mut laptop] {
            let a = b.post(rt, "/login", &form(&[("email", &email_again), ("password", "long enough")]));
            assert_eq!(a.status, 303, "{}", a.body);
            assert_eq!(b.get(rt, "/me").body, "Hello Ada");
        }
        let a = phone.post(rt, "/everywhere", "");
        assert_eq!((a.status, a.body.as_str()), (200, "logged out everywhere, Ada"));
        assert_eq!(phone.get(rt, "/me").body, "Hello stranger");
        assert_eq!(laptop.get(rt, "/me").body, "Hello stranger");
        let user = facile::auth::users::find_by_email(&email_again).unwrap().unwrap();
        assert_eq!(facile::kv::keys(&format!("facile:logins:{}:", user.id)).unwrap(), Vec::<String>::new());
        // The button of the account page does the same.
        for b in [&mut phone, &mut laptop] {
            assert_eq!(b.post(rt, "/login", &form(&[("email", &email_again), ("password", "long enough")])).status, 303);
        }
        let account = laptop.get(rt, "/account");
        assert!(account.body.contains("<input type=\"hidden\" name=\"everywhere\" value=\"1\"><button type=\"submit\" class=\"ghost\">Log out of every device</button>"), "{}", account.body);
        assert_eq!(laptop.post(rt, "/logout", "everywhere=1").status, 303);
        assert_eq!(phone.get(rt, "/me").body, "Hello stranger");
        assert_eq!(laptop.get(rt, "/me").body, "Hello stranger");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn in_memory() {
    scenario("memory", "memory://");
}

#[test]
fn on_sqlite() {
    let dir = std::env::temp_dir().join(format!("facile-sessions-store-sqlite-db-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    scenario("sqlite", &format!("sqlite://{}", dir.join("app.db").display()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The address of a server to test on, when its variable gives one.
fn variable(name: &str) -> Option<String> {
    let url = std::env::var(name).ok().filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("{name} is not set: sessions kept on the server are not tested there");
    }
    url
}

#[test]
fn on_postgres() {
    let Some(url) = variable("FACILE_TEST_POSTGRES") else { return };
    scenario("postgres", &url);
}

#[test]
fn on_mysql() {
    let Some(url) = variable("FACILE_TEST_MYSQL") else { return };
    scenario("mysql", &url);
}

#[test]
fn on_redis() {
    let Some(url) = variable("FACILE_TEST_REDIS") else { return };
    scenario("redis", &url);
}

#[test]
fn the_signed_cookie_stays_the_default() {
    let dir = std::env::temp_dir().join(format!("facile-sessions-store-default-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("app.ry"),
        format!("app(\"Cookie\") |> settings({{secret: \"{KEY}\"}}) |> on_get(\"/\" fn(req) = \"hi\" |> with_session({{n: 1}}))\n"),
    )
    .unwrap();
    // A database of its own: nothing else writes in its store.
    let url = format!("sqlite://{}", dir.join("app.db").display());
    server(&dir, &url, |rt| {
        let mut b = Browser::default();
        assert_eq!(b.get(rt, "/").body, "hi");
        assert_eq!(held(b.cookie("facile_session").unwrap()), "{\"n\":1}");
        assert!(facile::kv::keys("facile:session:").unwrap().is_empty());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_settings_of_sessions_say_what_to_write() {
    for (setting, wanted) in [
        ("{session: {store: :redis}}", "`store` is :cookie (the default: the session in its cookie, signed) or :kv"),
        ("{session: {ttl: 0}}", "`ttl` is how long a session lasts, in seconds, above 0"),
        ("{session: {where: :kv}}", "`session` has no `where`: it takes `store` and `ttl`"),
        ("{session: :kv}", "`session` says where sessions are kept and how long they last: `{session: {store: :kv ttl: 86400}}`"),
    ] {
        let app = format!("app(\"Wrong\") |> settings({setting})\n");
        let said = load_error("sessions-store-wrong", &[("app.ry", &app)]);
        assert!(said.contains(wanted), "{setting}: {said}");
    }
    let app = format!(
        "app(\"Wrong\") |> settings({{secret: \"{KEY}\"}}) |> on_get(\"/\" fn(req) = \"x\" |> with_session({{n: 1}} {{fresh: true}}))\n"
    );
    let dir = std::env::temp_dir().join(format!("facile-sessions-store-option-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ry"), app).unwrap();
    server(&dir, "memory://", |rt| {
        let a = Browser::default().get(rt, "/");
        assert_eq!(a.status, 500);
    });
    let _ = std::fs::remove_dir_all(&dir);
}
