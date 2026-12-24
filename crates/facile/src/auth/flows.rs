//! What the pages of the accounts do: the handlers of their routes, and
//! the two middlewares that guard the routes of the application.
//!
//! Each handler is a function of Facile like `health`'s: it gets the
//! request record, reads the rest of the request itself, and returns a
//! response record.

use std::sync::Arc;
use std::time::Duration;

use facile_core::util::{self, error, field, tr};
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

use super::pages::{self, Fields, Setup};
use super::users::{self, User};
use super::{current_user, forget_seen, secret_context, state_for, State, MAILER, PENDING_COOKIE, USER_COOKIE};
use crate::host::{request, respond};
use crate::http::Response;
use crate::secure::totp::Totp;
use crate::session::cookie_line;

/// How long the cookie between the password and the two-factor code lasts.
const PENDING_SECONDS: u64 = 300;
/// How long a reset link works.
const RESET_SECONDS: u64 = 3600;
/// How long the secret shown on the account page can be turned on.
const SETUP_SECONDS: u64 = 900;

/// What a handler reads of the request, once.
struct Seen {
    /// The path and the query: where to come back after logging in.
    target: String,
    path: String,
    fields: Fields,
    pending: Option<String>,
    wants_html: bool,
    host: Option<String>,
    https: bool,
    cross_site: bool,
    ip: String,
}

fn fields_of(pairs: Vec<(String, String)>) -> Fields {
    let mut f = Fields::default();
    for (k, v) in pairs {
        match k.as_str() {
            "name" => f.name = v,
            "email" => f.email = v,
            "password" => f.password = v,
            "password_confirmation" => f.password_confirmation = v,
            "next" => f.next = v,
            "token" => f.token = v,
            "code" => f.code = v,
            "secret" => f.secret = v,
            "everywhere" => f.everywhere = v,
            _ => {}
        }
    }
    f
}

fn seen(f: &str, span: Span) -> Fallible<Seen> {
    let ip = request::client_ip(f, span)?;
    request::current(f, span, |r| {
        let post = !matches!(r.method(), "GET" | "HEAD");
        let pairs = if post { crate::http::parse_query(&String::from_utf8_lossy(&r.body)) } else { crate::http::parse_query(r.query()) };
        Seen {
            target: r.target().to_string(),
            path: r.path().to_string(),
            fields: fields_of(pairs),
            pending: r.cookie_text(PENDING_COOKIE).map(|c| c.into_owned()),
            wants_html: r.header("accept").is_some_and(|a| a.contains("text/html")),
            host: r.header("host").map(str::to_string),
            https: r.secure || r.header("x-forwarded-proto").is_some_and(|p| p.eq_ignore_ascii_case("https")),
            cross_site: post && crate::natives::cross_site(r),
            ip,
        }
    })
}

/// The fields of the query, read from the request record: a page that
/// only shows a form reads nothing else, and is kept like any pure response.
fn query_fields(a: &[Value]) -> Fields {
    let mut pairs = Vec::new();
    if let Some(Value::Record(q)) = a.first().and_then(|req| field(req, "query")) {
        for (k, v) in q.iter() {
            pairs.push((k.to_string(), v.display()));
        }
    }
    fields_of(pairs)
}

fn page(status: u16, html: String) -> Response {
    let mut r = Response::html(status, html);
    r.set_header(crate::csp::POLICY, pages::policy());
    r.set_header("cache-control", "no-store");
    r
}

fn see_other(location: &str) -> Response {
    let mut r = Response::empty(303);
    r.set_header("location", location.to_string());
    r.set_header("cache-control", "no-store");
    r
}

fn done(r: Response) -> Fallible<Value> {
    Ok(respond::to_value(&r))
}

fn database(f: &str, span: Span) -> impl Fn(String) -> Box<rythme::diagnostic::Diagnostic> + '_ {
    move |e| error(f, e, span)
}

/// A local path to go back to: never another site.
fn safe_next<'a>(next: &'a str, home: &'a str) -> &'a str {
    let local = next.starts_with('/')
        && !next.starts_with("//")
        && next.len() <= 2000
        && !next.contains(|c: char| c == '\\' || c.is_control() || c.is_whitespace());
    if local {
        next
    } else {
        home
    }
}

/// Percent-encodes a part of a query.
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The login page, to come back here afterwards; `401` for the clients
/// that do not ask for a page (`Accept: application/json`).
fn to_login(state: &State, s: &Seen) -> Response {
    if s.wants_html {
        see_other(&format!("{}?next={}", state.config.path("/login"), encode_component(&s.target)))
    } else {
        let mut r = respond::error_response(401, "log in first", "connectez-vous d'abord");
        r.set_header("cache-control", "no-store");
        r
    }
}

/// A form posted by a page of another site is refused, as `mw.csrf` does.
fn refused_form(state: &State, s: &Seen) -> Option<Response> {
    s.cross_site.then(|| {
        let t = pages::texts(&state.config.lang);
        page(403, pages::message(&state.config, "403", t.other_site))
    })
}

/// The page of a key that failed too often, with the wait.
fn too_many(state: &State, wait: u64, view: impl FnOnce(&str) -> String) -> Response {
    let t = pages::texts(&state.config.lang);
    let message = format!("{}{}{}", t.too_many.0, wait.div_ceil(60).max(1), t.too_many.1);
    let mut r = page(429, view(&message));
    r.set_header("retry-after", wait.max(1).to_string());
    r
}

/// The cookies of a login of `user`, on a response.
fn add_login(state: &State, user: &User, r: &mut Response) -> Result<(), String> {
    r.add_header("set-cookie", cookie_line(USER_COOKIE, &state.session_token(user)?, state.config.session_ttl));
    r.add_header("set-cookie", cookie_line(PENDING_COOKIE, "", 0));
    forget_seen();
    Ok(())
}

/// Logs `user` in: the cookie of the login, then the page asked.
fn log_in(state: &State, user: &User, next: &str) -> Result<Response, String> {
    let mut r = see_other(safe_next(next, &state.config.home));
    add_login(state, user, &mut r)?;
    Ok(r)
}

/// Why a login is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The request comes from a page of another site.
    OtherSite,
    /// No account has this address and this password.
    Credentials,
    /// The password is right, and the account asks for a code too.
    CodeRequired,
    /// The code is wrong.
    Code,
    /// Too many failures: the seconds to wait.
    TooMany(u64),
}

/// The user of an address and a password. Failures are counted for the
/// account and the address of the client, whatever way it logs in.
fn check_password(state: &State, ip: &impl std::fmt::Display, email: &str, password: &str) -> Result<Result<User, Refusal>, String> {
    let address = users::normalize_email(email);
    let key = state.throttle_key("login", &format!("{address}|{ip}"));
    let throttle = state.config.throttle;
    let failures = match throttle.check(&key)? {
        Ok(failures) => failures,
        Err(wait) => return Ok(Err(Refusal::TooMany(wait))),
    };
    let user = users::find_by_email(&address)?;
    // An address without an account (or without a password) takes as long as a wrong password.
    let valid = match user.as_ref().filter(|u| !u.password_hash.is_empty()) {
        Some(u) => state.hasher.verify(password, &u.password_hash),
        None => state.hasher.verify_dummy(password),
    };
    let Some(mut user) = user.filter(|_| valid) else {
        throttle.hit(&key)?;
        return Ok(Err(Refusal::Credentials));
    };
    throttle.succeeded(&key, failures)?;
    promote(state, &mut user)?;
    Ok(Ok(user))
}

/// `auth.login`: the rules of the login page, for a handler that answers
/// JSON. The response holds the user and the cookie of its login.
pub fn login_by_code(f: &str, email: &str, password: &str, code: &str, span: Span) -> Fallible<Result<Response, Refusal>> {
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if s.cross_site {
        return Ok(Err(Refusal::OtherSite));
    }
    let user = match check_password(&state, &s.ip, email, password).map_err(database(f, span))? {
        Ok(user) => user,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if state.asks_code(&user) {
        if code.trim().is_empty() {
            return Ok(Err(Refusal::CodeRequired));
        }
        let key = state.throttle_key("two-factor", &user.email);
        let right = || state.totp_of(&user).is_some_and(|totp| totp.verify(code));
        match state.config.throttle.attempt(&key, right).map_err(database(f, span))? {
            Ok(true) => {}
            Ok(false) => return Ok(Err(Refusal::Code)),
            Err(wait) => return Ok(Err(Refusal::TooMany(wait))),
        }
    }
    let mut r = Response::json(200, facile_core::json::to_json_text(&users::value(&user)));
    r.set_header("cache-control", "no-store");
    add_login(&state, &user, &mut r).map_err(database(f, span))?;
    Ok(Ok(r))
}

/// `auth.logout`: ends the login of the request; an empty response.
pub fn logout_by_code(f: &str, span: Span) -> Fallible<Result<Response, Refusal>> {
    let state = state_for(f, span)?;
    if seen(f, span)?.cross_site {
        return Ok(Err(Refusal::OtherSite));
    }
    let mut r = Response::empty(204);
    r.set_header("cache-control", "no-store");
    end_this_login(f, &state, &mut r, span)?;
    Ok(Ok(r))
}

/// Ends the login of the request, and takes its cookies back.
fn end_this_login(f: &str, state: &State, r: &mut Response, span: Span) -> Fallible<()> {
    // A login kept on the server is deleted: its cookie, copied, no longer opens anything.
    if let Some(token) = request::current(f, span, |r| r.cookie_text(USER_COOKIE).map(|c| c.into_owned()))? {
        state.end_login(&token).map_err(database(f, span))?;
    }
    r.add_header("set-cookie", cookie_line(USER_COOKIE, "", 0));
    r.add_header("set-cookie", cookie_line(PENDING_COOKIE, "", 0));
    forget_seen();
    Ok(())
}

/// Marks the administrators named by `auth.accounts(app {admins: [...]})`.
fn promote(state: &State, user: &mut User) -> Result<(), String> {
    if !user.admin && state.config.admins.contains(&user.email) {
        users::set_admin(user.id, true)?;
        user.admin = true;
    }
    Ok(())
}

// ----- logging in ---------------------------------------------------------

pub fn login_page(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let state = state_for("auth.accounts", span)?;
    let t = pages::texts(&state.config.lang);
    let fields = query_fields(a);
    let reset = a.first().and_then(|req| field(req, "query")).is_some_and(|q| field(q, "reset").is_some());
    done(page(200, pages::login(&state.config, &fields, None, reset.then_some(t.password_changed))))
}

pub fn login(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let t = pages::texts(&state.config.lang);
    let user = match check_password(&state, &s.ip, &s.fields.email, &s.fields.password).map_err(database(f, span))? {
        Ok(user) => user,
        Err(Refusal::TooMany(wait)) => {
            return done(too_many(&state, wait, |m| pages::login(&state.config, &s.fields, Some(m), None)));
        }
        Err(_) => return done(page(422, pages::login(&state.config, &s.fields, Some(t.bad_credentials), None))),
    };
    if state.asks_code(&user) {
        let token = state.pending.sign(&user.claim(), Some(Duration::from_secs(PENDING_SECONDS)));
        let next = safe_next(&s.fields.next, &state.config.home);
        let mut r = see_other(&format!("{}?next={}", state.config.path("/two-factor"), encode_component(next)));
        r.add_header("set-cookie", cookie_line(PENDING_COOKIE, &token, PENDING_SECONDS));
        return done(r);
    }
    done(log_in(&state, &user, &s.fields.next).map_err(database(f, span))?)
}

pub fn logout(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    // "Log out of every device": every login of the user ends, this one with them.
    if s.fields.everywhere == "1" {
        if let Some(user) = current_user(f, span)? {
            super::end_logins(user.id).map_err(|e| error(f, e.into_iter().map(|(_, m)| m).collect::<Vec<_>>().join(", "), span))?;
        }
    }
    let mut r = see_other(&state.config.path("/login"));
    end_this_login(f, &state, &mut r, span)?;
    done(r)
}

// ----- signing up ---------------------------------------------------------

pub fn register_page(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let state = state_for("auth.accounts", span)?;
    done(page(200, pages::register(&state.config, &query_fields(a), &vec![])))
}

pub fn register(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let t = pages::texts(&state.config.lang);
    let invalid = |errors: &pages::Errors| done(page(422, pages::register(&state.config, &s.fields, errors)));
    let mut errors = super::account_errors(t, &s.fields.name, &s.fields.email);
    errors.extend(super::password_errors(t, &s.fields.password, Some(&s.fields.password_confirmation)));
    if !errors.is_empty() {
        return invalid(&errors);
    }
    let address = users::normalize_email(&s.fields.email);
    let Some(hash) = state.hash(&s.fields.password) else { return invalid(&vec![("password", t.password_long)]) };
    let admin = state.config.admins.contains(&address);
    match users::create(&address, &s.fields.name, &hash, admin) {
        Ok(user) => done(log_in(&state, &user, &s.fields.next).map_err(database(f, span))?),
        Err(users::CreateError::Taken) => invalid(&vec![("email", t.taken)]),
        Err(users::CreateError::Database(e)) => Err(error(f, e, span)),
    }
}

// ----- a forgotten password ------------------------------------------------

pub fn forgot_page(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let state = state_for("auth.accounts", span)?;
    done(page(200, pages::forgot(&state.config, &Fields::default(), None)))
}

/// The address of the site, for a link sent by e-mail: the one the
/// application gave, else `APP_URL`, else the `Host` of the request.
fn base_url(state: &State, s: &Seen) -> String {
    if let Some(url) = &state.config.url {
        return url.clone();
    }
    if let Some(url) = std::env::var("APP_URL").ok().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty()) {
        return url;
    }
    let host = s.host.as_deref().filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)));
    format!("{}://{}", if s.https { "https" } else { "http" }, host.unwrap_or("localhost"))
}

pub fn forgot(it: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let t = pages::texts(&state.config.lang);
    let address = users::normalize_email(&s.fields.email);
    let key = state.throttle_key("reset", &format!("{address}|{}", s.ip));
    let throttle = state.config.throttle;
    if let Err(wait) = throttle.check(&key).map_err(database(f, span))? {
        return done(too_many(&state, wait, |m| pages::forgot(&state.config, &s.fields, Some(pages::error(m)))));
    }
    // Every request counts, whether the address has an account or not.
    throttle.hit(&key).map_err(database(f, span))?;
    if let Some(user) = users::find_by_email(&address).map_err(database(f, span))? {
        let token = state.reset.sign(&user.claim(), Some(Duration::from_secs(RESET_SECONDS)));
        let url = format!("{}{}?token={}", base_url(&state, &s), state.config.path("/reset-password"), encode_component(&token));
        send_link(it, &user, &url, span);
    }
    // The same answer whether the account exists or not.
    done(page(200, pages::forgot(&state.config, &Fields::default(), Some(pages::notice(t.link_sent)))))
}

/// Gives the link to the application's mailer; without one, prints it in
/// the terminal outside production. A mailer that fails is told in the
/// terminal only: the page answers the same, so that it tells nothing
/// about which addresses have an account.
fn send_link(it: &mut Interp, user: &User, url: &str, span: Span) {
    match MAILER.with(|m| m.borrow().clone()) {
        Some(mailer) => {
            let link = util::record(vec![("url", Value::text(url)), ("user", users::value(user))]);
            if let Err(d) = it.call(mailer, vec![link], span) {
                rythme::io::err_line(&format!(
                    "facile: {}\n{}",
                    tr("the mailer of `auth.accounts` failed: the reset link was not sent", "le `mailer` de `auth.accounts` a échoué : le lien n'a pas été envoyé"),
                    d.render(false)
                ));
            }
        }
        None if !crate::runtime::production() => {
            rythme::io::out_line(&tr(&format!("Password reset for {}: {url}", user.email), &format!("Nouveau mot de passe pour {} : {url}", user.email)));
        }
        None => rythme::io::err_line(&format!(
            "facile: {}",
            tr(
                "a password reset was asked, but nothing sends the link: give `auth.accounts(app {mailer: fn(link) ...})` a function that sends `link.url` to `link.user.email`",
                "un nouveau mot de passe a été demandé, mais rien n'envoie le lien : donnez à `auth.accounts(app {mailer: fn(lien) ...})` une fonction qui envoie `lien.url` à `lien.user.email`",
            )
        )),
    }
}

pub fn reset_page(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    // The link ends with time and with its use: never a kept response.
    let s = seen(f, span)?;
    match state.user_of_claim(&state.reset, &s.fields.token).map_err(database(f, span))? {
        Some(_) => done(page(200, pages::reset(&state.config, &s.fields.token, &vec![]))),
        None => done(page(400, pages::invalid_link(&state.config))),
    }
}

pub fn reset(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let t = pages::texts(&state.config.lang);
    let Some(user) = state.user_of_claim(&state.reset, &s.fields.token).map_err(database(f, span))? else {
        return done(page(400, pages::invalid_link(&state.config)));
    };
    let errors = super::password_errors(t, &s.fields.password, Some(&s.fields.password_confirmation));
    if !errors.is_empty() {
        return done(page(422, pages::reset(&state.config, &s.fields.token, &errors)));
    }
    let Some(hash) = state.hash(&s.fields.password) else {
        return done(page(422, pages::reset(&state.config, &s.fields.token, &vec![("password", t.password_long)])));
    };
    // Every session and every link made before stops working: this link too.
    users::set_password(&user, &hash).map_err(database(f, span))?;
    super::delete_logins(user.id).map_err(database(f, span))?;
    let mut r = see_other(&format!("{}?reset=1", state.config.path("/login")));
    r.add_header("set-cookie", cookie_line(USER_COOKIE, "", 0));
    forget_seen();
    done(r)
}

// ----- the account and its two-factor codes --------------------------------

/// A new secret to show on the account page.
fn new_setup(state: &State, user: &User) -> Setup {
    let totp = Totp::generate();
    let secret = totp.secret_base32();
    Setup {
        uri: totp.provisioning_uri(&state.config.name, &user.email),
        signed: state.setup.sign(&secret, Some(Duration::from_secs(SETUP_SECONDS))),
        secret,
    }
}

fn account_page(state: &State, user: &User, status: u16, message: Option<Value>) -> Response {
    let setup = (state.config.two_factor && !user.two_factor).then(|| new_setup(state, user));
    page(status, pages::account(&state.config, user, message, setup.as_ref()))
}

/// The user of the request, or the answer to a visitor.
fn logged_in(f: &str, state: &State, s: &Seen, span: Span) -> Fallible<Result<User, Response>> {
    Ok(current_user(f, span)?.ok_or_else(|| to_login(state, s)))
}

pub fn account(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    match logged_in(f, &state, &s, span)? {
        Ok(user) => done(account_page(&state, &user, 200, None)),
        Err(answer) => done(answer),
    }
}

pub fn enable_two_factor(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let mut user = match logged_in(f, &state, &s, span)? {
        Ok(user) => user,
        Err(answer) => return done(answer),
    };
    let t = pages::texts(&state.config.lang);
    let totp = state.setup.unsign(&s.fields.secret).and_then(|secret| Totp::from_base32(&secret));
    let Some(totp) = totp.filter(|totp| totp.verify(&s.fields.code)) else {
        return done(account_page(&state, &user, 422, Some(pages::error(t.code_wrong_next))));
    };
    let sealed = state.vault.seal(&secret_context(user.id), totp.secret_base32().as_bytes());
    users::set_two_factor(user.id, Some(&sealed)).map_err(database(f, span))?;
    forget_seen();
    user.two_factor = true;
    done(account_page(&state, &user, 200, Some(pages::notice(t.turned_on))))
}

pub fn disable_two_factor(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let mut user = match logged_in(f, &state, &s, span)? {
        Ok(user) => user,
        Err(answer) => return done(answer),
    };
    let t = pages::texts(&state.config.lang);
    // A code has a million values: the tries are counted, as at the login.
    let key = state.throttle_key("two-factor", &user.email);
    match state
        .config
        .throttle
        .attempt(&key, || state.totp_of(&user).is_some_and(|totp| totp.verify(&s.fields.code)))
        .map_err(database(f, span))?
    {
        Ok(true) => {
            users::set_two_factor(user.id, None).map_err(database(f, span))?;
            forget_seen();
            user.two_factor = false;
            done(account_page(&state, &user, 200, Some(pages::notice(t.turned_off))))
        }
        Ok(false) => done(account_page(&state, &user, 422, Some(pages::error(t.code_wrong)))),
        Err(wait) => {
            let message = format!("{}{}{}", t.too_many.0, wait.div_ceil(60).max(1), t.too_many.1);
            let mut r = account_page(&state, &user, 429, Some(pages::error(&message)));
            r.set_header("retry-after", wait.max(1).to_string());
            done(r)
        }
    }
}

/// The user who typed the right password and must now give a code.
fn pending_user(state: &State, s: &Seen) -> Result<Option<User>, String> {
    match &s.pending {
        Some(token) => state.user_of_claim(&state.pending, token),
        None => Ok(None),
    }
}

pub fn challenge_page(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if pending_user(&state, &s).map_err(database(f, span))?.is_none() {
        return done(see_other(&state.config.path("/login")));
    }
    done(page(200, pages::challenge(&state.config, &s.fields.next, None)))
}

pub fn challenge(_: &mut Interp, _: &[Value], span: Span) -> Fallible<Value> {
    let f = "auth.accounts";
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    if let Some(refused) = refused_form(&state, &s) {
        return done(refused);
    }
    let Some(user) = pending_user(&state, &s).map_err(database(f, span))? else {
        return done(see_other(&state.config.path("/login")));
    };
    let t = pages::texts(&state.config.lang);
    let key = state.throttle_key("two-factor", &user.email);
    match state
        .config
        .throttle
        .attempt(&key, || state.totp_of(&user).is_some_and(|totp| totp.verify(&s.fields.code)))
        .map_err(database(f, span))?
    {
        Ok(true) => done(log_in(&state, &user, &s.fields.next).map_err(database(f, span))?),
        Ok(false) => done(page(422, pages::challenge(&state.config, &s.fields.next, Some(t.code_wrong)))),
        Err(wait) => done(too_many(&state, wait, |m| pages::challenge(&state.config, &s.fields.next, Some(m)))),
    }
}

// ----- the middlewares -----------------------------------------------------

fn next(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    it.call(a[1].clone(), vec![a[0].clone()], span)
}

/// What both middlewares read of the request.
fn guard(f: &str, span: Span) -> Fallible<(Arc<State>, Seen, Option<User>)> {
    let state = state_for(f, span)?;
    let s = seen(f, span)?;
    let user = current_user(f, span)?;
    Ok((state, s, user))
}

fn admins_only(state: &State, s: &Seen) -> Response {
    if s.wants_html {
        let t = pages::texts(&state.config.lang);
        return page(403, pages::message(&state.config, t.admins_only, t.admins_only_text));
    }
    let mut r = respond::error_response(403, "administrators only", "réservé aux administrateurs");
    r.set_header("cache-control", "no-store");
    r
}

/// For a handler written in Rust: the user who is logged in, or the
/// response to give instead (the login page, or `401` for a program).
pub fn require_login(f: &str, span: Span) -> Fallible<Result<User, Value>> {
    let (state, s, user) = guard(f, span)?;
    Ok(user.ok_or_else(|| respond::to_value(&to_login(&state, &s))))
}

/// For a handler written in Rust: the administrator who is logged in, or
/// the response to give instead (`403` for another user, the login page
/// for a visitor).
pub fn require_admin(f: &str, span: Span) -> Fallible<Result<User, Value>> {
    let (state, s, user) = guard(f, span)?;
    Ok(match user {
        Some(user) if user.admin => Ok(user),
        Some(_) => Err(respond::to_value(&admins_only(&state, &s))),
        None => Err(respond::to_value(&to_login(&state, &s))),
    })
}

/// `auth.login_required`: lets the users who are logged in through.
pub fn login_required(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let (state, s, user) = guard("auth.login_required", span)?;
    // Around the whole application, the pages where one logs in stay open.
    if user.is_some() || state.config.open_to_visitors(&s.path) {
        return next(it, a, span);
    }
    done(to_login(&state, &s))
}

/// `auth.admin_required`: lets the administrators through.
pub fn admin_required(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let (state, s, user) = guard("auth.admin_required", span)?;
    match user {
        Some(user) if user.admin => next(it, a, span),
        Some(_) => done(admins_only(&state, &s)),
        None if state.config.open_to_visitors(&s.path) => next(it, a, span),
        None => done(to_login(&state, &s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_pages_stay_on_the_site() {
        assert_eq!(safe_next("/dashboard?tab=1", "/"), "/dashboard?tab=1");
        assert_eq!(safe_next("https://evil.example", "/"), "/");
        assert_eq!(safe_next("//evil.example", "/"), "/");
        assert_eq!(safe_next("/\\evil.example", "/"), "/");
        assert_eq!(safe_next("/a\r\nset-cookie: x=1", "/"), "/");
        assert_eq!(safe_next("/a b", "/"), "/");
        assert_eq!(safe_next("", "/home"), "/home");
        assert_eq!(safe_next(&format!("/{}", "x".repeat(2000)), "/home"), "/home");
    }

    #[test]
    fn components_are_encoded() {
        assert_eq!(encode_component("/a b?c=d&e"), "/a%20b%3Fc%3Dd%26e");
        assert_eq!(encode_component("é\"<"), "%C3%A9%22%3C");
    }

    #[test]
    fn the_fields_of_a_form() {
        let f = fields_of(crate::http::parse_query("email=Ada%40Example.com&password=a+b%26c&next=%2Fx&other=1&code=123+456"));
        assert_eq!(
            (f.email.as_str(), f.password.as_str(), f.next.as_str(), f.code.as_str()),
            ("Ada@Example.com", "a b&c", "/x", "123 456")
        );
        assert!(f.name.is_empty() && f.token.is_empty());
    }
}
