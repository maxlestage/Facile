//! Sessions: a record kept in a signed cookie, and the key that signs.
//!
//! `req.session()` reads the record, `with_session(response record)`
//! writes it, `clear_session(response)` ends it. The cookie holds the
//! record itself, as JSON, signed with HMAC-SHA256 (the visitor can read
//! it, not change it): nothing is kept on the server, and every worker,
//! every server of several, reads the same session.
//!
//! The key is `APP_KEY` (or `settings(app {secret: "..."})`), 32 bytes or
//! more. Without one, a random key is drawn when the first session is
//! signed, and a warning says so: sessions then end when the server stops.
//! After a change of key, the old ones (`APP_KEY_PREVIOUS`, or
//! `{previous_secret: [...]}`) are still accepted.
//!
//! Nothing here runs for an application that reads no session.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use facile_core::util::{field, tr};
use rythme::value::Value;

use crate::http::Request;
use crate::secure::signing::{Signer, MIN_KEY_BYTES};

/// The cookie of the session.
pub const COOKIE: &str = "facile_session";

/// How long a session lasts when the application does not say: 30 days.
pub const DEFAULT_TTL: u64 = 30 * 24 * 3600;

/// The largest cookie written: browsers refuse them above 4096 bytes, name and attributes included.
const MAX_COOKIE: usize = 3800;

/// What the application wrote in its settings.
#[derive(Clone, Default)]
struct Asked {
    secret: Option<String>,
    previous: Vec<String>,
    ttl: Option<u64>,
}

/// The keys of an application: the one that signs, and the older ones.
pub struct Keys {
    pub current: Vec<u8>,
    pub previous: Vec<Vec<u8>>,
}

impl Keys {
    /// A signer for one purpose (`"session"`, `"password-reset"`...).
    pub fn signer(&self, purpose: &str) -> Signer {
        Signer::new(&self.current, &self.previous, purpose)
    }
}

struct Sessions {
    signer: Signer,
    ttl: u64,
}

thread_local! {
    /// `None` on a thread that loaded no application.
    static ASKED: RefCell<Option<Asked>> = const { RefCell::new(None) };
    static KEYS: RefCell<Option<Rc<Keys>>> = const { RefCell::new(None) };
    static SESSIONS: RefCell<Option<Rc<Sessions>>> = const { RefCell::new(None) };
}

/// The settings of the application the server loaded first: those of the
/// threads that load none (Rythme's tasks, `async fn`).
static FIRST: OnceLock<Asked> = OnceLock::new();

fn texts(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Text(t)) => vec![t.to_string()],
        Some(Value::List(l)) => l.iter().map(|x| x.display()).collect(),
        _ => Vec::new(),
    }
}

/// Reads the settings of an application when it is loaded, on its thread.
/// The keys themselves are only looked for when a session is first read
/// or written.
pub fn configure(settings: &Value) {
    let asked = Asked {
        secret: field(settings, "secret").map(|s| s.display()).filter(|s| !s.is_empty()),
        previous: texts(field(settings, "previous_secret")),
        ttl: match field(settings, "session_ttl") {
            Some(Value::Int(n)) if *n > 0 => Some(*n as u64),
            _ => None,
        },
    };
    let _ = FIRST.set(asked.clone());
    ASKED.with(|a| *a.borrow_mut() = Some(asked));
    KEYS.with(|k| *k.borrow_mut() = None);
    SESSIONS.with(|s| *s.borrow_mut() = None);
}

fn asked() -> Asked {
    ASKED.with(|a| a.borrow().clone()).or_else(|| FIRST.get().cloned()).unwrap_or_default()
}

/// What says a key is too short, for the setting or the variable `name`.
pub fn too_short(name: &str) -> String {
    tr(
        &format!("{name} must be at least {MIN_KEY_BYTES} bytes long: make one with `openssl rand -base64 48`"),
        &format!("{name} doit faire au moins {MIN_KEY_BYTES} octets : faites-en une avec `openssl rand -base64 48`"),
    )
}

/// The key drawn for this process when the application has none: the same
/// for every worker. `facile dev` gives its own to the servers it starts,
/// so that sessions survive a reload.
fn random_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        rythme::io::err_line(&format!(
            "facile: {}",
            tr(
                "no APP_KEY: a random key signs the sessions, which stop working when the server restarts (set APP_KEY to 32 random bytes or more: `openssl rand -base64 48`)",
                "pas d'APP_KEY : une clé tirée au hasard signe les sessions, qui cessent de marcher quand le serveur redémarre (donnez à APP_KEY 32 octets aléatoires ou plus : `openssl rand -base64 48`)",
            )
        ));
        std::env::var("FACILE_DEV_KEY").ok().filter(|k| k.len() >= MIN_KEY_BYTES).unwrap_or_else(crate::secure::random_key)
    })
}

/// The keys of this thread's application: its setting `secret`, else
/// `APP_KEY`, else a random key; and the older keys still accepted.
pub fn keys() -> Result<Rc<Keys>, String> {
    if let Some(k) = KEYS.with(|k| k.borrow().clone()) {
        return Ok(k);
    }
    let asked = asked();
    let variable = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let current = match (asked.secret, variable("APP_KEY")) {
        (Some(s), _) if s.len() < MIN_KEY_BYTES => return Err(too_short(&tr("the setting `secret`", "le réglage `secret`"))),
        (Some(s), _) => s,
        (None, Some(k)) if k.len() < MIN_KEY_BYTES => return Err(too_short("APP_KEY")),
        (None, Some(k)) => k,
        (None, None) => random_key().to_string(),
    };
    let mut previous: Vec<Vec<u8>> = Vec::new();
    for old in &asked.previous {
        if old.len() < MIN_KEY_BYTES {
            return Err(too_short(&tr("each key of `previous_secret`", "chaque clé de `previous_secret`")));
        }
        previous.push(old.clone().into_bytes());
    }
    // Several old keys: separated by commas.
    for old in variable("APP_KEY_PREVIOUS").unwrap_or_default().split([',', '\n']).map(str::trim).filter(|k| !k.is_empty()) {
        if old.len() < MIN_KEY_BYTES {
            return Err(too_short(&tr("each key of APP_KEY_PREVIOUS", "chaque clé d'APP_KEY_PREVIOUS")));
        }
        previous.push(old.as_bytes().to_vec());
    }
    let keys = Rc::new(Keys { current: current.into_bytes(), previous });
    KEYS.with(|k| *k.borrow_mut() = Some(keys.clone()));
    Ok(keys)
}

fn sessions() -> Result<Rc<Sessions>, String> {
    if let Some(s) = SESSIONS.with(|s| s.borrow().clone()) {
        return Ok(s);
    }
    let made = Rc::new(Sessions { signer: keys()?.signer("session"), ttl: asked().ttl.unwrap_or(DEFAULT_TTL) });
    SESSIONS.with(|s| *s.borrow_mut() = Some(made.clone()));
    Ok(made)
}

/// The session of a request, as the JSON text of its record: `None`
/// without a cookie, or with one that was changed, has expired, or was
/// signed with another key.
pub fn read(req: &Request) -> Result<Option<String>, String> {
    let Some(token) = req.cookie_text(COOKIE) else { return Ok(None) };
    Ok(sessions()?.signer.unsign(&token))
}

/// A `Set-Cookie` line: `HttpOnly`, `SameSite=Lax` (`Strict` under the
/// strict shield), `Secure` in production.
pub fn cookie_line(name: &str, value: &str, max_age: u64) -> String {
    let mut line = format!("{name}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=");
    line.push_str(if crate::host::respond::cookies_are_strict() { "Strict" } else { "Lax" });
    if crate::runtime::secure_cookies() {
        line.push_str("; Secure");
    }
    line
}

/// The `Set-Cookie` line that writes a session, from the JSON of its record.
pub fn write(json: &str) -> Result<String, String> {
    let s = sessions()?;
    let token = s.signer.sign(json, Some(Duration::from_secs(s.ttl)));
    if token.len() > MAX_COOKIE {
        return Err(tr(
            &format!(
                "this session takes {} bytes, and a cookie holds {MAX_COOKIE} at most: keep ids in the session, and the rest in the database",
                token.len()
            ),
            &format!(
                "cette session prend {} octets, et un cookie en contient {MAX_COOKIE} au plus : gardez des identifiants dans la session, et le reste dans la base",
                token.len()
            ),
        ));
    }
    Ok(cookie_line(COOKIE, &token, s.ttl))
}

/// The `Set-Cookie` line that ends the session.
pub fn clear() -> String {
    cookie_line(COOKIE, "", 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::request;
    use facile_core::util;

    const KEY: &str = "a key of at least thirty-two bytes, for the tests";

    fn with_settings(fields: Vec<(&str, Value)>) {
        configure(&util::record(fields));
    }

    fn token_of(line: &str) -> String {
        line.split(';').next().unwrap().split_once('=').unwrap().1.to_string()
    }

    #[test]
    fn a_session_comes_back_from_its_cookie() {
        with_settings(vec![("secret", Value::text(KEY))]);
        let line = write("{\"cart\":[1,2]}").unwrap();
        assert!(line.starts_with("facile_session="), "{line}");
        assert!(line.ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax"), "{line}");
        let cookie = format!("theme=dark; facile_session={}", token_of(&line));
        let req = request("GET", "/", &[("cookie", &cookie)], "");
        assert_eq!(read(&req).unwrap().as_deref(), Some("{\"cart\":[1,2]}"));
        // No cookie, or one that was changed: no session.
        assert_eq!(read(&request("GET", "/", &[], "")).unwrap(), None);
        let changed = format!("facile_session=x{}", token_of(&line));
        assert_eq!(read(&request("GET", "/", &[("cookie", &changed)], "")).unwrap(), None);
        assert_eq!(clear(), "facile_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax");
    }

    #[test]
    fn the_lifetime_is_a_setting() {
        with_settings(vec![("secret", Value::text(KEY)), ("session_ttl", Value::Int(3600))]);
        let line = write("{}").unwrap();
        assert!(line.contains("; Max-Age=3600;"), "{line}");
        // The expiry is in the token too: `<value>.<seconds>.<signature>`.
        let expires: u64 = token_of(&line).split('.').nth(1).unwrap().parse().unwrap();
        let now = crate::secure::now();
        assert!((now + 3590..=now + 3610).contains(&expires));
    }

    #[test]
    fn old_keys_are_accepted_and_short_ones_refused() {
        let old = "the key the application had before, long enough";
        with_settings(vec![("secret", Value::text(old))]);
        let cookie = format!("facile_session={}", token_of(&write("{\"n\":1}").unwrap()));
        let req = request("GET", "/", &[("cookie", &cookie)], "");
        // Another key: the session is not read.
        with_settings(vec![("secret", Value::text(KEY))]);
        assert_eq!(read(&req).unwrap(), None);
        // The old key named: it is read again.
        with_settings(vec![("secret", Value::text(KEY)), ("previous_secret", Value::text(old))]);
        assert_eq!(read(&req).unwrap().as_deref(), Some("{\"n\":1}"));
        with_settings(vec![
            ("secret", Value::text(KEY)),
            ("previous_secret", Value::list(vec![Value::text("another old key, as long as the others"), Value::text(old)])),
        ]);
        assert_eq!(read(&req).unwrap().as_deref(), Some("{\"n\":1}"));
        with_settings(vec![("secret", Value::text("too short"))]);
        assert!(write("{}").unwrap_err().contains("32"));
        with_settings(vec![("secret", Value::text(KEY)), ("previous_secret", Value::text("short"))]);
        assert!(write("{}").unwrap_err().contains("previous_secret"));
    }

    #[test]
    fn a_session_too_large_for_a_cookie_is_refused() {
        with_settings(vec![("secret", Value::text(KEY))]);
        let big = format!("{{\"text\":\"{}\"}}", "x".repeat(4000));
        let e = write(&big).unwrap_err();
        assert!(e.contains("3800"), "{e}");
        assert!(write(&format!("{{\"text\":\"{}\"}}", "x".repeat(2000))).is_ok());
    }
}
