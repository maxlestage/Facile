//! Files served as they are: `assets(app "/static" "public")`, and the
//! files of Facile itself under `/_facile/`.
//!
//! In production, each file is read once, with its gzip version and its
//! ETag; during development it is read again at each request (edit, reload).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};

use crate::http::{compressible, content_type, gzip, Coding, FileBody, Request};

/// A file larger than this is not read into memory: it is read from the
/// disk in pieces, as each client takes it...
pub const LARGE: u64 = 1 << 20;
/// ...but a text (a script, a style sheet, WebAssembly) up to this size,
/// which is kept compressed and sent compressed to who accepts it.
pub const LARGE_TEXT: u64 = 8 << 20;

/// Whether a file of this length and this type is read into memory.
pub fn in_memory(len: u64, content_type: &str) -> bool {
    len <= LARGE || (len <= LARGE_TEXT && compressible(content_type))
}

pub struct Asset {
    pub body: Rc<[u8]>,
    pub gz: Option<Rc<[u8]>>,
    /// Its Brotli: the `.br` file beside it, or made the first time a
    /// client accepts it, when `brotli` says so.
    pub br: std::cell::OnceCell<Option<Rc<[u8]>>>,
    pub brotli: bool,
    /// For a large file: the `.br` and `.gz` files beside it, sent from the disk too.
    pub file_br: Option<Rc<FileBody>>,
    pub file_gz: Option<Rc<FileBody>>,
    pub etag: String,
    pub content_type: &'static str,
    pub cache_control: &'static str,
    /// A large file, left on the disk (`body` is then empty).
    pub file: Option<Rc<FileBody>>,
    /// When the file last changed, in seconds since 1970, and as HTTP writes it.
    pub modified: Option<u64>,
    pub last_modified: Option<Box<str>>,
    /// What the Content-Security-Policy must allow for this file: the hash
    /// of each script an HTML file writes itself (`script-src 'sha256-...'`),
    /// computed once for this version of the file.
    pub policy: Option<Box<str>>,
    /// The head of its response with that policy, written at its first request.
    pub head: std::cell::OnceCell<Box<[u8]>>,
}

impl Asset {
    pub fn new(path: &str, bytes: Vec<u8>, cache_control: &'static str) -> Asset {
        let ct = content_type(path);
        let digest = Sha256::digest(&bytes);
        let etag = format!("\"{}\"", digest.iter().take(10).map(|b| format!("{b:02x}")).collect::<String>());
        let gz = (compressible(ct) && bytes.len() > 1024).then(|| gzip(&bytes)).filter(|g| g.len() < bytes.len()).map(Rc::from);
        let policy = if ct.starts_with("text/html") { inline_policy(&bytes) } else { None };
        let brotli = compressible(ct) && bytes.len() > 1024;
        Asset {
            body: Rc::from(bytes),
            gz,
            br: std::cell::OnceCell::new(),
            brotli,
            file_br: None,
            file_gz: None,
            etag,
            content_type: ct,
            cache_control,
            file: None,
            modified: None,
            last_modified: None,
            policy,
            head: std::cell::OnceCell::new(),
        }
    }

    /// The file at `path` (served under `name`): read when it is small, left
    /// on the disk when it is large (see [`in_memory`]). `None` when it is not a file.
    pub fn read(path: &Path, name: &str, cache_control: &'static str) -> Option<Asset> {
        let info = FileBody::of(path)?;
        let large = !in_memory(info.len, content_type(name));
        let mut asset = if large {
            Asset {
                body: Rc::from(Vec::new()),
                gz: None,
                br: std::cell::OnceCell::new(),
                brotli: false,
                file_br: None,
                file_gz: None,
                etag: info.etag(),
                content_type: content_type(name),
                cache_control,
                file: None,
                modified: None,
                last_modified: None,
                policy: None,
                head: std::cell::OnceCell::new(),
            }
        } else {
            Asset::new(name, std::fs::read(path).ok()?, cache_control)
        };
        asset.modified = info.modified;
        asset.last_modified = info.modified.map(|m| crate::http::http_date(m).into_boxed_str());
        // Compressed beforehand (`app.js.br`, `app.js.gz`): sent in place of the file to who accepts them.
        let beside = |ext: &str| {
            let mut name = path.file_name()?.to_os_string();
            name.push(format!(".{ext}"));
            FileBody::of(&path.with_file_name(name))
        };
        let (br, gz) = (beside("br"), beside("gz"));
        if large {
            asset.file = Some(Rc::new(info));
            asset.file_br = br.map(Rc::new);
            asset.file_gz = gz.map(Rc::new);
        } else {
            if let Some(bytes) = br.and_then(|f| std::fs::read(&f.path).ok()) {
                let _ = asset.br.set(Some(Rc::from(bytes)));
            }
            if let Some(bytes) = gz.and_then(|f| std::fs::read(&f.path).ok()) {
                asset.gz = Some(Rc::from(bytes));
            }
        }
        Some(asset)
    }

    /// Its Brotli, when it has one or may make it.
    pub fn br(&self) -> Option<&Rc<[u8]>> {
        self.br
            .get_or_init(|| {
                // What is compressed once and kept is compressed well; a very large text, a little faster.
                let quality = if self.body.len() <= 1 << 20 { 9 } else { 5 };
                self.brotli.then(|| Rc::from(crate::http::brotli(&self.body, quality))).filter(|b: &Rc<[u8]>| b.len() < self.body.len())
            })
            .as_ref()
    }

    fn may_br(&self) -> bool {
        self.br.get().map_or(self.brotli, Option::is_some)
    }

    /// What a client is sent of a file in memory: its Brotli, its gzip, or itself (`None`).
    pub fn encoded(&self, req: &Request) -> Option<(Coding, Rc<[u8]>)> {
        match req.coding(self.may_br(), self.gz.is_some()) {
            Coding::Br => match self.br() {
                Some(b) => Some((Coding::Br, b.clone())),
                None => self.gz.clone().filter(|_| req.coding(false, true) == Coding::Gzip).map(|g| (Coding::Gzip, g)),
            },
            Coding::Gzip => self.gz.clone().map(|g| (Coding::Gzip, g)),
            Coding::Identity => None,
        }
    }

    /// What a client is sent of a large file: its `.br` or `.gz` beside it, or itself (`None`).
    pub fn sidecar(&self, req: &Request) -> Option<(Coding, Rc<FileBody>)> {
        self.file.as_ref()?;
        match req.coding(self.file_br.is_some(), self.file_gz.is_some()) {
            Coding::Br => self.file_br.clone().map(|f| (Coding::Br, f)),
            Coding::Gzip => self.file_gz.clone().map(|f| (Coding::Gzip, f)),
            Coding::Identity => None,
        }
    }

    /// The length of its content.
    pub fn len(&self) -> u64 {
        self.file.as_ref().map_or(self.body.len() as u64, |f| f.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `script-src 'sha256-...' ...` for the scripts an HTML file writes itself.
fn inline_policy(html: &[u8]) -> Option<Box<str>> {
    let html = std::str::from_utf8(html).ok()?;
    let mut sources = String::new();
    for script in crate::csp::inline_scripts(html) {
        let source = crate::csp::hash_source(script);
        if !sources.contains(&source) {
            sources.push(' ');
            sources.push_str(&source);
        }
    }
    (!sources.is_empty()).then(|| format!("script-src{sources}").into_boxed_str())
}

/// Whether a file or a folder is hidden: its name starts with a dot
/// (`.env`, `.git`, `.htpasswd`). Such names are never served.
fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// The one folder with a dot that a site serves: what certificate tools,
/// `security.txt` and application links are looked for in.
const WELL_KNOWN: &str = ".well-known";

/// A folder served under a prefix.
struct Mount {
    prefix: String,
    folder: PathBuf,
}

#[derive(Default)]
pub struct Statics {
    mounts: Vec<Mount>,
    files: HashMap<String, Rc<Asset>>,
    dev: bool,
}

/// `app.4f3a9c1e.js`: a name that changes with the content can be kept for a year.
fn fingerprinted(name: &str) -> bool {
    name.split('.').any(|part| part.len() >= 8 && part.chars().all(|c| c.is_ascii_hexdigit()))
}

fn cache_for(name: &str, dev: bool) -> &'static str {
    if dev {
        "no-cache"
    } else if fingerprinted(name) {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600"
    }
}

impl Statics {
    pub fn new(dev: bool) -> Statics {
        Statics { dev, ..Statics::default() }
    }

    pub fn mount(&mut self, prefix: &str, folder: PathBuf) {
        let prefix = prefix.trim_end_matches('/').to_string();
        if !self.dev {
            let mut stack = vec![folder.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let p = e.path();
                    // Hidden files and folders are not read: nothing serves them.
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    if hidden(&name) && !(name == WELL_KNOWN && dir == folder) {
                        continue;
                    }
                    if p.is_dir() {
                        stack.push(p);
                    } else if let Ok(rel) = p.strip_prefix(&folder) {
                        let url = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        if let Some(asset) = Asset::read(&p, &name, cache_for(&name, false)) {
                            self.files.insert(url, Rc::new(asset));
                        }
                    }
                }
            }
        }
        self.mounts.push(Mount { prefix, folder });
    }

    pub fn is_empty(&self) -> bool {
        self.mounts.is_empty()
    }

    /// The file for this path, if it is one of the served files.
    pub fn find(&self, path: &str) -> Option<Rc<Asset>> {
        if !self.dev && !path.ends_with('/') {
            return self.files.get(path).cloned();
        }
        let path = if path.ends_with('/') { format!("{path}index.html") } else { path.to_string() };
        if !self.dev {
            return self.files.get(&path).cloned();
        }
        for m in &self.mounts {
            let Some(rest) = path.strip_prefix(&m.prefix) else { continue };
            let Some(rest) = rest.strip_prefix('/') else { continue };
            if let Some(file) = safe_join(&m.folder, rest) {
                if let Some(mut asset) = Asset::read(&file, rest, cache_for(rest, true)) {
                    // Read again at each request: only the Brotli written beside it.
                    asset.brotli = false;
                    return Some(Rc::new(asset));
                }
            }
        }
        None
    }
}

/// `folder/rest`, unless `rest` tries to leave the folder or names a
/// hidden file. `rest` is a part of a URL, decoded here.
pub fn safe_join(folder: &Path, rest: &str) -> Option<PathBuf> {
    inside(folder, &crate::http::percent_decode(rest))
}

/// The file `rest` of `folder`: `None` when it does not exist, when `rest`
/// tries to leave the folder (`..`, an absolute path, a drive), or when one
/// of its names is hidden (it starts with a dot: `.env`, `.git/config`) —
/// but `.well-known/`, right in the folder, which sites are meant to serve.
pub fn inside(folder: &Path, rest: &str) -> Option<PathBuf> {
    let mut p = folder.to_path_buf();
    let mut depth = 0;
    for part in rest.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            part if part.contains('\0') || part.contains(':') => return None,
            part if hidden(part) && !(part == WELL_KNOWN && depth == 0) => return None,
            part => {
                p.push(part);
                depth += 1;
            }
        }
    }
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(fingerprinted("app.4f3a9c1e.js"));
        assert!(!fingerprinted("site.css"));
        assert!(safe_join(Path::new("."), "../etc/passwd").is_none());
        assert!(safe_join(Path::new("."), "%2e%2e/x").is_none());
    }

    #[test]
    fn hidden_files_are_not_served() {
        let dir = std::env::temp_dir().join(format!("facile-statics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, content) in [
            ("a.txt", "a"),
            (".env", "SECRET=1"),
            (".git/config", "[core]"),
            ("docs/.htpasswd", "ada:x"),
            ("docs/page.html", "<p>ok</p>"),
            (".well-known/security.txt", "Contact: mailto:a@example.com"),
            (".well-known/.secret", "x"),
            ("docs/.well-known/x.txt", "x"),
        ] {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }
        let served = ["a.txt", "docs/page.html", ".well-known/security.txt"];
        let refused = [
            ".env",
            ".git/config",
            "docs/.htpasswd",
            ".well-known/.secret",
            "docs/.well-known/x.txt",
            "%2eenv",
            "docs/%2ehtpasswd",
            "./.env",
            "docs//.htpasswd",
        ];
        // While developing: each file is looked for when asked.
        for path in served {
            assert!(safe_join(&dir, path).is_some(), "{path}");
        }
        for path in refused {
            assert!(safe_join(&dir, path).is_none(), "{path}");
        }
        for (dev, name) in [(true, "dev"), (false, "production")] {
            let mut statics = Statics::new(dev);
            statics.mount("/static", dir.clone());
            for path in served {
                assert!(statics.find(&format!("/static/{path}")).is_some(), "{name}: {path}");
            }
            for path in refused {
                assert!(statics.find(&format!("/static/{path}")).is_none(), "{name}: {path}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_file_stays_on_the_disk() {
        let dir = std::env::temp_dir().join(format!("facile-statics-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("small.txt"), "a".repeat(2000)).unwrap();
        std::fs::File::create(dir.join("video.mp4")).unwrap().set_len(LARGE + 1).unwrap();
        std::fs::write(dir.join("bundle.js"), "let a = 1;\n".repeat(200_000)).unwrap();
        for dev in [true, false] {
            let mut statics = Statics::new(dev);
            statics.mount("/static", dir.clone());
            let small = statics.find("/static/small.txt").unwrap();
            assert!(small.file.is_none() && small.body.len() == 2000 && small.gz.is_some());
            assert!(small.last_modified.as_deref().and_then(crate::http::parse_http_date) == small.modified && small.modified.is_some());
            let video = statics.find("/static/video.mp4").unwrap();
            // Nothing of it was read: what it is, and where.
            assert!(video.body.is_empty() && video.gz.is_none());
            assert_eq!(video.file.as_ref().map(|f| f.len), Some(LARGE + 1));
            assert_eq!((video.len(), video.content_type), (LARGE + 1, "video/mp4"));
            assert_eq!(video.etag, video.file.as_ref().unwrap().etag());
            // A large text stays in memory, compressed.
            let bundle = statics.find("/static/bundle.js").unwrap();
            assert!(bundle.file.is_none() && bundle.gz.is_some() && bundle.body.len() == 2_200_000);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn brotli_is_made_once_in_production_and_chosen_by_quality() {
        let dir = std::env::temp_dir().join(format!("facile-statics-br-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let css = "body { margin: 0 auto; color: rebeccapurple }\n".repeat(200);
        std::fs::write(dir.join("site.css"), &css).unwrap();
        let ask = |accept: &str| crate::testing::request("GET", "/static/site.css", &[("accept-encoding", accept)], "");
        let mut production = Statics::new(false);
        production.mount("/static", dir.clone());
        let asset = production.find("/static/site.css").unwrap();
        // Nothing is made before a client asks for it.
        assert!(asset.br.get().is_none());
        let (coding, br) = asset.encoded(&ask("gzip, br")).unwrap();
        assert_eq!(coding, Coding::Br);
        assert_eq!(crate::http::decode_body("br", &br, 1 << 20).unwrap(), css.as_bytes());
        assert!(br.len() < asset.gz.as_ref().unwrap().len());
        // Made once: the same bytes again.
        assert!(Rc::ptr_eq(&asset.encoded(&ask("br")).unwrap().1, &br));
        assert_eq!(asset.encoded(&ask("br;q=0.1, gzip")).unwrap().0, Coding::Gzip);
        assert!(asset.encoded(&ask("identity")).is_none());
        // While developing, the file is read again at each request: only gzip is made.
        let mut dev = Statics::new(true);
        dev.mount("/static", dir.clone());
        assert_eq!(dev.find("/static/site.css").unwrap().encoded(&ask("br, gzip")).unwrap().0, Coding::Gzip);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_html_file_names_its_own_scripts() {
        let page = Asset::new(
            "page.html",
            b"<script>let a = 1</script><script src=\"/a.js\"></script><script>let a = 1</script>".to_vec(),
            "no-cache",
        );
        assert_eq!(page.policy.as_deref(), Some(format!("script-src {}", crate::csp::hash_source("let a = 1")).as_str()));
        assert!(Asset::new("plain.html", b"<p>no script</p>".to_vec(), "no-cache").policy.is_none());
        assert!(Asset::new("data.html", b"<script type=\"application/ld+json\">{}</script>".to_vec(), "no-cache").policy.is_none());
        // Only HTML files: a script in a text is a text.
        assert!(Asset::new("note.txt", b"<script>let a = 1</script>".to_vec(), "no-cache").policy.is_none());
    }
}
