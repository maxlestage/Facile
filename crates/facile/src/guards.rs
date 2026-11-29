//! What the guards of `mw` compare a request with: sets of addresses
//! (`mw.ip_filter`, `mw.maintenance`), names of hosts (`mw.host_filter`),
//! keys (`mw.api_key`) and the signatures of webhooks (`mw.signature`).
//!
//! Each is made once, when the application is loaded; a request is then
//! compared without allocating.

use std::net::IpAddr;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::http::Request;

// ----- sets of addresses ---------------------------------------------------

/// Addresses and networks (`203.0.113.7`, `10.0.0.0/8`, `2001:db8::/32`),
/// as sorted ranges of one space of 128 bits where IPv4 is `::ffff:a.b.c.d`:
/// an address is looked for by a binary search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IpSet {
    ranges: Vec<(u128, u128)>,
}

/// The networks no one reaches from outside: private, this machine, the link.
const PRIVATE: [&str; 9] =
    ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8", "169.254.0.0/16", "100.64.0.0/10", "::1/128", "fc00::/7", "fe80::/10"];

fn number(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(a) => u128::from(a.to_ipv6_mapped()),
        IpAddr::V6(a) => u128::from(a),
    }
}

/// `address` or `address/bits` as the first and last numbers of the network.
fn network(text: &str) -> Option<(u128, u128)> {
    let text = text.trim();
    let (address, bits) = match text.split_once('/') {
        Some((a, b)) => (a, Some(b.parse::<u32>().ok()?)),
        None => (text, None),
    };
    let ip: IpAddr = address.parse().ok()?;
    let (width, offset) = if ip.is_ipv4() { (32, 96) } else { (128, 0) };
    let bits = bits.unwrap_or(width);
    if bits > width {
        return None;
    }
    let bits = bits + offset;
    let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
    let first = number(ip) & mask;
    Some((first, first | !mask))
}

impl IpSet {
    /// The set of these addresses and networks; `:private` (written
    /// `private` here) stands for the private networks. The text that is
    /// neither is given back.
    pub fn parse<S: AsRef<str>>(items: &[S]) -> Result<IpSet, String> {
        let mut ranges = Vec::with_capacity(items.len());
        for item in items {
            let item = item.as_ref();
            if item == "private" {
                ranges.extend(PRIVATE.iter().filter_map(|p| network(p)));
            } else {
                ranges.push(network(item).ok_or_else(|| item.to_string())?);
            }
        }
        ranges.sort_unstable();
        // Networks that overlap or touch become one range.
        let mut merged: Vec<(u128, u128)> = Vec::with_capacity(ranges.len());
        for (first, last) in ranges {
            match merged.last_mut() {
                Some(m) if first <= m.1.saturating_add(1) => m.1 = m.1.max(last),
                _ => merged.push((first, last)),
            }
        }
        Ok(IpSet { ranges: merged })
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        // An IPv4 address that came inside IPv6 is that IPv4 address: the same number.
        let n = number(ip);
        let i = self.ranges.partition_point(|r| r.1 < n);
        self.ranges.get(i).is_some_and(|r| r.0 <= n)
    }
}

// ----- names of hosts ------------------------------------------------------

/// The names a request may be addressed to: `example.com`, and
/// `*.example.com` for every name below it (not `example.com` itself).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hosts {
    exact: Vec<String>,
    /// `.example.com` for `*.example.com`.
    below: Vec<String>,
}

/// A host as it is compared: in lowercase, without its port nor a last dot.
fn bare_host(host: &str) -> &str {
    let host = host.trim();
    let host = match host.strip_prefix('[') {
        // `[::1]:3000`: the brackets are kept, the port is not.
        Some(rest) => rest.find(']').map_or(host, |end| &host[..end + 2]),
        None => host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(name, _)| name),
    };
    host.strip_suffix('.').unwrap_or(host)
}

impl Hosts {
    /// The names given; `localhost` (written by `:localhost`) also stands
    /// for `127.0.0.1` and `[::1]`. A text that is not a name is given back.
    pub fn parse<S: AsRef<str>>(items: &[S], localhost: bool) -> Result<Hosts, String> {
        let mut hosts = Hosts::default();
        for item in items {
            let item = item.as_ref();
            let name = bare_host(item).to_ascii_lowercase();
            let plain = |n: &str| !n.is_empty() && !n.contains(['/', '*', ' ', '@']) && !n.contains("://");
            match name.strip_prefix("*.") {
                Some(rest) if plain(rest) => hosts.below.push(format!(".{rest}")),
                None if plain(&name) => hosts.exact.push(name),
                _ => return Err(item.to_string()),
            }
        }
        if localhost {
            hosts.exact.extend(["localhost", "127.0.0.1", "[::1]"].map(String::from));
        }
        Ok(hosts)
    }

    /// Whether a `Host` header (with or without a port) names one of them.
    pub fn allows(&self, host: &str) -> bool {
        let host = bare_host(host);
        self.exact.iter().any(|e| e.eq_ignore_ascii_case(host))
            || self.below.iter().any(|b| host.len() > b.len() && host.as_bytes()[host.len() - b.len()..].eq_ignore_ascii_case(b.as_bytes()))
    }
}

// ----- keys ----------------------------------------------------------------

/// Whether `given` is one of `keys`, in a time that tells neither which
/// one nor where it differs: every key is compared, whole.
pub fn one_of(keys: &[Vec<u8>], given: &[u8]) -> bool {
    keys.iter().fold(false, |found, key| found | bool::from(key.as_slice().ct_eq(given)))
}

/// The value of a field of a query (`?api_key=...`), decoded.
pub fn query_value<'a>(query: &'a str, name: &str) -> Option<std::borrow::Cow<'a, str>> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (crate::http::decode(k) == name).then(|| crate::http::decode(v))
    })
}

// ----- signatures of webhooks ----------------------------------------------

/// How a signature is written in its header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Encoding {
    Hex,
    Base64,
}

/// What is signed, and where the time of the signature is read.
#[derive(Clone, Debug, PartialEq)]
pub enum Signed {
    /// The body.
    Body,
    /// `<time>.<body>`, the time (seconds since 1970) in a header of its own.
    Timed { header: String },
    /// Slack: `v0:<time>:<body>`, the time in `X-Slack-Request-Timestamp`.
    Slack,
    /// Stripe: `<time>.<body>`, both in one header, `t=<time>,v1=<signature>`.
    Stripe,
}

/// The check of a webhook's signature: an HMAC-SHA256 of what was sent,
/// made with a secret the sender shares.
#[derive(Clone)]
pub struct Signature {
    pub secret: Vec<u8>,
    /// The header that carries the signature, in lowercase.
    pub header: String,
    /// What precedes the signature in the header (`sha256=`).
    pub prefix: String,
    pub encoding: Encoding,
    pub signed: Signed,
    /// How old (or how far ahead) a signed time may be, in seconds.
    pub tolerance: u64,
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    s.as_bytes().chunks(2).map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?)).collect()
}

/// The HMAC-SHA256 of the parts, one after the other.
pub fn hmac_sha256(secret: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).expect("HMAC takes any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// 64 hexadecimal digits.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(b"0123456789abcdef"[(b >> 4) as usize] as char);
        out.push(b"0123456789abcdef"[(b & 15) as usize] as char);
    }
    out
}

impl Signature {
    /// What a provider sends, by its name.
    pub fn of_provider(provider: &str, secret: &[u8]) -> Option<Signature> {
        let (header, prefix, encoding, signed) = match provider {
            "github" => ("x-hub-signature-256", "sha256=", Encoding::Hex, Signed::Body),
            "stripe" => ("stripe-signature", "", Encoding::Hex, Signed::Stripe),
            "slack" => ("x-slack-signature", "v0=", Encoding::Hex, Signed::Slack),
            "shopify" => ("x-shopify-hmac-sha256", "", Encoding::Base64, Signed::Body),
            _ => return None,
        };
        Some(Signature { secret: secret.to_vec(), header: header.into(), prefix: prefix.into(), encoding, signed, tolerance: 300 })
    }

    fn matches(&self, parts: &[&[u8]], given: &str) -> bool {
        let given = match self.encoding {
            Encoding::Hex => hex_decode(given.trim()),
            Encoding::Base64 => crate::natives::base64_decode(given.trim()),
        };
        // Compared whole, whatever was sent: the time taken tells nothing of the signature.
        given.is_some_and(|g| bool::from(hmac_sha256(&self.secret, parts).as_slice().ct_eq(&g)))
    }

    fn fresh(&self, time: &str, now: u64) -> bool {
        time.trim().parse::<u64>().is_ok_and(|t| now.abs_diff(t) <= self.tolerance)
    }

    /// Whether `req` carries the signature of its body (and, for the
    /// signatures that hold a time, one that is not too old).
    pub fn verify(&self, req: &Request, now: u64) -> bool {
        let Some(value) = req.header(&self.header) else { return false };
        let body = req.body.as_slice();
        match &self.signed {
            Signed::Body => value.strip_prefix(self.prefix.as_str()).is_some_and(|s| self.matches(&[body], s)),
            Signed::Timed { header } => {
                let Some(time) = req.header(header).map(str::trim) else { return false };
                self.fresh(time, now)
                    && value.strip_prefix(self.prefix.as_str()).is_some_and(|s| self.matches(&[time.as_bytes(), b".", body], s))
            }
            Signed::Slack => {
                let Some(time) = req.header("x-slack-request-timestamp").map(str::trim) else { return false };
                self.fresh(time, now)
                    && value.strip_prefix(self.prefix.as_str()).is_some_and(|s| self.matches(&[b"v0:", time.as_bytes(), b":", body], s))
            }
            Signed::Stripe => {
                let fields = || value.split(',').filter_map(|f| f.trim().split_once('='));
                let Some(time) = fields().find(|(k, _)| *k == "t").map(|(_, t)| t) else { return false };
                // Every `v1` is tried: two are sent while a secret is being replaced.
                self.fresh(time, now)
                    && fields().filter(|(k, _)| *k == "v1").fold(false, |ok, (_, s)| ok | self.matches(&[time.as_bytes(), b".", body], s))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::request;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn addresses_and_networks() {
        let set = IpSet::parse(&["203.0.113.7", "10.0.0.0/8", "2001:db8::/32", "192.168.1.77/24"]).unwrap();
        for inside in ["203.0.113.7", "10.0.0.0", "10.255.255.255", "2001:db8::1", "2001:db8:ffff::9", "192.168.1.1", "::ffff:10.1.2.3"] {
            assert!(set.contains(ip(inside)), "{inside}");
        }
        for outside in ["203.0.113.8", "203.0.113.6", "11.0.0.0", "9.255.255.255", "2001:db9::1", "192.168.2.1", "::1", "0.0.0.0"] {
            assert!(!set.contains(ip(outside)), "{outside}");
        }
        assert!(IpSet::default().is_empty() && !IpSet::default().contains(ip("10.0.0.1")));
        // Everything, in each family: `::/0` holds IPv4 too, `0.0.0.0/0` only IPv4.
        let v4 = IpSet::parse(&["0.0.0.0/0"]).unwrap();
        assert!(v4.contains(ip("8.8.8.8")) && !v4.contains(ip("2001:db8::1")));
        let all = IpSet::parse(&["::/0"]).unwrap();
        assert!(all.contains(ip("8.8.8.8")) && all.contains(ip("2001:db8::1")));
        // Networks that overlap or touch are one range.
        let merged = IpSet::parse(&["10.0.0.0/9", "10.128.0.0/9", "10.1.0.0/16"]).unwrap();
        assert_eq!(merged, IpSet::parse(&["10.0.0.0/8"]).unwrap());
        for wrong in ["", "10.0.0", "10.0.0.0/33", "2001:db8::/129", "example.com", "10.0.0.0/x", "1.2.3.4/"] {
            assert_eq!(IpSet::parse(&[wrong]), Err(wrong.to_string()), "{wrong}");
        }
    }

    #[test]
    fn private_networks() {
        let set = IpSet::parse(&["private", "198.51.100.10"]).unwrap();
        for inside in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "198.51.100.10",
        ] {
            assert!(set.contains(ip(inside)), "{inside}");
        }
        for outside in ["172.32.0.1", "8.8.8.8", "198.51.100.11", "2001:db8::1", "100.128.0.1"] {
            assert!(!set.contains(ip(outside)), "{outside}");
        }
    }

    #[test]
    fn hosts_by_name() {
        let hosts = Hosts::parse(&["Example.com", "*.example.com", "api.example.org:8443"], false).unwrap();
        for ok in ["example.com", "EXAMPLE.com:443", "example.com.", "api.example.com", "a.b.example.com:8080", "api.example.org"] {
            assert!(hosts.allows(ok), "{ok}");
        }
        for no in ["www.example.org", "example.com.evil.com", "evilexample.com", "localhost", "127.0.0.1", "", ".example.com"] {
            assert!(!hosts.allows(no), "{no}");
        }
        let local = Hosts::parse::<&str>(&[], true).unwrap();
        for ok in ["localhost", "localhost:3000", "127.0.0.1:3000", "[::1]", "[::1]:3000"] {
            assert!(local.allows(ok), "{ok}");
        }
        assert!(!local.allows("localhost.example.com"));
        for wrong in ["https://example.com", "example.com/path", "*", "a b", ""] {
            assert!(Hosts::parse(&[wrong], false).is_err(), "{wrong}");
        }
    }

    #[test]
    fn one_key_among_several() {
        let keys = vec![b"premiere-cle-0123".to_vec(), b"seconde-cle-45678".to_vec()];
        assert!(one_of(&keys, b"premiere-cle-0123") && one_of(&keys, b"seconde-cle-45678"));
        assert!(!one_of(&keys, b"premiere-cle-0124") && !one_of(&keys, b"") && !one_of(&[], b""));
        assert_eq!(query_value("a=1&api_key=k%2B1&b", "api_key").as_deref(), Some("k+1"));
        assert_eq!(query_value("a=1&b", "b").as_deref(), Some(""));
        assert_eq!(query_value("a=1", "api_key"), None);
    }

    fn signed(headers: &[(&str, &str)], body: &str) -> Request {
        request("POST", "/hook", headers, body)
    }

    #[test]
    fn the_signature_of_github() {
        // The example of GitHub's documentation.
        let s = Signature::of_provider("github", b"It's a Secret to Everybody").unwrap();
        let good = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        assert!(s.verify(&signed(&[("X-Hub-Signature-256", good)], "Hello, World!"), 0));
        assert!(!s.verify(&signed(&[("X-Hub-Signature-256", good)], "Hello, World?"), 0));
        assert!(!s.verify(&signed(&[("X-Hub-Signature-256", &good[7..])], "Hello, World!"), 0));
        assert!(!s.verify(&signed(&[("X-Hub-Signature-256", "sha256=7571")], "Hello, World!"), 0));
        assert!(!s.verify(&signed(&[("X-Hub-Signature-256", "sha256=zz")], "Hello, World!"), 0));
        assert!(!s.verify(&signed(&[], "Hello, World!"), 0));
        let other = Signature::of_provider("github", b"another secret").unwrap();
        assert!(!other.verify(&signed(&[("X-Hub-Signature-256", good)], "Hello, World!"), 0));
    }

    #[test]
    fn signatures_with_a_time() {
        let now = 1_700_000_000u64;
        let body = "{\"id\":\"evt_1\"}";
        let stripe = Signature::of_provider("stripe", b"whsec_test").unwrap();
        let sign = |time: u64| hex(&hmac_sha256(b"whsec_test", &[time.to_string().as_bytes(), b".", body.as_bytes()]));
        let header = |time: u64| format!("t={time},v1={}", sign(time));
        assert!(stripe.verify(&signed(&[("Stripe-Signature", &header(now))], body), now));
        assert!(stripe.verify(&signed(&[("Stripe-Signature", &header(now - 300))], body), now));
        assert!(stripe.verify(&signed(&[("Stripe-Signature", &header(now + 300))], body), now));
        // Too old, or from too far ahead: a request sent again later.
        assert!(!stripe.verify(&signed(&[("Stripe-Signature", &header(now - 301))], body), now));
        assert!(!stripe.verify(&signed(&[("Stripe-Signature", &header(now + 301))], body), now));
        // The time is signed: it cannot be changed.
        assert!(!stripe.verify(&signed(&[("Stripe-Signature", &format!("t={now},v1={}", sign(now - 400)))], body), now));
        // Two signatures while the secret is replaced: one good one is enough.
        let two = format!("t={now},v1={},v1={},v0=x", "0".repeat(64), sign(now));
        assert!(stripe.verify(&signed(&[("Stripe-Signature", &two)], body), now));
        assert!(!stripe.verify(&signed(&[("Stripe-Signature", &format!("v1={}", sign(now)))], body), now));

        let slack = Signature::of_provider("slack", b"8f742231b10e8888abcd99yyyzzz85a5").unwrap();
        let sig = hex(&hmac_sha256(&slack.secret, &[b"v0:", now.to_string().as_bytes(), b":", body.as_bytes()]));
        let headers = [("X-Slack-Signature", format!("v0={sig}")), ("X-Slack-Request-Timestamp", now.to_string())];
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert!(slack.verify(&signed(&headers, body), now + 10));
        assert!(!slack.verify(&signed(&headers, body), now + 600));
        assert!(!slack.verify(&signed(&headers[..1], body), now));

        // One's own: a header for the signature, another for the time.
        let own = Signature {
            secret: b"entre-nous".to_vec(),
            header: "x-signature".into(),
            prefix: String::new(),
            encoding: Encoding::Hex,
            signed: Signed::Timed { header: "x-timestamp".into() },
            tolerance: 60,
        };
        let sig = hex(&hmac_sha256(b"entre-nous", &[now.to_string().as_bytes(), b".", body.as_bytes()]));
        let time = now.to_string();
        assert!(own.verify(&signed(&[("X-Signature", &sig), ("X-Timestamp", &time)], body), now + 60));
        assert!(!own.verify(&signed(&[("X-Signature", &sig), ("X-Timestamp", &time)], body), now + 61));
        assert!(!own.verify(&signed(&[("X-Signature", &sig)], body), now));
    }

    #[test]
    fn the_signature_of_shopify_in_base64() {
        let s = Signature::of_provider("shopify", b"hush").unwrap();
        let mac = hmac_sha256(b"hush", &[b"{}"]);
        let mut b64 = String::new();
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for chunk in mac.chunks(3) {
            let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
            for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
                b64.push(if i <= chunk.len() { ALPHABET[(n >> shift) as usize & 63] as char } else { '=' });
            }
        }
        assert!(s.verify(&signed(&[("X-Shopify-Hmac-Sha256", &b64)], "{}"), 0));
        assert!(!s.verify(&signed(&[("X-Shopify-Hmac-Sha256", &b64)], "{ }"), 0));
        assert!(Signature::of_provider("inconnu", b"x").is_none());
    }

    #[test]
    fn hexadecimal() {
        assert_eq!(hex(&[0, 1, 0xab, 0xff]), "0001abff");
        assert_eq!(hex_decode("0001abFF"), Some(vec![0, 1, 0xab, 0xff]));
        assert_eq!(hex_decode("abc"), None);
        assert_eq!(hex_decode("zz"), None);
    }
}
