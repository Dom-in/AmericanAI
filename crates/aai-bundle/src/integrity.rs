//! Canonical JSON and the payload digest.
//!
//! The digest detects corruption and after-the-fact editing of a bundle. It
//! does **not** say who made the bundle: anyone who edits the payload can
//! recompute it. Authorship would need a signature with a key the importer
//! trusts, which this crate does not offer.

use crate::error::{BundleError, BundleResult};
use crate::model::{INTEGRITY_ALGORITHM, INTEGRITY_NOTE, Integrity, Payload};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Canonical text of a JSON value: object keys sorted by their UTF-8 bytes,
/// no insignificant whitespace, strings and numbers as `serde_json` writes
/// them. Independent of whether `serde_json` preserves insertion order.
pub fn canonical_json(value: &Value) -> BundleResult<String> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Value, out: &mut String) -> BundleResult<()> {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key)?);
                out.push(':');
                if let Some(v) = map.get(key) {
                    write_canonical(v, out)?;
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        scalar => out.push_str(&serde_json::to_string(scalar)?),
    }
    Ok(())
}

/// Lower-case hex SHA-256 of the canonical payload.
pub fn payload_digest(payload: &Payload) -> BundleResult<String> {
    let value = serde_json::to_value(payload)?;
    let text = canonical_json(&value)?;
    Ok(hex(&Sha256::digest(text.as_bytes())))
}

/// The integrity record for `payload`.
pub fn integrity_for(payload: &Payload) -> BundleResult<Integrity> {
    Ok(Integrity {
        algorithm: INTEGRITY_ALGORITHM.to_string(),
        payload_sha256: payload_digest(payload)?,
        note: INTEGRITY_NOTE.to_string(),
    })
}

/// Check a stored integrity record against the payload.
pub fn verify(integrity: &Integrity, payload: &Payload) -> BundleResult<()> {
    if integrity.algorithm != INTEGRITY_ALGORITHM {
        return Err(BundleError::rejected(format!(
            "unknown integrity algorithm {:?}; only {INTEGRITY_ALGORITHM} is supported",
            integrity.algorithm
        )));
    }
    let actual = payload_digest(payload)?;
    if !actual.eq_ignore_ascii_case(integrity.payload_sha256.trim()) {
        return Err(BundleError::IntegrityMismatch(
            "the payload's SHA-256 differs from the one stored in the bundle; the file was \
             damaged or edited after export"
                .into(),
        ));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_form_sorts_keys_recursively() {
        let a = json!({"b": 1, "a": {"y": [2, {"d": 1, "c": 2}], "x": "s"}});
        assert_eq!(
            canonical_json(&a).unwrap(),
            r#"{"a":{"x":"s","y":[2,{"c":2,"d":1}]},"b":1}"#
        );
    }

    #[test]
    fn hex_is_lower_case() {
        assert_eq!(hex(&[0x00, 0xab, 0xff]), "00abff");
    }
}
