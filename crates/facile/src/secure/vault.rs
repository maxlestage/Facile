//! Encryption for what is kept in the database and must not be read
//! there: XChaCha20-Poly1305, with a new random nonce of 192 bits for each
//! value.
//!
//! What is encrypted is bound to a purpose and to a context (the row it
//! belongs to): moved to another row, it does not open. Each value says
//! which key sealed it (a fingerprint of 4 bytes, never the key), so the
//! older keys still open what they sealed after a rotation.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::{b64url, b64url_decode, random};

const VERSION: u8 = 1;
const ID_BYTES: usize = 4;
const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;
const HEADER_BYTES: usize = 1 + ID_BYTES;
const MAX_TOKEN: usize = 16 * 1024;

#[derive(Clone)]
struct Key {
    id: [u8; ID_BYTES],
    cipher: XChaCha20Poly1305,
}

fn key_of(raw: &[u8; 32]) -> Key {
    let digest = Sha256::new().chain_update(b"facile.vault.key\0").chain_update(raw).finalize();
    let mut id = [0u8; ID_BYTES];
    id.copy_from_slice(&digest[..ID_BYTES]);
    Key { id, cipher: XChaCha20Poly1305::new(raw.into()) }
}

/// A key of 32 bytes for one use, derived from the application's key with
/// HMAC-SHA256: each use has its own, and none of them is the key that signs.
pub fn derive_key(secret: &[u8], usage: &str) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(b"facile/key/v1/");
    mac.update(usage.as_bytes());
    mac.finalize().into_bytes().into()
}

/// Encrypts and decrypts values for one purpose. The first key encrypts;
/// every key decrypts.
#[derive(Clone)]
pub struct Vault {
    keys: Vec<Key>,
    purpose: String,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault").field("keys", &self.keys.len()).field("purpose", &self.purpose).finish()
    }
}

impl Vault {
    pub fn new(key: &[u8; 32], previous: &[[u8; 32]], purpose: &str) -> Vault {
        let mut keys = vec![key_of(key)];
        keys.extend(previous.iter().map(key_of));
        Vault { keys, purpose: purpose.to_string() }
    }

    /// What the cipher authenticates besides the value: the header, the purpose, the context.
    fn bound(&self, header: &[u8], context: &str) -> Vec<u8> {
        let mut aad = Vec::with_capacity(48 + self.purpose.len() + context.len());
        aad.extend_from_slice(b"facile.vault.v1\0");
        aad.extend_from_slice(header);
        aad.extend_from_slice(&(self.purpose.len() as u64).to_be_bytes());
        aad.extend_from_slice(self.purpose.as_bytes());
        aad.extend_from_slice(&(context.len() as u64).to_be_bytes());
        aad.extend_from_slice(context.as_bytes());
        aad
    }

    /// `plain`, encrypted for `context` (`"user:42"`): a text safe in a column.
    pub fn seal(&self, context: &str, plain: &[u8]) -> String {
        let key = &self.keys[0];
        let mut header = [0u8; HEADER_BYTES];
        header[0] = VERSION;
        header[1..].copy_from_slice(&key.id);
        let mut nonce = [0u8; NONCE_BYTES];
        random(&mut nonce);
        let aad = self.bound(&header, context);
        let sealed = key
            .cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: &aad })
            .expect("XChaCha20-Poly1305 encrypts anything below 256 GiB");
        let mut out = Vec::with_capacity(HEADER_BYTES + NONCE_BYTES + sealed.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        b64url(&out)
    }

    /// What [`seal`](Self::seal) encrypted for the same context; `None`
    /// for anything else, changed, or sealed with an unknown key.
    pub fn open(&self, context: &str, sealed: &str) -> Option<Vec<u8>> {
        if sealed.len() > MAX_TOKEN {
            return None;
        }
        let raw = b64url_decode(sealed)?;
        if raw.len() < HEADER_BYTES + NONCE_BYTES + TAG_BYTES || raw[0] != VERSION {
            return None;
        }
        let (header, rest) = raw.split_at(HEADER_BYTES);
        let (nonce, message) = rest.split_at(NONCE_BYTES);
        let nonce = XNonce::try_from(nonce).ok()?;
        let aad = self.bound(header, context);
        self.keys
            .iter()
            .filter(|k| k.id[..] == header[1..])
            .find_map(|k| k.cipher.decrypt(&nonce, Payload { msg: message, aad: &aad }).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K1: [u8; 32] = [1u8; 32];
    const K2: [u8; 32] = [2u8; 32];

    #[test]
    fn what_is_sealed_opens_in_its_context_only() {
        let v = Vault::new(&K1, &[], "two-factor-secret");
        let sealed = v.seal("user:42", b"JBSWY3DPEHPK3PXP");
        assert!(!sealed.contains("JBSWY3DP"));
        assert!(sealed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_eq!(v.open("user:42", &sealed).as_deref(), Some(&b"JBSWY3DPEHPK3PXP"[..]));
        // Copied to another row, or read for another purpose, or with another key.
        assert_eq!(v.open("user:43", &sealed), None);
        assert_eq!(Vault::new(&K1, &[], "something else").open("user:42", &sealed), None);
        assert_eq!(Vault::new(&K2, &[], "two-factor-secret").open("user:42", &sealed), None);
        // A new nonce each time: the same value, another text.
        assert_ne!(v.seal("user:42", b"JBSWY3DPEHPK3PXP"), sealed);
    }

    #[test]
    fn a_changed_value_does_not_open() {
        let v = Vault::new(&K1, &[], "p");
        let sealed = v.seal("c", b"secret");
        let mut raw = b64url_decode(&sealed).unwrap();
        for i in [0, 2, HEADER_BYTES + 3, raw.len() - 1] {
            raw[i] ^= 1;
            assert_eq!(v.open("c", &b64url(&raw)), None, "byte {i}");
            raw[i] ^= 1;
        }
        assert_eq!(v.open("c", &b64url(&raw)).as_deref(), Some(&b"secret"[..]));
        for junk in ["", "AAAA", "not base64 !", &"A".repeat(MAX_TOKEN + 4)] {
            assert_eq!(v.open("c", junk), None);
        }
    }

    #[test]
    fn old_keys_still_open_after_a_rotation() {
        let before = Vault::new(&K1, &[], "p");
        let sealed = before.seal("c", b"secret");
        let after = Vault::new(&K2, &[K1], "p");
        assert_eq!(after.open("c", &sealed).as_deref(), Some(&b"secret"[..]));
        assert_eq!(before.open("c", &after.seal("c", b"secret")), None);
    }

    #[test]
    fn derived_keys_are_independent() {
        let secret = b"a secret that is long enough for the tests ......";
        assert_ne!(derive_key(secret, "a"), derive_key(secret, "b"));
        assert_ne!(derive_key(secret, "a"), derive_key(b"another secret, also long enough", "a"));
        assert_eq!(derive_key(secret, "a"), derive_key(secret, "a"));
    }
}
