//! Password, PIN and recovery-code hashing with Argon2id.
//!
//! Construction: `Argon2id(v=0x13, m, t, p)(secret, salt)` with a fresh 16-byte
//! salt from the OS CSPRNG per hash and a 32-byte output, stored as a standard
//! PHC string (`$argon2id$v=19$m=..,t=..,p=..$salt$hash`). Verification
//! recomputes the hash with the *stored* parameters and compares in constant
//! time. Nothing here is home-made: the `argon2` crate does the hashing.
//!
//! Parameters ([`PasswordParams::CURRENT`]): 64 MiB, 3 passes, 1 lane. That is
//! RFC 9106's second recommended memory size and pass count (section 4,
//! "m = 64 MiB, t = 3") and more than three times the memory of OWASP's
//! minimum Argon2id setting (19 MiB, t = 2, p = 1). One lane because the
//! `argon2` crate computes lanes one after another unless its `parallel`
//! feature (rayon) is enabled; more lanes would cost the user time without
//! costing an attacker more. Unlock happens a few times a day on a desktop
//! machine, so roughly a tenth of a second is affordable.
//!
//! When the parameters are raised in a later release, hashes made with the old
//! ones still verify and are replaced after the next successful login
//! ([`Verified::needs_rehash`]).

use crate::crypto::{ct_eq, random_bytes};
use crate::error::{SecurityError, SecurityResult};
use crate::secret::Secret;
use argon2::{Algorithm, Argon2, Params, Version};
use data_encoding::BASE64_NOPAD;
use zeroize::Zeroize;

const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;

/// Upper bounds accepted when *reading* a stored hash, so a tampered row
/// cannot make verification allocate gigabytes or run for minutes.
const MAX_M_KIB: u32 = 1024 * 1024;
const MAX_T: u32 = 16;
const MAX_P: u32 = 16;

/// Longest secret accepted, in bytes. Bounds the work of one attempt.
pub const MAX_SECRET_BYTES: usize = 1024;

/// Argon2id cost parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl PasswordParams {
    /// What new hashes are made with. See the module documentation.
    pub const CURRENT: Self = Self {
        m_kib: 64 * 1024,
        t: 3,
        p: 1,
    };

    /// Deliberately weak parameters so the test suite stays fast. Test builds only.
    #[cfg(test)]
    pub(crate) const TEST: Self = Self {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    fn argon2(self) -> SecurityResult<Argon2<'static>> {
        let params = Params::new(self.m_kib, self.t, self.p, Some(HASH_LEN))
            .map_err(|e| SecurityError::Crypto(format!("argon2 parameters: {e}")))?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }
}

/// Result of a successful verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Verified {
    /// The stored hash used other parameters than the current ones.
    pub needs_rehash: bool,
}

/// Hash `secret` with a fresh salt. CPU and memory heavy: call from
/// `spawn_blocking` in async code (see [`hash_blocking`]).
pub(crate) fn hash(params: PasswordParams, secret: &str) -> SecurityResult<String> {
    let salt: [u8; SALT_LEN] = random_bytes()?;
    let mut out = [0u8; HASH_LEN];
    params
        .argon2()?
        .hash_password_into(secret.as_bytes(), &salt, &mut out)
        .map_err(|e| SecurityError::Crypto(format!("argon2: {e}")))?;
    let phc = format!(
        "$argon2id$v=19$m={},t={},p={}${}${}",
        params.m_kib,
        params.t,
        params.p,
        BASE64_NOPAD.encode(&salt),
        BASE64_NOPAD.encode(&out)
    );
    out.zeroize();
    Ok(phc)
}

struct Parsed {
    params: PasswordParams,
    salt: Vec<u8>,
    hash: Vec<u8>,
}

fn parse(phc: &str) -> Option<Parsed> {
    let mut parts = phc.split('$');
    if !parts.next()?.is_empty() || parts.next()? != "argon2id" || parts.next()? != "v=19" {
        return None;
    }
    let mut costs = parts.next()?.split(',');
    let m_kib = costs.next()?.strip_prefix("m=")?.parse().ok()?;
    let t = costs.next()?.strip_prefix("t=")?.parse().ok()?;
    let p = costs.next()?.strip_prefix("p=")?.parse().ok()?;
    if costs.next().is_some() {
        return None;
    }
    let salt = BASE64_NOPAD.decode(parts.next()?.as_bytes()).ok()?;
    let hash = BASE64_NOPAD.decode(parts.next()?.as_bytes()).ok()?;
    if parts.next().is_some() || salt.len() < 8 || hash.len() != HASH_LEN {
        return None;
    }
    if m_kib > MAX_M_KIB || t > MAX_T || p > MAX_P {
        return None;
    }
    Some(Parsed {
        params: PasswordParams { m_kib, t, p },
        salt,
        hash,
    })
}

/// Check `secret` against a stored PHC string.
///
/// `Ok(None)` means "does not match". A stored value that cannot be parsed is
/// an error, not a mismatch, so corruption is noticed.
pub(crate) fn verify(
    current: PasswordParams,
    stored: &str,
    secret: &str,
) -> SecurityResult<Option<Verified>> {
    let parsed = parse(stored)
        .ok_or_else(|| SecurityError::Crypto("stored password hash is malformed".into()))?;
    let mut out = [0u8; HASH_LEN];
    parsed
        .params
        .argon2()?
        .hash_password_into(secret.as_bytes(), &parsed.salt, &mut out)
        .map_err(|e| SecurityError::Crypto(format!("argon2: {e}")))?;
    let ok = ct_eq(&out, &parsed.hash);
    out.zeroize();
    Ok(ok.then_some(Verified {
        needs_rehash: parsed.params != current,
    }))
}

/// [`hash`] on the blocking pool.
pub(crate) async fn hash_blocking(
    params: PasswordParams,
    secret: Secret<String>,
) -> SecurityResult<String> {
    tokio::task::spawn_blocking(move || hash(params, secret.expose()))
        .await
        .map_err(|e| SecurityError::Internal(format!("hashing task: {e}")))?
}

/// [`verify`] on the blocking pool.
pub(crate) async fn verify_blocking(
    current: PasswordParams,
    stored: String,
    secret: Secret<String>,
) -> SecurityResult<Option<Verified>> {
    tokio::task::spawn_blocking(move || verify(current, &stored, secret.expose()))
        .await
        .map_err(|e| SecurityError::Internal(format!("verification task: {e}")))?
}

/// What kind of secret a user unlocks with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    Password,
    Pin,
}

impl CredentialKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Pin => "pin",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "password" => Some(Self::Password),
            "pin" => Some(Self::Pin),
            _ => None,
        }
    }
}

/// A new password or PIN supplied by a human.
#[derive(Debug, Clone)]
pub enum NewCredential {
    /// At least 8 characters.
    Password(Secret<String>),
    /// 6 to 12 digits. Weaker than a password: see the README.
    Pin(Secret<String>),
}

impl NewCredential {
    pub fn password(s: impl Into<String>) -> Self {
        Self::Password(Secret::new(s.into()))
    }

    pub fn pin(s: impl Into<String>) -> Self {
        Self::Pin(Secret::new(s.into()))
    }

    pub fn kind(&self) -> CredentialKind {
        match self {
            Self::Password(_) => CredentialKind::Password,
            Self::Pin(_) => CredentialKind::Pin,
        }
    }

    pub(crate) fn secret(&self) -> &Secret<String> {
        match self {
            Self::Password(s) | Self::Pin(s) => s,
        }
    }

    /// Minimum quality rules. Error messages never echo the secret.
    pub(crate) fn validate(&self) -> SecurityResult<()> {
        let s = self.secret().expose();
        if s.len() > MAX_SECRET_BYTES {
            return Err(SecurityError::Invalid(format!(
                "the secret is longer than {MAX_SECRET_BYTES} bytes"
            )));
        }
        match self {
            Self::Password(_) => {
                if s.chars().count() < 8 {
                    return Err(SecurityError::Invalid(
                        "a password needs at least 8 characters".into(),
                    ));
                }
                let first = s.chars().next();
                if s.chars().all(|c| Some(c) == first) {
                    return Err(SecurityError::Invalid(
                        "a password cannot be one repeated character".into(),
                    ));
                }
            }
            Self::Pin(_) => {
                if !(6..=12).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(SecurityError::Invalid("a PIN is 6 to 12 digits".into()));
                }
                let b = s.as_bytes();
                let same = b.iter().all(|x| *x == b[0]);
                let up = b.windows(2).all(|w| w[1] == w[0].wrapping_add(1));
                let down = b.windows(2).all(|w| w[0] == w[1].wrapping_add(1));
                if same || up || down {
                    return Err(SecurityError::Invalid(
                        "a PIN cannot be one repeated digit or a straight run".into(),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A recovery code: 128 bits from the OS CSPRNG, shown to the user exactly
/// once, stored only as an Argon2id hash.
pub(crate) fn new_recovery_code() -> SecurityResult<Secret<String>> {
    let mut raw: [u8; 16] = random_bytes()?;
    // 16 bytes -> 26 base32 characters, grouped for reading: XXXXX-XXXXX-...
    let mut encoded = data_encoding::BASE32_NOPAD.encode(&raw);
    raw.zeroize();
    let grouped = encoded
        .as_bytes()
        .chunks(5)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-");
    encoded.zeroize();
    Ok(Secret::new(grouped))
}

/// Strip grouping and case so the code can be typed loosely.
pub(crate) fn normalize_recovery_code(input: &str) -> Secret<String> {
    Secret::new(
        input
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    )
}

#[cfg(test)]
mod tests;
