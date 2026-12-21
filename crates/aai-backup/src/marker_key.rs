//! Signing of the restore marker (`restore-pending.json`).
//!
//! The marker tells the next start which files to swap into place, so a
//! planted or edited marker could make startup move data around. Every marker
//! this crate writes is therefore wrapped in an envelope carrying an
//! HMAC-SHA-256 over its exact bytes, keyed with a [`MarkerKey`] the
//! application derives from a secret held in its key provider (the OS
//! credential store), not in the data folder. A marker whose MAC does not
//! verify is refused before any of its paths are acted on.
//!
//! HMAC is the standard RFC 2104 construction over `sha2`'s SHA-256; it is
//! checked against the RFC 4231 test vectors below.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

use crate::error::{BackupError, BackupResult};
use crate::fsutil::hex;

/// Domain separation: a MAC made for anything else never verifies as a marker MAC.
const MARKER_DOMAIN: &[u8] = b"aai-restore-marker-v1\0";
/// The record of a finished undo has its own domain, so it never verifies as
/// a marker, nor a marker as it, whatever their JSON shapes.
const UNDO_FINISHED_DOMAIN: &[u8] = b"aai-restore-undo-finished-v1\0";
const KEY_DOMAIN: &[u8] = b"aai-restore-marker-key-v1\0";
const BLOCK: usize = 64;
/// Shortest secret accepted for deriving a [`MarkerKey`].
pub const MIN_MARKER_SECRET_BYTES: usize = 16;

/// Key for signing and verifying restore markers.
///
/// Derive it from a secret the application keeps in its key provider (for
/// example a random value stored under `backup.restore-marker-key`). The same
/// secret must be used when a restore is staged and when it is applied at the
/// next start.
#[derive(Clone)]
pub struct MarkerKey([u8; 32]);

impl MarkerKey {
    /// Derive the key from secret material of at least
    /// [`MIN_MARKER_SECRET_BYTES`] bytes.
    pub fn derive(secret: &[u8]) -> BackupResult<Self> {
        if secret.len() < MIN_MARKER_SECRET_BYTES {
            return Err(BackupError::Invalid(format!(
                "the restore marker secret must be at least {MIN_MARKER_SECRET_BYTES} bytes"
            )));
        }
        let mut hasher = Sha256::new();
        hasher.update(KEY_DOMAIN);
        hasher.update(secret);
        let mut key = [0u8; 32];
        key.copy_from_slice(hasher.finalize().as_slice());
        Ok(Self(key))
    }

    fn mac_hex(&self, kind: Signed, payload: &[u8]) -> String {
        hex(&hmac_sha256(&self.0, &[kind.domain(), payload]))
    }

    /// Constant-time comparison of `mac` with the MAC of `payload` as `kind`.
    fn verify(&self, kind: Signed, payload: &[u8], mac: &str) -> bool {
        let expected = self.mac_hex(kind, payload);
        let (a, b) = (expected.as_bytes(), mac.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

impl fmt::Debug for MarkerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MarkerKey(..)")
    }
}

/// What a signed file is. Each kind is signed in its own domain, and a file
/// opens only as the kind it was sealed as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signed {
    /// `restore-pending.json`.
    RestoreMarker,
    /// The record that an undo of an unexpected swap finished.
    UndoFinished,
}

impl Signed {
    fn domain(self) -> &'static [u8] {
        match self {
            Self::RestoreMarker => MARKER_DOMAIN,
            Self::UndoFinished => UNDO_FINISHED_DOMAIN,
        }
    }
}

/// On-disk form of the marker: the marker JSON as an exact string, plus its MAC.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignedMarker {
    pub payload: String,
    pub mac: String,
}

impl SignedMarker {
    pub(crate) fn seal(key: &MarkerKey, kind: Signed, payload: String) -> Self {
        let mac = key.mac_hex(kind, payload.as_bytes());
        Self { payload, mac }
    }

    /// The payload, if the MAC verifies for `kind`.
    pub(crate) fn open(&self, key: &MarkerKey, kind: Signed) -> Option<&str> {
        key.verify(kind, self.payload.as_bytes(), &self.mac)
            .then_some(self.payload.as_str())
    }
}

/// HMAC-SHA-256 (RFC 2104) over the concatenation of `parts`.
fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(Sha256::digest(key).as_slice());
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize().as_slice());
    let mut out = [0u8; 32];
    out.copy_from_slice(outer.finalize().as_slice());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_vectors() {
        // Test case 1.
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], &[b"Hi There"])),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        // Test case 2, message split in two parts.
        assert_eq!(
            hex(&hmac_sha256(
                b"Jefe",
                &[b"what do ya want ", b"for nothing?"]
            )),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: key longer than the block size.
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                &[b"Test Using Larger Than Block-Size Key - Hash Key First"]
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn sealed_marker_opens_only_with_its_key_and_bytes() {
        let key = MarkerKey::derive(b"0123456789abcdef-secret").unwrap();
        let other = MarkerKey::derive(b"another secret of enough length").unwrap();
        let sealed = SignedMarker::seal(&key, Signed::RestoreMarker, "{\"a\":1}".into());
        assert_eq!(sealed.open(&key, Signed::RestoreMarker), Some("{\"a\":1}"));
        assert_eq!(sealed.open(&other, Signed::RestoreMarker), None);
        let tampered = SignedMarker {
            payload: "{\"a\":2}".into(),
            mac: sealed.mac.clone(),
        };
        assert_eq!(tampered.open(&key, Signed::RestoreMarker), None);
        let truncated = SignedMarker {
            payload: sealed.payload.clone(),
            mac: sealed.mac[..10].into(),
        };
        assert_eq!(truncated.open(&key, Signed::RestoreMarker), None);
    }

    /// S112: each kind has its own MAC domain, so the same bytes sealed as
    /// one kind never open as the other.
    #[test]
    fn a_kind_opens_only_as_itself() {
        let key = MarkerKey::derive(b"0123456789abcdef-secret").unwrap();
        let payload = "{\"restore_id\":\"r1\"}";
        for (sealed_as, other) in [
            (Signed::RestoreMarker, Signed::UndoFinished),
            (Signed::UndoFinished, Signed::RestoreMarker),
        ] {
            let sealed = SignedMarker::seal(&key, sealed_as, payload.into());
            assert_eq!(sealed.open(&key, sealed_as), Some(payload));
            assert_eq!(
                sealed.open(&key, other),
                None,
                "{sealed_as:?} opened as {other:?}"
            );
        }
    }

    #[test]
    fn short_secrets_are_refused_and_debug_hides_the_key() {
        assert!(MarkerKey::derive(b"short").is_err());
        let key = MarkerKey::derive(&[7u8; 16]).unwrap();
        assert_eq!(format!("{key:?}"), "MarkerKey(..)");
    }
}
