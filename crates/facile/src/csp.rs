//! The Content-Security-Policy of one response.
//!
//! `mw.security_headers()` writes one policy for every response, once. A
//! page that writes code itself (speculation rules, the registration of a
//! service worker) names it in the header [`ADD`], as a list of sources by
//! directive: `script-src 'sha256-...'; style-src 'sha256-...'`. The server
//! never sends that header: it sends the policy with these sources added,
//! for that response only. Nothing else inline can run.

use std::borrow::Cow;

use sha2::{Digest, Sha256};

/// The header in which a response names the sources its policy must allow.
pub const ADD: &str = "x-facile-csp";

/// The name of the policy's header.
pub const POLICY: &str = "content-security-policy";

/// `'sha256-...'`: the source that allows the inline code `content`.
pub fn hash_source(content: &str) -> String {
    let mut out = String::with_capacity(54);
    out.push_str("'sha256-");
    base64(&Sha256::digest(content.as_bytes()), &mut out);
    out.push('\'');
    out
}

fn base64(bytes: &[u8], out: &mut String) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> shift) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
}

/// `script-src a b; style-src c` as `[("script-src", "a b"), ("style-src", "c")]`.
fn directives(policy: &str) -> Vec<(String, String)> {
    policy
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| match d.split_once(char::is_whitespace) {
            Some((name, sources)) => (name.to_ascii_lowercase(), sources.trim().to_string()),
            None => (d.to_ascii_lowercase(), String::new()),
        })
        .collect()
}

/// A source that allows one piece of inline code.
fn names_inline_code(source: &str) -> bool {
    ["'sha256-", "'sha384-", "'sha512-", "'nonce-"].iter().any(|p| source.starts_with(p))
}

/// The directives that take the sources of `default-src` when they are not written.
fn falls_back_to_default(name: &str) -> bool {
    matches!(
        name,
        "script-src" | "style-src" | "img-src" | "font-src" | "connect-src" | "media-src" | "frame-src" | "worker-src" | "manifest-src"
    )
}

/// Adds `sources` to one directive. False when nothing changed.
fn add_sources(list: &mut String, sources: &str) -> bool {
    let mut changed = false;
    for source in sources.split_whitespace() {
        let known: Vec<&str> = list.split_whitespace().collect();
        if known.contains(&source) {
            continue;
        }
        // A hash next to `'unsafe-inline'` would turn it off, and the other
        // inline code of the page with it: all of it is allowed already.
        if names_inline_code(source) && known.contains(&"'unsafe-inline'") && !known.iter().any(|k| names_inline_code(k)) {
            continue;
        }
        if known == ["'none'"] {
            list.clear();
        }
        if !list.is_empty() {
            list.push(' ');
        }
        list.push_str(source);
        changed = true;
    }
    changed
}

/// `policy` with the sources of `additions` (`script-src 'sha256-...'; ...`)
/// in their directives. A directive the policy does not write starts from
/// `default-src`; a policy without it restricts nothing there, and stays as it is.
pub fn merged<'a>(policy: &'a str, additions: Option<&str>) -> Cow<'a, str> {
    let Some(additions) = additions.filter(|a| !a.trim().is_empty()) else {
        return Cow::Borrowed(policy);
    };
    let mut list = directives(policy);
    let mut changed = false;
    for (name, sources) in directives(additions) {
        if !list.iter().any(|(n, _)| *n == name) {
            let default = list.iter().find(|(n, _)| n == "default-src").map(|(_, s)| s.clone());
            match default {
                Some(d) if falls_back_to_default(&name) => list.push((name.clone(), d)),
                _ => continue,
            }
        }
        // `script-src-elem`, when written, is what the browser reads for `<script>`.
        for target in [name.clone(), format!("{name}-elem")] {
            if let Some((_, known)) = list.iter_mut().find(|(n, _)| *n == target) {
                changed |= add_sources(known, &sources);
            }
        }
    }
    if !changed {
        return Cow::Borrowed(policy);
    }
    let parts: Vec<String> = list.into_iter().map(|(n, s)| if s.is_empty() { n } else { format!("{n} {s}") }).collect();
    Cow::Owned(parts.join("; "))
}

/// `additions` with the sources of `more`, each directive written once.
pub fn joined(additions: &str, more: &str) -> String {
    let mut list = directives(additions);
    for (name, sources) in directives(more) {
        match list.iter_mut().find(|(n, _)| *n == name) {
            Some((_, known)) => {
                add_all(known, &sources);
            }
            None => list.push((name, sources)),
        }
    }
    let parts: Vec<String> = list.into_iter().filter(|(_, s)| !s.is_empty()).map(|(n, s)| format!("{n} {s}")).collect();
    parts.join("; ")
}

fn add_all(list: &mut String, sources: &str) {
    for source in sources.split_whitespace() {
        if !list.split_whitespace().any(|k| k == source) {
            if !list.is_empty() {
                list.push(' ');
            }
            list.push_str(source);
        }
    }
}

/// The code of each `<script>` written in `html` itself (those without
/// `src`, data blocks like JSON-LD left out): what a policy must allow.
pub fn inline_scripts(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    // Most heads have none: no copy to search one.
    if !html.as_bytes().windows(7).any(|w| w.eq_ignore_ascii_case(b"<script")) {
        return out;
    }
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<script") {
        let open = at + found;
        let Some(end_of_tag) = lower[open..].find('>').map(|i| open + i) else { break };
        let tag = &lower[open..end_of_tag];
        let Some(close) = lower[end_of_tag..].find("</script").map(|i| end_of_tag + i) else { break };
        let data_block =
            tag.contains("type=") && !["module", "javascript", "speculationrules", "importmap"].iter().any(|t| tag.contains(t));
        if !tag.contains("src=") && !data_block {
            out.push(&html[end_of_tag + 1..close]);
        }
        at = close + "</script".len();
    }
    out
}

/// The CSS of each `<style>` written in `html` itself: what a policy that
/// forbids inline styles must allow.
pub fn inline_styles(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    if !html.as_bytes().windows(6).any(|w| w.eq_ignore_ascii_case(b"<style")) {
        return out;
    }
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<style") {
        let open = at + found;
        let Some(end_of_tag) = lower[open..].find('>').map(|i| open + i) else { break };
        let Some(close) = lower[end_of_tag..].find("</style").map(|i| end_of_tag + i) else { break };
        out.push(&html[end_of_tag + 1..close]);
        at = close + "</style".len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIELD: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; object-src 'none'";

    #[test]
    fn hashes_as_browsers_compute_them() {
        // `echo -n "alert('Hello, world.');" | openssl dgst -sha256 -binary | base64`
        assert_eq!(hash_source("alert('Hello, world.');"), "'sha256-qznLcsROx4GACP2dm0UCKCzCG+HiZ1guq6ZZDob/Tng='");
        assert_eq!(hash_source(""), "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='");
    }

    #[test]
    fn sources_join_their_directive() {
        let p = merged(SHIELD, Some("script-src 'sha256-abc='"));
        assert_eq!(
            p,
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' 'sha256-abc='; style-src 'self' 'unsafe-inline'; object-src 'none'"
        );
        // Nothing to add: the policy as it was, without a copy.
        assert!(matches!(merged(SHIELD, None), Cow::Borrowed(_)));
        assert!(matches!(merged(SHIELD, Some(" ")), Cow::Borrowed(_)));
        assert!(matches!(merged(SHIELD, Some("script-src 'self'")), Cow::Borrowed(_)));
    }

    #[test]
    fn inline_code_already_allowed_keeps_its_policy() {
        // A hash would turn `'unsafe-inline'` off.
        assert!(matches!(merged(SHIELD, Some("style-src 'sha256-abc='")), Cow::Borrowed(_)));
        // An origin is no hash: it is added.
        assert!(merged(SHIELD, Some("style-src https://fonts.example")).contains("style-src 'self' 'unsafe-inline' https://fonts.example"));
        // With a hash already there, `'unsafe-inline'` is off: the new one is needed.
        let p = "style-src 'unsafe-inline' 'sha256-old='";
        assert_eq!(merged(p, Some("style-src 'sha256-new='")), "style-src 'unsafe-inline' 'sha256-old=' 'sha256-new='");
    }

    #[test]
    fn missing_directives_start_from_default_src() {
        assert_eq!(merged("default-src 'self'", Some("script-src 'sha256-abc='")), "default-src 'self'; script-src 'self' 'sha256-abc='");
        assert_eq!(merged("default-src 'none'", Some("script-src 'sha256-abc='")), "default-src 'none'; script-src 'sha256-abc='");
        // Nothing restricts scripts here: nothing to allow.
        assert!(matches!(merged("img-src 'self'", Some("script-src 'sha256-abc='")), Cow::Borrowed(_)));
        assert_eq!(
            merged("script-src 'self'; script-src-elem 'self'", Some("script-src 'sha256-abc='")),
            "script-src 'self' 'sha256-abc='; script-src-elem 'self' 'sha256-abc='"
        );
    }

    #[test]
    fn additions_join() {
        assert_eq!(joined("", "script-src 'sha256-a='"), "script-src 'sha256-a='");
        assert_eq!(
            joined("script-src 'sha256-a='", "script-src 'sha256-b=' 'sha256-a='; font-src https://f.example"),
            "script-src 'sha256-a=' 'sha256-b='; font-src https://f.example"
        );
    }

    #[test]
    fn inline_scripts_are_found() {
        let html = "<script src=\"/a.js\"></script><script>let a = 1</script>\n<SCRIPT type=\"module\">import '/b.js'</SCRIPT>\
<script type=\"application/ld+json\">{}</script><script type=\"speculationrules\">{\"prefetch\":[]}</script>";
        assert_eq!(inline_scripts(html), vec!["let a = 1", "import '/b.js'", "{\"prefetch\":[]}"]);
        assert!(inline_scripts("<p>no script</p><script").is_empty());
        assert_eq!(inline_styles("<style>a{}</style><link rel=\"stylesheet\"><STYLE media=\"print\">b{}</STYLE>"), vec!["a{}", "b{}"]);
        assert!(inline_styles("<p style=\"color:red\">no block</p>").is_empty());
    }
}
