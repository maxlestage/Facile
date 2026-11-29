//! The pages of the accounts: views made here as an application would
//! write them, rendered by `page` with the built-in theme, in English or
//! in French.
//!
//! Each page is sent `noindex`, with a Content-Security-Policy of its own:
//! the theme, the few rules below (allowed by their hash) and forms that
//! post to the site. No script at all.

use std::rc::Rc;
use std::sync::OnceLock;

use facile_core::util;
use facile_core::view::element;
use rythme::value::Value;

use super::users::User;
use super::Config;

/// What the pages need besides the theme.
const STYLE: &str =
    ".auth{max-width:28rem;margin:3rem auto}.auth h1{font-size:1.8rem}.auth .error{color:#d33;margin:.3em 0 0;font-weight:400}\
.auth .notice{border-left:3px solid currentColor;padding-left:.75rem}.auth .links{display:flex;gap:1rem;flex-wrap:wrap}\
.auth code{word-break:break-all}.auth button{margin-top:.4em}";

/// The policy sent with every page of the accounts.
pub fn policy() -> &'static str {
    static POLICY: OnceLock<String> = OnceLock::new();
    POLICY.get_or_init(|| {
        format!(
            "default-src 'none'; style-src 'self' {}; img-src 'self' data:; manifest-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            crate::csp::hash_source(STYLE)
        )
    })
}

/// The texts of the pages, in one language.
pub struct Texts {
    pub login: &'static str,
    pub email: &'static str,
    pub password: &'static str,
    pub log_in: &'static str,
    pub forgot_link: &'static str,
    pub register_link: &'static str,
    pub bad_credentials: &'static str,
    pub password_changed: &'static str,
    pub too_many: (&'static str, &'static str),
    pub register: &'static str,
    pub name: &'static str,
    pub confirm: &'static str,
    pub create_account: &'static str,
    pub have_account: &'static str,
    pub name_required: &'static str,
    pub name_long: &'static str,
    pub email_required: &'static str,
    pub email_invalid: &'static str,
    pub password_short: &'static str,
    pub password_long: &'static str,
    pub passwords_differ: &'static str,
    pub taken: &'static str,
    pub forgot: &'static str,
    pub forgot_intro: &'static str,
    pub send_link: &'static str,
    pub back_to_login: &'static str,
    pub link_sent: &'static str,
    pub reset: &'static str,
    pub new_password: &'static str,
    pub change_password: &'static str,
    pub link_expired: &'static str,
    pub link_invalid: &'static str,
    pub new_link: &'static str,
    pub account: &'static str,
    pub name_is: &'static str,
    pub email_is: &'static str,
    pub role_admin: &'static str,
    pub role_user: &'static str,
    pub two_factor_on: &'static str,
    pub current_code: &'static str,
    pub turn_off: &'static str,
    pub two_factor_intro: &'static str,
    pub code: &'static str,
    pub turn_on: &'static str,
    pub log_out: &'static str,
    pub log_out_everywhere: &'static str,
    pub code_wrong_next: &'static str,
    pub code_wrong: &'static str,
    pub turned_on: &'static str,
    pub turned_off: &'static str,
    pub challenge: &'static str,
    pub challenge_intro: &'static str,
    pub go_on: &'static str,
    pub admins_only: &'static str,
    pub admins_only_text: &'static str,
    pub other_site: &'static str,
}

static EN: Texts = Texts {
    login: "Log in",
    email: "E-mail",
    password: "Password",
    log_in: "Log in",
    forgot_link: "Forgot your password?",
    register_link: "Create an account",
    bad_credentials: "These credentials do not match our records.",
    password_changed: "Your password was changed: log in with the new one.",
    too_many: ("Too many attempts. Try again in ", " minute(s)."),
    register: "Create an account",
    name: "Name",
    confirm: "Confirm the password",
    create_account: "Create my account",
    have_account: "I already have an account",
    name_required: "Enter your name",
    name_long: "At most 120 characters",
    email_required: "Enter your e-mail address",
    email_invalid: "This is not an e-mail address",
    password_short: "At least 8 characters",
    password_long: "At most 1024 bytes",
    passwords_differ: "The two passwords are different",
    taken: "This address already has an account",
    forgot: "Forgotten password",
    forgot_intro: "Give the address of your account: we will send you a link to choose a new password.",
    send_link: "Send the link",
    back_to_login: "Back to the login page",
    link_sent: "If an account exists for this address, a link is on its way.",
    reset: "Choose a new password",
    new_password: "New password",
    change_password: "Change my password",
    link_expired: "Link expired",
    link_invalid: "This link is invalid, expired or already used.",
    new_link: "Ask for a new link",
    account: "My account",
    name_is: "Name: ",
    email_is: "E-mail: ",
    role_admin: "Role: administrator",
    role_user: "Role: user",
    two_factor_on: "Two-factor codes are on.",
    current_code: "Current code",
    turn_off: "Turn off two-factor codes",
    two_factor_intro: "Two-factor codes: add this key to an authenticator app, then type its code.",
    code: "Code",
    turn_on: "Turn on two-factor codes",
    log_out: "Log out",
    log_out_everywhere: "Log out of every device",
    code_wrong_next: "This code is not right: try the next one.",
    code_wrong: "This code is not right.",
    turned_on: "Two-factor codes are on: you will be asked for one at each login.",
    turned_off: "Two-factor codes are off.",
    challenge: "Two-factor code",
    challenge_intro: "Type the code of your authenticator app.",
    go_on: "Continue",
    admins_only: "Administrators only",
    admins_only_text: "This page is for administrators.",
    other_site: "This form was sent from another site: go back and try again.",
};

static FR: Texts = Texts {
    login: "Connexion",
    email: "Adresse e-mail",
    password: "Mot de passe",
    log_in: "Se connecter",
    forgot_link: "Mot de passe oublié ?",
    register_link: "Créer un compte",
    bad_credentials: "Ces identifiants ne correspondent à aucun compte.",
    password_changed: "Votre mot de passe a été changé : connectez-vous avec le nouveau.",
    too_many: ("Trop de tentatives. Réessayez dans ", " minute(s)."),
    register: "Créer un compte",
    name: "Nom",
    confirm: "Confirmez le mot de passe",
    create_account: "Créer mon compte",
    have_account: "J'ai déjà un compte",
    name_required: "Indiquez votre nom",
    name_long: "Au plus 120 caractères",
    email_required: "Indiquez votre adresse e-mail",
    email_invalid: "Ce n'est pas une adresse e-mail",
    password_short: "Au moins 8 caractères",
    password_long: "Au plus 1024 octets",
    passwords_differ: "Les deux mots de passe sont différents",
    taken: "Cette adresse a déjà un compte",
    forgot: "Mot de passe oublié",
    forgot_intro: "Donnez l'adresse de votre compte : nous vous enverrons un lien pour choisir un nouveau mot de passe.",
    send_link: "Envoyer le lien",
    back_to_login: "Retour à la connexion",
    link_sent: "Si un compte existe pour cette adresse, un lien est en route.",
    reset: "Choisir un nouveau mot de passe",
    new_password: "Nouveau mot de passe",
    change_password: "Changer mon mot de passe",
    link_expired: "Lien expiré",
    link_invalid: "Ce lien est invalide, expiré ou déjà utilisé.",
    new_link: "Demander un nouveau lien",
    account: "Mon compte",
    name_is: "Nom : ",
    email_is: "Adresse e-mail : ",
    role_admin: "Rôle : administrateur",
    role_user: "Rôle : utilisateur",
    two_factor_on: "Les codes à deux facteurs sont activés.",
    current_code: "Code actuel",
    turn_off: "Désactiver les codes à deux facteurs",
    two_factor_intro: "Codes à deux facteurs : ajoutez cette clé à une application d'authentification, puis saisissez son code.",
    code: "Code",
    turn_on: "Activer les codes à deux facteurs",
    log_out: "Se déconnecter",
    log_out_everywhere: "Se déconnecter de tous les appareils",
    code_wrong_next: "Ce code n'est pas le bon : essayez le suivant.",
    code_wrong: "Ce code n'est pas le bon.",
    turned_on: "Les codes à deux facteurs sont activés : un code vous sera demandé à chaque connexion.",
    turned_off: "Les codes à deux facteurs sont désactivés.",
    challenge: "Code à deux facteurs",
    challenge_intro: "Saisissez le code de votre application d'authentification.",
    go_on: "Continuer",
    admins_only: "Réservé aux administrateurs",
    admins_only_text: "Cette page est réservée aux administrateurs.",
    other_site: "Ce formulaire a été envoyé depuis un autre site : revenez en arrière et réessayez.",
};

/// The texts in a language: French for `fr`, `fr-CA`..., English otherwise.
pub fn texts(lang: &str) -> &'static Texts {
    if lang == "fr" || lang.starts_with("fr-") || lang.starts_with("fr_") {
        &FR
    } else {
        &EN
    }
}

/// The errors of a form, by field.
pub type Errors = Vec<(&'static str, &'static str)>;

fn el(tag: &str, attrs: Vec<(&str, Value)>, children: Vec<Value>) -> Value {
    element(tag, util::record(attrs), children)
}

fn text_el(tag: &str, class: &str, text: &str) -> Value {
    let attrs = if class.is_empty() { vec![] } else { vec![("class", Value::text(class))] };
    el(tag, attrs, vec![Value::text(text)])
}

pub fn error(message: &str) -> Value {
    el("p", vec![("class", Value::text("error")), ("role", Value::text("alert"))], vec![Value::text(message)])
}

pub fn notice(message: &str) -> Value {
    el("p", vec![("class", Value::text("notice")), ("role", Value::text("status"))], vec![Value::text(message)])
}

/// A field with its label, and its error under it. `new_password` is a
/// password being chosen; it is sent as `password`.
fn input(title: &str, name: &'static str, kind: &str, value: &str, errors: &Errors) -> Value {
    let sent = if name == "new_password" { "password" } else { name };
    let mut attrs =
        vec![("type", Value::text(kind)), ("name", Value::text(sent)), ("id", Value::text(sent)), ("required", Value::Bool(true))];
    match (kind, name) {
        ("password", "password") => attrs.push(("autocomplete", Value::text("current-password"))),
        // A password being chosen: password managers offer a new one.
        ("password", _) => attrs.push(("autocomplete", Value::text("new-password"))),
        ("email", _) => attrs.push(("autocomplete", Value::text("email"))),
        _ if name == "code" => {
            attrs.push(("autocomplete", Value::text("one-time-code")));
            attrs.push(("inputmode", Value::text("numeric")));
        }
        _ => {}
    }
    // A password is never written back in a page.
    if kind != "password" {
        attrs.push(("value", Value::text(value)));
    }
    let mut children = vec![Value::text(title), el("input", attrs, vec![])];
    if let Some((_, message)) = errors.iter().find(|(f, _)| *f == sent) {
        children.push(error(message));
    }
    el("label", vec![("for", Value::text(sent))], children)
}

fn hidden(name: &str, value: &str) -> Value {
    el("input", vec![("type", Value::text("hidden")), ("name", Value::text(name)), ("value", Value::text(value))], vec![])
}

fn submit(text: &str, ghost: bool) -> Value {
    let mut attrs = vec![("type", Value::text("submit"))];
    if ghost {
        attrs.push(("class", Value::text("ghost")));
    }
    el("button", attrs, vec![Value::text(text)])
}

fn form(action: &str, children: Vec<Value>) -> Value {
    el("form", vec![("method", Value::text("post")), ("action", Value::text(action))], children)
}

fn links(items: Vec<(String, &str)>) -> Value {
    let items = items.into_iter().map(|(href, text)| el("a", vec![("href", Value::text(&href))], vec![Value::text(text)])).collect();
    el("p", vec![("class", Value::text("links"))], items)
}

/// The whole document of a page: `title` in a card, then `content`.
pub fn document(config: &Config, title: &str, content: Vec<Value>) -> String {
    let style = Value::Record(Rc::new({
        let mut r = rythme::value::Record::new();
        r.set(Rc::from("raw"), Value::text(&format!("<style>{STYLE}</style>")));
        r
    }));
    let settings = util::record(vec![
        ("title", Value::text(&format!("{title} · {}", config.name))),
        ("lang", Value::text(&config.lang)),
        ("theme", Value::Bool(true)),
        ("noindex", Value::Bool(true)),
        // No script on these pages: not even the one that registers a service worker.
        ("pwa", Value::Bool(false)),
        // The address of a reset page holds its link: it is told to no other page.
        (
            "head",
            Value::list(vec![el("meta", vec![("name", Value::text("referrer")), ("content", Value::text("no-referrer"))], vec![]), style]),
        ),
    ]);
    let mut card = vec![el("h1", vec![], vec![Value::text(title)])];
    card.extend(content);
    let body = el("main", vec![("class", Value::text("auth"))], vec![el("div", vec![("class", Value::text("card"))], card)]);
    crate::host::page::document(&settings, &Value::list(vec![body]))
}

/// What a form sent, and what is written back in it.
#[derive(Default)]
pub struct Fields {
    pub name: String,
    pub email: String,
    pub password: String,
    pub password_confirmation: String,
    pub next: String,
    pub token: String,
    pub code: String,
    pub secret: String,
    /// `"1"` from the button that logs out of every device.
    pub everywhere: String,
}

impl std::fmt::Debug for Fields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fields").field("email", &self.email).finish_non_exhaustive()
    }
}

pub fn login(config: &Config, fields: &Fields, error_text: Option<&str>, notice_text: Option<&str>) -> String {
    let t = texts(&config.lang);
    let mut content = Vec::new();
    content.extend(notice_text.map(notice));
    content.extend(error_text.map(error));
    content.push(form(
        &config.path("/login"),
        vec![
            input(t.email, "email", "email", &fields.email, &vec![]),
            input(t.password, "password", "password", "", &vec![]),
            hidden("next", &fields.next),
            submit(t.log_in, false),
        ],
    ));
    let mut more = vec![(config.path("/forgot-password"), t.forgot_link)];
    if config.registration {
        more.push((config.path("/register"), t.register_link));
    }
    content.push(links(more));
    document(config, t.login, content)
}

pub fn register(config: &Config, fields: &Fields, errors: &Errors) -> String {
    let t = texts(&config.lang);
    let content = vec![
        form(
            &config.path("/register"),
            vec![
                input(t.name, "name", "text", &fields.name, errors),
                input(t.email, "email", "email", &fields.email, errors),
                input(t.password, "new_password", "password", "", errors),
                input(t.confirm, "password_confirmation", "password", "", errors),
                hidden("next", &fields.next),
                submit(t.create_account, false),
            ],
        ),
        links(vec![(config.path("/login"), t.have_account)]),
    ];
    document(config, t.register, content)
}

pub fn forgot(config: &Config, fields: &Fields, message: Option<Value>) -> String {
    let t = texts(&config.lang);
    let mut content = vec![text_el("p", "muted", t.forgot_intro)];
    content.extend(message);
    content.push(form(
        &config.path("/forgot-password"),
        vec![input(t.email, "email", "email", &fields.email, &vec![]), submit(t.send_link, false)],
    ));
    content.push(links(vec![(config.path("/login"), t.back_to_login)]));
    document(config, t.forgot, content)
}

pub fn reset(config: &Config, token: &str, errors: &Errors) -> String {
    let t = texts(&config.lang);
    let content = vec![form(
        &config.path("/reset-password"),
        vec![
            input(t.new_password, "new_password", "password", "", errors),
            input(t.confirm, "password_confirmation", "password", "", errors),
            hidden("token", token),
            submit(t.change_password, false),
        ],
    )];
    document(config, t.reset, content)
}

pub fn invalid_link(config: &Config) -> String {
    let t = texts(&config.lang);
    document(config, t.link_expired, vec![error(t.link_invalid), links(vec![(config.path("/forgot-password"), t.new_link)])])
}

/// What the account page shows to turn the two-factor codes on: a new
/// secret, its address for authenticator apps, and the secret signed, for
/// the form.
pub struct Setup {
    pub secret: String,
    pub uri: String,
    pub signed: String,
}

pub fn account(config: &Config, user: &User, message: Option<Value>, setup: Option<&Setup>) -> String {
    let t = texts(&config.lang);
    let line = |text: String| el("li", vec![], vec![Value::text(&text)]);
    let mut content = vec![el(
        "ul",
        vec![],
        vec![
            line(format!("{}{}", t.name_is, user.name)),
            line(format!("{}{}", t.email_is, user.email)),
            line(if user.admin { t.role_admin } else { t.role_user }.to_string()),
        ],
    )];
    content.extend(message);
    if config.two_factor {
        if user.two_factor {
            content.push(text_el("p", "", t.two_factor_on));
            content.push(form(
                &config.path("/two-factor/disable"),
                vec![input(t.current_code, "code", "text", "", &vec![]), submit(t.turn_off, true)],
            ));
        } else if let Some(setup) = setup {
            content.push(text_el("p", "", t.two_factor_intro));
            content.push(el(
                "p",
                vec![],
                vec![el("a", vec![("href", Value::text(&setup.uri))], vec![el("code", vec![], vec![Value::text(&setup.secret)])])],
            ));
            content.push(form(
                &config.path("/two-factor/enable"),
                vec![hidden("secret", &setup.signed), input(t.code, "code", "text", "", &vec![]), submit(t.turn_on, false)],
            ));
        }
    }
    content.push(form(&config.path("/logout"), vec![submit(t.log_out, true)]));
    content.push(form(&config.path("/logout"), vec![hidden("everywhere", "1"), submit(t.log_out_everywhere, true)]));
    document(config, t.account, content)
}

pub fn challenge(config: &Config, next: &str, error_text: Option<&str>) -> String {
    let t = texts(&config.lang);
    let mut content = vec![text_el("p", "muted", t.challenge_intro)];
    content.extend(error_text.map(error));
    content.push(form(
        &config.path("/two-factor"),
        vec![input(t.code, "code", "text", "", &vec![]), hidden("next", next), submit(t.go_on, false)],
    ));
    document(config, t.challenge, content)
}

/// A page that only says something (administrators only, a form from another site).
pub fn message(config: &Config, title: &str, text: &str) -> String {
    document(config, title, vec![error(text)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(lang: &str) -> Config {
        Config { name: "My <app>".into(), lang: lang.into(), prefix: "/auth".into(), ..Config::default() }
    }

    #[test]
    fn a_page_is_themed_hidden_from_search_engines_and_escaped() {
        let fields = Fields { email: "ada\"><script>@example.com".into(), next: "/dashboard?tab=1&x=\"".into(), ..Fields::default() };
        let html = login(&config("en"), &fields, Some("These credentials do not match our records."), None);
        assert!(html.starts_with("<!doctype html>\n<html lang=\"en\""), "{html}");
        assert!(html.contains("<title>Log in · My &lt;app&gt;</title>"), "{html}");
        assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"), "{html}");
        assert!(html.contains("<meta name=\"referrer\" content=\"no-referrer\">"), "{html}");
        assert!(html.contains(crate::assets::theme_url()), "{html}");
        assert!(html.contains(&format!("<style>{STYLE}</style>")), "{html}");
        assert!(html.contains("<form method=\"post\" action=\"/auth/login\">"), "{html}");
        // What the visitor typed comes back as text, never as HTML.
        assert!(html.contains("value=\"ada&quot;&gt;&lt;script&gt;@example.com\""), "{html}");
        assert!(html.contains("name=\"next\" value=\"/dashboard?tab=1&amp;x=&quot;\""), "{html}");
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("<p class=\"error\" role=\"alert\">These credentials do not match our records.</p>"), "{html}");
        assert!(html.contains("href=\"/auth/register\"") && html.contains("href=\"/auth/forgot-password\""), "{html}");
    }

    #[test]
    fn the_pages_follow_the_language() {
        let fr = register(&config("fr"), &Fields::default(), &vec![("password", texts("fr").password_short)]);
        assert!(fr.contains("<html lang=\"fr\""), "{fr}");
        assert!(fr.contains("<h1>Créer un compte</h1>") && fr.contains("Confirmez le mot de passe"), "{fr}");
        assert!(fr.contains("<p class=\"error\" role=\"alert\">Au moins 8 caractères</p>"), "{fr}");
        let en = register(&config("en"), &Fields::default(), &vec![]);
        assert!(en.contains("<h1>Create an account</h1>") && en.contains("Confirm the password"), "{en}");
        assert!(std::ptr::eq(texts("fr-CA"), texts("fr")) && std::ptr::eq(texts("de"), texts("en")));
    }

    #[test]
    fn a_password_is_never_written_back() {
        let fields = Fields {
            name: "Ada".into(),
            password: "hunter2hunter2".into(),
            password_confirmation: "hunter2hunter2".into(),
            ..Fields::default()
        };
        let html = register(&config("en"), &fields, &vec![]);
        assert!(!html.contains("hunter2"), "{html}");
        assert!(html.contains("name=\"name\" id=\"name\" required value=\"Ada\""), "{html}");
        assert_eq!(format!("{fields:?}"), "Fields { email: \"\", .. }");
    }

    #[test]
    fn the_policy_allows_the_theme_and_the_style_of_the_pages_only() {
        let p = policy();
        assert!(p.starts_with("default-src 'none'; style-src 'self' 'sha256-"), "{p}");
        assert!(p.contains(&crate::csp::hash_source(STYLE)));
        assert!(p.contains("form-action 'self'") && p.contains("frame-ancestors 'none'"));
        assert!(!p.contains("script-src") && !p.contains("unsafe"));
    }
}
