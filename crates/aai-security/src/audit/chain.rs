//! The hash chain and MAC of the audit trail.
//!
//! For row `n` with stored columns `c1..ck`:
//!
//! ```text
//! hash_n = SHA-256( "aai-audit-row-v1\0" || enc(seq) || enc(c1) || ... || enc(ck) || enc(hash_{n-1}) )
//! mac_n  = HMAC-SHA-256( key, "aai-audit-mac-v1\0" || hash_n )
//! ```
//!
//! `enc` is an unambiguous encoding: a presence byte, then for present values
//! the length as 8 little-endian bytes and the UTF-8 bytes. Two different
//! rows can therefore never produce the same input. `hash_0` is
//! [`GENESIS_HASH`]. The hash is computed over the *stored strings* (the
//! timestamp text, the redacted details JSON text), so verification needs no
//! re-serialisation.
//!
//! Because `hash_n` covers `hash_{n-1}`, the MAC of the newest row
//! authenticates every row before it. The plain hash chain detects accidental
//! corruption and careless edits; the MAC is what stops someone who can write
//! the database file from recomputing the chain, because the key is not in
//! the database.

use crate::crypto::{hex, hmac_sha256, sha256};
use crate::error::SecurityResult;
use serde::{Deserialize, Serialize};

/// `prev_hash` of the very first row: 64 zeros.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

const ROW_DOMAIN: &[u8] = b"aai-audit-row-v1\0";
const MAC_DOMAIN: &[u8] = b"aai-audit-mac-v1\0";
const SEGMENT_DOMAIN: &[u8] = b"aai-audit-segment-v1\0";
const KEY_ID_DOMAIN: &[u8] = b"aai-audit-key-id-v1\0";

/// A row exactly as stored: every column as its database text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRow {
    pub seq: i64,
    pub id: String,
    pub at: String,
    pub actor_kind: String,
    pub actor_id: Option<String>,
    pub session_id: Option<String>,
    pub action: String,
    pub resource_kind: String,
    pub resource_id: Option<String>,
    pub outcome: String,
    pub risk: Option<String>,
    pub reason: Option<String>,
    pub company_id: Option<String>,
    pub task_id: Option<String>,
    pub run_id: Option<String>,
    /// Redacted details, as JSON text.
    pub details: String,
    pub prev_hash: String,
    pub hash: String,
    pub key_id: String,
    pub mac: String,
}

fn enc(buf: &mut Vec<u8>, value: Option<&str>) {
    match value {
        None => buf.push(0),
        Some(s) => {
            buf.push(1);
            buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        }
    }
}

impl RawRow {
    /// The hash this row must have, from its content and `prev_hash`.
    pub(crate) fn compute_hash(&self) -> String {
        let mut buf = Vec::with_capacity(512 + self.details.len());
        buf.extend_from_slice(&self.seq.to_le_bytes());
        enc(&mut buf, Some(&self.id));
        enc(&mut buf, Some(&self.at));
        enc(&mut buf, Some(&self.actor_kind));
        enc(&mut buf, self.actor_id.as_deref());
        enc(&mut buf, self.session_id.as_deref());
        enc(&mut buf, Some(&self.action));
        enc(&mut buf, Some(&self.resource_kind));
        enc(&mut buf, self.resource_id.as_deref());
        enc(&mut buf, Some(&self.outcome));
        enc(&mut buf, self.risk.as_deref());
        enc(&mut buf, self.reason.as_deref());
        enc(&mut buf, self.company_id.as_deref());
        enc(&mut buf, self.task_id.as_deref());
        enc(&mut buf, self.run_id.as_deref());
        enc(&mut buf, Some(&self.details));
        enc(&mut buf, Some(&self.prev_hash));
        hex(&sha256(&[ROW_DOMAIN, &buf]))
    }
}

/// MAC of a row hash (hex in, hex out).
pub(crate) fn row_mac(key: &[u8], hash_hex: &str) -> SecurityResult<String> {
    Ok(hex(&hmac_sha256(key, &[MAC_DOMAIN, hash_hex.as_bytes()])?))
}

/// Public identifier of a key: lets verification tell "signed with another
/// key" from "forged". Reveals nothing useful about the key.
pub(crate) fn key_id(key: &[u8]) -> String {
    hex(&sha256(&[KEY_ID_DOMAIN, key])[..8])
}

/// The checkpoint columns of a sealed segment, in MAC order.
pub(crate) struct SegmentFields<'a> {
    pub id: &'a str,
    pub first_seq: i64,
    pub last_seq: i64,
    pub entry_count: i64,
    pub first_prev_hash: &'a str,
    pub last_hash: &'a str,
    pub export_sha256: &'a str,
    pub sealed_at: &'a str,
    pub sealed_by_kind: &'a str,
    pub sealed_by_id: Option<&'a str>,
}

pub(crate) fn segment_mac(key: &[u8], s: &SegmentFields<'_>) -> SecurityResult<String> {
    let mut buf = Vec::with_capacity(400);
    buf.extend_from_slice(&s.first_seq.to_le_bytes());
    buf.extend_from_slice(&s.last_seq.to_le_bytes());
    buf.extend_from_slice(&s.entry_count.to_le_bytes());
    enc(&mut buf, Some(s.id));
    enc(&mut buf, Some(s.first_prev_hash));
    enc(&mut buf, Some(s.last_hash));
    enc(&mut buf, Some(s.export_sha256));
    enc(&mut buf, Some(s.sealed_at));
    enc(&mut buf, Some(s.sealed_by_kind));
    enc(&mut buf, s.sealed_by_id);
    Ok(hex(&hmac_sha256(key, &[SEGMENT_DOMAIN, &buf])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> RawRow {
        RawRow {
            seq: 1,
            id: "id".into(),
            at: "2026-01-01T00:00:00.000000Z".into(),
            actor_kind: "system".into(),
            actor_id: None,
            session_id: None,
            action: "a.b".into(),
            resource_kind: "app".into(),
            resource_id: None,
            outcome: "allowed".into(),
            risk: None,
            reason: None,
            company_id: None,
            task_id: None,
            run_id: None,
            details: "null".into(),
            prev_hash: GENESIS_HASH.into(),
            hash: String::new(),
            key_id: String::new(),
            mac: String::new(),
        }
    }

    #[test]
    fn every_hashed_column_changes_the_hash() {
        let base = row().compute_hash();
        let mut variants: Vec<RawRow> = Vec::new();
        let mut push = |f: &dyn Fn(&mut RawRow)| {
            let mut r = row();
            f(&mut r);
            variants.push(r);
        };
        push(&|r| r.seq = 2);
        push(&|r| r.id = "id2".into());
        push(&|r| r.at = "2026-01-01T00:00:00.000001Z".into());
        push(&|r| r.actor_kind = "human".into());
        push(&|r| r.actor_id = Some("x".into()));
        push(&|r| r.session_id = Some("x".into()));
        push(&|r| r.action = "a.c".into());
        push(&|r| r.resource_kind = "task".into());
        push(&|r| r.resource_id = Some("x".into()));
        push(&|r| r.outcome = "denied".into());
        push(&|r| r.risk = Some("low".into()));
        push(&|r| r.reason = Some("x".into()));
        push(&|r| r.company_id = Some("x".into()));
        push(&|r| r.task_id = Some("x".into()));
        push(&|r| r.run_id = Some("x".into()));
        push(&|r| r.details = "{}".into());
        push(&|r| r.prev_hash = "1".repeat(64));
        let mut seen = std::collections::HashSet::new();
        seen.insert(base);
        for v in &variants {
            assert!(
                seen.insert(v.compute_hash()),
                "a column is not covered by the hash, or two variants collide: {v:?}"
            );
        }
    }

    #[test]
    fn encoding_is_unambiguous_between_adjacent_fields() {
        // Moving a value from one optional column to its neighbour, or
        // splitting a string differently across two columns, must not collide.
        let mut a = row();
        a.actor_id = Some("x".into());
        let mut b = row();
        b.session_id = Some("x".into());
        assert_ne!(a.compute_hash(), b.compute_hash());
        let mut c = row();
        c.action = "ab".into();
        c.resource_kind = "c".into();
        let mut d = row();
        d.action = "a".into();
        d.resource_kind = "bc".into();
        assert_ne!(c.compute_hash(), d.compute_hash());
        let mut e = row();
        e.reason = Some(String::new());
        assert_ne!(
            e.compute_hash(),
            row().compute_hash(),
            "empty string and NULL must differ"
        );
    }

    #[test]
    fn mac_depends_on_key_and_hash() {
        let h = row().compute_hash();
        let m = row_mac(b"key-one-key-one-key-one-key-one!", &h).unwrap();
        assert_eq!(m.len(), 64);
        assert_ne!(m, row_mac(b"key-two-key-two-key-two-key-two!", &h).unwrap());
        assert_ne!(
            m,
            row_mac(b"key-one-key-one-key-one-key-one!", &"f".repeat(64)).unwrap()
        );
        assert_ne!(key_id(b"a"), key_id(b"b"));
        assert_eq!(key_id(b"a").len(), 16);
    }
}
