//! Whole pages, finished on the server: `page({title description} [h1("Bonjour")])`.
//!
//! The head carries what search engines and social networks read (title,
//! description, canonical URL, Open Graph, Twitter, JSON-LD); islands get the
//! script that brings them to life in the browser.
//!
//! A page may also ask for the built-in theme (`theme: true`), animated
//! changes of page (`transitions: true`) and the next pages loaded before
//! the click (`prefetch: :hover`, `prerender: :hover`). What it then writes
//! inline is named in the response (see [`crate::csp`]): the
//! Content-Security-Policy sent with the page allows exactly that code.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use facile_core::component::Component;
use facile_core::host;
use facile_core::json::{escaped, to_json_text};
use facile_core::util::{self, error, field, name_of, record_arg, tr};
use facile_core::view::{self, element};
use rythme::builtins::Builtin;
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::value::Value;

use super::respond::response_value;

/// A setting given: not `()` nor `None`, and `x` for `Some(x)`.
fn given(o: &Value, k: &str) -> Option<Value> {
    match field(o, k)? {
        Value::Unit => None,
        v @ Value::Variant(var) => match facile_core::util::variant_name(v).as_deref() {
            Some("None") => None,
            Some("Some") => Some(var.fields[0].clone()),
            _ => Some(v.clone()),
        },
        v => Some(v.clone()),
    }
}

/// A setting as a text (a symbol gives its name: `display: :standalone`).
pub(crate) fn opt_text(o: &Value, k: &str) -> Option<String> {
    given(o, k).map(|v| match &v {
        Value::Symbol(s) => s.name().to_string(),
        v => v.display(),
    })
}

/// What `theme:` asks: whether the built-in stylesheet is linked (when it
/// says so), and the name written in `data-theme`.
type Theme = (Option<bool>, Option<String>);

fn theme_of(v: Option<&Value>) -> Theme {
    match v {
        Some(Value::Bool(b)) => (Some(*b), None),
        // The two modes of the built-in theme.
        Some(Value::Symbol(s)) if matches!(&*s.name(), "light" | "dark") => (Some(true), Some(s.name().to_string())),
        // Any other name is the page's own: its stylesheets read `data-theme`.
        Some(v @ (Value::Symbol(_) | Value::Text(_))) => (None, name_of(v)),
        _ => (None, None),
    }
}

/// What every page of the application gets, unless it says otherwise:
/// the theme of `settings(app {theme: true})`, the tags of `pwa(app ...)`,
/// and the SEO settings the application gives once (`title_template`,
/// `base_url`, `locale`, `twitter`, `site_name`).
#[derive(Default)]
pub struct Defaults {
    theme: Theme,
    pwa: Option<Arc<crate::pwa::Head>>,
    title_template: Option<String>,
    base_url: Option<String>,
    locale: Option<String>,
    twitter: Option<String>,
    site_name: Option<String>,
}

impl Defaults {
    /// From the settings of the application (`settings` checked them).
    pub fn new(settings: Option<&Value>, pwa: Option<Arc<crate::pwa::Head>>) -> Defaults {
        let text = |k: &str| settings.and_then(|s| opt_text(s, k));
        Defaults {
            theme: theme_of(settings.and_then(|s| field(s, "theme"))),
            pwa,
            title_template: text("title_template"),
            base_url: text("base_url"),
            locale: text("locale"),
            twitter: text("twitter"),
            site_name: text("site_name"),
        }
    }
}

/// The settings `page` knows: another one is a mistake, said with the nearest.
pub const SETTINGS: &[&str] = &[
    "title",
    "description",
    "lang",
    "url",
    "canonical",
    "image",
    "icon",
    "css",
    "js",
    "style",
    "head",
    "json_ld",
    "theme_color",
    "alternates",
    "noindex",
    "nofollow",
    "robots",
    "status",
    "theme",
    "transitions",
    "prefetch",
    "prerender",
    "pwa",
    "base_css",
    "manifest",
    "preload",
    "body_class",
    "type",
    "site_name",
    "title_template",
    "base_url",
    "locale",
    "twitter",
];

/// `k` when it is not a setting of `page`: what to write instead, with the
/// nearest setting. `facile check` says it too when the record is written
/// in the code (see [`crate::review`]).
pub fn unknown_setting(k: &str) -> Option<String> {
    if SETTINGS.contains(&k) {
        return None;
    }
    Some(match rythme::suggest::closest(k, SETTINGS.iter().copied()) {
        Some(n) => tr(
            &format!("`{k}` is not a setting of `page`: did you mean `{n}`?"),
            &format!("`{k}` n'est pas un réglage de `page` : vouliez-vous dire `{n}` ?"),
        ),
        None => tr(
            &format!("`{k}` is not a setting of `page`, which takes {}", SETTINGS.join(", ")),
            &format!("`{k}` n'est pas un réglage de `page`, qui prend {}", SETTINGS.join(", ")),
        ),
    })
}

/// What the settings of a page must look like, said before it is written.
fn check_settings(opts: &Value) -> Result<(), String> {
    let Value::Record(r) = opts else { return Ok(()) };
    for (k, v) in r.iter() {
        let k: &str = k;
        if let Some(e) = unknown_setting(k) {
            return Err(e);
        }
        let given = !matches!(v, Value::Unit) && util::variant_name(v).as_deref() != Some("None");
        match (k, v) {
            (_, _) if !given => {}
            ("title_template", Value::Text(t)) if t.contains("%s") => {}
            ("title_template", Value::Bool(false)) => {}
            ("title_template", _) => {
                return Err(tr(
                    "`title_template` is the title of every page, where `%s` is the page's: `{title_template: \"%s · Shop\"}` (`false`: the title alone)",
                    "`title_template` est le titre de chaque page, où `%s` est celui de la page : `{title_template: \"%s · Boutique\"}` (`false` : le titre seul)",
                ))
            }
            ("base_url", Value::Text(t)) if t.starts_with("https://") || t.starts_with("http://") => {}
            ("base_url", _) => {
                return Err(tr(
                    "`base_url` is the address of the site, which makes the canonical URL, the image and the other languages absolute: `{base_url: \"https://shop.example.com\"}`",
                    "`base_url` est l'adresse du site, qui rend absolues l'URL canonique, l'image et les autres langues : `{base_url: \"https://boutique.example.com\"}`",
                ))
            }
            ("locale" | "twitter" | "site_name", Value::Text(_)) => {}
            ("locale", _) => {
                return Err(tr(
                    "`locale` is the language and the country of the page, for Open Graph: `{locale: \"en_US\"}`",
                    "`locale` est la langue et le pays de la page, pour Open Graph : `{locale: \"fr_FR\"}`",
                ))
            }
            ("twitter", _) => {
                return Err(tr(
                    "`twitter` is the account of the site on X (Twitter): `{twitter: \"@shop\"}`",
                    "`twitter` est le compte du site sur X (Twitter) : `{twitter: \"@boutique\"}`",
                ))
            }
            ("style", Value::Text(css)) if !css.to_ascii_lowercase().contains("</style") => {}
            ("style", Value::List(l))
                if l.iter().all(|c| matches!(c, Value::Text(css) if !css.to_ascii_lowercase().contains("</style"))) => {}
            ("style", _) => {
                return Err(tr(
                    "`style` is CSS written in the page, a text or a list of texts, without `</style`: `{style: \":root \\{ --accent: #e11d48 }\"}`",
                    "`style` est du CSS écrit dans la page, un texte ou une liste de textes, sans `</style` : `{style: \":root \\{ --accent: #e11d48 }\"}`",
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

/// `url` made absolute with the address of the site, when it is a path.
fn absolute(base: Option<&str>, url: &str) -> String {
    match base {
        Some(base) if !url.contains("://") && !url.starts_with("//") && !url.starts_with("data:") => {
            format!("{}/{}", base.trim_end_matches('/'), url.trim_start_matches('/'))
        }
        _ => url.to_string(),
    }
}

/// The defaults of the application the server loaded first: those of the
/// threads that load none (Rythme's tasks, `async fn`).
static FIRST: OnceLock<Arc<Defaults>> = OnceLock::new();

/// Speculation rules as the page writes them, and the sources that allow them.
type Rules = Rc<(String, String)>;

thread_local! {
    static DEFAULTS: RefCell<Option<Arc<Defaults>>> = const { RefCell::new(None) };
    /// The speculation rules of each `(action, moment)`, with what allows
    /// them in a policy: written and hashed once.
    static SPECULATION: RefCell<Vec<(&'static str, &'static str, Rules)>> = const { RefCell::new(Vec::new()) };
}

/// Set when the application is loaded, on its thread.
pub fn set_defaults(d: Defaults) {
    let d = Arc::new(d);
    let _ = FIRST.set(d.clone());
    DEFAULTS.with(|c| *c.borrow_mut() = Some(d));
}

fn defaults() -> Arc<Defaults> {
    DEFAULTS.with(|c| c.borrow().clone()).or_else(|| FIRST.get().cloned()).unwrap_or_default()
}

/// When a linked page is loaded: `:hover` (the pointer rests on its link,
/// or the link gets the focus), `:press` (the link is pressed), `:visible`
/// (the link is on screen). `true` is `:hover`.
fn moment(o: &Value, k: &str) -> Result<Option<&'static str>, String> {
    match given(o, k) {
        None | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some("hover")),
        Some(v) => match name_of(&v).as_deref() {
            Some("hover") => Ok(Some("hover")),
            Some("press") => Ok(Some("press")),
            Some("visible") => Ok(Some("visible")),
            _ => Err(tr(
                &format!("`{k}` is :hover, :press or :visible, not {}", util::short(&v)),
                &format!("`{k}` vaut :hover, :press ou :visible, pas {}", util::short(&v)),
            )),
        },
    }
}

/// The script of the browsers without speculation rules (and of `:visible`):
/// it adds a `<link rel="prefetch">` for each link of the site, once.
const PREFETCH_JS: &str = r##"(function(m){var s={},p=function(a){if(!a||!a.href||a.origin!==location.origin||a.hasAttribute("download")||a.closest("[data-no-prefetch]")||/(^|\s)nofollow(\s|$)/.test(a.rel))return;var u=a.href.split("#")[0];if(s[u]||u===location.href.split("#")[0])return;s[u]=1;var l=document.createElement("link");l.rel="prefetch";l.href=u;document.head.appendChild(l)};if(m==="visible"&&window.IntersectionObserver){var o=new IntersectionObserver(function(e){e.forEach(function(x){if(x.isIntersecting){o.unobserve(x.target);p(x.target)}})}),w=function(){document.querySelectorAll("a[href]").forEach(function(a){o.observe(a)})};document.readyState==="loading"?document.addEventListener("DOMContentLoaded",w):w()}else if(!(HTMLScriptElement.supports&&HTMLScriptElement.supports("speculationrules"))){(m==="press"?["pointerdown","touchstart"]:["pointerover","focusin","touchstart"]).forEach(function(n){document.addEventListener(n,function(v){var t=v.target;p(t&&t.closest&&t.closest("a[href]"))},{passive:true,capture:true})})}})"##;

/// The animated changes of page: the browser fades from a page of the site
/// to the next (nothing for the visitors who ask for less motion).
const TRANSITIONS_CSS: &str = "@view-transition{navigation:auto}@media (prefers-reduced-motion:reduce){::view-transition-group(*),::view-transition-old(*),::view-transition-new(*){animation:none!important}}";

/// The speculation rules of `prefetch` or `prerender` (same-site links,
/// but those with `rel="nofollow"`, `download`, or inside `data-no-prefetch`),
/// and the sources that allow them in a policy.
fn speculation(action: &'static str, when: &'static str) -> Rules {
    if let Some(known) = SPECULATION.with(|s| s.borrow().iter().find(|(a, w, _)| *a == action && *w == when).map(|(_, _, x)| x.clone())) {
        return known;
    }
    let eagerness = match when {
        "press" => "conservative",
        "visible" => "eager",
        _ => "moderate",
    };
    let rules = format!(
        r#"{{"{action}":[{{"where":{{"and":[{{"href_matches":"/*"}},{{"not":{{"selector_matches":"[rel~=nofollow],[download],[data-no-prefetch] a"}}}}]}},"eagerness":"{eagerness}"}}]}}"#
    );
    let mut html = format!("<script type=\"speculationrules\">{rules}</script>\n");
    let mut sources = crate::csp::hash_source(&rules);
    if action == "prefetch" {
        let script = format!("{PREFETCH_JS}(\"{when}\")");
        sources.push(' ');
        sources.push_str(&crate::csp::hash_source(&script));
        html.push_str(&format!("<script>{script}</script>\n"));
    }
    let made = Rc::new((html, sources));
    SPECULATION.with(|s| s.borrow_mut().push((action, when, made.clone())));
    made
}

fn list_texts(o: &Value, k: &str) -> Vec<String> {
    match field(o, k) {
        Some(Value::List(l)) => l.iter().map(|x| x.display()).collect(),
        Some(Value::Text(t)) => vec![t.to_string()],
        _ => Vec::new(),
    }
}

/// The HTML document of a page.
pub fn document(opts: &Value, body: &Value) -> String {
    document_with_policy(opts, body).0
}

/// The HTML document of a page, and the sources its Content-Security-Policy
/// must allow for what the page writes inline (empty when it writes nothing).
pub fn document_with_policy(opts: &Value, body: &Value) -> (String, String) {
    let defaults = defaults();
    let (themed, theme_name) = match (theme_of(field(opts, "theme")), &defaults.theme) {
        ((Some(false), _), _) => (false, None),
        ((on, name), (default_on, default_name)) => (on.or(*default_on).unwrap_or(false), name.or_else(|| default_name.clone())),
    };
    let pwa = defaults.pwa.as_ref().filter(|_| !matches!(field(opts, "pwa"), Some(Value::Bool(false))));
    // What the page writes inline, for its policy.
    let (mut scripts, mut styles) = (String::new(), String::new());
    let title = opt_text(opts, "title").unwrap_or_else(|| "Facile".into());
    // `title_template: "%s · Shop"`: the page's, or the application's (`false`: none).
    let template = match given(opts, "title_template") {
        Some(Value::Bool(false)) => None,
        Some(v) => Some(v.display()),
        None => defaults.title_template.clone(),
    };
    let full_title = match &template {
        Some(t) if t.contains("%s") => t.replace("%s", &title),
        _ => title.clone(),
    };
    let base_url = opt_text(opts, "base_url").or_else(|| defaults.base_url.clone());
    let base = base_url.as_deref();
    let lang = opt_text(opts, "lang").unwrap_or_else(crate::runtime::default_lang);
    let mut body_html = String::new();
    view::render_into(body, &mut body_html);
    let mut h = String::with_capacity(body_html.len() + 2048);
    h.push_str("<!doctype html>\n<html lang=\"");
    h.push_str(&escaped(&lang));
    h.push('"');
    if let Some(theme) = theme_name {
        h.push_str(" data-theme=\"");
        h.push_str(&escaped(&theme));
        h.push('"');
    }
    h.push_str(">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>");
    h.push_str(&escaped(&full_title));
    h.push_str("</title>\n");
    let meta = |h: &mut String, attr: &str, name: &str, content: &str| {
        h.push_str(&format!("<meta {attr}=\"{}\" content=\"{}\">\n", escaped(name), escaped(content)));
    };
    let description = opt_text(opts, "description");
    if let Some(d) = &description {
        meta(&mut h, "name", "description", d);
    }
    let flag = |k: &str| matches!(field(opts, k), Some(Value::Bool(true)));
    if let Some(r) = opt_text(opts, "robots") {
        meta(&mut h, "name", "robots", &r);
    } else if flag("noindex") || flag("nofollow") {
        let r = [("noindex", flag("noindex")), ("nofollow", flag("nofollow"))]
            .iter()
            .filter(|(_, on)| *on)
            .map(|(k, _)| *k)
            .collect::<Vec<_>>();
        meta(&mut h, "name", "robots", &r.join(", "));
    }
    if let Some(c) = opt_text(opts, "theme_color").or_else(|| pwa.map(|p| p.theme_color.clone())) {
        meta(&mut h, "name", "theme-color", &c);
    }
    let url = opt_text(opts, "url").or_else(|| opt_text(opts, "canonical")).map(|u| absolute(base, &u));
    if let Some(u) = &url {
        h.push_str(&format!("<link rel=\"canonical\" href=\"{}\">\n", escaped(u)));
    }
    // Open Graph and Twitter cards.
    meta(&mut h, "property", "og:title", &title);
    meta(&mut h, "property", "og:type", &opt_text(opts, "type").unwrap_or_else(|| "website".into()));
    if let Some(d) = &description {
        meta(&mut h, "property", "og:description", d);
    }
    if let Some(u) = &url {
        meta(&mut h, "property", "og:url", u);
    }
    if let Some(s) = opt_text(opts, "site_name").or_else(|| defaults.site_name.clone()) {
        meta(&mut h, "property", "og:site_name", &s);
    }
    if let Some(l) = opt_text(opts, "locale").or_else(|| defaults.locale.clone()) {
        meta(&mut h, "property", "og:locale", &l);
    }
    let image = opt_text(opts, "image").map(|i| absolute(base, &i));
    if let Some(i) = &image {
        meta(&mut h, "property", "og:image", i);
    }
    meta(&mut h, "name", "twitter:card", if image.is_some() { "summary_large_image" } else { "summary" });
    if let Some(t) = opt_text(opts, "twitter").or_else(|| defaults.twitter.clone()) {
        let handle = if t.starts_with('@') { t } else { format!("@{t}") };
        meta(&mut h, "name", "twitter:site", &handle);
    }
    meta(&mut h, "name", "twitter:title", &title);
    if let Some(d) = &description {
        meta(&mut h, "name", "twitter:description", d);
    }
    if let Some(i) = &image {
        meta(&mut h, "name", "twitter:image", i);
    }
    // Other languages of the page: `alternates: {en: "/en/", fr: "/"}`.
    if let Some(Value::Record(alts)) = field(opts, "alternates") {
        for (k, v) in alts.iter() {
            h.push_str(&format!(
                "<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">\n",
                escaped(k),
                escaped(&absolute(base, &v.display()))
            ));
        }
    }
    let icon = opt_text(opts, "icon").unwrap_or_else(|| "/_facile/icon.svg".into());
    h.push_str(&format!("<link rel=\"icon\" href=\"{}\">\n", escaped(&icon)));
    if let Some(m) = opt_text(opts, "manifest").or_else(|| pwa.map(|p| p.manifest_url(&lang))) {
        h.push_str(&format!("<link rel=\"manifest\" href=\"{}\">\n", escaped(&m)));
    }
    if let Some(p) = pwa {
        h.push_str(&p.tags);
    }
    if themed {
        // The built-in theme, in place of the base stylesheet.
        h.push_str("<link rel=\"stylesheet\" href=\"");
        h.push_str(crate::assets::theme_url());
        h.push_str("\">\n");
    } else if !matches!(field(opts, "base_css"), Some(Value::Bool(false))) {
        h.push_str("<link rel=\"stylesheet\" href=\"/_facile/facile.css\">\n");
    }
    for css in list_texts(opts, "css") {
        h.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\">\n", escaped(&css)));
    }
    // CSS written in the page (`style: "..."`), allowed by its hash where the policy forbids inline styles.
    for css in list_texts(opts, "style") {
        h.push_str("<style>");
        h.push_str(&css);
        h.push_str("</style>\n");
        styles.push(' ');
        styles.push_str(&crate::csp::hash_source(&css));
    }
    for p in list_texts(opts, "preload") {
        let kind = if p.ends_with(".woff2") {
            "font\" type=\"font/woff2\" crossorigin"
        } else if p.ends_with(".js") {
            "script"
        } else {
            "fetch\" crossorigin"
        };
        h.push_str(&format!("<link rel=\"preload\" href=\"{}\" as=\"{kind}>\n", escaped(&p)));
    }
    if let Some(ld) = given(opts, "json_ld") {
        // `</` would end the script early.
        let json = to_json_text(&ld).replace("</", "<\\/");
        h.push_str(&format!("<script type=\"application/ld+json\">{json}</script>\n"));
    }
    if let Some(Value::List(extra)) = field(opts, "head") {
        let start = h.len();
        for x in extra.iter() {
            view::render_into(x, &mut h);
        }
        // A script or a style written in the head by the application (`raw("<script>...")`) is its own.
        for code in crate::csp::inline_scripts(&h[start..]) {
            scripts.push(' ');
            scripts.push_str(&crate::csp::hash_source(code));
        }
        for css in crate::csp::inline_styles(&h[start..]) {
            styles.push(' ');
            styles.push_str(&crate::csp::hash_source(css));
        }
    }
    if flag("transitions") {
        h.push_str("<meta name=\"view-transition\" content=\"same-origin\">\n<style>");
        h.push_str(TRANSITIONS_CSS);
        h.push_str("</style>\n");
        styles.push(' ');
        styles.push_str(&crate::csp::hash_source(TRANSITIONS_CSS));
    }
    for action in ["prefetch", "prerender"] {
        // `page` checked the value: anything else asks for nothing.
        if let Ok(Some(when)) = moment(opts, action) {
            let rules = speculation(action, when);
            h.push_str(&rules.0);
            scripts.push(' ');
            scripts.push_str(&rules.1);
        }
    }
    if let Some(p) = pwa {
        h.push_str(&p.register);
        scripts.push(' ');
        scripts.push_str(&p.register_source);
    }
    let islands = body_html.contains("<facile-island");
    // Under a service worker the files come from its cache, and a preload made
    // before it took the page (`clients.claim()`) is one Chromium cannot use
    // ("cross-world service worker resource mismatch"): no preload then.
    if islands && pwa.is_none() {
        h.push_str("<link rel=\"modulepreload\" href=\"/_facile/facile.js\">\n");
        // A page with a 3D scene: its module is on its way before the island wakes up.
        if body_html.contains(" data-scene3d=") {
            h.push_str("<link rel=\"modulepreload\" href=\"");
            h.push_str(crate::assets::SCENE_URL);
            h.push_str("\">\n");
        }
    }
    h.push_str("</head>\n<body");
    if let Some(c) = opt_text(opts, "body_class") {
        h.push_str(&format!(" class=\"{}\"", escaped(&c)));
    }
    h.push_str(">\n");
    h.push_str(&body_html);
    h.push('\n');
    if islands {
        h.push_str("<script type=\"module\" src=\"/_facile/facile.js\"></script>\n");
    }
    for js in list_texts(opts, "js") {
        h.push_str(&format!("<script type=\"module\" src=\"{}\"></script>\n", escaped(&js)));
    }
    if crate::runtime::live_reload().is_some() {
        // Under `facile dev`: the page reloads when the server started again.
        h.push_str("<script src=\"/_facile/live.js\" defer></script>\n");
    }
    h.push_str("</body>\n</html>\n");
    let mut sources = String::new();
    for (directive, list) in [("script-src", scripts), ("style-src", styles)] {
        if !list.is_empty() {
            if !sources.is_empty() {
                sources.push_str("; ");
            }
            sources.push_str(directive);
            sources.push_str(&list);
        }
    }
    (h, sources)
}

fn page(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let (opts, body) = match a {
        [o @ Value::Record(r), rest @ ..] if !view::is_element(r) => (o.clone(), Value::list(rest.to_vec())),
        [Value::Text(t), rest @ ..] => (util::record(vec![("title", Value::text(t))]), Value::list(rest.to_vec())),
        _ => {
            return Err(error(
                "page",
                tr(
                    "give the page's settings (`{title: \"...\"}`) or its title, then its content",
                    "donnez les réglages de la page (`{title: \"...\"}`) ou son titre, puis son contenu",
                ),
                span,
            ))
        }
    };
    let status = match field(&opts, "status") {
        Some(Value::Int(n)) => *n as u16,
        _ => 200,
    };
    check_settings(&opts).map_err(|e| error("page", e, span))?;
    for k in ["prefetch", "prerender"] {
        moment(&opts, k).map_err(|e| error("page", e, span))?;
    }
    let (html, sources) = document_with_policy(&opts, &body);
    let mut headers = vec![("content-type".into(), "text/html; charset=utf-8".into())];
    if !sources.is_empty() {
        headers.push((crate::csp::ADD.into(), sources));
    }
    Ok(response_value(status, headers, &html))
}

/// `with_csp(res "script-src https://cdn.example.com")`: sources added to
/// the Content-Security-Policy of this response only.
fn with_csp(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let more = util::text_arg(a, 1, "with_csp", span)?;
    let well_formed = !crate::http::breaks_line(more)
        && more.split(';').map(str::trim).filter(|d| !d.is_empty()).all(|d| {
            let name = d.split_whitespace().next().unwrap_or("");
            name.contains('-') && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') && d.split_whitespace().count() > 1
        });
    if !well_formed || more.trim().is_empty() {
        return Err(error(
            "with_csp",
            tr(
                "give directives with their sources, as a policy writes them: `\"script-src https://cdn.example.com; font-src https://fonts.example.com\"`",
                "donnez des directives avec leurs sources, comme une politique les écrit : `\"script-src https://cdn.example.com; font-src https://fonts.example.com\"`",
            ),
            span,
        ));
    }
    let mut r = super::respond::from_value(&a[0]);
    let all = crate::csp::joined(r.header(crate::csp::ADD).unwrap_or(""), more);
    r.set_header(crate::csp::ADD, all);
    let v = super::respond::to_value(&r);
    // A response made from a file keeps its file.
    Ok(match (field(&a[0], "file"), &v) {
        (Some(f), Value::Record(rec)) => util::with_field(rec, "file", f.clone()),
        _ => v,
    })
}

/// `island(compteur.component {depart: 3})`: a component computed on the
/// server, then brought to life in the browser by WebAssembly.
fn island(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let c = Component::from_value(&a[0], span)?;
    if !c.name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') || c.name.is_empty() {
        return Err(error(
            "island",
            tr(
                "a component's name is letters, digits, `_` and `-`",
                "le nom d'un composant s'écrit avec des lettres, des chiffres, `_` et `-`",
            ),
            span,
        ));
    }
    let props = a.get(1).cloned().unwrap_or_else(|| util::record(vec![]));
    let (state, _) = c.initial(it, props.clone(), span)?;
    let view = c.render(it, state, span)?;
    crate::runtime::note_component(&c.name);
    let attrs = util::record(vec![
        ("data-component", Value::text(&c.name)),
        ("data-props", Value::text(&to_json_text(&props))),
        ("data-src", Value::text(&format!("/_facile/client/{}.ry", c.name))),
    ]);
    Ok(element("facile-island", attrs, vec![view]))
}

/// `stylesheet("/static/site.css")`, `script("/static/3d.js")`: for `head` and the end of `body`.
fn stylesheet(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let href = util::text_arg(a, 0, "stylesheet", span)?;
    Ok(element("link", util::record(vec![("rel", Value::text("stylesheet")), ("href", Value::text(href))]), vec![]))
}

fn script(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let src = util::text_arg(a, 0, "script", span)?;
    Ok(element("script", util::record(vec![("type", Value::text("module")), ("src", Value::text(src))]), vec![]))
}

fn meta_fn(_: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    let r = record_arg(a, 0, "meta", span)?;
    Ok(element("meta", Value::Record(std::rc::Rc::new(r.clone())), vec![]))
}

pub static PAGE: &[Builtin] = &[
    host!("page", "page(settings content...)", 1, util::MANY, page,
        "A whole HTML page. Settings: `{title description lang url image icon css: [...] js: [...] style head: [...] json_ld theme_color alternates noindex nofollow robots status}`; for search engines and social networks, `type` (Open Graph's, `\"website\"` without it), `site_name`, `locale` (`\"en_US\"`), `twitter` (`\"@shop\"`), `title_template` (`\"%s · Shop\"`: the `<title>`, `%s` being the page's) and `base_url` (`\"https://shop.example.com\"`: the canonical URL, the image and the other languages made absolute), each also given once for every page by `settings(app {...})`; `style: \"...\"` is CSS written in the page, allowed by its hash; the built-in theme (`theme: true`, `:light`, `:dark`), animated changes of page (`transitions: true`), the next pages loaded before the click (`prefetch` and `prerender`: `:hover`, `:press`, `:visible`). Another setting is a mistake, said with the nearest one.",
        "Une page HTML entière. Réglages : `{title description lang url image icon css: [...] js: [...] style head: [...] json_ld theme_color alternates noindex nofollow robots status}` ; pour les moteurs de recherche et les réseaux sociaux, `type` (celui d'Open Graph, `\"website\"` sans lui), `site_name`, `locale` (`\"fr_FR\"`), `twitter` (`\"@boutique\"`), `title_template` (`\"%s · Boutique\"` : le `<title>`, `%s` étant celui de la page) et `base_url` (`\"https://boutique.example.com\"` : l'URL canonique, l'image et les autres langues rendues absolues), chacun donné aussi une fois pour toutes les pages par `settings(app {...})` ; `style: \"...\"` est du CSS écrit dans la page, permis par son empreinte ; le thème intégré (`theme: true`, `:light`, `:dark`), les changements de page animés (`transitions: true`), les pages suivantes chargées avant le clic (`prefetch` et `prerender` : `:hover`, `:press`, `:visible`). Un autre réglage est une erreur, dite avec le plus proche."),
    host!("with_csp", "with_csp(response sources)", 2, 2, with_csp,
        "The response with sources added to its Content-Security-Policy, for itself only: `with_csp(res \"script-src https://cdn.example.com\")`.",
        "La réponse avec des sources ajoutées à sa Content-Security-Policy, pour elle seule : `with_csp(res \"script-src https://cdn.example.com\")`."),
    host!("island", "island(component props)", 1, 2, island,
        "A component computed on the server and brought to life in the browser by WebAssembly: `island(counter.component {start: 0})`.",
        "Un composant calculé sur le serveur puis animé dans le navigateur par WebAssembly : `island(compteur.component {depart: 0})`."),
    host!("stylesheet", "stylesheet(href)", 1, 1, stylesheet,
        "A `<link rel=\"stylesheet\">`.", "Un `<link rel=\"stylesheet\">`."),
    host!("script", "script(src)", 1, 1, script,
        "A `<script type=\"module\">` loaded from a file.", "Un `<script type=\"module\">` chargé depuis un fichier."),
    host!("meta", "meta(attributes)", 1, 1, meta_fn,
        "A `<meta>` element: `meta({name: \"author\" content: \"Ada\"})`.", "Un élément `<meta>` : `meta({name: \"author\" content: \"Ada\"})`."),
];
