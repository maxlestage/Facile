//! Passwords, hashed with Argon2id: the algorithm OWASP and RFC 9106
//! recommend, with OWASP's parameters (19 MiB of memory, 2 passes).
//!
//! A hash is a text that says how it was made
//! (`$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>`), with a salt of its own.

use std::sync::OnceLock;

use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, PasswordHasher as _, PasswordVerifier as _, Version};

use super::{b64url, random};

/// The longest password accepted, in bytes: refused beyond, never cut.
pub const MAX_PASSWORD_BYTES: usize = 1024;

const SALT_BYTES: usize = 16;

/// Hashes and checks passwords.
#[derive(Clone)]
pub struct PasswordHasher {
    params: Params,
}

/// The hash of a random password, for the addresses without an account:
/// one for the real parameters, one for those of tests, made once for the
/// whole server.
static DUMMY: [OnceLock<String>; 2] = [OnceLock::new(), OnceLock::new()];

impl std::fmt::Debug for PasswordHasher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordHasher").field("m", &self.params.m_cost()).field("t", &self.params.t_cost()).finish()
    }
}

impl Default for PasswordHasher {
    fn default() -> Self {
        PasswordHasher::new()
    }
}

impl PasswordHasher {
    /// Argon2id with OWASP's parameters: `m = 19456 KiB, t = 2, p = 1`.
    pub fn new() -> PasswordHasher {
        PasswordHasher { params: Params::new(19 * 1024, 2, 1, None).expect("valid Argon2 parameters") }
    }

    /// Parameters that cost nothing (`m = 8 KiB, t = 1`), for tests only:
    /// such hashes are guessed quickly.
    pub fn insecure_fast_for_tests() -> PasswordHasher {
        PasswordHasher { params: Params::new(8, 1, 1, None).expect("valid Argon2 parameters") }
    }

    /// Whether this is the hasher of tests.
    pub fn is_fast(&self) -> bool {
        self.params.m_cost() < 7 * 1024
    }

    fn argon2(&self) -> Argon2<'static> {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, self.params.clone())
    }

    /// The hash of a password, with a new random salt. `None` for a
    /// password that is empty or longer than [`MAX_PASSWORD_BYTES`].
    pub fn hash(&self, password: &str) -> Option<String> {
        if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
            return None;
        }
        let mut salt = [0u8; SALT_BYTES];
        random(&mut salt);
        self.argon2().hash_password_with_salt(password.as_bytes(), &salt).ok().map(|h| h.to_string())
    }

    /// Whether `password` is the one `hash` was made from. A hash that is
    /// not one, or that asks for far more work than this hasher (a row
    /// someone changed, to slow the server down), never matches.
    pub fn verify(&self, password: &str, hash: &str) -> bool {
        if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
            return false;
        }
        let Ok(parsed) = PasswordHash::new(hash) else { return false };
        if !matches!(parsed.algorithm.as_str(), "argon2id" | "argon2i" | "argon2d") {
            return false;
        }
        let Ok(stored) = Params::try_from(&parsed) else { return false };
        // Hashes made with the real parameters are still checked by the hasher of tests.
        let memory = self.params.m_cost().max(19 * 1024);
        if stored.m_cost() > memory.saturating_mul(4) || stored.t_cost() > 8 || stored.p_cost() > 8 {
            return false;
        }
        self.argon2().verify_password(password.as_bytes(), &parsed).is_ok()
    }

    /// Does the work of a check, and answers `false`: for an address
    /// without an account, so that the time taken does not tell which
    /// addresses have one.
    pub fn verify_dummy(&self, password: &str) -> bool {
        let _ = self.verify(password, self.dummy());
        false
    }

    fn dummy(&self) -> &'static str {
        DUMMY[usize::from(self.is_fast())].get_or_init(|| {
            let mut secret = [0u8; 24];
            random(&mut secret);
            self.hash(&b64url(&secret)).unwrap_or_default()
        })
    }

    /// Makes now the hash [`verify_dummy`](Self::verify_dummy) checks
    /// against: the first address without an account then takes no longer
    /// than the next ones.
    pub fn warm(&self) {
        let _ = self.dummy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_matches_its_hash_only() {
        let h = PasswordHasher::insecure_fast_for_tests();
        let stored = h.hash("correct horse battery staple").unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=8,t=1,p=1$"), "{stored}");
        assert!(h.verify("correct horse battery staple", &stored));
        assert!(!h.verify("Tr0ub4dor&3", &stored));
        assert!(!h.verify("", &stored));
        // A salt each time: the same password, another hash.
        assert_ne!(h.hash("correct horse battery staple").unwrap(), stored);
    }

    #[test]
    fn what_is_not_a_hash_never_matches() {
        let h = PasswordHasher::insecure_fast_for_tests();
        for bad in [
            "",
            "secret",
            "$argon2id$",
            "$2b$12$abcdefghijklmnopqrstuuJ5oM1yq1sG4vRkq1Yx5dVbCkQnY0b2e",
            "$argon2id$v=19$m=8,t=1,p=1$AAAAAAAAAAA$AAAA",
        ] {
            assert!(!h.verify("secret", bad), "{bad}");
        }
        // A row changed to ask for 4 GiB of memory is refused without doing the work.
        let heavy = "$argon2id$v=19$m=4194304,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$RdescudvJCsgt3ub+b+dWRWJTmaaJObG";
        assert!(!h.verify("secret", heavy));
    }

    #[test]
    fn passwords_too_long_or_empty_are_refused() {
        let h = PasswordHasher::insecure_fast_for_tests();
        assert_eq!(h.hash(""), None);
        assert_eq!(h.hash(&"x".repeat(MAX_PASSWORD_BYTES + 1)), None);
        let longest = "x".repeat(MAX_PASSWORD_BYTES);
        let stored = h.hash(&longest).unwrap();
        assert!(h.verify(&longest, &stored));
        assert!(!h.verify(&"x".repeat(MAX_PASSWORD_BYTES + 1), &stored));
    }

    #[test]
    fn an_address_without_an_account_is_never_let_in() {
        let h = PasswordHasher::insecure_fast_for_tests();
        assert!(!h.verify_dummy("anything"));
        assert!(!h.verify_dummy(""));
    }

    #[test]
    fn the_real_parameters_are_those_of_owasp() {
        let h = PasswordHasher::new();
        assert!(!h.is_fast());
        assert!(PasswordHasher::insecure_fast_for_tests().is_fast());
        let stored = h.hash("a real password").unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{stored}");
        assert!(h.verify("a real password", &stored));
        assert!(!h.verify("another one", &stored));
        // The hasher of tests reads the real hashes too.
        assert!(PasswordHasher::insecure_fast_for_tests().verify("a real password", &stored));
    }
}
