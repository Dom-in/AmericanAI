//! Export of audit entries to JSON and CSV.

use super::log::AuditLog;
use super::query::AuditQuery;
use super::{AuditRecord, risk_str};
use crate::error::SecurityResult;
use aai_storage::ts;

/// Most entries one export returns. Larger trails are exported in pages
/// (`before_seq`) or archived as sealed segments.
pub const EXPORT_MAX_ROWS: i64 = 100_000;

const CSV_HEADER: &str = "seq,id,at,actor_kind,actor_id,session_id,action,resource_kind,resource_id,outcome,risk,reason,\
                          company_id,task_id,run_id,details,prev_hash,hash";

/// One CSV cell (RFC 4180 quoting).
///
/// Cells that a spreadsheet would treat as a formula (`=`, `+`, `-`, `@`, tab
/// or carriage return first) get a leading apostrophe, so an audit export
/// opened in Excel cannot run attacker-chosen formulas ("CSV injection").
fn csv_cell(value: &str) -> String {
    let mut v = String::with_capacity(value.len() + 3);
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        v.push('\'');
    }
    v.push_str(value);
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

pub(crate) fn to_csv(entries: &[AuditRecord]) -> SecurityResult<String> {
    let mut out = String::from(CSV_HEADER);
    out.push_str("\r\n");
    for e in entries {
        let details = serde_json::to_string(&e.details)?;
        let cells: [&str; 18] = [
            &e.seq.to_string(),
            &e.id.to_string(),
            &ts(e.at),
            e.actor.kind().as_str(),
            e.actor.id().unwrap_or(""),
            e.actor.session_id().unwrap_or(""),
            &e.action,
            &e.resource_kind,
            e.resource_id.as_deref().unwrap_or(""),
            e.outcome.as_str(),
            e.risk.map(risk_str).unwrap_or(""),
            e.reason.as_deref().unwrap_or(""),
            e.company_id.as_deref().unwrap_or(""),
            e.task_id.as_deref().unwrap_or(""),
            e.run_id.as_deref().unwrap_or(""),
            &details,
            &e.prev_hash,
            &e.hash,
        ];
        out.push_str(
            &cells
                .iter()
                .map(|c| csv_cell(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    Ok(out)
}

impl AuditLog {
    /// Matching entries (newest first, at most [`EXPORT_MAX_ROWS`]) as a JSON array.
    pub async fn export_json(&self, q: &AuditQuery) -> SecurityResult<String> {
        let entries = self
            .fetch(
                q,
                q.limit.unwrap_or(EXPORT_MAX_ROWS).clamp(1, EXPORT_MAX_ROWS),
            )
            .await?;
        Ok(serde_json::to_string_pretty(&entries)?)
    }

    /// Matching entries (newest first, at most [`EXPORT_MAX_ROWS`]) as CSV.
    pub async fn export_csv(&self, q: &AuditQuery) -> SecurityResult<String> {
        let entries = self
            .fetch(
                q,
                q.limit.unwrap_or(EXPORT_MAX_ROWS).clamp(1, EXPORT_MAX_ROWS),
            )
            .await?;
        to_csv(&entries)
    }
}

#[cfg(test)]
mod tests {
    use super::csv_cell;

    #[test]
    fn csv_cells_are_quoted_and_defused() {
        assert_eq!(csv_cell("plain"), "plain");
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("line\nbreak"), "\"line\nbreak\"");
        assert_eq!(
            csv_cell("=HYPERLINK(\"http://x\")"),
            "\"'=HYPERLINK(\"\"http://x\"\")\""
        );
        assert_eq!(csv_cell("+1"), "'+1");
        assert_eq!(csv_cell("-1"), "'-1");
        assert_eq!(csv_cell("@cmd"), "'@cmd");
    }
}
