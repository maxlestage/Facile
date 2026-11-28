//! Signed tokens: a value handed to a client that must come back
//! unchanged (a session, a link sent by e-mail).
//!
//! `<value in base64>.<expiry>.<signature>`: the signature is an
//! HMAC-SHA256 of the two first parts and of the purpose of the token, so a
//! token made for one use is refused for another. Signed, not encrypted:
//! the client can read the value.

use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use super::{b64url, b64url_decode, now};

/// The shortest key that signs: 32 bytes.
pub const MIN_KEY_BYTES: usize = 32;

/// The longest token that is looked at.
const MAX_TOKEN: usize = 16 * 1024;

const DOMAIN: &[u8] = b"facile.token.v1\0";

/// Signs and checks tokens for one purpose. The first key signs; every
/// key is accepted when checking (the old ones, after a rotation).
#[derive(Clone)]
pub struct Signer {
    keys: Vec<Vec<u8>>,
    purpose: String,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer").field("keys", &self.keys.len()).field("purpose", &self.purpose).finish()
    }
}

impl Signer {
    /// A signer for `purpose`, with the key that signs and the older keys
    /// still accepted. Keys are checked before ([`MIN_KEY_BYTES`]).
    pub fn new(key: &[u8], previous: &[Vec<u8>], purpose: &str) -> Signer {
        let mut keys = vec![key.to_vec()];
        keys.extend(previous.iter().cloned());
        Signer { keys, purpose: purpose.to_string() }
    }

    fn mac(&self, key: &[u8], message: &[u8]) -> [u8; 32] {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
        mac.update(DOMAIN);
        mac.update(&(self.purpose.len() as u64).to_be_bytes());
        mac.update(self.purpose.as_bytes());
        mac.update(message);
        mac.finalize().into_bytes().into()
    }

    /// Signs `value`; with `ttl`, the token is refused after that time.
    pub fn sign(&self, value: &str, ttl: Option<Duration>) -> String {
        self.sign_until(value, ttl.map(|t| now().saturating_add(t.as_secs())))
    }

    fn sign_until(&self, value: &str, expires: Option<u64>) -> String {
        let mut token = b64url(value.as_bytes());
        token.push('.');
        if let Some(at) = expires {
            token.push_str(&at.to_string());
        }
        let signature = self.mac(&self.keys[0], token.as_bytes());
        token.push('.');
        token.push_str(&b64url(&signature));
        token
    }

    /// The value of a token this signer (or one of its older keys) made
    /// for this purpose, and that has not expired.
    pub fn unsign(&self, token: &str) -> Option<String> {
        self.unsign_at(token, now())
    }

    fn unsign_at(&self, token: &str, now: u64) -> Option<String> {
        if token.len() > MAX_TOKEN {
            return None;
        }
        let (body, signature) = token.rsplit_once('.')?;
        let (payload, expires) = body.split_once('.')?;
        let signature = b64url_decode(signature).filter(|s| s.len() == 32)?;
        // Every key is tried, without stopping at the one that matches.
        let mut ok = subtle::Choice::from(0);
        for key in &self.keys {
            ok |= self.mac(key, body.as_bytes()).as_slice().ct_eq(&signature);
        }
        if !bool::from(ok) {
            return None;
        }
        if !expires.is_empty() && now > expires.parse::<u64>().ok()? {
            return None;
        }
        String::from_utf8(b64url_decode(payload)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"a key of at least thirty-two bytes, for the tests";
    const OTHER: &[u8] = b"another key, as long as the first one, to rotate";

    #[test]
    fn a_token_comes_back_unchanged() {
        let s = Signer::new(KEY, &[], "session");
        for value in ["", "42:3", "{\"cart\":[1,2]}", "é ✓ \n"] {
            let token = s.sign(value, None);
            assert_eq!(s.unsign(&token).as_deref(), Some(value));
            assert!(token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)), "{token}");
        }
    }

    #[test]
    fn a_changed_token_is_refused() {
        let s = Signer::new(KEY, &[], "session");
        let token = s.sign("42:3", None);
        let (payload, rest) = token.split_once('.').unwrap();
        // Another value under the same signature.
        let forged = format!("{}.{rest}", b64url(b"1:0"));
        assert_eq!(s.unsign(&forged), None);
        // A signature cut, lengthened, or of another token.
        assert_eq!(s.unsign(&token[..token.len() - 1]), None);
        assert_eq!(s.unsign(&format!("{token}A")), None);
        assert_eq!(s.unsign(&format!("{payload}..{}", b64url(&[0u8; 32]))), None);
        for junk in ["", ".", "..", "a.b", "a.b.c", "....", &"x".repeat(MAX_TOKEN + 1)] {
            assert_eq!(s.unsign(junk), None, "{junk}");
        }
    }

    #[test]
    fn purposes_and_keys_do_not_mix() {
        let session = Signer::new(KEY, &[], "session");
        let reset = Signer::new(KEY, &[], "password-reset");
        let token = session.sign("42:3", None);
        assert_eq!(reset.unsign(&token), None);
        assert_eq!(Signer::new(OTHER, &[], "session").unsign(&token), None);
    }

    #[test]
    fn old_keys_are_accepted_after_a_rotation() {
        let before = Signer::new(KEY, &[], "session");
        let token = before.sign("42:3", None);
        let after = Signer::new(OTHER, &[KEY.to_vec()], "session");
        assert_eq!(after.unsign(&token).as_deref(), Some("42:3"));
        // New tokens are signed with the new key: the old signer refuses them.
        assert_eq!(before.unsign(&after.sign("42:3", None)), None);
    }

    #[test]
    fn tokens_expire() {
        let s = Signer::new(KEY, &[], "password-reset");
        let token = s.sign_until("42:3", Some(1000));
        assert_eq!(s.unsign_at(&token, 999).as_deref(), Some("42:3"));
        assert_eq!(s.unsign_at(&token, 1000).as_deref(), Some("42:3"));
        assert_eq!(s.unsign_at(&token, 1001), None);
        // The expiry is signed: it cannot be pushed back.
        let later = token.replace(".1000.", ".9999.");
        assert_eq!(s.unsign_at(&later, 999), None);
        let never = token.replace(".1000.", "..");
        assert_eq!(s.unsign_at(&never, 999), None);
        assert!(s.unsign(&s.sign("x", Some(Duration::from_secs(60)))).is_some());
    }
}
