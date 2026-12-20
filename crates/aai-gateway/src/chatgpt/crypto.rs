//! The nonce, the host id and base64url. Uses the crypto library the app's
//! TLS already brings in. PKCE and `state` come from `aai-oauth`.

use super::SignInError;
use aai_oauth::{OAuthError, Pkce, State};
use aws_lc_rs::rand;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub(super) fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(super) fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    rand::fill(&mut bytes).map_err(|_| "no secure random numbers are available".to_string())?;
    Ok(bytes)
}

/// One sign-in attempt's secrets. Deliberately not `Debug`.
pub(super) struct Attempt {
    pub state: State,
    pub nonce: String,
    pub pkce: Pkce,
}

impl Attempt {
    pub fn new() -> Result<Self, SignInError> {
        let failed = |e: OAuthError| SignInError::Listener(e.to_string());
        Ok(Self {
            state: State::new().map_err(failed)?,
            nonce: b64url(&random::<32>().map_err(SignInError::Listener)?),
            pkce: Pkce::new().map_err(failed)?,
        })
    }
}

/// Compare without stopping at the first difference.
pub(super) fn same(a: &str, b: &str) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

/// A new host id: `urn:uuid:` and a random (version 4) UUID.
pub(super) fn new_host_id() -> Result<String, String> {
    let mut b = random::<16>()?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_id_is_a_version_4_uuid_urn() {
        let id = new_host_id().unwrap();
        let uuid = id.strip_prefix("urn:uuid:").unwrap();
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.as_bytes()[14], b'4');
        assert!(b"89ab".contains(&uuid.as_bytes()[19]));
        assert_ne!(id, new_host_id().unwrap());
    }

    #[test]
    fn comparison() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "ab"));
    }
}
