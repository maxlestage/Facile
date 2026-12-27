//! The file of `memory://file`, encrypted: `MEMORY_ENCRYPTION_KEY`.
//!
//! The primitives are those Nuage DB encrypts its log with: AES-256-GCM,
//! under keys derived with HKDF-SHA256, and Argon2id for a passphrase.
//!
//! | What | How |
//! |---|---|
//! | the secret | 64 hexadecimal digits or the Base64 of 32 bytes (a key), anything else of 12 characters or more (a passphrase) |
//! | the root key of a file | HKDF-SHA256(key, salt), or Argon2id(passphrase, salt) (64 MiB, 3 passes); the salt is random, in the first line of the file |
//! | each time the file is written whole | a new random number, and a key of its own for the lines that follow, derived from the root key and that number |
//! | each line (a change) | AES-256-GCM; its nonce is its number in the file, which it is also bound to: a line moved, changed or left out in the middle does not open |
//!
//! The first line of the file says how it is encrypted and holds a value
//! that tells a wrong key from the right one (never the key): a wrong key is
//! said when the server starts, before anything is read or written.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;

use crate::secure::random;

/// The variable that holds the secret.
pub const VARIABLE: &str = "MEMORY_ENCRYPTION_KEY";

const SALT: usize = 16;
/// The shortest passphrase accepted.
const PASSPHRASE_MIN: usize = 12;

fn tr(en: &str, fr: &str) -> String {
    facile_core::util::tr(en, fr)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn hkdf(salt: &[u8], key: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    // Infallible for an output of 32 bytes.
    Hkdf::<Sha256>::new(Some(salt), key).expand(info, &mut out).expect("HKDF output length");
    out
}

/// The secret of the variable: a key, or a passphrase.
#[derive(Clone)]
pub enum Secret {
    Key([u8; 32]),
    Passphrase(String),
}

impl Secret {
    /// What `MEMORY_ENCRYPTION_KEY` holds; `None` when it is not set.
    pub fn from_env() -> Result<Option<Secret>, String> {
        match std::env::var(VARIABLE).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(text) => Secret::parse(&text).map(Some),
            None => Ok(None),
        }
    }

    /// 64 hexadecimal digits or the Base64 of 32 bytes is a key; anything else, a passphrase.
    pub fn parse(text: &str) -> Result<Secret, String> {
        let as_key = |bytes: Vec<u8>| <[u8; 32]>::try_from(bytes).ok().map(Secret::Key);
        if text.len() == 64 {
            if let Some(key) = unhex(text).and_then(as_key) {
                return Ok(key);
            }
        }
        if let Some(key) = super::model::base64_bytes(text).filter(|b| b.len() == 32).and_then(as_key) {
            return Ok(key);
        }
        if text.chars().count() < PASSPHRASE_MIN {
            return Err(tr(
                &format!("{VARIABLE} is too short for a passphrase: use at least {PASSPHRASE_MIN} characters, or a key (`openssl rand -hex 32`)"),
                &format!("{VARIABLE} est trop court pour une phrase secrète : au moins {PASSPHRASE_MIN} caractères, ou une clé (`openssl rand -hex 32`)"),
            ));
        }
        Ok(Secret::Passphrase(text.to_string()))
    }

    fn kind(&self) -> &'static str {
        match self {
            Secret::Key(_) => "hkdf-sha256",
            Secret::Passphrase(_) => "argon2id",
        }
    }

    /// The root key of a file, from its salt.
    fn root(&self, salt: &[u8]) -> Result<[u8; 32], String> {
        match self {
            Secret::Key(key) => Ok(hkdf(salt, key, b"facile/memory/v1/root")),
            Secret::Passphrase(p) => {
                let mut root = [0u8; 32];
                let said = |e: argon2::Error| format!("Argon2id: {e}");
                let params = argon2::Params::new(65_536, 3, 1, Some(32)).map_err(said)?;
                argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
                    .hash_password_into(p.as_bytes(), salt, &mut root)
                    .map_err(said)?;
                Ok(root)
            }
        }
    }
}

/// What opens and seals the lines of one file.
#[derive(Clone)]
pub struct Sealed {
    secret: Secret,
    salt: [u8; SALT],
    root: [u8; 32],
}

/// What the first line of an encrypted file says after `facile-memory 1`.
const MARK: &str = "aes-256-gcm";

impl Sealed {
    /// For a file that is not encrypted yet (or does not exist): a new salt.
    pub fn new(secret: Secret) -> Result<Sealed, String> {
        let mut salt = [0u8; SALT];
        random(&mut salt);
        let root = secret.root(&salt)?;
        Ok(Sealed { secret, salt, root })
    }

    fn check(&self) -> String {
        hex(&hkdf(&[], &self.root, b"facile/memory/v1/check")[..8])
    }

    /// The rest of the first line of a file written whole now, and what seals its lines.
    pub fn start(&self) -> (String, Lines) {
        let mut segment = [0u8; 16];
        random(&mut segment);
        let head = format!("{MARK} {} {} {} {}", self.secret.kind(), hex(&self.salt), self.check(), hex(&segment));
        (head, self.lines(&segment))
    }

    fn lines(&self, segment: &[u8]) -> Lines {
        let key = hkdf(segment, &self.root, b"facile/memory/v1/lines");
        Lines { cipher: Aes256Gcm::new(&key.into()), next: 0 }
    }

    /// Reads the rest of the first line of an encrypted file (`None` when it
    /// is not one this version writes), with the secret of the variable:
    /// what opens its lines.
    pub fn open(head: &str, secret: Secret, shown: &str) -> Result<Option<(Sealed, Lines)>, String> {
        let parts: Vec<&str> = head.split(' ').collect();
        let [MARK, kind, salt, check, segment] = parts.as_slice() else { return Ok(None) };
        let (Some(salt), Some(segment)) = (unhex(salt).and_then(|s| <[u8; SALT]>::try_from(s).ok()), unhex(segment)) else {
            return Ok(None);
        };
        let wrong = || {
            tr(
                &format!("{shown} is encrypted with another key than the one of {VARIABLE}: nothing was read, nothing was written"),
                &format!("{shown} est chiffré avec une autre clé que celle de {VARIABLE} : rien n'a été lu, rien n'a été écrit"),
            )
        };
        // A key for a file sealed with a passphrase, or the other way round, is not its key.
        if *kind != secret.kind() {
            return Err(wrong());
        }
        let root = secret.root(&salt)?;
        let sealed = Sealed { secret, salt, root };
        if sealed.check() != *check {
            return Err(wrong());
        }
        let lines = sealed.lines(&segment);
        Ok(Some((sealed, lines)))
    }
}

/// The lines of a file since it was written whole: each sealed under its number.
pub struct Lines {
    cipher: Aes256Gcm,
    next: u64,
}

impl Lines {
    fn nonce(n: u64) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[4..].copy_from_slice(&n.to_be_bytes());
        nonce
    }

    /// A change, as the line of the file that holds it (without its end).
    pub fn seal(&mut self, plain: &str) -> String {
        let n = self.next;
        self.next += 1;
        let nonce = Lines::nonce(n);
        let sealed = self
            .cipher
            .encrypt(&Nonce::from(nonce), Payload { msg: plain.as_bytes(), aad: &n.to_be_bytes() })
            .expect("AES-256-GCM encrypts a line");
        super::model::base64(&sealed)
    }

    /// The change a line holds, when it is the next line of the file and nothing touched it.
    pub fn open(&mut self, line: &str) -> Option<String> {
        let n = self.next;
        let sealed = super::model::base64_bytes(line)?;
        let plain = self.cipher.decrypt(&Nonce::from(Lines::nonce(n)), Payload { msg: &sealed, aad: &n.to_be_bytes() }).ok()?;
        self.next += 1;
        String::from_utf8(plain).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets() {
        assert!(matches!(Secret::parse(&"ab".repeat(32)), Ok(Secret::Key(k)) if k == [0xab; 32]));
        assert!(matches!(Secret::parse("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="), Ok(Secret::Key(k)) if k == [0; 32]));
        assert!(matches!(Secret::parse("correct horse battery staple"), Ok(Secret::Passphrase(_))));
        assert!(Secret::parse("short").is_err_and(|e| e.contains("openssl rand -hex 32")));
    }

    #[test]
    fn lines_open_in_their_place_only() {
        let sealed = Sealed::new(Secret::Key([7; 32])).unwrap();
        let (head, mut lines) = sealed.start();
        let (a, b) = (lines.seal("{\"put\":1}"), lines.seal("{\"put\":2}"));
        assert!(!a.contains("\"put\"") && a != b);
        // Read again with the key: each line in its place.
        let (_, mut again) = Sealed::open(&head, Secret::Key([7; 32]), "f").unwrap().unwrap();
        assert_eq!(again.open(&a).as_deref(), Some("{\"put\":1}"));
        assert_eq!(again.open(&b).as_deref(), Some("{\"put\":2}"));
        // Out of its place, or changed: not opened.
        let (_, mut moved) = Sealed::open(&head, Secret::Key([7; 32]), "f").unwrap().unwrap();
        assert_eq!(moved.open(&b), None);
        let mut changed = a.clone().into_bytes();
        changed[10] = if changed[10] == b'A' { b'B' } else { b'A' };
        assert_eq!(moved.open(&String::from_utf8(changed).unwrap()), None);
        // Another key, or a passphrase for a file sealed with a key: said, before any line.
        assert!(Sealed::open(&head, Secret::Key([8; 32]), "f").is_err_and(|e| e.contains("another key")));
        assert!(Sealed::open(&head, Secret::Passphrase("a passphrase of mine".into()), "f").is_err());
        assert!(Sealed::open("something else", Secret::Key([7; 32]), "f").unwrap().is_none());
    }
}
