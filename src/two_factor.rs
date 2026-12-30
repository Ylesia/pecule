//! Second factor of the login: a code of six digits that an application of the phone changes every
//! 30 seconds (TOTP, RFC 6238), or one of the recovery codes kept on paper.

use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use qrcodegen::{QrCode, QrCodeEcc};
use rand::seq::IndexedRandom;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::SecretKey;

const PERIOD: i64 = 30;
const DIGITS: usize = 6;
/// Periods accepted before and after the present one: the clock of a phone is never exact.
const TOLERANCE: i64 = 1;
pub const RECOVERY_CODES: usize = 10;
/// No I, L, O, U, 0 nor 1: easy to read again on paper. 16 characters give 78 bits.
const RECOVERY_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
const RECOVERY_LENGTH: usize = 16;
/// Longest code read: digits, or a recovery code with its dashes and a few spaces.
pub const MAX_CODE_CHARS: usize = 40;

/// The secret shared with the phone. No `Debug`, so it cannot reach a log.
///
/// It is made of the secret key of the server and of a random value of the database: a copy of the
/// database alone gives no code.
pub struct TotpSecret([u8; 20]);

impl TotpSecret {
    pub fn new(secret_key: &SecretKey, user_id: i64, salt: &[u8]) -> Self {
        let user = user_id.to_be_bytes();
        let long = secret_key.derive("two-factor", &[&user, salt]);
        let mut secret = [0; 20];
        secret.copy_from_slice(&long[..20]);
        Self(secret)
    }

    /// To type by hand when the picture cannot be read.
    pub fn to_base32(&self) -> String {
        base32(&self.0)
    }

    /// Address that the applications read, in the picture or in a link.
    pub fn address(&self, username: &str) -> String {
        let name: String = username
            .bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                    char::from(byte).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect();
        format!(
            "otpauth://totp/Pecule:{name}?secret={}&issuer=Pecule",
            self.to_base32()
        )
    }

    /// Six digits of a period of 30 seconds, counted from 1970.
    pub fn code(&self, step: i64) -> String {
        // The applications all know SHA-1, and only it for some. Its weakness does not touch HMAC.
        let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(&self.0) else {
            unreachable!("HMAC accepts keys of any length")
        };
        mac.update(&step.to_be_bytes());
        let hash: [u8; 20] = mac.finalize().into_bytes().into();
        // RFC 4226: the last four bits say where to read 31 bits.
        let start = usize::from(hash[19] & 0x0f);
        let number = hash[start..start + 4]
            .iter()
            .fold(0_u32, |number, byte| number << 8 | u32::from(*byte));
        let number = (number & 0x7fff_ffff) % 10_u32.pow(DIGITS as u32);
        format!("{number:0DIGITS$}")
    }

    /// Period of the code typed. None when it is wrong. The caller refuses a period already used.
    pub fn matching_step(&self, typed: &str, now: Timestamp) -> Option<i64> {
        let present = now.as_second() / PERIOD;
        let mut found = None;
        // Every period is looked at: the time taken says nothing.
        for step in present - TOLERANCE..=present + TOLERANCE {
            if bool::from(self.code(step).as_bytes().ct_eq(typed.as_bytes())) {
                found = Some(step);
            }
        }
        found
    }
}

/// What was typed, without the spaces and dashes that people add.
pub fn clean(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .take(MAX_CODE_CHARS)
        .collect::<String>()
        .to_ascii_uppercase()
}

/// True for six digits: anything else may be a recovery code.
pub fn looks_like_totp(cleaned: &str) -> bool {
    cleaned.len() == DIGITS && cleaned.bytes().all(|byte| byte.is_ascii_digit())
}

/// New codes such as "ABCD-EFGH-JKMN-PQRS". Shown once: the database keeps their hashes.
pub fn new_recovery_codes() -> Vec<String> {
    let mut rng = rand::rng();
    let mut code = || {
        let letters: Vec<char> = (0..RECOVERY_LENGTH)
            .filter_map(|_| RECOVERY_ALPHABET.choose(&mut rng))
            .map(|byte| char::from(*byte))
            .collect();
        let groups: Vec<String> = letters
            .chunks(4)
            .map(|four| four.iter().collect())
            .collect();
        groups.join("-")
    };
    (0..RECOVERY_CODES).map(|_| code()).collect()
}

/// A plain hash is enough: nobody can try every random code of this length.
pub fn recovery_hash(code: &str) -> Vec<u8> {
    Sha256::digest(clean(code).as_bytes()).to_vec()
}

/// A picture for the camera of the phone: its side in squares, margin included, and the outline of
/// the dark ones for an SVG.
pub struct Qr {
    pub side: i32,
    pub path: String,
}

pub fn qr(text: &str) -> anyhow::Result<Qr> {
    /// Asked by the standard around the picture.
    const MARGIN: i32 = 4;
    let code = QrCode::encode_text(text, QrCodeEcc::Medium)?;
    let mut path = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            path.push_str(&format!("M{} {}h1v1h-1z", x + MARGIN, y + MARGIN));
        }
    }
    Ok(Qr {
        side: code.size() + 2 * MARGIN,
        path,
    })
}

fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut text = String::new();
    // 20 bytes make 32 characters exactly: no padding.
    for five in bytes.chunks(5) {
        let number = five
            .iter()
            .fold(0_u64, |number, byte| number << 8 | u64::from(*byte));
        for place in (0..8).rev() {
            let index = (number >> (place * 5) & 31) as usize;
            text.push(char::from(ALPHABET[index]));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Key of the examples of RFC 6238.
    const RFC: TotpSecret = TotpSecret(*b"12345678901234567890");

    #[test]
    fn the_codes_are_those_of_the_standard() {
        // Appendix B of RFC 6238, without the first two of its eight digits.
        for (second, expected) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(RFC.code(second / PERIOD), expected, "{second}");
        }
        assert_eq!(RFC.to_base32(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
    }

    #[test]
    fn a_code_works_30_seconds_early_or_late_but_no_more() {
        let at = |second| Timestamp::from_second(second).unwrap();
        // 1,111,111,109 is in the period 37,037,036.
        let step = Some(37_037_036);
        for second in [1_111_111_109, 1_111_111_109 - 30, 1_111_111_109 + 30] {
            assert_eq!(RFC.matching_step("081804", at(second)), step, "{second}");
        }
        for second in [1_111_111_109 - 60, 1_111_111_109 + 60] {
            assert_eq!(RFC.matching_step("081804", at(second)), None, "{second}");
        }
        for wrong in ["", "081805", "81804", "0818040"] {
            assert_eq!(RFC.matching_step(wrong, at(1_111_111_109)), None);
        }
    }

    #[test]
    fn recovery_codes_are_long_different_and_forgiving_to_type() {
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODES);
        let hashes: std::collections::BTreeSet<_> =
            codes.iter().map(|code| recovery_hash(code)).collect();
        assert_eq!(hashes.len(), RECOVERY_CODES);
        assert_eq!(codes[0].len(), 19);
        let typed = format!(" {} ", codes[0].to_lowercase().replace('-', " "));
        assert_eq!(recovery_hash(&typed), recovery_hash(&codes[0]));
    }

    #[test]
    fn the_address_of_the_picture_escapes_the_name() {
        let address = RFC.address("a+b@home&secret=X");
        assert!(address.starts_with("otpauth://totp/Pecule:a%2Bb%40home%26secret%3DX?secret=GEZD"));
        assert!(qr(&address).unwrap().side > 40);
    }
}
