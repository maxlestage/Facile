//! What sessions and accounts are made of: signed tokens (HMAC-SHA256),
//! passwords (Argon2id), the codes of authenticator apps (TOTP, RFC 6238),
//! encryption for what is kept in the database (XChaCha20-Poly1305), and
//! the count of failed attempts.
//!
//! Everything that compares a secret does it in constant time; random
//! bytes come from the operating system.

pub mod password;
pub mod signing;
pub mod throttle;
pub mod totp;
pub mod vault;

use std::time::{SystemTime, UNIX_EPOCH};

/// Fills `buf` with random bytes from the operating system.
///
/// # Panics
///
/// When the system has no random source: nothing safe can be made then.
pub fn random(buf: &mut [u8]) {
    getrandom::fill(buf).expect("the operating system gives random bytes");
}

/// Now, in seconds since 1970.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64 for URLs and cookies, without padding.
pub fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(B64URL[(n >> shift) as usize & 63] as char);
            }
        }
    }
    out
}

/// What [`b64url`] wrote; `None` for anything else (padding included).
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'-' => 62,
                b'_' => 63,
                _ => return None,
            };
            n |= (v as u32) << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
        // The bits left over in a last, shorter group must be zero: one text per value.
        let used = (chunk.len() * 6 / 8) * 8;
        if chunk.len() < 4 && n << (8 + used) != 0 {
            return None;
        }
    }
    Some(out)
}

/// A new random key, as a text of 64 characters (48 random bytes).
pub fn random_key() -> String {
    let mut raw = [0u8; 48];
    random(&mut raw);
    b64url(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_for_urls() {
        for (bytes, text) in
            [(&b""[..], ""), (b"f", "Zg"), (b"fo", "Zm8"), (b"foo", "Zm9v"), (b"foob", "Zm9vYg"), (b"\xfb\xff\xfe", "-__-")]
        {
            assert_eq!(b64url(bytes), text);
            assert_eq!(b64url_decode(text).as_deref(), Some(bytes));
        }
        for bad in ["Z", "Zg==", "Zm9v!", "Zh", "Zm9", "é"] {
            assert_eq!(b64url_decode(bad), None, "{bad}");
        }
        let mut raw = [0u8; 257];
        random(&mut raw);
        assert_eq!(b64url_decode(&b64url(&raw)).unwrap(), raw);
    }

    #[test]
    fn random_keys_differ() {
        let (a, b) = (random_key(), random_key());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
}
