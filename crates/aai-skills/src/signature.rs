//! Optional publisher signatures.
//!
//! A package may carry a detached signature file, `aai-package.sig`, next to
//! its manifest. The signature covers the package id, version and canonical
//! content hash, so it binds a publisher key to exactly these bytes.
//!
//! Two separate questions are kept apart, because conflating them is how
//! "verified" badges end up meaning nothing:
//!
//! 1. *Is the signature mathematically valid for the key it names?*
//!    ([`SignatureState`]) — anyone can generate a key and sign a package, so
//!    on its own this proves only that the files were not altered after
//!    signing.
//! 2. *Does the user trust that key?* ([`PublisherVerification`]) — only a
//!    valid signature from a key the user has explicitly added to their
//!    trusted publishers is ever reported as verified.

use crate::inventory::{hex, unhex};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Name of the detached signature file at the package root. Excluded from the content hash.
pub const SIGNATURE_FILE: &str = "aai-package.sig";
/// The only signature algorithm implemented.
pub const ALGORITHM_ED25519: &str = "ed25519";
const SIGNING_DOMAIN: &str = "aai-package-signature-v1";

/// Contents of `aai-package.sig` (JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureFile {
    /// `"ed25519"`.
    pub algorithm: String,
    /// Hex-encoded public key (32 bytes for Ed25519).
    pub public_key: String,
    /// Hex-encoded signature (64 bytes for Ed25519) over [`signing_message`].
    pub signature: String,
}

/// The exact bytes a publisher signs.
pub fn signing_message(package_id: &str, version: &str, content_hash: &str) -> Vec<u8> {
    format!("{SIGNING_DOMAIN}\n{package_id}\n{version}\n{content_hash}\n").into_bytes()
}

/// Checks a signature. The application may supply its own implementation
/// (another algorithm, a hardware-backed verifier); [`Ed25519Verifier`] is the default.
pub trait SignatureVerifier: Send + Sync {
    /// Algorithm name this verifier accepts in `aai-package.sig`.
    fn algorithm(&self) -> &'static str;
    /// `Ok(())` only when `signature` is a valid signature of `message` under `public_key`.
    fn verify(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<(), String>;
}

/// Ed25519 verification using `ed25519-dalek`'s strict mode, which rejects
/// small-order keys and non-canonical signatures.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ed25519Verifier;

impl SignatureVerifier for Ed25519Verifier {
    fn algorithm(&self) -> &'static str {
        ALGORITHM_ED25519
    }

    fn verify(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<(), String> {
        let key: &[u8; 32] = public_key
            .try_into()
            .map_err(|_| "the public key must be 32 bytes".to_string())?;
        let key = VerifyingKey::from_bytes(key)
            .map_err(|e| format!("the public key is not a valid Ed25519 key: {e}"))?;
        let signature = Signature::from_slice(signature)
            .map_err(|e| format!("the signature is malformed: {e}"))?;
        key.verify_strict(message, &signature)
            .map_err(|_| "the signature does not match the package contents".to_string())
    }
}

/// Cryptographic outcome only; says nothing about whether the key is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SignatureState {
    /// No signature file.
    Unsigned,
    /// A signature file is present but wrong or unreadable.
    Invalid { reason: String },
    /// The signature matches the key named in the signature file.
    Valid,
}

/// What was found in the package, stored with the version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecord {
    #[serde(flatten)]
    pub state: SignatureState,
    pub algorithm: Option<String>,
    /// Lowercase hex public key from the signature file.
    pub public_key: Option<String>,
    pub signature: Option<String>,
}

impl SignatureRecord {
    pub fn unsigned() -> Self {
        Self {
            state: SignatureState::Unsigned,
            algorithm: None,
            public_key: None,
            signature: None,
        }
    }
}

/// Whether the publisher of a package version is verified, as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PublisherVerification {
    /// The default. `reason` says why: unsigned, bad signature, or a valid signature from an unknown key.
    Unverified { reason: String },
    /// A valid signature from a key the user trusts. `publisher` is the name
    /// the *user* gave that key, not the name the package claims.
    Verified {
        publisher: String,
        public_key: String,
    },
}

impl PublisherVerification {
    pub fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
    }
}

/// A publisher key the user chose to trust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPublisher {
    /// Lowercase hex public key.
    pub public_key: String,
    pub name: String,
    pub added_at: chrono::DateTime<chrono::Utc>,
}

/// Evaluate the signature file of a package against its identity and content hash.
pub fn check_signature(
    verifier: &dyn SignatureVerifier,
    signature_file: Option<&[u8]>,
    package_id: &str,
    version: &str,
    content_hash: &str,
) -> SignatureRecord {
    let Some(bytes) = signature_file else {
        return SignatureRecord::unsigned();
    };
    let invalid = |reason: String, file: Option<&SignatureFile>| SignatureRecord {
        state: SignatureState::Invalid { reason },
        algorithm: file.map(|f| f.algorithm.clone()),
        public_key: file.map(|f| f.public_key.to_lowercase()),
        signature: file.map(|f| f.signature.to_lowercase()),
    };
    let file: SignatureFile = match serde_json::from_slice(bytes) {
        Ok(f) => f,
        Err(e) => return invalid(format!("{SIGNATURE_FILE} is not valid: {e}"), None),
    };
    if file.algorithm != verifier.algorithm() {
        return invalid(
            format!("unsupported signature algorithm {:?}", file.algorithm),
            Some(&file),
        );
    }
    let (Some(key), Some(sig)) = (unhex(&file.public_key), unhex(&file.signature)) else {
        return invalid(
            "the public key and signature must be hex encoded".into(),
            Some(&file),
        );
    };
    match verifier.verify(
        &key,
        &signing_message(package_id, version, content_hash),
        &sig,
    ) {
        Ok(()) => SignatureRecord {
            state: SignatureState::Valid,
            algorithm: Some(file.algorithm),
            public_key: Some(hex(&key)),
            signature: Some(hex(&sig)),
        },
        Err(reason) => invalid(reason, Some(&file)),
    }
}

/// Combine the stored signature outcome with the user's current trust list.
pub fn publisher_verification(
    record: &SignatureRecord,
    trusted: &[TrustedPublisher],
) -> PublisherVerification {
    match (&record.state, &record.public_key) {
        (SignatureState::Unsigned, _) => PublisherVerification::Unverified {
            reason: "the package is not signed".into(),
        },
        (SignatureState::Invalid { reason }, _) => PublisherVerification::Unverified {
            reason: format!("the signature is invalid: {reason}"),
        },
        (SignatureState::Valid, Some(key)) => match trusted
            .iter()
            .find(|t| t.public_key.eq_ignore_ascii_case(key))
        {
            Some(t) => PublisherVerification::Verified {
                publisher: t.name.clone(),
                public_key: t.public_key.clone(),
            },
            None => PublisherVerification::Unverified {
                reason: "the signature is valid, but its key is not one of your trusted publishers"
                    .into(),
            },
        },
        (SignatureState::Valid, None) => PublisherVerification::Unverified {
            reason: "the signature record carries no public key".into(),
        },
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// A deterministic test key and the signature file it produces.
    pub fn sign(seed: u8, package_id: &str, version: &str, content_hash: &str) -> (String, String) {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let sig = key.sign(&signing_message(package_id, version, content_hash));
        let public = hex(key.verifying_key().as_bytes());
        let file = SignatureFile {
            algorithm: ALGORITHM_ED25519.into(),
            public_key: public.clone(),
            signature: hex(&sig.to_bytes()),
        };
        (
            public,
            serde_json::to_string(&file).expect("signature file serialises"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc8032_test_vector_verifies() {
        // RFC 8032 section 7.1, TEST 2 (one-byte message 0x72).
        let key =
            unhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c").unwrap();
        let sig = unhex(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        )
        .unwrap();
        assert!(Ed25519Verifier.verify(&key, &[0x72], &sig).is_ok());
        assert!(Ed25519Verifier.verify(&key, &[0x73], &sig).is_err());
        assert!(Ed25519Verifier.verify(&key[..31], &[0x72], &sig).is_err());
    }

    #[test]
    fn valid_signature_is_unverified_until_the_key_is_trusted() {
        let (public, file) = testkit::sign(7, "acme.tools", "1.0.0", "abc123");
        let record = check_signature(
            &Ed25519Verifier,
            Some(file.as_bytes()),
            "acme.tools",
            "1.0.0",
            "abc123",
        );
        assert_eq!(record.state, SignatureState::Valid);
        let v = publisher_verification(&record, &[]);
        assert!(!v.is_verified());
        let trusted = [TrustedPublisher {
            public_key: public.clone(),
            name: "Acme (checked by me)".into(),
            added_at: aai_core::now(),
        }];
        assert_eq!(
            publisher_verification(&record, &trusted),
            PublisherVerification::Verified {
                publisher: "Acme (checked by me)".into(),
                public_key: public
            }
        );
    }

    #[test]
    fn signature_is_bound_to_id_version_and_content() {
        let (_, file) = testkit::sign(7, "acme.tools", "1.0.0", "abc123");
        for (id, version, hash) in [
            ("acme.other", "1.0.0", "abc123"),
            ("acme.tools", "1.0.1", "abc123"),
            ("acme.tools", "1.0.0", "abc124"),
        ] {
            let record =
                check_signature(&Ed25519Verifier, Some(file.as_bytes()), id, version, hash);
            assert!(
                matches!(record.state, SignatureState::Invalid { .. }),
                "{id} {version} {hash}"
            );
            assert!(!publisher_verification(&record, &[]).is_verified());
        }
    }

    #[test]
    fn malformed_signature_files_are_invalid_not_unsigned() {
        let record = check_signature(&Ed25519Verifier, Some(b"not json"), "a", "1.0.0", "h");
        assert!(matches!(record.state, SignatureState::Invalid { .. }));
        let other = br#"{"algorithm":"rsa","public_key":"00","signature":"00"}"#;
        let record = check_signature(&Ed25519Verifier, Some(other), "a", "1.0.0", "h");
        assert!(
            matches!(&record.state, SignatureState::Invalid { reason } if reason.contains("unsupported"))
        );
        assert_eq!(
            check_signature(&Ed25519Verifier, None, "a", "1.0.0", "h"),
            SignatureRecord::unsigned()
        );
    }
}
