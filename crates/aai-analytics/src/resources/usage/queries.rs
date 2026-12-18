//! Usage queries: totals, breakdowns and time series.

use super::*;

/// `(account_id, model_id)` pairs whose pricing provenance is "local" and
/// that have no user pricing override.
pub(crate) async fn local_models(pool: &SqlitePool) -> AnalyticsResult<HashSet<(String, String)>> {
    let rows = sqlx::query(
        "SELECT account_id, model_id FROM models
         WHERE json_valid(info) AND json_extract(info, '$.pricing.source') = 'local'
           AND (NOT json_valid(overrides) OR json_extract(overrides, '$.pricing') IS NULL)",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("account_id")?, r.try_get("model_id")?)))
        .collect()
}

pub(super) struct GroupedRow {
    pub(super) key: Option<String>,
    pub(super) label: Option<String>,
    pub(super) model: String,
    pub(super) first_at: Option<DateTime<Utc>>,
    pub(super) agg: Agg,
}

/// Run an aggregate grouped by `key_expr` and by (account, model); the latter
/// lets requests to local models be told apart without a per-row join.
pub(super) async fn grouped(
    pool: &SqlitePool,
    select_key: Sql,
    label_expr: &'static str,
    scope: &Sql,
) -> AnalyticsResult<Vec<GroupedRow>> {
    let local = local_models(pool).await?;
    let mut sql = Sql::new("SELECT");
    sql.append(&select_key);
    sql.push("AS k, MAX(");
    sql.push(label_expr);
    sql.push(") AS label, u.account_id AS account_id, u.model_id AS model_id,");
    sql.push(AGG);
    sql.append(scope);
    sql.push("GROUP BY k, u.account_id, u.model_id");
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let account = get_string(r, "account_id")?;
            let model = get_string(r, "model_id")?;
            let mut agg = Agg::from_row(r)?;
            if local.contains(&(account, model.clone())) {
                agg.local_requests = agg.requests;
            }
            Ok(GroupedRow {
                key: get_opt_string(r, "k")?,
                label: get_opt_string(r, "label")?,
                model,
                first_at: get_opt_ts(r, "first_at", "model_usage")?,
                agg,
            })
        })
        .collect()
}

/// Totals over everything the filter and range select.
pub(crate) async fn totals(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<Agg> {
    let scope = usage_scope(filter, range, Joins::default());
    let rows = grouped(pool, Sql::new("NULL"), "NULL", &scope).await?;
    let mut total = Agg::default();
    for r in &rows {
        total.add(&r.agg);
    }
    Ok(total)
}

/// (group key, model when grouping by account and model)
pub(super) type GroupSlot = (Option<String>, Option<String>);

/// Usage per group, busiest first.
pub(crate) async fn breakdown(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    group: UsageGroup,
    page: Page,
) -> AnalyticsResult<Paged<UsageRow>> {
    let (key_expr, label_expr, joins) = group.spec();
    let scope = usage_scope(filter, range, joins);
    let rows = grouped(pool, Sql::new(key_expr), label_expr, &scope).await?;
    let mut folded: BTreeMap<GroupSlot, (Option<String>, Agg)> = BTreeMap::new();
    for r in rows {
        let model = (group == UsageGroup::AccountModel).then(|| r.model.clone());
        let slot = folded
            .entry((r.key, model))
            .or_insert((None, Agg::default()));
        slot.0 = slot.0.take().or(r.label);
        slot.1.add(&r.agg);
    }
    let mut items: Vec<(UsageRow, u64)> = folded
        .into_iter()
        .map(|((key, model), (label, agg))| {
            (
                UsageRow {
                    key,
                    label,
                    model,
                    figures: agg.figures(),
                },
                agg.requests,
            )
        })
        .collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.key.cmp(&b.0.key)));
    let total = items.len() as u64;
    let items = items
        .into_iter()
        .map(|(row, _)| row)
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(Paged { items, total, page })
}

/// Raw sums per time bucket, every bucket of the range present.
pub(crate) async fn series_agg(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<Vec<(BucketSpan, Agg)>> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut key = Sql::new(bucket.sql_key(TsColumn::UsageAt));
    key.bind(range.offset.sqlite_modifier());
    let rows = grouped(pool, key, "NULL", &scope).await?;
    let first = rows.iter().filter_map(|r| r.first_at).min();
    let mut by_key: BTreeMap<String, Agg> = BTreeMap::new();
    for r in &rows {
        if let Some(k) = &r.key {
            by_key.entry(k.clone()).or_default().add(&r.agg);
        }
    }
    Ok(bucket
        .series(range, first)?
        .into_iter()
        .map(|b| {
            let agg = by_key.get(&b.key).copied().unwrap_or_default();
            (b, agg)
        })
        .collect())
}

/// Usage per time bucket, every bucket of the range present.
pub(crate) async fn series(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<Vec<UsagePoint>> {
    Ok(series_agg(pool, filter, range, bucket)
        .await?
        .into_iter()
        .map(|(bucket, agg)| UsagePoint {
            bucket,
            figures: agg.figures(),
        })
        .collect())
}
