//! Accounts in Rythme, under the name `auth`:
//! `app("Shop") |> auth.accounts({name: "Shop"})` adds the pages,
//! `auth.login_required` and `auth.admin_required` guard routes,
//! `auth.users` is the model of the users. See [`crate::auth`].

use std::rc::Rc;

use facile_core::host;
use facile_core::util::{self, error, field, int_arg, name_of, record_arg, tr};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::symbol::Sym;
use rythme::value::{List, Record, Value};

use super::app::app_arg;
use crate::auth::{flows, given, users};
use crate::secure::signing::MIN_KEY_BYTES;

const OPTIONS: [&str; 13] = [
    "prefix",
    "home",
    "name",
    "url",
    "secret",
    "previous_secret",
    "registration",
    "two_factor",
    "admins",
    "session_ttl",
    "throttle",
    "mailer",
    "hasher",
];

/// A path of the site, without parameters: `/auth`, `/dashboard?tab=1`.
fn local_path(v: &Value) -> bool {
    matches!(v, Value::Text(p) if p.starts_with('/') && !p.starts_with("//") && !p.contains(|c: char| c == '\\' || c.is_whitespace() || c.is_control()))
}

/// Checks the options of `accounts`: each one is known, and of its kind.
fn check(options: &Record, span: Span) -> Fallible<()> {
    let wrong = |en: String, fr: String| Err(error("auth.accounts", tr(&en, &fr), span));
    let whole = Value::Record(Rc::new(options.clone()));
    for (k, raw) in options.iter() {
        if !OPTIONS.contains(&&**k) {
            let all = OPTIONS.join(", ");
            return wrong(format!("`{k}` is not one of its options: {all}"), format!("`{k}` n'est pas l'une de ses options : {all}"));
        }
        // `None` and `()` are an option left out (`env("APP_URL")` gives them).
        let Some(v) = given(&whole, k) else { continue };
        let short = util::short(raw);
        let ok = match &**k {
            "prefix" => {
                if !(local_path(v) && crate::router::Pattern::parse(&v.display()).is_ok_and(|p| p.is_static())) {
                    return wrong(
                        format!("`prefix` is where the pages go, a path that starts with `/` (`{{prefix: \"/auth\"}}` gives `/auth/login`), not {short}"),
                        format!("`prefix` dit où vont les pages, un chemin qui commence par `/` (`{{prefix: \"/auth\"}}` donne `/auth/login`), pas {short}"),
                    );
                }
                true
            }
            "home" => {
                if !local_path(v) {
                    return wrong(
                        format!("`home` is the page shown after logging in, a path of the site (`{{home: \"/dashboard\"}}`), not {short}"),
                        format!(
                            "`home` est la page montrée après la connexion, un chemin du site (`{{home: \"/dashboard\"}}`), pas {short}"
                        ),
                    );
                }
                true
            }
            "name" => matches!(v, Value::Text(t) if !t.trim().is_empty()),
            "url" => {
                if !matches!(v, Value::Text(u) if (u.starts_with("https://") || u.starts_with("http://")) && !crate::http::breaks_line(u)) {
                    return wrong(
                        format!("`url` is the public address of the site, for the links sent by e-mail (`{{url: \"https://example.com\"}}`), not {short}"),
                        format!("`url` est l'adresse publique du site, pour les liens envoyés par e-mail (`{{url: \"https://example.com\"}}`), pas {short}"),
                    );
                }
                true
            }
            "secret" => {
                if !matches!(v, Value::Text(s) if s.len() >= MIN_KEY_BYTES) {
                    return Err(error("auth.accounts", crate::session::too_short("`secret`"), span));
                }
                true
            }
            "previous_secret" => {
                let keys: Vec<&Value> = match v {
                    Value::List(l) => l.iter().collect(),
                    one => vec![one],
                };
                if !keys.iter().all(|k| matches!(k, Value::Text(s) if s.len() >= MIN_KEY_BYTES)) {
                    return Err(error(
                        "auth.accounts",
                        crate::session::too_short(&tr("each key of `previous_secret`", "chaque clé de `previous_secret`")),
                        span,
                    ));
                }
                true
            }
            "registration" | "two_factor" => matches!(v, Value::Bool(_)),
            "admins" => {
                let all = match v {
                    Value::List(l) => l.iter().all(|a| matches!(a, Value::Text(t) if t.contains('@'))),
                    Value::Text(t) => t.contains('@'),
                    _ => false,
                };
                if !all {
                    return wrong(
                        format!("`admins` is the list of the administrators' e-mail addresses (`{{admins: [\"me@example.com\"]}}`), not {short}"),
                        format!("`admins` est la liste des adresses e-mail des administrateurs (`{{admins: [\"moi@example.com\"]}}`), pas {short}"),
                    );
                }
                true
            }
            "session_ttl" => {
                if !matches!(v, Value::Int(n) if *n > 0) {
                    return wrong(
                        format!("`session_ttl` is how long a login lasts, in seconds, above 0 (`{{session_ttl: 86400}}` for a day), not {short}"),
                        format!("`session_ttl` est la durée d'une connexion, en secondes, au-dessus de 0 (`{{session_ttl: 86400}}` pour un jour), pas {short}"),
                    );
                }
                true
            }
            "throttle" => {
                let ok = match v {
                    Value::Record(t) => {
                        t.iter().all(|(k, n)| matches!(&**k, "attempts" | "minutes") && matches!(n, Value::Int(n) if *n > 0))
                    }
                    _ => false,
                };
                if !ok {
                    return wrong(
                        format!("`throttle` is how many failures are allowed, and for how long the next tries are refused: `{{throttle: {{attempts: 5 minutes: 15}}}}`, not {short}"),
                        format!("`throttle` dit combien d'échecs sont permis, et combien de temps les essais suivants sont refusés : `{{throttle: {{attempts: 5 minutes: 15}}}}`, pas {short}"),
                    );
                }
                true
            }
            "mailer" => {
                if !v.is_callable() {
                    return wrong(
                        format!("`mailer` is a function that sends a reset link, `fn(link)` with `link.url` and `link.user`, not {short}"),
                        format!("`mailer` est une fonction qui envoie un lien de réinitialisation, `fn(lien)` avec `lien.url` et `lien.user`, pas {short}"),
                    );
                }
                true
            }
            "hasher" => {
                if !matches!(name_of(v).as_deref(), Some("argon2id" | "fast_for_tests")) {
                    return wrong(
                        format!("`hasher` is :argon2id (the default) or :fast_for_tests (refused in production), not {short}"),
                        format!("`hasher` vaut :argon2id (par défaut) ou :fast_for_tests (refusé en production), pas {short}"),
                    );
                }
                true
            }
            _ => true,
        };
        if !ok {
            let (en, fr) = match &**k {
                "name" => ("a text", "un texte"),
                _ => ("true or false", "true ou false"),
            };
            return wrong(format!("`{k}` must be {en}, not {short}"), format!("`{k}` doit être {fr}, pas {short}"));
        }
    }
    Ok(())
}

/// Where the options put the pages: `""` for `/login`, `"/auth"` for `/auth/login`.
fn prefix_of(options: &Value) -> String {
    given(options, "prefix").map(|p| p.display().trim_end_matches('/').to_string()).unwrap_or_default()
}

/// The routes `auth.accounts` mounts for these options: the method, the
/// path under the prefix, the handler, and what it is.
fn pages_of(options: &Value) -> Vec<(&'static str, &'static str, &'static Builtin, &'static str)> {
    let flag = |k: &str| !matches!(given(options, k), Some(Value::Bool(false)));
    let mut pages: Vec<(&str, &str, &'static Builtin, &str)> = Vec::new();
    if flag("registration") {
        pages.push(("get", "/register", &REGISTER_PAGE, "Sign-up page"));
        pages.push(("post", "/register", &REGISTER, "Sign up"));
    }
    pages.extend([
        ("get", "/login", &LOGIN_PAGE, "Login page"),
        ("post", "/login", &LOGIN, "Log in"),
        ("post", "/logout", &LOGOUT, "Log out"),
        ("get", "/forgot-password", &FORGOT_PAGE, "Forgotten password page"),
        ("post", "/forgot-password", &FORGOT, "Send a password-reset link"),
        ("get", "/reset-password", &RESET_PAGE, "Password-reset page"),
        ("post", "/reset-password", &RESET, "Choose a new password"),
        ("get", "/account", &ACCOUNT, "Account page"),
    ]);
    if flag("two_factor") {
        pages.extend([
            ("get", "/two-factor", &CHALLENGE_PAGE, "Two-factor code page"),
            ("post", "/two-factor", &CHALLENGE, "Check a two-factor code"),
            ("post", "/two-factor/enable", &ENABLE_TWO_FACTOR, "Turn two-factor codes on"),
            ("post", "/two-factor/disable", &DISABLE_TWO_FACTOR, "Turn two-factor codes off"),
        ]);
    }
    pages
}

/// The paths of the routes `auth.accounts` mounted on an application, each
/// once, in the order of the routes; none without accounts. What the
/// service worker of `pwa` never keeps a copy of.
pub fn paths(app: &Value) -> Vec<String> {
    let Some(options) = util::field(app, "accounts") else { return Vec::new() };
    let prefix = prefix_of(options);
    let mut paths: Vec<String> = Vec::new();
    for (_, path, _, _) in pages_of(options) {
        let path = format!("{prefix}{path}");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// `auth.accounts(app)`, `auth.accounts(app {name: "Shop" admins: ["me@example.com"]})`.
fn accounts(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let app = app_arg(a, "auth.accounts", span)?;
    let options = match a.get(1) {
        None | Some(Value::Unit) => Record::new(),
        Some(Value::Record(r)) => (**r).clone(),
        Some(v) => {
            return Err(error(
                "accounts",
                tr(
                    &format!("the options are a record (`auth.accounts(app {{name: \"Shop\"}})`), not {}", util::short(v)),
                    &format!("les options sont un enregistrement (`auth.accounts(app {{name: \"Boutique\"}})`), pas {}", util::short(v)),
                ),
                span,
            ))
        }
    };
    if app.get("accounts").is_some() {
        return Err(error(
            "accounts",
            tr(
                "this application has accounts already: call `auth.accounts` once",
                "cette application a déjà des comptes : appelez `auth.accounts` une seule fois",
            ),
            span,
        ));
    }
    check(&options, span)?;
    let whole = Value::Record(Rc::new(options.clone()));
    let prefix = prefix_of(&whole);
    let mut routes = match app.get("routes") {
        Some(Value::List(l)) => l.clone(),
        _ => List::new(Vec::new()),
    };
    for (method, path, handler, summary) in pages_of(&whole) {
        // Pages for people: left out of the API documentation.
        let doc = util::record(vec![
            ("summary", Value::text(summary)),
            ("tags", Value::list(vec![Value::text("auth")])),
            ("hidden", Value::Bool(true)),
        ]);
        routes = routes.push(util::record(vec![
            ("method", util::sym(method)),
            ("path", Value::text(&format!("{prefix}{path}"))),
            ("handler", Value::Builtin(handler)),
            ("middlewares", Value::list(Vec::new())),
            ("natives", Value::list(Vec::new())),
            ("doc", doc),
            ("at", crate::host::app::place(span)),
        ]));
    }
    let mut out = app.clone();
    out.set(Rc::from("routes"), Value::List(routes));
    // One key signs everything: the one given here is the application's.
    let mut settings = match app.get("settings") {
        Some(Value::Record(r)) => (**r).clone(),
        _ => Record::new(),
    };
    for key in ["secret", "previous_secret"] {
        if let Some(v) = given(&whole, key) {
            settings.set(Rc::from(key), v.clone());
        }
    }
    out.set(Rc::from("settings"), Value::Record(Rc::new(settings)));
    out.set(Rc::from("accounts"), whole);
    Ok(Value::Record(Rc::new(out)))
}

/// `Err({status: 422 error: "..." fields: {password: "..."}})`, as the ORM answers.
fn invalid(it: &Interp, errors: crate::auth::Invalid) -> Value {
    let status = if errors.iter().any(|(f, _)| *f == "database" || *f == "accounts") {
        500
    } else if errors.iter().all(|(f, _)| *f == "id") {
        404
    } else {
        422
    };
    let mut fields = Record::new();
    for (k, v) in &errors {
        fields.set(Rc::from(*k), Value::text(v));
    }
    let summary = errors.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ");
    it.err(util::record(vec![("status", Value::Int(status)), ("error", Value::text(&summary)), ("fields", Value::Record(Rc::new(fields)))]))
}

/// `auth.create_user({email: "ada@example.com" name: "Ada" password: "..." admin: true})`.
fn create_user(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let r = record_arg(a, 0, "auth.create_user", span)?;
    for (k, _) in r.iter() {
        if !matches!(&**k, "email" | "name" | "password" | "admin") {
            return Err(error(
                "auth.create_user",
                tr(
                    &format!("`{k}` is not a field of a new user: give `{{email name password}}`, and `admin: true` for an administrator"),
                    &format!("`{k}` n'est pas un champ d'un nouvel utilisateur : donnez `{{email name password}}`, et `admin: true` pour un administrateur"),
                ),
                span,
            ));
        }
    }
    let text = |k: &str| r.get(k).map(|v| v.display()).unwrap_or_default();
    let admin = matches!(r.get("admin"), Some(Value::Bool(true)));
    Ok(match crate::auth::create_user(&text("email"), &text("name"), &text("password"), admin) {
        Ok(user) => it.ok(users::value(&user)),
        Err(errors) => invalid(it, errors),
    })
}

/// `auth.set_password(user.id "a new password")`.
fn set_password(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let id = match a.first() {
        // The user itself, as `req.user()` gives it.
        Some(u @ Value::Record(_)) => match field(u, "id") {
            Some(Value::Int(id)) => *id,
            _ => int_arg(a, 0, "auth.set_password", span)?,
        },
        _ => int_arg(a, 0, "auth.set_password", span)?,
    };
    let password = util::text_arg(a, 1, "auth.set_password", span)?;
    Ok(match crate::auth::set_password(id, password) {
        Ok(user) => it.ok(users::value(&user)),
        Err(errors) => invalid(it, errors),
    })
}

/// `auth.logout_everywhere(user)`, or with its id.
fn logout_everywhere(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let id = match a.first() {
        Some(u @ Value::Record(_)) => match field(u, "id") {
            Some(Value::Int(id)) => *id,
            _ => int_arg(a, 0, "auth.logout_everywhere", span)?,
        },
        _ => int_arg(a, 0, "auth.logout_everywhere", span)?,
    };
    // The accounts must be there: called outside a request too (a task, `on_start`).
    crate::auth::state().map_err(|e| error("auth.logout_everywhere", e, span))?;
    Ok(match crate::auth::end_logins(id) {
        Ok(user) => it.ok(users::value(&user)),
        Err(errors) => invalid(it, errors),
    })
}

/// `Err({status error reason})` for a login that is refused; `retry_after`
/// too, in seconds, after too many failures.
fn refused(it: &Interp, refusal: flows::Refusal) -> Value {
    use flows::Refusal::*;
    let (status, reason, message) = match refusal {
        OtherSite => (403, "other_site", tr("this request comes from another site", "cette requête vient d'un autre site")),
        Credentials => (401, "credentials", tr("wrong address or password", "adresse ou mot de passe incorrect")),
        CodeRequired => (401, "code_required", tr("this account asks for a two-factor code", "ce compte demande un code à deux facteurs")),
        Code => (401, "code", tr("wrong two-factor code", "code à deux facteurs incorrect")),
        TooMany(_) => (429, "too_many", tr("too many attempts, try again later", "trop d'essais, réessayez plus tard")),
    };
    let mut fields = vec![("status", Value::Int(status)), ("error", Value::text(&message)), ("reason", Value::text(reason))];
    if let TooMany(wait) = refusal {
        fields.push(("retry_after", Value::Int(wait.max(1) as i64)));
    }
    it.err(util::record(fields))
}

/// `auth.login({email: "ada@example.com" password: "..." code: "123456"})`.
fn login(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    let r = record_arg(a, 0, "auth.login", span)?;
    let text = |k: &str| match r.get(k) {
        Some(Value::Text(t)) => t.to_string(),
        _ => String::new(),
    };
    Ok(match flows::login_by_code("auth.login", &text("email"), &text("password"), &text("code"), span)? {
        Ok(response) => it.ok(super::respond::to_value(&response)),
        Err(refusal) => refused(it, refusal),
    })
}

/// `auth.logout()`.
fn logout(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    util::mark_impure();
    Ok(match flows::logout_by_code("auth.logout", span)? {
        Ok(response) => it.ok(super::respond::to_value(&response)),
        Err(refusal) => refused(it, refusal),
    })
}

/// `auth.accounts`.
pub static ACCOUNTS: Builtin = host!(
    "accounts",
    "auth.accounts(app options)",
    1,
    2,
    accounts,
    "Accounts for the application: the pages `/register`, `/login`, `/logout`, `/forgot-password`, `/reset-password`, `/account` and `/two-factor`, in the built-in theme, in English or French (`settings(app {lang})`), and the table `users`. Passwords are hashed with Argon2id, failures are counted (5, then 15 minutes), reset links are signed and work once, two-factor codes work with any authenticator app. Options: `{prefix: \"/auth\" home: \"/dashboard\" name: \"My app\" url: \"https://example.com\" secret previous_secret registration: false two_factor: false admins: [\"me@example.com\"] session_ttl: 2592000 throttle: {attempts: 5 minutes: 15} mailer: fn(link) hasher: :fast_for_tests}`.",
    "Des comptes pour l'application : les pages `/register`, `/login`, `/logout`, `/forgot-password`, `/reset-password`, `/account` et `/two-factor`, dans le thème intégré, en anglais ou en français (`settings(app {lang})`), et la table `users`. Les mots de passe sont hachés avec Argon2id, les échecs sont comptés (5, puis 15 minutes), les liens de réinitialisation sont signés et ne servent qu'une fois, les codes à deux facteurs marchent avec toute application d'authentification. Options : `{prefix: \"/auth\" home: \"/dashboard\" name: \"Mon appli\" url: \"https://example.com\" secret previous_secret registration: false two_factor: false admins: [\"moi@example.com\"] session_ttl: 2592000 throttle: {attempts: 5 minutes: 15} mailer: fn(lien) hasher: :fast_for_tests}`."
);

/// `auth.login_required`, as a value: a middleware for a route, a group or the application.
pub static LOGIN_REQUIRED: Builtin = host!(
    "login_required",
    "auth.login_required",
    2,
    2,
    flows::login_required,
    "A middleware that lets logged-in users through: visitors are sent to the login page and come back afterwards; clients that do not ask for a page (`Accept: application/json`) get `401`. For one route (`on_get(app \"/dashboard\" dashboard [auth.login_required])`), a group (`mount`) or the whole application (`middleware(app auth.login_required)`: the login pages stay open).",
    "Un middleware qui laisse passer les utilisateurs connectés : les visiteurs sont envoyés à la page de connexion et reviennent ensuite ; les clients qui ne demandent pas une page (`Accept: application/json`) reçoivent `401`. Pour une route (`on_get(app \"/dashboard\" tableau [auth.login_required])`), un groupe (`mount`) ou toute l'application (`middleware(app auth.login_required)` : les pages de connexion restent ouvertes)."
);

/// `auth.admin_required`, as a value.
pub static ADMIN_REQUIRED: Builtin = host!(
    "admin_required",
    "auth.admin_required",
    2,
    2,
    flows::admin_required,
    "A middleware that lets administrators through (`admin` is true on their row): `403` for the other users, the login page for visitors.",
    "Un middleware qui laisse passer les administrateurs (`admin` est vrai sur leur ligne) : `403` pour les autres utilisateurs, la page de connexion pour les visiteurs."
);

/// The functions of `auth`, besides its two middlewares and its model.
pub static AUTH: &[Builtin] = &[
    host!("login", "auth.login(credentials)", 1, 1, login,
        "Logs a user in from a handler, for an API: `auth.login({email password code})` gives `Ok(response)`, the user in JSON with the cookie of its login, or `Err({status error reason})`, where `reason` is `credentials`, `code_required`, `code`, `too_many` (with `retry_after`, in seconds) or `other_site`. Failures are counted with those of the login page.",
        "Connecte un utilisateur depuis un handler, pour une API : `auth.login({email password code})` donne `Ok(réponse)`, l'utilisateur en JSON avec le cookie de sa connexion, ou `Err({status error reason})`, où `reason` vaut `credentials`, `code_required`, `code`, `too_many` (avec `retry_after`, en secondes) ou `other_site`. Les échecs sont comptés avec ceux de la page de connexion."),
    host!("logout", "auth.logout()", 0, 0, logout,
        "Logs the user of the request out from a handler, for an API: `Ok(response)`, an empty response that takes the cookie of the login back, or `Err({status: 403 ...})` for a request of another site.",
        "Déconnecte l'utilisateur de la requête depuis un handler, pour une API : `Ok(réponse)`, une réponse vide qui reprend le cookie de la connexion, ou `Err({status: 403 ...})` pour une requête d'un autre site."),
    host!("create_user", "auth.create_user(user)", 1, 1, create_user,
        "Creates a user from code, with the rules of the sign-up page: `auth.create_user({email: \"ada@example.com\" name: \"Ada\" password: \"...\" admin: true})` gives `Ok(user)`, or `Err({status: 422 error fields})`.",
        "Crée un utilisateur depuis le code, avec les règles de la page d'inscription : `auth.create_user({email: \"ada@example.com\" name: \"Ada\" password: \"...\" admin: true})` donne `Ok(utilisateur)`, ou `Err({status: 422 error fields})`."),
    host!("set_password", "auth.set_password(id password)", 2, 2, set_password,
        "Gives a user (its id, or its record) a new password: `Ok(user)` or `Err(...)`. Its sessions and its reset links end.",
        "Donne un nouveau mot de passe à un utilisateur (son identifiant, ou son enregistrement) : `Ok(utilisateur)` ou `Err(...)`. Ses sessions et ses liens de réinitialisation prennent fin."),
    host!("logout_everywhere", "auth.logout_everywhere(user)", 1, 1, logout_everywhere,
        "Logs a user (its record, or its id) out everywhere: every login it has, on every device, ends at its next request; its password stays. `Ok(user)`, or `Err({status: 404 ...})` without such a user. With `settings(app {session: {store: :kv}})` the logins kept on the server are deleted too.",
        "Déconnecte un utilisateur (son enregistrement, ou son identifiant) partout : toutes ses connexions, sur tous ses appareils, prennent fin à leur prochaine requête ; son mot de passe reste. `Ok(utilisateur)`, ou `Err({status: 404 ...})` sans un tel utilisateur. Avec `settings(app {session: {store: :kv}})` les connexions gardées sur le serveur sont aussi supprimées."),
];

/// What the reference says of `auth.users`, which is a value, not a function.
pub static USERS: Builtin = host!(
    "users",
    "auth.users",
    0,
    0,
    users_doc,
    "The model of the users, to query like any model (`auth.users |> where(:admin true) |> db.all`) or to list in an API (`resource(app \"/api/users\" auth.users [:list :show])`): `{id email name admin two_factor created_at updated_at}`. It never holds the password nor the two-factor secret.",
    "Le modèle des utilisateurs, à interroger comme tout modèle (`auth.users |> where(:admin true) |> db.all`) ou à lister dans une API (`resource(app \"/api/users\" auth.users [:list :show])`) : `{id email name admin two_factor created_at updated_at}`. Il ne contient jamais le mot de passe ni le secret à deux facteurs."
);

fn users_doc(_: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    Ok(users::public_value())
}

/// Defines the namespace `auth` in an interpreter.
pub fn install(it: &mut Interp) {
    let mut r = Record::new();
    r.set(Rc::from("accounts"), Value::Builtin(&ACCOUNTS));
    r.set(Rc::from("users"), users::public_value());
    r.set(Rc::from("login_required"), Value::Builtin(&LOGIN_REQUIRED));
    r.set(Rc::from("admin_required"), Value::Builtin(&ADMIN_REQUIRED));
    for b in AUTH {
        r.set(Rc::from(b.name), Value::Builtin(b));
    }
    it.globals.insert(Sym::new("auth"), Value::Record(Rc::new(r)));
}

macro_rules! handler {
    ($name:ident, $f:path, $en:literal) => {
        pub static $name: Builtin = host!("accounts", "accounts(req)", 1, 1, $f, $en, $en);
    };
}

handler!(LOGIN_PAGE, flows::login_page, "The login page.");
handler!(LOGIN, flows::login, "Logs in.");
handler!(LOGOUT, flows::logout, "Logs out.");
handler!(REGISTER_PAGE, flows::register_page, "The sign-up page.");
handler!(REGISTER, flows::register, "Signs up.");
handler!(FORGOT_PAGE, flows::forgot_page, "The forgotten-password page.");
handler!(FORGOT, flows::forgot, "Sends a reset link.");
handler!(RESET_PAGE, flows::reset_page, "The page of a reset link.");
handler!(RESET, flows::reset, "Changes the password.");
handler!(ACCOUNT, flows::account, "The account page.");
handler!(CHALLENGE_PAGE, flows::challenge_page, "The page that asks for a two-factor code.");
handler!(CHALLENGE, flows::challenge, "Checks a two-factor code.");
handler!(ENABLE_TWO_FACTOR, flows::enable_two_factor, "Turns the two-factor codes on.");
handler!(DISABLE_TWO_FACTOR, flows::disable_two_factor, "Turns the two-factor codes off.");
