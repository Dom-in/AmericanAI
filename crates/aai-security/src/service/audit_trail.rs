//! Viewing, exporting and archiving the audit trail.

use super::*;

impl SecurityService {
    /// A page of the audit trail for a user. Needs `AuditView`; a user limited
    /// to certain companies must name one of them in `query.company_id`.
    pub async fn query_audit(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<AuditPage> {
        self.require(
            actor,
            Action::AuditView,
            &Resource::AuditLog {
                company: query.company_id,
            },
        )
        .await?;
        self.inner.audit.query(query).await
    }

    /// Export matching entries as JSON. Needs `AuditExport`; the export is itself audited.
    pub async fn export_audit_json(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<String> {
        self.require_and_record(
            actor,
            Action::AuditExport,
            &Resource::AuditLog {
                company: query.company_id,
            },
            json!({ "format": "json" }),
        )
        .await?;
        self.inner.audit.export_json(query).await
    }

    /// Export matching entries as CSV. Needs `AuditExport`; the export is itself audited.
    pub async fn export_audit_csv(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<String> {
        self.require_and_record(
            actor,
            Action::AuditExport,
            &Resource::AuditLog {
                company: query.company_id,
            },
            json!({ "format": "csv" }),
        )
        .await?;
        self.inner.audit.export_csv(query).await
    }

    /// Seal the oldest unsealed rows up to `through_seq` into an archive
    /// segment. Needs `AuditArchive`. Deletes nothing.
    pub async fn seal_audit_segment(
        &self,
        actor: &Actor,
        through_seq: i64,
    ) -> SecurityResult<SealedSegment> {
        let resource = Resource::AuditLog { company: None };
        self.require(actor, Action::AuditArchive, &resource).await?;
        let sealed = self
            .inner
            .audit
            .seal_segment(through_seq, &actor.to_ref())
            .await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::AuditArchive,
                    &resource,
                    AuditOutcome::Allowed,
                )
                .with_details(json!({
                    "step": "seal",
                    "segment_id": sealed.info.id,
                    "first_seq": sealed.info.first_seq,
                    "last_seq": sealed.info.last_seq,
                    "export_sha256": sealed.info.export_sha256,
                })),
            )
            .await?;
        Ok(sealed)
    }

    /// Remove the rows of a sealed segment after its export was stored.
    /// Needs `AuditArchive` and the SHA-256 of the stored export.
    pub async fn prune_audit_segment(
        &self,
        actor: &Actor,
        segment: SegmentId,
        export_sha256: &str,
    ) -> SecurityResult<u64> {
        let resource = Resource::AuditLog { company: None };
        self.require(actor, Action::AuditArchive, &resource).await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::AuditArchive,
                    &resource,
                    AuditOutcome::Allowed,
                )
                .with_details(json!({ "step": "prune", "segment_id": segment })),
            )
            .await?;
        match self.inner.audit.prune_segment(segment, export_sha256).await {
            Ok(n) => Ok(n),
            Err(e) => {
                self.inner
                    .audit
                    .record(
                        AuditEntry::new(
                            actor,
                            Action::AuditArchive,
                            &resource,
                            AuditOutcome::Failed,
                        )
                        .with_reason(e.to_string())
                        .with_details(json!({ "step": "prune", "segment_id": segment })),
                    )
                    .await?;
                Err(e)
            }
        }
    }
}
