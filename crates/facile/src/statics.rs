//! Files served as they are: `assets(app "/static" "public")`, and the
//! files of Facile itself under `/_facile/`.
//!
//! In production, each file is read once, with its gzip version and its
//! ETag; during development it is read again at each request (edit, reload).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};

use crate::http::{compressible, content_type, gzip};

pub struct Asset {
    pub body: Rc<[u8]>,
    pub gz: Option<Rc<[u8]>>,
    pub etag: String,
    pub content_type: &'static str,
    pub cache_control: &'static str,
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
        Asset { body: Rc::from(bytes), gz, etag, content_type: ct, cache_control, policy, head: std::cell::OnceCell::new() }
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
                        if let Ok(bytes) = std::fs::read(&p) {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            self.files.insert(url, Rc::new(Asset::new(&name, bytes, cache_for(&name, false))));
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
                if let Ok(bytes) = std::fs::read(&file) {
                    return Some(Rc::new(Asset::new(rest, bytes, cache_for(rest, true))));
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
