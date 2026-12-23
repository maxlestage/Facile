//! Installable applications (PWA): `pwa(app {name: "Tasks"})` serves the web
//! app manifest and a service worker, and every page links them.
//!
//! The worker's strategy: pages come from the network first, so visitors
//! get the latest version, and from the cache when the network is down
//! (the start page when the page was never visited); the other files of
//! the site (styles, scripts, WebAssembly, images) come from the cache at
//! once and are refreshed behind; the REST APIs, the operations' routes,
//! the admin panel and the pages of the accounts always go to the network
//! (no copy of them is kept). A new version of the application replaces
//! the old caches.

use std::sync::Arc;

use facile_core::json::escaped;
use facile_core::util::{field, name_of};
use rythme::value::Value;
use serde_json::{json, Map, Value as Json};

use crate::host::page::opt_text;

pub const MANIFEST_URL: &str = "/manifest.webmanifest";
pub const WORKER_URL: &str = "/sw.js";

/// Where the start page writes the language, like a parameter of a route:
/// `start_url: "/:lang/"` gives each language its manifest.
const LANG: &str = ":lang";

/// The icons of Facile, used when the application gives none:
/// `(address, sizes, purpose)`.
const ICONS: [(&str, &str, &str); 3] = [
    ("/_facile/icon-192.png", "192x192", "any"),
    ("/_facile/icon-512.png", "512x512", "any"),
    ("/_facile/icon-maskable-512.png", "512x512", "maskable"),
];
const APPLE_ICON: &str = "/_facile/apple-touch-icon.png";

/// What a page of an installable application writes in its `<head>`.
pub struct Head {
    /// The theme colour of the manifest (a page may have its own).
    pub theme_color: String,
    /// Whether each language has its manifest (`start_url: "/:lang/"`).
    pub localized: bool,
    /// The tags after the manifest's link: the home screen title, the icon.
    pub tags: String,
    /// The `<script>` that registers the service worker.
    pub register: String,
    /// What allows that script in a Content-Security-Policy.
    pub register_source: String,
}

impl Head {
    /// The address of the manifest for a page in `lang`.
    pub fn manifest_url(&self, lang: &str) -> String {
        if self.localized && valid_lang(lang) {
            format!("/{lang}{MANIFEST_URL}")
        } else {
            MANIFEST_URL.to_string()
        }
    }
}

pub struct Pwa {
    /// The manifest (with `:lang` where each language writes its code).
    manifest: Map<String, Json>,
    pub localized: bool,
    /// The language of the manifest served at [`MANIFEST_URL`].
    pub lang: String,
    /// The service worker's script.
    pub worker: String,
    pub head: Arc<Head>,
}

/// A language code (`fr`, `pt-BR`), safe in an address and in JSON.
pub fn valid_lang(lang: &str) -> bool {
    !lang.is_empty() && lang.len() <= 12 && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn texts(v: &Value, k: &str) -> Vec<String> {
    match field(v, k) {
        Some(Value::List(l)) => l.iter().map(|x| x.display()).collect(),
        Some(Value::Text(t)) => vec![t.to_string()],
        _ => Vec::new(),
    }
}

/// The records of a list among the options.
fn records(v: &Value, k: &str) -> Vec<Value> {
    match field(v, k) {
        Some(Value::List(l)) => l.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

/// An icon: its address, its sizes, its type, its purpose.
type Icon = (String, String, String, String);

/// The icons `{src sizes type purpose}` of the application, or of a shortcut.
fn icons_of(v: &Value) -> Vec<Icon> {
    let mut icons = Vec::new();
    for icon in records(v, "icons") {
        let Some(src) = opt_text(&icon, "src") else { continue };
        let kind = opt_text(&icon, "type").unwrap_or_else(|| crate::http::content_type(&src).to_string());
        let sizes = opt_text(&icon, "sizes").unwrap_or_else(|| "any".into());
        let purpose = field(&icon, "purpose").and_then(name_of).unwrap_or_else(|| "any".into());
        icons.push((src, sizes, kind, purpose));
    }
    icons
}

fn icons_json(icons: &[Icon]) -> Json {
    icons.iter().map(|(src, sizes, kind, purpose)| json!({"src": src, "sizes": sizes, "type": kind, "purpose": purpose})).collect()
}

/// `shortcuts: [{name url short_name description icons}]`.
fn shortcuts(options: &Value) -> Vec<Json> {
    let mut out = Vec::new();
    for shortcut in records(options, "shortcuts") {
        let mut m = Map::new();
        for key in ["name", "short_name", "description", "url"] {
            if let Some(v) = opt_text(&shortcut, key) {
                m.insert(key.into(), json!(v));
            }
        }
        let icons = icons_of(&shortcut);
        if !icons.is_empty() {
            m.insert("icons".into(), icons_json(&icons));
        }
        out.push(Json::Object(m));
    }
    out
}

/// `screenshots: [{src sizes type form_factor label}]`.
fn screenshots(options: &Value) -> Vec<Json> {
    let mut out = Vec::new();
    for shot in records(options, "screenshots") {
        let Some(src) = opt_text(&shot, "src") else { continue };
        let mut m = Map::new();
        m.insert("type".into(), json!(opt_text(&shot, "type").unwrap_or_else(|| crate::http::content_type(&src).to_string())));
        m.insert("src".into(), json!(src));
        for key in ["sizes", "form_factor", "label"] {
            if let Some(v) = opt_text(&shot, key) {
                m.insert(key.into(), json!(v));
            }
        }
        out.push(Json::Object(m));
    }
    out
}

/// The start page as a path of the site (`./` and `.` are the root).
fn start_page(start: &str) -> String {
    match start {
        "" | "." | "./" => "/".to_string(),
        s if s.starts_with('/') => s.to_string(),
        s => format!("/{}", s.trim_start_matches("./")),
    }
}

/// `My App!` gives `my-app`: the name of the worker's caches.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "app".to_string()
    } else {
        out.to_string()
    }
}

/// A short hash of `parts` (FNV-1a, 10 hexadecimal digits): the version of
/// the worker's caches, new when one of the parts changes.
fn version<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for part in parts {
        for byte in part {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
        // A separator: moving bytes from one part to the next changes the hash too.
        hash = (hash ^ 0xff).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")[..10].to_string()
}

/// The path and the content of every `.css` and `.js` file under `dir`, in a stable order.
fn styles_and_scripts(dir: &std::path::Path, out: &mut Vec<Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            styles_and_scripts(&path, out);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("css" | "js")) {
            if let Ok(bytes) = std::fs::read(&path) {
                out.push(path.to_string_lossy().into_owned().into_bytes());
                out.push(bytes);
            }
        }
    }
}

/// A JavaScript text that cannot close a `<script>` element.
fn js_text(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()).replace('<', "\\u003c")
}

fn js_list(list: &[String]) -> String {
    format!("[{}]", list.iter().map(|s| js_text(s)).collect::<Vec<_>>().join(","))
}

/// The script that registers the worker, once the page is loaded.
fn register_script() -> String {
    format!("if(\"serviceWorker\"in navigator)addEventListener(\"load\",()=>navigator.serviceWorker.register({}))", js_text(WORKER_URL))
}

impl Pwa {
    /// The manifest and the worker of `app`, from the options of `pwa(app options)`.
    pub fn new(app: &Value, options: &Value) -> Pwa {
        let name = opt_text(options, "name").or_else(|| field(app, "name").map(|n| n.display())).unwrap_or_else(|| "Facile".into());
        let short_name = opt_text(options, "short_name");
        let start_url = opt_text(options, "start_url").unwrap_or_else(|| "/".into());
        let theme_color = opt_text(options, "theme_color").unwrap_or_else(|| "#000000".into());
        let mut m = Map::new();
        m.insert("name".into(), json!(name));
        for key in ["short_name", "description", "id"] {
            if let Some(v) = opt_text(options, key) {
                m.insert(key.into(), json!(v));
            }
        }
        m.insert("start_url".into(), json!(start_url));
        if let Some(v) = opt_text(options, "scope") {
            m.insert("scope".into(), json!(v));
        }
        m.insert("display".into(), json!(opt_text(options, "display").unwrap_or_else(|| "standalone".into())));
        if let Some(v) = opt_text(options, "orientation") {
            m.insert("orientation".into(), json!(v));
        }
        m.insert("theme_color".into(), json!(theme_color));
        m.insert("background_color".into(), json!(opt_text(options, "background_color").unwrap_or_else(|| "#ffffff".into())));
        for key in ["lang", "dir"] {
            if let Some(v) = opt_text(options, key) {
                m.insert(key.into(), json!(v));
            }
        }
        let categories = texts(options, "categories");
        if !categories.is_empty() {
            m.insert("categories".into(), json!(categories));
        }
        // The icons: `{src sizes type purpose}`, or Facile's.
        let mut icons = icons_of(options);
        let mut apple = None;
        if icons.is_empty() {
            icons = ICONS
                .iter()
                .map(|(src, sizes, purpose)| (src.to_string(), sizes.to_string(), "image/png".to_string(), purpose.to_string()))
                .collect();
            apple = Some(APPLE_ICON.to_string());
        }
        // On the home screen of an iPhone: the PNG of its size (180x180) when there is one, else
        // the largest that is not cut to a mask.
        let apple = apple.or_else(|| {
            icons
                .iter()
                .filter(|(_, _, kind, purpose)| purpose == "any" && kind == "image/png")
                .max_by_key(|(_, sizes, _, _)| (sizes == "180x180", sizes.split('x').next().and_then(|w| w.parse::<u32>().ok())))
                .map(|(src, _, _, _)| src.clone())
        });
        m.insert("icons".into(), icons_json(&icons));
        // The pages a long press on the icon opens, and the pictures of the installation's window.
        let shortcuts = shortcuts(options);
        if !shortcuts.is_empty() {
            m.insert("shortcuts".into(), Json::Array(shortcuts));
        }
        let screenshots = screenshots(options);
        if !screenshots.is_empty() {
            m.insert("screenshots".into(), Json::Array(screenshots));
        }
        let manifest = Json::Object(m.clone()).to_string();
        let localized = start_url.contains(LANG);

        // What is saved when the application is installed.
        let start = (!localized).then(|| start_page(&start_url));
        let offline = opt_text(options, "offline").or_else(|| start.clone());
        let mut precache: Vec<String> = Vec::new();
        let mut keep = |url: String| {
            if !precache.contains(&url) {
                precache.push(url);
            }
        };
        if let Some(s) = &start {
            keep(s.clone());
        }
        if let Some(o) = &offline {
            keep(o.clone());
        }
        keep("/_facile/facile.css".into());
        keep(crate::assets::theme_url().to_string());
        // The islands: the browser's runtime and the components' sources.
        let mut components: Vec<String> = std::fs::read_dir(crate::runtime::resolve("client"))
            .map(|d| d.flatten().filter_map(|e| e.file_name().to_str().filter(|n| n.ends_with(".ry")).map(String::from)).collect())
            .unwrap_or_default();
        components.sort();
        if !components.is_empty() {
            keep("/_facile/facile.js".into());
            keep("/_facile/facile.wasm".into());
            for c in &components {
                keep(format!("/_facile/client/{c}"));
            }
            // The 3D module, when a component draws a scene: an application
            // without 3D does not download it.
            let draws =
                |c: &String| std::fs::read_to_string(crate::runtime::resolve("client").join(c)).is_ok_and(|src| src.contains("scene3d("));
            if components.iter().any(draws) {
                keep(crate::assets::SCENE_URL.into());
                keep(crate::assets::scene_wasm_url().to_string());
            }
        }
        for (src, _, _, _) in &icons {
            if src.starts_with('/') {
                keep(src.clone());
            }
        }
        for url in texts(options, "precache") {
            keep(url);
        }
        // What always goes to the network: the REST APIs, the operations' routes, the admin panel.
        let mut network_only: Vec<String> = Vec::new();
        if let Some(Value::List(routes)) = field(app, "routes") {
            for r in routes.iter() {
                if field(r, "handler").and_then(|h| field(h, "resource")).is_some() {
                    let path = field(r, "path").map(|p| p.display()).unwrap_or_default();
                    let path = path.strip_suffix("/:id").unwrap_or(&path).to_string();
                    if !network_only.contains(&path) {
                        network_only.push(path);
                    }
                }
            }
        }
        if let Some(ops) = field(app, "ops") {
            network_only.extend(opt_text(ops, "health"));
            network_only.extend(field(ops, "metrics").and_then(|m| opt_text(m, "path")));
        }
        // The admin panel shows the rows of the tables: no copy of its pages is kept.
        network_only.extend(field(app, "admin").and_then(|a| opt_text(a, "path")));
        for prefix in texts(options, "network_only") {
            if !network_only.contains(&prefix) {
                network_only.push(prefix);
            }
        }
        // The pages of the accounts (login, account, reset link...) show who is
        // logged in, or work once: no copy of them either. By their exact
        // paths: `/account` is not `/accounting`, a page of the application.
        let account_pages = crate::host::auth::paths(app);
        // The version: new when Facile, the manifest, what is saved, what is
        // never saved (the copies kept before are dropped with the old
        // cache) or a stylesheet or script of the served folders changes.
        let mut parts: Vec<Vec<u8>> = vec![
            env!("CARGO_PKG_VERSION").into(),
            manifest.clone().into_bytes(),
            js_list(&precache).into_bytes(),
            js_list(&network_only).into_bytes(),
            js_list(&account_pages).into_bytes(),
        ];
        if let Some(Value::List(folders)) = field(app, "assets") {
            for a in folders.iter() {
                let folder = field(a, "folder").map(|f| f.display()).unwrap_or_default();
                styles_and_scripts(&crate::runtime::resolve(&folder), &mut parts);
            }
        }
        let cache = slug(&name);
        let worker = WORKER
            .replace("__CACHE__", &js_text(&format!("{cache}-{}", version(parts.iter().map(Vec::as_slice)))))
            .replace("__PREFIX__", &js_text(&format!("{cache}-")))
            .replace("__PRECACHE__", &js_list(&precache))
            .replace("__NETWORK_ONLY__", &js_list(&network_only))
            .replace("__ACCOUNT_PAGES__", &js_list(&account_pages))
            .replace("__OFFLINE__", &offline.as_deref().map(js_text).unwrap_or_else(|| "null".into()));

        let mut tags = String::from(
            "<meta name=\"mobile-web-app-capable\" content=\"yes\">\n<meta name=\"apple-mobile-web-app-capable\" content=\"yes\">\n<meta name=\"apple-mobile-web-app-title\" content=\"",
        );
        tags.push_str(&escaped(short_name.as_deref().unwrap_or(&name)));
        tags.push_str("\">\n");
        if let Some(icon) = apple {
            tags.push_str(&format!("<link rel=\"apple-touch-icon\" href=\"{}\">\n", escaped(&icon)));
        }
        let script = register_script();
        let head = Head {
            theme_color,
            localized,
            tags,
            register_source: crate::csp::hash_source(&script),
            register: format!("<script>{script}</script>\n"),
        };
        let lang = opt_text(options, "lang").unwrap_or_else(crate::runtime::default_lang);
        Pwa { manifest: m, localized, lang, worker, head: Arc::new(head) }
    }

    /// The manifest of the pages in `lang`, as JSON.
    pub fn manifest_for(&self, lang: &str) -> String {
        let mut m = self.manifest.clone();
        if self.localized {
            for key in ["start_url", "scope", "id"] {
                if let Some(Json::String(text)) = m.get_mut(key) {
                    *text = text.replace(LANG, lang);
                }
            }
            for shortcut in m.get_mut("shortcuts").and_then(Json::as_array_mut).into_iter().flatten() {
                if let Some(Json::String(text)) = shortcut.get_mut("url") {
                    *text = text.replace(LANG, lang);
                }
            }
        }
        Json::Object(m).to_string()
    }
}

const WORKER: &str = r#"// The service worker of an application made with Facile.
const CACHE = __CACHE__;
const PREFIX = __PREFIX__;
const PRECACHE = __PRECACHE__;
const NETWORK_ONLY = __NETWORK_ONLY__;
const ACCOUNT_PAGES = __ACCOUNT_PAGES__;
const OFFLINE = __OFFLINE__;

self.addEventListener("install", (event) => {
  // "reload": from the server, never an old copy of the browser's own cache.
  event.waitUntil(
    caches.open(CACHE)
      .then((cache) => cache.addAll(PRECACHE.map((url) => new Request(url, { cache: "reload" }))))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(
        keys.filter((key) => key.startsWith(PREFIX) && key !== CACHE).map((key) => caches.delete(key)),
      ))
      .then(() => self.clients.claim()),
  );
});

function keep(request, response) {
  if (response.ok && response.type === "basic") {
    const copy = response.clone();
    caches.open(CACHE).then((cache) => cache.put(request, copy));
  }
  return response;
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  if (NETWORK_ONLY.some((prefix) => url.pathname.startsWith(prefix))) return;
  // The pages of the accounts: the page itself and what is under it, not a page whose name starts alike.
  if (ACCOUNT_PAGES.some((page) => url.pathname === page || url.pathname.startsWith(page + "/"))) return;

  // Pages: the network first, the saved copy when it is down.
  if (request.mode === "navigate") {
    event.respondWith(
      fetch(request)
        .then((response) => keep(request, response))
        .catch(() => caches.match(request)
          .then((cached) => cached || (OFFLINE ? caches.match(OFFLINE) : undefined))
          .then((response) => response || Response.error())),
    );
    return;
  }

  // Other files: the saved copy at once, refreshed behind.
  event.respondWith(
    caches.match(request).then((cached) => {
      const network = fetch(request).then((response) => keep(request, response));
      if (cached) {
        event.waitUntil(network.catch(() => {}));
        return cached;
      }
      return network;
    }),
  );
});
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_start_pages_and_versions() {
        assert_eq!(slug("My App!"), "my-app");
        assert_eq!(slug("📦"), "app");
        assert_eq!(start_page("./"), "/");
        assert_eq!(start_page("/en/"), "/en/");
        assert_eq!(start_page("./app"), "/app");
        let v = version([b"a".as_slice(), b"b".as_slice()]);
        assert_eq!(v.len(), 10);
        assert_eq!(v, version([b"a".as_slice(), b"b".as_slice()]));
        assert_ne!(v, version([b"ab".as_slice()]));
        assert_ne!(v, version([b"b".as_slice(), b"a".as_slice()]));
        assert!(valid_lang("pt-BR") && !valid_lang("../x") && !valid_lang(""));
    }

    #[test]
    fn texts_cannot_close_the_script() {
        assert_eq!(js_text("/x</script>.js"), "\"/x\\u003c/script>.js\"");
        assert_eq!(js_list(&["/".into(), "/a\"b".into()]), r#"["/","/a\"b"]"#);
        assert_eq!(
            register_script(),
            r#"if("serviceWorker"in navigator)addEventListener("load",()=>navigator.serviceWorker.register("/sw.js"))"#
        );
    }
}
