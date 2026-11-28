//! The codes of authenticator apps: time-based one-time passwords
//! (TOTP, RFC 6238), as Google Authenticator, Authy, 1Password, Bitwarden
//! and FreeOTP compute them: HMAC-SHA1, 6 digits, a new code every 30
//! seconds, the code before and the code after accepted (clocks drift).

use hmac::{Hmac, KeyInit, Mac};
use subtle::ConstantTimeEq;

use super::{now, random};

/// The shortest secret: 128 bits (RFC 4226).
const MIN_SECRET_BYTES: usize = 16;
const DIGITS: usize = 6;
const PERIOD: u64 = 30;
const SKEW: u64 = 1;

/// A secret shared with an authenticator app.
#[derive(Clone)]
pub struct Totp {
    secret: Vec<u8>,
}

impl std::fmt::Debug for Totp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Totp(<redacted>)")
    }
}

impl Totp {
    /// A new secret of 160 random bits.
    pub fn generate() -> Totp {
        let mut secret = vec![0u8; 20];
        random(&mut secret);
        Totp { secret }
    }

    /// A secret written in base32, as it is kept and as users type it:
    /// case, spaces, `-` and `=` do not count.
    pub fn from_base32(text: &str) -> Option<Totp> {
        let secret = base32_decode(text)?;
        (secret.len() >= MIN_SECRET_BYTES).then_some(Totp { secret })
    }

    /// The secret in base32, without padding.
    pub fn secret_base32(&self) -> String {
        base32_encode(&self.secret)
    }

    fn code_of_step(&self, step: u64) -> String {
        let mut mac = <Hmac<sha1::Sha1> as KeyInit>::new_from_slice(&self.secret).expect("HMAC takes any key length");
        mac.update(&step.to_be_bytes());
        let digest = mac.finalize().into_bytes();
        // RFC 4226: four bytes taken where the last one says.
        let at = usize::from(digest[digest.len() - 1] & 0x0f);
        let number = u32::from_be_bytes([digest[at] & 0x7f, digest[at + 1], digest[at + 2], digest[at + 3]]);
        format!("{:0DIGITS$}", number % 10u32.pow(DIGITS as u32))
    }

    /// The code at a time, in seconds since 1970.
    pub fn code_at(&self, seconds: u64) -> String {
        self.code_of_step(seconds / PERIOD)
    }

    /// The code now.
    pub fn current_code(&self) -> String {
        self.code_at(now())
    }

    /// Whether `code` is right now (spaces in it do not count).
    pub fn verify(&self, code: &str) -> bool {
        self.verify_at(code, now())
    }

    pub fn verify_at(&self, code: &str, seconds: u64) -> bool {
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if code.len() != DIGITS || !code.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let step = seconds / PERIOD;
        // Every code that would do is computed and compared: no early exit.
        let mut ok = subtle::Choice::from(0);
        for s in step.saturating_sub(SKEW)..=step.saturating_add(SKEW) {
            ok |= self.code_of_step(s).as_bytes().ct_eq(code.as_bytes());
        }
        ok.into()
    }

    /// The `otpauth://` address authenticator apps read (often as a QR code).
    pub fn provisioning_uri(&self, issuer: &str, account: &str) -> String {
        let issuer = uri_encode(issuer);
        format!("otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}", uri_encode(account), self.secret_base32())
    }
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((buffer >> bits) & 31) as usize] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(B32[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if matches!(c, b' ' | b'-' | b'=') {
            continue;
        }
        let v = B32.iter().position(|&x| x == c.to_ascii_uppercase())? as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
        buffer &= (1 << bits) - 1;
    }
    Some(out)
}

fn uri_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The secret of RFC 6238's test vectors (SHA-1): "12345678901234567890".
    fn rfc() -> Totp {
        Totp { secret: b"12345678901234567890".to_vec() }
    }

    #[test]
    fn the_codes_of_rfc_6238() {
        // The RFC gives 8 digits; the 6 last ones are the code of 6 digits.
        for (seconds, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(rfc().code_at(seconds), code, "at {seconds}");
        }
    }

    #[test]
    fn a_code_is_right_for_its_time_and_its_neighbours() {
        let t = rfc();
        let at = 1_111_111_111;
        let code = t.code_at(at);
        assert!(t.verify_at(&code, at));
        assert!(t.verify_at("050 471", at), "spaces do not count");
        // The step before and the step after are accepted, not further.
        assert!(t.verify_at(&code, at + 30));
        assert!(t.verify_at(&code, at - 30));
        assert!(!t.verify_at(&code, at + 60));
        assert!(!t.verify_at(&code, at - 60));
        for wrong in ["", "050470", "50471", "0504711", "abcdef", "05047a", "０５０４７１"] {
            assert!(!t.verify_at(wrong, at), "{wrong}");
        }
        assert!(t.verify(&t.current_code()));
    }

    #[test]
    fn secrets_in_base32() {
        assert_eq!(rfc().secret_base32(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        let read = Totp::from_base32("gezd gnbv-gy3t qojq gezd gnbv gy3t qojq").unwrap();
        assert_eq!(read.secret, rfc().secret);
        assert!(Totp::from_base32("GEZDGNBV").is_none(), "too short");
        assert!(Totp::from_base32("not base32 at all!").is_none());
        let new = Totp::generate();
        assert_eq!(new.secret_base32().len(), 32);
        assert_eq!(Totp::from_base32(&new.secret_base32()).unwrap().secret, new.secret);
        assert_ne!(Totp::generate().secret, new.secret);
        for bytes in [&b"f"[..], b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(base32_decode(&base32_encode(bytes)).unwrap(), bytes);
        }
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn the_address_for_authenticator_apps() {
        assert_eq!(
            rfc().provisioning_uri("My app", "ada@example.com"),
            "otpauth://totp/My%20app:ada%40example.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=My%20app"
        );
        assert_eq!(format!("{:?}", rfc()), "Totp(<redacted>)");
    }
}
