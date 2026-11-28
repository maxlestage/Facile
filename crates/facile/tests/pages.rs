//! Pages: the built-in theme, the changes of page, the next pages loaded
//! before the click, and the Content-Security-Policy that allows what a
//! page writes inline, served by `tests/apps/operations`.

mod support;

use support::{get, send, with_app, with_folder, Answer};

/// The policy of a response that has exactly one.
fn policy(a: &Answer) -> &str {
    let all = a.all("content-security-policy");
    assert_eq!(all.len(), 1, "{:?}", a.headers);
    all[0]
}

/// The sources of a directive in a policy.
fn sources<'a>(policy: &'a str, directive: &str) -> Vec<&'a str> {
    policy
        .split(';')
        .map(str::trim)
        .find_map(|d| d.strip_prefix(directive).and_then(|rest| rest.strip_prefix(' ')))
        .map(|s| s.split(' ').collect())
        .unwrap_or_default()
}

/// Checks that the policy of a page allows each script the page writes, and nothing more.
fn allows_exactly_its_scripts(a: &Answer, shield: &str) {
    let inline: Vec<String> = facile::csp::inline_scripts(&a.body).into_iter().map(facile::csp::hash_source).collect();
    let mut expected = sources(shield, "script-src");
    expected.extend(inline.iter().map(String::as_str));
    assert_eq!(sources(policy(a), "script-src"), expected, "{}", a.body);
    // The other directives are the shield's.
    let rest = |p: &str| p.split(';').map(str::trim).filter(|d| !d.starts_with("script-src")).map(String::from).collect::<Vec<_>>();
    assert_eq!(rest(policy(a)), rest(shield));
    assert!(a.header("x-facile-csp").is_none(), "{:?}", a.headers);
}

#[test]
fn the_built_in_theme() {
    with_folder("operations", None, |rt| {
        // Asked by the page: the theme's stylesheet in place of the base one.
        let a = get(rt, "/");
        let link = a.body.lines().find(|l| l.contains("/_facile/theme.")).unwrap_or_else(|| panic!("{}", a.body));
        let href = link.trim_start_matches("<link rel=\"stylesheet\" href=\"").trim_end_matches("\">");
        assert!(
            href.starts_with("/_facile/theme.") && href.ends_with(".css") && href.len() == "/_facile/theme.0123456789.css".len(),
            "{href}"
        );
        assert!(!a.body.contains("/_facile/facile.css"));
        assert!(a.body.contains("<html lang=\"en\">"));

        // Served once and kept: its name changes with its content.
        let css = get(rt, href);
        assert_eq!((css.status, css.header("content-type")), (200, Some("text/css; charset=utf-8")));
        assert_eq!(css.header("cache-control"), Some("public, max-age=31536000, immutable"));
        let etag = css.header("etag").expect("an ETag").to_string();
        assert_eq!(send(rt, "GET", href, &[("if-none-match", &etag)], "").status, 304);
        for class in [".hero", ".card", ".grid", ".row", ".stack", ".center", ".muted", ".button", ".ghost"] {
            assert!(css.body.contains(class), "{class}");
        }
        for variable in ["--accent:", "--bg:", "--fg:", "--muted:", "--line:", "--card:", "--radius:", "--font:"] {
            assert!(css.body.contains(variable), "{variable}");
        }
        // Light and dark: the visitor's choice, or the page's.
        assert!(css.body.contains("@media (prefers-color-scheme:dark)"));
        assert!(css.body.contains(":root[data-theme=dark]") && css.body.contains(":root[data-theme=light]"));
        assert!(css.body.contains("facile-island{display:contents}"));
        // Under a name that does not change too, for a stylesheet that imports it.
        assert_eq!(get(rt, "/_facile/theme.css").body, css.body);
        assert_eq!(get(rt, "/_facile/theme.0000000000.css").status, 404);

        // `:dark`: the theme, in its dark mode.
        let a = get(rt, "/dark");
        assert!(a.body.contains("<html lang=\"en\" data-theme=\"dark\">"), "{}", a.body);
        assert!(a.body.contains(href) && !a.body.contains("/_facile/facile.css"));

        // A page that asks nothing is as before.
        let a = get(rt, "/plain");
        assert!(
            a.body.contains("<link rel=\"stylesheet\" href=\"/_facile/facile.css\">") && !a.body.contains("/_facile/theme."),
            "{}",
            a.body
        );
        assert!(a.body.contains("<html lang=\"en\">"));
        // Another name is the page's own: `data-theme` only, as before.
        let a = get(rt, "/sepia");
        assert!(a.body.contains("<html lang=\"en\" data-theme=\"sepia\">"), "{}", a.body);
        assert!(a.body.contains("/_facile/facile.css") && !a.body.contains("/_facile/theme."));
    });
}

#[test]
fn the_theme_for_every_page() {
    const APP: &str = r#"
fn home(req) = page({title: "Home"}, [h1("Home")])
fn light(req) = page({title: "Light" theme: :light} [h1("Light")])
fn none(req) = page({title: "None" theme: false} [h1("None")])
fn bare(req) = page({title: "Bare" theme: false base_css: false} [h1("Bare")])
fn own(req) = page({title: "Own" theme: "sepia"} [h1("Own")])

app("Themed")
  |> on_get("/" home)
  |> on_get("/light" light)
  |> on_get("/none" none)
  |> on_get("/bare" bare)
  |> on_get("/own" own)
  |> settings({theme: :dark})
"#;
    with_app("theme-settings", &[("app.ry", APP)], |rt| {
        let a = get(rt, "/");
        assert!(
            a.body.contains("data-theme=\"dark\"") && a.body.contains("/_facile/theme.") && !a.body.contains("facile.css"),
            "{}",
            a.body
        );
        // The page's choice wins.
        let a = get(rt, "/light");
        assert!(a.body.contains("data-theme=\"light\"") && a.body.contains("/_facile/theme."), "{}", a.body);
        let a = get(rt, "/own");
        assert!(a.body.contains("data-theme=\"sepia\"") && a.body.contains("/_facile/theme."), "{}", a.body);
        let a = get(rt, "/none");
        assert!(
            !a.body.contains("data-theme") && !a.body.contains("/_facile/theme.") && a.body.contains("/_facile/facile.css"),
            "{}",
            a.body
        );
        let a = get(rt, "/bare");
        assert!(!a.body.contains("rel=\"stylesheet\""), "{}", a.body);
    });
    const ON: &str = r#"
fn home(req) = page({title: "Home"}, [h1("Home")])
app("Themed") |> on_get("/" home) |> settings({theme: true})
"#;
    with_app("theme-on", &[("app.ry", ON)], |rt| {
        let a = get(rt, "/");
        assert!(!a.body.contains("data-theme") && a.body.contains("/_facile/theme."), "{}", a.body);
    });
}

#[test]
fn pages_change_faster_and_the_policy_allows_what_they_write() {
    with_folder("operations", None, |rt| {
        // The policy of a response that writes nothing inline: the shield's, written once.
        let shield = policy(&get(rt, "/stats")).to_string();
        assert!(shield.contains("script-src 'self' 'wasm-unsafe-eval';"), "{shield}");

        // Transitions, prefetch on hover, and the registration of the worker.
        let a = get(rt, "/");
        assert!(a.body.contains("<meta name=\"view-transition\" content=\"same-origin\">"), "{}", a.body);
        assert!(a.body.contains("<style>@view-transition{navigation:auto}@media (prefers-reduced-motion:reduce){"));
        assert!(a.body.contains("<script type=\"speculationrules\">{\"prefetch\":[{\"where\":{\"and\":[{\"href_matches\":\"/*\"},"));
        assert!(a.body.contains("\"eagerness\":\"moderate\"}]}</script>"));
        assert!(a.body.contains("(\"hover\")</script>"));
        let inline = facile::csp::inline_scripts(&a.body);
        assert_eq!(inline.len(), 3, "the rules, the script of the other browsers, the registration");
        allows_exactly_its_scripts(&a, &shield);
        // The shield allows inline styles already: a hash would turn that off.
        assert_eq!(sources(policy(&a), "style-src"), ["'self'", "'unsafe-inline'"]);
        // The page is the same each time: given again from the cache, with its policy.
        let again = get(rt, "/");
        assert_eq!((again.body.as_str(), policy(&again)), (a.body.as_str(), policy(&a)));
        assert_eq!(again.header("x-content-type-options"), Some("nosniff"));

        // Prerender when visible: rules only (no script for the other browsers); `noindex`.
        let a = get(rt, "/next");
        assert!(a.body.contains("<script type=\"speculationrules\">{\"prerender\":[{"), "{}", a.body);
        assert!(a.body.contains("\"eagerness\":\"eager\"}]}</script>"));
        assert!(a.body.contains("<meta name=\"robots\" content=\"noindex, nofollow\">"));
        assert_eq!(facile::csp::inline_scripts(&a.body).len(), 2);
        allows_exactly_its_scripts(&a, &shield);
        assert_ne!(policy(&a), policy(&again));

        // On press.
        let a = get(rt, "/press");
        assert!(a.body.contains("\"eagerness\":\"conservative\"}]}</script>") && a.body.contains("(\"press\")</script>"), "{}", a.body);
        allows_exactly_its_scripts(&a, &shield);

        // A script the application writes in the head of its page is its own.
        let a = get(rt, "/inline");
        assert_eq!(facile::csp::inline_scripts(&a.body), ["window.answer = 42"]);
        allows_exactly_its_scripts(&a, &shield);

        // Sources added for one response.
        let a = get(rt, "/fonts");
        assert_eq!(sources(policy(&a), "style-src"), ["'self'", "'unsafe-inline'", "https://fonts.example"]);
        assert_eq!(sources(policy(&a), "font-src"), ["'self'", "data:", "https:", "https://fonts.example", "https://more.example"]);
        assert_eq!(sources(policy(&a), "script-src"), sources(&shield, "script-src"));
        assert!(a.header("x-facile-csp").is_none());

        // Any directive of the policy, on any response.
        let a = get(rt, "/framed");
        assert_eq!((a.body.as_str(), a.header("content-type")), ("framed", Some("text/plain; charset=utf-8")));
        assert_eq!(sources(policy(&a), "frame-ancestors"), ["'self'", "https://partner.example"]);

        // A response with its own policy keeps it, with what its page writes.
        let a = get(rt, "/own");
        let inline: Vec<String> = facile::csp::inline_scripts(&a.body).into_iter().map(facile::csp::hash_source).collect();
        assert_eq!(policy(&a), format!("default-src 'none'; script-src {}", inline.join(" ")));

        // The other responses kept the shield's policy.
        for path in ["/stats", "/plain?x=1", "/api/tasks", "/health", "/_facile/facile.css", "/nowhere"] {
            let a = get(rt, path);
            if path == "/plain?x=1" {
                // A page of an installable application registers its worker.
                assert_eq!(sources(policy(&a), "script-src").len(), 3);
            } else {
                assert_eq!(policy(&a), shield, "{path}");
            }
        }

        // What is asked wrongly.
        let a = get(rt, "/never");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("`prefetch` is :hover, :press or :visible, not :never"), "{}", a.body);
        let a = get(rt, "/wrong");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("with_csp: give directives with their sources"), "{}", a.body);
    });
}

#[test]
fn pages_without_a_policy_and_with_other_policies() {
    const APP: &str = r#"
fn fast(req) = page({title: "Fast" transitions: true prefetch: :visible prerender: true} [h1("Fast")])
fn slow(req) = page({title: "Slow" prefetch: false} [h1("Slow")])
fn data(req) = {ok: true}

strict = app("Strict")
  |> on_get("/" fast)
  |> on_get("/data" data)
  |> middleware(mw.security_headers({csp: "default-src 'self'; style-src 'self'"}))

loose = app("Loose")
  |> on_get("/" fast)
  |> middleware(mw.security_headers({csp: "default-src 'self'; script-src 'self' 'unsafe-inline'"}))

open = app("Open")
  |> on_get("/" fast)
  |> middleware(mw.security_headers({csp: "img-src 'self'"}))

headers = app("Headers")
  |> on_get("/" fast)
  |> on_get("/data" data)
  |> middleware(mw.headers({"Content-Security-Policy": "script-src 'self'" "x-app": "1"}))

sensitive = app("Sensitive")
  |> on_get("/" fast)
  |> middleware(mw.shield({preset: :strict}))

app("Policies")
  |> on_get("/" fast)
  |> on_get("/slow" slow)
  |> on_get("/route" fast [mw.security_headers({csp: "script-src 'self'"})])
  |> mount("/sensitive" sensitive)
  |> mount("/strict" strict)
  |> mount("/loose" loose)
  |> mount("/open" open)
  |> mount("/headers" headers)
"#;
    with_app("policies", &[("app.ry", APP)], |rt| {
        // No security middleware: no policy, and the page's note for it is not sent.
        let a = get(rt, "/");
        assert!(a.header("content-security-policy").is_none() && a.header("x-facile-csp").is_none(), "{:?}", a.headers);
        let inline = facile::csp::inline_scripts(&a.body);
        assert_eq!(inline.len(), 3, "{}", a.body);
        assert!(
            a.body.contains("\"eagerness\":\"eager\"") && a.body.contains("(\"visible\")</script>") && a.body.contains("{\"prerender\":[{")
        );
        let scripts: Vec<String> = inline.into_iter().map(facile::csp::hash_source).collect();
        let style = facile::csp::hash_source(a.body.split("<style>").nth(1).unwrap().split("</style>").next().unwrap());
        let again = get(rt, "/");
        assert!(again.header("content-security-policy").is_none() && again.header("x-facile-csp").is_none());
        let a = get(rt, "/slow");
        assert!(!a.body.contains("<script") && !a.body.contains("view-transition"), "{}", a.body);

        // The policy of a mounted application, with what its page writes:
        // scripts start from `default-src`, the style gets its hash.
        let a = get(rt, "/strict");
        assert_eq!(policy(&a), format!("default-src 'self'; style-src 'self' {style}; script-src 'self' {}", scripts.join(" ")));
        assert_eq!(a.header("x-frame-options"), Some("SAMEORIGIN"));
        assert_eq!(policy(&get(rt, "/strict")), policy(&a), "from the cache too");
        // Its other responses keep its policy as it was written.
        assert_eq!(policy(&get(rt, "/strict/data")), "default-src 'self'; style-src 'self'");
        // Inline scripts allowed already: a hash would forbid the others. The style needs its own.
        assert_eq!(policy(&get(rt, "/loose")), format!("default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' {style}"));
        // A policy that does not restrict scripts has nothing to allow.
        assert_eq!(policy(&get(rt, "/open")), "img-src 'self'");
        // The policy of a middleware given to one route.
        let a = get(rt, "/route");
        assert_eq!(policy(&a), format!("script-src 'self' {}", scripts.join(" ")));
        assert_eq!(a.header("x-frame-options"), Some("SAMEORIGIN"));
        assert_eq!(policy(&get(rt, "/route")), policy(&a), "from the cache too");
        // The strict shield: its policy, with what the page writes.
        let a = get(rt, "/sensitive");
        assert_eq!(
            sources(policy(&a), "script-src"),
            [&["'self'", "'wasm-unsafe-eval'"][..], &scripts.iter().map(String::as_str).collect::<Vec<_>>()].concat()
        );
        assert_eq!(sources(policy(&a), "frame-ancestors"), ["'none'"]);
        assert_eq!((a.header("x-frame-options"), a.header("referrer-policy")), (Some("DENY"), Some("no-referrer")));
        // A policy written with `mw.headers` is a policy too.
        let a = get(rt, "/headers");
        assert_eq!(policy(&a), format!("script-src 'self' {}", scripts.join(" ")));
        assert_eq!(a.header("x-app"), Some("1"));
        let a = get(rt, "/headers/data");
        assert_eq!((policy(&a), a.header("x-app")), ("script-src 'self'", Some("1")));
    });
    const EVERYWHERE: &str = r#"
fn fast(req) = page({title: "Fast" prerender: :hover} [h1("Fast")])
fn data(req) = {ok: true}

app("Headers")
  |> on_get("/" fast)
  |> on_get("/data" data)
  |> middleware(mw.headers({"content-security-policy": "script-src 'self'" "x-app": "1"}))
"#;
    with_app("policy-in-headers", &[("app.ry", EVERYWHERE)], |rt| {
        let a = get(rt, "/");
        let scripts: Vec<String> = facile::csp::inline_scripts(&a.body).into_iter().map(facile::csp::hash_source).collect();
        assert_eq!(scripts.len(), 1);
        assert_eq!((policy(&a), a.header("x-app")), (format!("script-src 'self' {}", scripts[0]).as_str(), Some("1")));
        let a = get(rt, "/data");
        assert_eq!((policy(&a), a.header("x-app")), ("script-src 'self'", Some("1")));
    });
}
