//! The two one-time secrets of a sign-in.

use crate::OAuthError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::fmt;

/// 32 random bytes as 43 base64url characters.
fn random_token() -> Result<String, OAuthError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| OAuthError::Random(e.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Proof Key for Code Exchange (RFC 7636), always with `S256`.
pub struct Pkce {
    verifier: String,
}

impl Pkce {
    pub const METHOD: &'static str = "S256";

    pub fn new() -> Result<Self, OAuthError> {
        Ok(Self {
            verifier: random_token()?,
        })
    }

    /// `code_challenge`, for the authorisation address.
    pub fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()))
    }

    /// `code_verifier`: secret, only for the token request.
    pub fn verifier(&self) -> &str {
        &self.verifier
    }
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pkce(..)")
    }
}

/// The `state` value that ties an answer to the sign-in that asked for it.
pub struct State(String);

impl State {
    pub fn new() -> Result<Self, OAuthError> {
        Ok(Self(random_token()?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Compares every byte, so the time taken says nothing about the value.
    pub(crate) fn matches(&self, other: &str) -> bool {
        self.0.len() == other.len()
            && self
                .0
                .bytes()
                .zip(other.bytes())
                .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                == 0
    }
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("State(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_matches_the_example_in_rfc_7636() {
        let pkce = Pkce {
            verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
        };
        assert_eq!(
            pkce.challenge(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn values_are_fresh_long_enough_and_never_printed() {
        let (a, b) = (Pkce::new().unwrap(), Pkce::new().unwrap());
        assert_ne!(a.verifier(), b.verifier());
        assert_eq!(a.verifier().len(), 43, "RFC 7636 asks for 43 to 128");
        assert!(!format!("{a:?}").contains(a.verifier()));
        let s = State::new().unwrap();
        assert!(!format!("{s:?}").contains(s.as_str()));
        assert!(s.matches(s.as_str()));
        assert!(!s.matches(State::new().unwrap().as_str()));
        assert!(!s.matches(""));
    }
}
