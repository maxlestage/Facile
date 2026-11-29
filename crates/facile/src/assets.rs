//! The files of Facile itself, served under `/_facile/`.

use facile_core::json::escaped;

const JS: &[u8] = include_bytes!("../assets/facile.js");
const CSS: &[u8] = include_bytes!("../assets/facile.css");
const ICON: &[u8] = include_bytes!("../assets/icon.svg");
/// Under `facile dev`: reloads the page when the server started again.
const LIVE: &[u8] = include_bytes!("../assets/live.js");
/// The Rythme interpreter and the components' runtime, compiled to WebAssembly
/// (`scripts/build-wasm.sh` builds it from `crates/facile-client`).
const WASM: &[u8] = include_bytes!("../assets/facile.wasm");

/// The 3D of the islands (`scene3d`): the scene, the renderer and the physics
/// of Active in a WebAssembly module of its own, with its JavaScript, loaded
/// only by the pages that have a scene (`scripts/build-wasm.sh` builds both
/// from `crates/facile-scene`).
const SCENE_JS: &[u8] = include_bytes!("../assets/scene.js");
const SCENE_WASM: &[u8] = include_bytes!("../assets/scene.wasm");

/// The built-in theme of the pages (`page({theme: true})`).
const THEME: &[u8] = include_bytes!("../assets/theme.css");
/// The icons of installable applications that give none (`scripts/build-icons.py` draws them).
const ICON_192: &[u8] = include_bytes!("../assets/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");
const ICON_MASKABLE: &[u8] = include_bytes!("../assets/icon-maskable-512.png");
const ICON_APPLE: &[u8] = include_bytes!("../assets/apple-touch-icon.png");

/// The theme's address: its name changes with its content, so browsers keep
/// it for a year and still get the next one at once.
pub fn theme_url() -> &'static str {
    static URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(THEME);
        format!("/_facile/theme.{}.css", digest.iter().take(5).map(|b| format!("{b:02x}")).collect::<String>())
    })
}

/// The address of the JavaScript of the 3D module.
pub const SCENE_URL: &str = "/_facile/scene.js";

/// The address of the WebAssembly of the 3D module: its name changes with
/// its content, so that the JavaScript and the WebAssembly a browser holds
/// always go together, and the module is kept for a year.
pub fn scene_wasm_url() -> &'static str {
    static URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(SCENE_WASM);
        format!("/_facile/scene.{}.wasm", digest.iter().take(5).map(|b| format!("{b:02x}")).collect::<String>())
    })
}

/// The JavaScript of the 3D module, which tells where its WebAssembly is.
fn scene_js() -> &'static [u8] {
    static JS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    JS.get_or_init(|| {
        let mut js = SCENE_JS.to_vec();
        js.extend_from_slice(format!("\nexport const wasmUrl = \"{}\";\n", scene_wasm_url()).as_bytes());
        js
    })
}

/// `(name, content, Cache-Control)` of a file of Facile.
pub fn find(name: &str) -> Option<(&'static str, &'static [u8], &'static str)> {
    let short = "public, max-age=3600";
    let day = "public, max-age=86400";
    Some(match name {
        "facile.js" => ("facile.js", JS, short),
        "facile.css" => ("facile.css", CSS, short),
        "live.js" => ("live.js", LIVE, "no-cache"),
        "icon.svg" => ("icon.svg", ICON, day),
        "facile.wasm" => ("facile.wasm", WASM, short),
        "scene.js" => ("scene.js", scene_js(), short),
        "theme.css" => ("theme.css", THEME, short),
        "icon-192.png" => ("icon-192.png", ICON_192, day),
        "icon-512.png" => ("icon-512.png", ICON_512, day),
        "icon-maskable-512.png" => ("icon-maskable-512.png", ICON_MASKABLE, day),
        "apple-touch-icon.png" => ("apple-touch-icon.png", ICON_APPLE, day),
        n if theme_url().strip_prefix("/_facile/") == Some(n) => {
            (&theme_url()["/_facile/".len()..], THEME, "public, max-age=31536000, immutable")
        }
        n if scene_wasm_url().strip_prefix("/_facile/") == Some(n) => {
            (&scene_wasm_url()["/_facile/".len()..], SCENE_WASM, "public, max-age=31536000, immutable")
        }
        _ => return None,
    })
}

fn shell(title: &str, body: &str) -> String {
    // Its texts are in English or in French.
    let lang = if rythme::lang::code() == "fr" { "fr" } else { "en" };
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>{title}</title><link rel=\"stylesheet\" href=\"/_facile/facile.css\"><link rel=\"icon\" href=\"/_facile/icon.svg\"></head>\
<body><main class=\"facile-error\">{body}</main></body></html>"
    )
}

/// The page of a path without a route, in the language of the application
/// (see [`crate::runtime::default_lang`]).
pub fn page_404(path: &str) -> String {
    let tr = facile_core::util::tr;
    shell(
        &tr("404 · Not found", "404 · Introuvable"),
        &format!(
            "<p class=\"facile-code\">404</p><h1>{}</h1><p>{}</p><p><a href=\"/\">{}</a></p>",
            tr("This page does not exist", "Cette page n'existe pas"),
            tr(
                &format!("<code>{}</code> matches no route.", escaped(path)),
                &format!("<code>{}</code> ne correspond à aucune route.", escaped(path)),
            ),
            tr("Back to the home page", "Retour à l'accueil"),
        ),
    )
}

/// The page of a handler that failed: its message while developing (`Some`), a short page in production.
pub fn page_500(message: Option<&str>) -> String {
    let tr = facile_core::util::tr;
    let title = tr("500 · Error", "500 · Erreur");
    match message {
        Some(m) => shell(
            &title,
            &format!(
                "<p class=\"facile-code\">500</p><h1>{}</h1><pre class=\"facile-trace\">{}</pre><p>{}</p>",
                tr("The handler stopped on an error", "Le handler s'est arrêté sur une erreur"),
                escaped(m),
                tr("This detailed page only shows while developing.", "Cette page détaillée n'apparaît qu'en développement."),
            ),
        ),
        None => shell(
            &title,
            &format!(
                "<p class=\"facile-code\">500</p><h1>{}</h1><p>{}</p>",
                tr("Something went wrong", "Une erreur est survenue"),
                tr("Try again in a moment.", "Réessayez dans un instant."),
            ),
        ),
    }
}

/// The page of `mw.maintenance`, in the language of the application.
pub fn page_503(message: Option<&str>) -> String {
    let (title, heading, text) = (
        facile_core::util::tr("503 · Maintenance", "503 · Maintenance"),
        facile_core::util::tr("Back soon", "De retour bientôt"),
        facile_core::util::tr(
            "The site is down for maintenance. Try again in a moment.",
            "Le site est en maintenance. Réessayez dans un instant.",
        ),
    );
    shell(&title, &format!("<p class=\"facile-code\">503</p><h1>{heading}</h1><p>{}</p>", escaped(message.unwrap_or(&text))))
}
