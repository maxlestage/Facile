//! Accounts: `auth.accounts(app)` adds the pages to sign up, log in, log out,
//! ask for a new password and turn two-factor codes on; `req.user()` is
//! the user who is logged in; `auth.login_required` and
//! `auth.admin_required` guard routes.
//!
//! - passwords are hashed with Argon2id; an address without an account
//!   takes as long to refuse as one with a wrong password;
//! - failed logins, requests for a reset link and two-factor codes are
//!   counted per account and address: 5 failures, then 15 minutes. The
//!   counts are in the key-value store of the database, so that several
//!   instances count together (in memory with `memory://`, see
//!   [`crate::secure::throttle`]);
//! - the login is a signed cookie (`HttpOnly`, `SameSite=Lax`), which a
//!   change of password ends everywhere; with `settings(app {session:
//!   {store: :kv}})` the cookie holds a random id and the login is kept in
//!   the key-value store, where logging out deletes it;
//!   [`end_logins`] (`auth.logout_everywhere`) ends every login of a user;
//! - the reset link is signed, lasts one hour and works once;
//! - the secret of the two-factor codes is encrypted in the database, for
//!   the row of its user.
//!
//! The application says what it wants in its field `accounts`
//! ([`crate::host::auth`]); [`prepare`] reads it when the application is
//! loaded, [`start`] finds the keys and makes the table when the server
//! starts. An application without accounts runs nothing of this.

pub mod flows;
pub mod pages;
pub mod users;

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use facile_core::util::{field, tr};
use rythme::diagnostic::Fallible;
use rythme::source::Span;
use rythme::value::Value;

use crate::secure::password::PasswordHasher;
use crate::secure::signing::Signer;
use crate::secure::throttle::Throttle;
use crate::secure::totp::Totp;
use crate::secure::vault::{derive_key, Vault};
use users::User;

/// The cookie of a login: the user's id and the version of its sessions, signed.
pub const USER_COOKIE: &str = "facile_user";
/// The logins kept in the key-value store (`settings(app {session: {store:
/// :kv}})`): `facile:login:<id>` holds the claim of the user, `id:version`;
/// `facile:logins:<user>:<id>` lists the logins of a user, to end them all.
const LOGIN_PREFIX: &str = "facile:login:";
const LOGINS_PREFIX: &str = "facile:logins:";

/// The cookie that remembers, for five minutes, who typed the right
/// password and still has a two-factor code to give.
pub const PENDING_COOKIE: &str = "facile_two_factor";

/// What `auth.accounts(app {...})` asked.
#[derive(Clone, Debug)]
pub struct Config {
    /// Where the pages are: `""` for `/login`, `"/auth"` for `/auth/login`.
    pub prefix: String,
    /// Where users go after logging in, without `?next=`.
    pub home: String,
    /// The name of the application, in the pages and in authenticator apps.
    pub name: String,
    /// The public address of the site, for the links sent by e-mail.
    pub url: Option<String>,
    pub registration: bool,
    pub two_factor: bool,
    /// The addresses of the administrators, in lowercase.
    pub admins: Vec<String>,
    /// How long a login lasts, in seconds.
    pub session_ttl: u64,
    pub throttle: Throttle,
    /// The hasher of tests: refused in production.
    pub fast_hasher: bool,
    /// The language of the pages.
    pub lang: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            prefix: String::new(),
            home: "/".into(),
            name: "Facile".into(),
            url: None,
            registration: true,
            two_factor: true,
            admins: Vec::new(),
            session_ttl: 30 * 24 * 3600,
            throttle: Throttle::default(),
            fast_hasher: false,
            lang: "en".into(),
        }
    }
}

impl Config {
    /// The path of a page: `path("/login")`.
    pub fn path(&self, page: &str) -> String {
        format!("{}{page}", self.prefix)
    }

    /// The pages a visitor must reach without being logged in.
    fn open_to_visitors(&self, path: &str) -> bool {
        let Some(page) = path.strip_prefix(self.prefix.as_str()) else { return false };
        matches!(page.trim_end_matches('/'), "/login" | "/register" | "/forgot-password" | "/reset-password" | "/two-factor")
    }
}

/// The accounts of a running application: what it asked, and its keys.
pub struct State {
    pub config: Config,
    session: Signer,
    pending: Signer,
    reset: Signer,
    setup: Signer,
    vault: Vault,
    hasher: PasswordHasher,
}

thread_local! {
    static CONFIG: RefCell<Option<Arc<Config>>> = const { RefCell::new(None) };
    static STATE: RefCell<Option<Arc<State>>> = const { RefCell::new(None) };
    /// The function of the application that sends the reset links.
    static MAILER: RefCell<Option<Value>> = const { RefCell::new(None) };
    /// The user of the request being answered, once it was looked for.
    static SEEN: RefCell<(u64, Option<User>)> = const { RefCell::new((0, None)) };
}

/// The accounts of the application the server started first: those of the
/// threads that load none (Rythme's tasks, `async fn`).
static FIRST: OnceLock<Arc<State>> = OnceLock::new();

/// A setting given: not `()` nor `None`, and `x` for `Some(x)` (what `env("X")` gives).
pub(crate) fn given<'a>(options: &'a Value, key: &str) -> Option<&'a Value> {
    match field(options, key)? {
        Value::Unit => None,
        v @ Value::Variant(var) => match facile_core::util::variant_name(v).as_deref() {
            Some("None") => None,
            Some("Some") => var.fields.first(),
            _ => Some(v),
        },
        v => Some(v),
    }
}

/// Reads what the application asked (its field `accounts`) when it is
/// loaded, on its thread. `seed` is the same on every worker of this
/// application, and tells its counts of failures in memory from another
/// application's. An error for what cannot run: the hasher of tests in production.
pub fn prepare(app: &Value, seed: u64, production: bool) -> Result<(), String> {
    STATE.with(|s| *s.borrow_mut() = None);
    MAILER.with(|m| *m.borrow_mut() = None);
    let Some(options) = field(app, "accounts") else {
        CONFIG.with(|c| *c.borrow_mut() = None);
        return Ok(());
    };
    let text = |k: &str| given(options, k).map(|v| v.display());
    let flag = |k: &str, default: bool| match given(options, k) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    };
    let number = |v: Option<&Value>| match v {
        Some(Value::Int(n)) if *n > 0 => Some(*n as u64),
        _ => None,
    };
    let default = Config::default();
    let throttle = given(options, "throttle");
    let fast_hasher = given(options, "hasher").and_then(facile_core::util::name_of).as_deref() == Some("fast_for_tests");
    if fast_hasher && production {
        return Err(tr(
            "`auth.accounts(app {hasher: :fast_for_tests})` hashes passwords with almost no work, for tests: it is refused in production. Remove the option to hash with Argon2id",
            "`auth.accounts(app {hasher: :fast_for_tests})` hache les mots de passe presque sans travail, pour les tests : il est refusé en production. Retirez l'option pour hacher avec Argon2id",
        ));
    }
    let settings = field(app, "settings");
    let config = Config {
        prefix: text("prefix").map(|p| p.trim_end_matches('/').to_string()).unwrap_or_default(),
        home: text("home").unwrap_or(default.home),
        name: text("name").or_else(|| field(app, "name").map(|n| n.display())).filter(|n| !n.is_empty()).unwrap_or(default.name),
        url: text("url").map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty()),
        registration: flag("registration", true),
        two_factor: flag("two_factor", true),
        admins: match given(options, "admins") {
            Some(Value::List(l)) => l.iter().map(|a| users::normalize_email(&a.display())).collect(),
            Some(one @ Value::Text(_)) => vec![users::normalize_email(&one.display())],
            _ => Vec::new(),
        },
        session_ttl: number(given(options, "session_ttl")).unwrap_or(default.session_ttl),
        throttle: Throttle {
            max: number(throttle.and_then(|t| given(t, "attempts"))).map_or(default.throttle.max, |n| n.min(u32::MAX as u64) as u32),
            window: number(throttle.and_then(|t| given(t, "minutes")))
                .map_or(default.throttle.window, |m| Duration::from_secs(m.saturating_mul(60))),
            scope: seed,
        },
        // The tests of `facile test` log in often: they never wait for Argon2id.
        fast_hasher: fast_hasher || crate::testing::active(),
        lang: settings.and_then(|s| field(s, "lang")).map(|l| l.display()).unwrap_or_else(crate::runtime::default_lang),
    };
    users::remember();
    MAILER.with(|m| *m.borrow_mut() = given(options, "mailer").filter(|f| f.is_callable()).cloned());
    CONFIG.with(|c| *c.borrow_mut() = Some(Arc::new(config)));
    Ok(())
}

/// Whether this thread's application has accounts.
pub fn enabled() -> bool {
    CONFIG.with(|c| c.borrow().is_some())
}

/// Finds the keys of the application; with `first` (once for the whole
/// server, before the workers), creates or completes the table of the users.
pub fn start(first: bool) -> Result<(), String> {
    let Some(config) = CONFIG.with(|c| c.borrow().clone()) else { return Ok(()) };
    let keys = crate::session::keys()?;
    let signer = |purpose: &str| keys.signer(&format!("accounts-{purpose}"));
    // A key of its own for the encryption, derived from the application's: never the one that signs.
    let old: Vec<[u8; 32]> = keys.previous.iter().map(|k| derive_key(k, "two-factor-secrets")).collect();
    let state = Arc::new(State {
        session: signer("session"),
        pending: signer("two-factor"),
        reset: signer("password-reset"),
        setup: signer("two-factor-setup"),
        vault: Vault::new(&derive_key(&keys.current, "two-factor-secrets"), &old, "accounts-two-factor-secret"),
        hasher: if config.fast_hasher { PasswordHasher::insecure_fast_for_tests() } else { PasswordHasher::new() },
        config: (*config).clone(),
    });
    if first {
        users::migrate()?;
        state.hasher.warm();
    }
    let _ = FIRST.set(state.clone());
    STATE.with(|s| *s.borrow_mut() = Some(state));
    Ok(())
}

/// Creates or completes the table of the accounts, when the application
/// has some: what the start does once, for `facile db:migrate` and `facile db:seed`.
pub fn migrate() -> Result<(), String> {
    if CONFIG.with(|c| c.borrow().is_some()) {
        users::migrate()?;
    }
    Ok(())
}

/// What is said to an application that uses accounts without having added them.
pub fn missing() -> String {
    tr(
        "this needs accounts: add them to the application that is served, `app(\"Name\") |> auth.accounts()`",
        "cela demande des comptes : ajoutez-les à l'application servie, `app(\"Nom\") |> auth.accounts()`",
    )
}

/// The accounts of this thread's application.
pub fn state() -> Result<Arc<State>, String> {
    if let Some(s) = STATE.with(|s| s.borrow().clone()) {
        return Ok(s);
    }
    if enabled() {
        // The application has accounts, and its server has not started: its file is being read.
        return Err(tr(
            "the accounts work once the server has started: call this from a handler, or from a function given to `on_start`",
            "les comptes marchent une fois le serveur démarré : appelez ceci depuis un handler, ou depuis une fonction donnée à `on_start`",
        ));
    }
    // A thread that loaded no application (a task): the accounts of the server.
    if let Some(s) = FIRST.get().filter(|_| !crate::runtime::loaded_here()) {
        return Ok(s.clone());
    }
    Err(missing())
}

fn state_for(f: &str, span: Span) -> Fallible<Arc<State>> {
    state().map_err(|e| facile_core::util::error(f, e, span))
}

impl State {
    /// The user a signed claim (`id:version`) names, when its sessions are still of that version.
    fn user_of_claim(&self, signer: &Signer, token: &str) -> Result<Option<User>, String> {
        let Some((id, version)) = signer.unsign(token).as_deref().and_then(users::parse_claim) else { return Ok(None) };
        Ok(users::find(id)?.filter(|u| u.session_version == version))
    }

    /// The user of a login cookie.
    pub fn session_user(&self, token: &str) -> Result<Option<User>, String> {
        if crate::session::store() != crate::session::Store::Kv {
            return self.user_of_claim(&self.session, token);
        }
        // Kept on the server: the cookie names a login of the store, which names the user.
        let Some(id) = self.session.unsign(token).filter(|id| crate::session::is_id(id)) else { return Ok(None) };
        let Some((user, version)) = crate::kv::get(&format!("{LOGIN_PREFIX}{id}"))?.as_deref().and_then(users::parse_claim) else {
            return Ok(None);
        };
        Ok(users::find(user)?.filter(|u| u.session_version == version))
    }

    /// The value of the login cookie of a user; kept on the server, the
    /// login is written in the store first.
    pub fn session_token(&self, user: &User) -> Result<String, String> {
        let ttl = Duration::from_secs(self.config.session_ttl);
        if crate::session::store() != crate::session::Store::Kv {
            return Ok(self.session.sign(&user.claim(), Some(ttl)));
        }
        let id = crate::session::new_id();
        let ms = self.config.session_ttl.saturating_mul(1000);
        crate::kv::set_for(&format!("{LOGIN_PREFIX}{id}"), &user.claim(), ms)?;
        crate::kv::set_for(&format!("{LOGINS_PREFIX}{}:{id}", user.id), "", ms)?;
        Ok(self.session.sign(&id, Some(ttl)))
    }

    /// Logging out: a login kept on the server is deleted from the store.
    pub fn end_login(&self, token: &str) -> Result<(), String> {
        if crate::session::store() != crate::session::Store::Kv {
            return Ok(());
        }
        let Some(id) = self.session.unsign(token).filter(|id| crate::session::is_id(id)) else { return Ok(()) };
        if let Some((user, _)) = crate::kv::get(&format!("{LOGIN_PREFIX}{id}"))?.as_deref().and_then(users::parse_claim) {
            crate::kv::delete(&format!("{LOGINS_PREFIX}{user}:{id}"))?;
        }
        crate::kv::delete(&format!("{LOGIN_PREFIX}{id}")).map(|_| ())
    }

    /// The hash of a password; `None` when it is empty or too long.
    pub fn hash(&self, password: &str) -> Option<String> {
        self.hasher.hash(password)
    }

    /// The authenticator of a user whose two-factor codes are on.
    fn totp_of(&self, user: &User) -> Option<Totp> {
        let sealed = user.two_factor_secret.as_deref().filter(|_| user.two_factor)?;
        let secret = self.vault.open(&secret_context(user.id), sealed)?;
        Totp::from_base32(std::str::from_utf8(&secret).ok()?)
    }

    /// Whether a code is asked after the password of this user.
    fn asks_code(&self, user: &User) -> bool {
        self.config.two_factor && self.totp_of(user).is_some()
    }

    /// A key of the counts of failures: what is tried, and by whom.
    fn throttle_key(&self, what: &str, who: &str) -> String {
        format!("{what}|{who}")
    }
}

/// What an encrypted two-factor secret is bound to: it does not open in another row.
fn secret_context(id: i64) -> String {
    format!("user:{id}")
}

/// The user who is logged in for the request being answered: `None` for a
/// visitor. Looked for once per request (the cookie is checked, the row
/// read); marks the response as one that cannot be kept.
pub fn current_user(f: &str, span: Span) -> Fallible<Option<User>> {
    let state = state_for(f, span)?;
    let (serial, token) =
        crate::host::request::current(f, span, |r| (crate::host::request::serial(), r.cookie_text(USER_COOKIE).map(|c| c.into_owned())))?;
    if let Some(known) = SEEN.with(|s| {
        let s = s.borrow();
        (s.0 == serial).then(|| s.1.clone())
    }) {
        return Ok(known);
    }
    let user = match token {
        Some(token) => state.session_user(&token).map_err(|e| facile_core::util::error(f, e, span))?,
        None => None,
    };
    SEEN.with(|s| *s.borrow_mut() = (serial, user.clone()));
    Ok(user)
}

/// Forgets the user found for this request: it just logged in or out.
fn forget_seen() {
    SEEN.with(|s| *s.borrow_mut() = (0, None));
}

/// Why a user could not be made, by field.
pub type Invalid = Vec<(&'static str, String)>;

/// An address a person can have: one `@`, something before, a domain with a dot after.
fn valid_email(s: &str) -> bool {
    match s.split_once('@') {
        Some((name, domain)) => {
            !name.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !s.contains(|c: char| c.is_whitespace() || c.is_control())
        }
        None => false,
    }
}

/// What is wrong with the fields of a new account, in the language of the pages.
fn account_errors(t: &pages::Texts, name: &str, email: &str) -> pages::Errors {
    let mut errors = Vec::new();
    if name.trim().is_empty() {
        errors.push(("name", t.name_required));
    } else if name.trim().chars().count() > 120 {
        errors.push(("name", t.name_long));
    }
    let email = email.trim();
    if email.is_empty() {
        errors.push(("email", t.email_required));
    } else if email.len() > 254 || !valid_email(email) {
        errors.push(("email", t.email_invalid));
    }
    errors
}

fn password_errors(t: &pages::Texts, password: &str, confirmation: Option<&str>) -> pages::Errors {
    let mut errors = Vec::new();
    if password.chars().count() < 8 {
        errors.push(("password", t.password_short));
    } else if password.len() > crate::secure::password::MAX_PASSWORD_BYTES {
        errors.push(("password", t.password_long));
    } else if confirmation.is_some_and(|c| c != password) {
        errors.push(("password_confirmation", t.passwords_differ));
    }
    errors
}

/// Creates a user from code (an administrator when the server starts, an
/// account made by an administrator): the same rules as the sign-up page.
pub fn create_user(email: &str, name: &str, password: &str, admin: bool) -> Result<User, Invalid> {
    let state = state().map_err(|e| vec![("accounts", e)])?;
    let t = pages::texts(&state.config.lang);
    let mut errors = account_errors(t, name, email);
    errors.extend(password_errors(t, password, None));
    if !errors.is_empty() {
        return Err(errors.into_iter().map(|(f, m)| (f, m.to_string())).collect());
    }
    let hash = state.hash(password).ok_or_else(|| vec![("password", t.password_long.to_string())])?;
    let admin = admin || state.config.admins.contains(&users::normalize_email(email));
    match users::create(email, name, &hash, admin) {
        Ok(user) => Ok(user),
        Err(users::CreateError::Taken) => Err(vec![("email", t.taken.to_string())]),
        Err(users::CreateError::Database(e)) => Err(vec![("database", e)]),
    }
}

/// The logins of a user kept on the server, deleted from the store; how many there were.
fn delete_logins(user: i64) -> Result<usize, String> {
    if crate::session::store() != crate::session::Store::Kv {
        return Ok(0);
    }
    let prefix = format!("{LOGINS_PREFIX}{user}:");
    let mut ended = 0;
    for key in crate::kv::keys(&prefix)? {
        let id = &key[prefix.len()..];
        if crate::kv::delete(&format!("{LOGIN_PREFIX}{id}"))? {
            ended += 1;
        }
        crate::kv::delete(&key)?;
    }
    Ok(ended)
}

/// Logs a user out everywhere: every login it has, on every device, ends
/// (the version of its sessions changes, and the logins kept on the server
/// are deleted). Its password stays.
pub fn end_logins(id: i64) -> Result<User, Invalid> {
    let database = |e: String| vec![("database", e)];
    let Some(user) = users::find(id).map_err(database)? else {
        return Err(vec![("id", tr("no user has this id", "aucun utilisateur n'a cet identifiant"))]);
    };
    users::end_sessions(&user).map_err(database)?;
    delete_logins(id).map_err(database)?;
    forget_seen();
    users::find(id).map_err(database)?.ok_or_else(|| vec![("id", tr("no user has this id", "aucun utilisateur n'a cet identifiant"))])
}

/// Gives a user a new password: its sessions and reset links end.
pub fn set_password(id: i64, password: &str) -> Result<User, Invalid> {
    let state = state().map_err(|e| vec![("accounts", e)])?;
    let t = pages::texts(&state.config.lang);
    let errors = password_errors(t, password, None);
    if !errors.is_empty() {
        return Err(errors.into_iter().map(|(f, m)| (f, m.to_string())).collect());
    }
    let database = |e: String| vec![("database", e)];
    let Some(user) = users::find(id).map_err(database)? else {
        return Err(vec![("id", tr("no user has this id", "aucun utilisateur n'a cet identifiant"))]);
    };
    let hash = state.hash(password).ok_or_else(|| vec![("password", t.password_long.to_string())])?;
    users::set_password(&user, &hash).map_err(database)?;
    delete_logins(id).map_err(database)?;
    forget_seen();
    users::find(id).map_err(database)?.ok_or_else(|| vec![("id", tr("no user has this id", "aucun utilisateur n'a cet identifiant"))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for ok in ["ada@example.com", "a.b+c@sub.example.co.uk", "é@exemple.fr"] {
            assert!(valid_email(ok), "{ok}");
        }
        for bad in [
            "",
            "ada",
            "@example.com",
            "ada@",
            "ada@example",
            "ada@.com",
            "ada@example.",
            "a da@example.com",
            "ada@@example.com",
            "ada@exa\nmple.com",
        ] {
            assert!(!valid_email(bad), "{bad}");
        }
    }

    #[test]
    fn the_rules_of_a_new_account() {
        let t = pages::texts("en");
        assert!(account_errors(t, "Ada", "ada@example.com").is_empty());
        assert_eq!(account_errors(t, " ", "not an address"), vec![("name", t.name_required), ("email", t.email_invalid)]);
        assert_eq!(account_errors(t, &"x".repeat(121), ""), vec![("name", t.name_long), ("email", t.email_required)]);
        assert_eq!(account_errors(t, "Ada", &format!("{}@example.com", "x".repeat(250))), vec![("email", t.email_invalid)]);
        assert!(password_errors(t, "long enough", Some("long enough")).is_empty());
        assert_eq!(password_errors(t, "short", Some("short")), vec![("password", t.password_short)]);
        assert_eq!(password_errors(t, "long enough", Some("different")), vec![("password_confirmation", t.passwords_differ)]);
        assert_eq!(password_errors(t, &"x".repeat(1025), None), vec![("password", t.password_long)]);
        // Eight characters, not eight bytes.
        assert!(password_errors(t, "éééééééé", None).is_empty());
    }

    #[test]
    fn the_pages_of_visitors() {
        let c = Config { prefix: "/auth".into(), ..Config::default() };
        for open in ["/auth/login", "/auth/register", "/auth/forgot-password", "/auth/reset-password", "/auth/two-factor", "/auth/login/"] {
            assert!(c.open_to_visitors(open), "{open}");
        }
        for closed in ["/login", "/auth/account", "/auth", "/auth/logout", "/auth/loginx", "/dashboard", "/auth/two-factor/enable"] {
            assert!(!c.open_to_visitors(closed), "{closed}");
        }
        assert!(Config::default().open_to_visitors("/login"));
        assert_eq!(c.path("/login"), "/auth/login");
    }
}
