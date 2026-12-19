//! Row decoding helpers for the skills store.

use super::*;

pub(super) fn corrupt(what: &str, value: &str) -> StorageError {
    StorageError::Corrupt(format!("{what} {value:?}"))
}

pub(super) fn opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

pub(super) fn package_from_row(r: &SqliteRow) -> Result<PackageRow> {
    let source: Option<String> = r.get("source_id");
    Ok(PackageRow {
        id: r.get("id"),
        name: r.get("name"),
        publisher: r.get("publisher"),
        active_version: r.get("active_version"),
        previous_version: r.get("previous_version"),
        enabled: r.get("enabled"),
        first_party: r.get("first_party"),
        source_id: source
            .map(|s| s.parse().map_err(|_| corrupt("source id", &s)))
            .transpose()?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

pub(super) fn version_from_row(r: &SqliteRow) -> Result<VersionRow> {
    let state: String = r.get("state");
    let granted: Option<String> = r.get("granted");
    let diff: Option<String> = r.get("diff");
    Ok(VersionRow {
        install_dir: r.get("install_dir"),
        version: PackageVersion {
            package_id: r.get("package_id"),
            version: r.get("version"),
            state: VersionState::parse(&state).ok_or_else(|| corrupt("version state", &state))?,
            manifest: serde_json::from_str(r.get("manifest"))?,
            inferred: r.get("inferred"),
            origin: r.get("origin"),
            content_hash: r.get("content_hash"),
            files: serde_json::from_str(r.get("files"))?,
            requested: serde_json::from_str(r.get("requested"))?,
            granted: granted
                .as_deref()
                .map(serde_json::from_str::<Permissions>)
                .transpose()?,
            approved_hash: r.get("approved_hash"),
            approved_by: r.get("approved_by"),
            approved_at: opt_ts(r.get("approved_at"))?,
            scan: serde_json::from_str::<ScanReport>(r.get("scan"))?,
            diff: diff
                .as_deref()
                .map(serde_json::from_str::<PackageDiff>)
                .transpose()?,
            signature: serde_json::from_str(r.get("signature"))?,
            state_reason: r.get("state_reason"),
            created_at: parse_ts(r.get("created_at"))?,
            updated_at: parse_ts(r.get("updated_at"))?,
        },
    })
}

pub(super) fn skill_from_row(r: &SqliteRow) -> Result<SkillInfo> {
    let body_tokens: i64 = r.get("body_tokens");
    Ok(SkillInfo {
        skill: SkillRef {
            package_id: r.get("package_id"),
            name: r.get("name"),
        },
        version: r.get("version"),
        description: r.get("description"),
        rel_dir: r.get("rel_dir"),
        license: r.get("license"),
        compatibility: r.get("compatibility"),
        metadata: serde_json::from_str(r.get("metadata"))?,
        allowed_tools: serde_json::from_str(r.get("allowed_tools"))?,
        body_tokens: body_tokens.max(0) as u64,
    })
}

pub(super) fn source_from_row(r: &SqliteRow) -> Result<Source> {
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    Ok(Source {
        id: id.parse().map_err(|_| corrupt("source id", &id))?,
        name: r.get("name"),
        kind: SourceKind::parse(&kind).ok_or_else(|| corrupt("source kind", &kind))?,
        location: r.get("location"),
        enabled: r.get("enabled"),
        last_refreshed_at: opt_ts(r.get("last_refreshed_at"))?,
        last_error: r.get("last_error"),
        created_at: parse_ts(r.get("created_at"))?,
    })
}
