//! Converting stored rows.

use super::*;

pub(crate) struct SegmentRow {
    pub id: String,
    pub first_seq: i64,
    pub last_seq: i64,
    pub entry_count: i64,
    pub first_prev_hash: String,
    pub last_hash: String,
    pub export_sha256: String,
    pub sealed_at: String,
    pub sealed_by_kind: String,
    pub sealed_by_id: Option<String>,
    pub key_id: String,
    pub mac: String,
}

impl SegmentRow {
    pub(crate) fn fields(&self) -> SegmentFields<'_> {
        SegmentFields {
            id: &self.id,
            first_seq: self.first_seq,
            last_seq: self.last_seq,
            entry_count: self.entry_count,
            first_prev_hash: &self.first_prev_hash,
            last_hash: &self.last_hash,
            export_sha256: &self.export_sha256,
            sealed_at: &self.sealed_at,
            sealed_by_kind: &self.sealed_by_kind,
            sealed_by_id: self.sealed_by_id.as_deref(),
        }
    }
}

pub(crate) fn raw_from_row(r: &sqlx::sqlite::SqliteRow) -> RawRow {
    RawRow {
        seq: r.get("seq"),
        id: r.get("id"),
        at: r.get("at"),
        actor_kind: r.get("actor_kind"),
        actor_id: r.get("actor_id"),
        session_id: r.get("session_id"),
        action: r.get("action"),
        resource_kind: r.get("resource_kind"),
        resource_id: r.get("resource_id"),
        outcome: r.get("outcome"),
        risk: r.get("risk"),
        reason: r.get("reason"),
        company_id: r.get("company_id"),
        task_id: r.get("task_id"),
        run_id: r.get("run_id"),
        details: r.get("details"),
        prev_hash: r.get("prev_hash"),
        hash: r.get("hash"),
        key_id: r.get("key_id"),
        mac: r.get("mac"),
    }
}

pub(crate) fn record_from_raw(raw: RawRow) -> SecurityResult<AuditRecord> {
    let corrupt = |what: &str, v: &str| {
        SecurityError::Storage(StorageError::Corrupt(format!("audit {what} {v:?}")))
    };
    Ok(AuditRecord {
        seq: raw.seq,
        id: raw
            .id
            .parse::<AuditId>()
            .map_err(|_| corrupt("id", &raw.id))?,
        at: parse_ts(&raw.at)?,
        actor: ActorRef::from_stored(
            ActorKind::parse(&raw.actor_kind)
                .ok_or_else(|| corrupt("actor kind", &raw.actor_kind))?,
            raw.actor_id,
            raw.session_id,
        ),
        action: raw.action,
        resource_kind: raw.resource_kind,
        resource_id: raw.resource_id,
        outcome: AuditOutcome::parse(&raw.outcome)
            .ok_or_else(|| corrupt("outcome", &raw.outcome))?,
        risk: raw
            .risk
            .as_deref()
            .map(|r| parse_risk(r).ok_or_else(|| corrupt("risk", r)))
            .transpose()?,
        reason: raw.reason,
        company_id: raw.company_id,
        task_id: raw.task_id,
        run_id: raw.run_id,
        details: serde_json::from_str(&raw.details)?,
        prev_hash: raw.prev_hash,
        hash: raw.hash,
        key_id: raw.key_id,
        mac: raw.mac,
    })
}
