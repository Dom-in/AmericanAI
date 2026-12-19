//! Random tokens, pairing codes and digests. Only audited primitives:
//! SHA-256 (`sha2`), the OS CSPRNG (`getrandom`), constant-time compare (`subtle`).

use crate::error::{LinkError, LinkResult};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Pairing-code alphabet: no 0/O, 1/I/L, so a code read off the screen and
/// typed on a phone is not misread. 31 symbols, 8 characters: about 39.6 bits.
const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub const CODE_LEN: usize = 8;

fn random_fill(buf: &mut [u8]) -> LinkResult<()> {
    getrandom::fill(buf).map_err(|_| LinkError::Invalid("the random source failed".into()))
}

/// An opaque single-use button token: 16 random bytes, base64url, 22 chars.
pub fn random_token() -> LinkResult<String> {
    let mut buf = [0u8; 16];
    random_fill(&mut buf)?;
    Ok(data_encoding::BASE64URL_NOPAD.encode(&buf))
}

/// A random salt for sender digests.
pub fn random_salt() -> LinkResult<String> {
    let mut buf = [0u8; 16];
    random_fill(&mut buf)?;
    Ok(data_encoding::HEXLOWER.encode(&buf))
}

/// An 8-character pairing code, uniformly drawn (rejection sampling).
pub fn pairing_code() -> LinkResult<String> {
    let n = CODE_ALPHABET.len() as u8;
    // Largest multiple of n below 256: bytes at or above it are redrawn.
    let limit: u16 = 256 - 256 % u16::from(n);
    let mut out = String::with_capacity(CODE_LEN);
    while out.len() < CODE_LEN {
        let mut b = [0u8; 16];
        random_fill(&mut b)?;
        for x in b {
            if (x as u16) < limit && out.len() < CODE_LEN {
                out.push(CODE_ALPHABET[(x % n) as usize] as char);
            }
        }
    }
    Ok(out)
}

/// Normalise what the owner typed: trim, upper-case, drop spaces and dashes.
pub fn normalise_code(text: &str) -> Option<String> {
    let s: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (s.len() == CODE_LEN && s.bytes().all(|b| CODE_ALPHABET.contains(&b))).then_some(s)
}

/// Hex SHA-256 of `parts` joined with a 0x1f separator.
pub fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            h.update([0x1f]);
        }
        h.update(p.as_bytes());
    }
    data_encoding::HEXLOWER.encode(h.finalize().as_slice())
}

/// Constant-time string compare.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_use_the_alphabet_and_length() {
        for _ in 0..50 {
            let c = pairing_code().unwrap();
            assert_eq!(c.len(), CODE_LEN);
            assert!(normalise_code(&c).is_some());
        }
        assert_ne!(pairing_code().unwrap(), pairing_code().unwrap());
    }

    #[test]
    fn normalise_accepts_spacing_and_case() {
        assert_eq!(normalise_code(" abcd-efgh ").as_deref(), Some("ABCDEFGH"));
        assert_eq!(normalise_code("ABCD EFG0"), None);
        assert_eq!(normalise_code("short"), None);
    }

    #[test]
    fn tokens_fit_callback_data() {
        let t = random_token().unwrap();
        assert_eq!(t.len(), 22);
        assert_ne!(t, random_token().unwrap());
    }
}
