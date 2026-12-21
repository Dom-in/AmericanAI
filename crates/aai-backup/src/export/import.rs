//! Importing a company bundle as a new company.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use super::remap::{is_uuid, remap_uuids};
use super::{
    COMPANY_EXPORT_FORMAT, COMPANY_EXPORT_VERSION, COMPANY_TABLES, CompanyTable, EMPLOYEE_ORIGINS,
    NO_PACKAGE, UNKNOWN_PACKAGE, find_table,
};
use crate::control::Control;
use crate::dbfile::quote_ident;
use crate::error::{BackupError, BackupResult};

/// Problems are collected up to this many, then validation stops.
const MAX_REPORTED_PROBLEMS: usize = 50;

#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Name for the imported company. `None` keeps the bundle's name, with
    /// " (imported)" appended if a company of that name already exists.
    pub new_name: Option<String>,
    /// Largest bundle file accepted (the bundle is validated in memory).
    pub max_bundle_bytes: u64,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            new_name: None,
            max_bundle_bytes: 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Id of the newly created company.
    pub company_id: String,
    pub company_name: String,
    /// The company's id in the bundle.
    pub source_company_id: String,
    /// Rows inserted per table.
    pub rows: BTreeMap<String, u64>,
    /// Number of ids that were replaced with fresh ones.
    pub ids_remapped: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Bundle {
    format: String,
    version: u32,
    company_id: String,
    #[serde(default)]
    tables: BTreeMap<String, Vec<Value>>,
}

struct ColumnInfo {
    name: String,
    not_null: bool,
    has_default: bool,
}

struct ForeignKey {
    columns: Vec<String>,
    ref_table: String,
    ref_columns: Vec<String>,
}

/// Import the bundle at `path` as a **new** company.
///
/// The whole bundle is validated before anything is written: format and
/// version, every table and column against the current schema, id shapes and
/// uniqueness, required values, and that every reference stays inside the
/// bundle (a bundle can never attach rows to, or modify, existing data).
/// All problems found are returned together in
/// [`BackupError::ImportInvalid`]. The rows are then inserted in one
/// transaction with foreign keys enforced: either the complete company
/// exists afterwards or nothing changed.
pub async fn import_company(
    pool: &SqlitePool,
    path: &Path,
    options: &ImportOptions,
    control: &Control,
) -> BackupResult<ImportReport> {
    let size = std::fs::metadata(path)
        .map_err(|e| BackupError::io_at("inspect", path, e))?
        .len();
    if size > options.max_bundle_bytes {
        return Err(BackupError::LimitExceeded(format!(
            "the bundle is {size} bytes; the limit is {}",
            options.max_bundle_bytes
        )));
    }
    let bytes = {
        let path = path.to_path_buf();
        crate::verify::run_blocking(move || {
            std::fs::read(&path).map_err(|e| BackupError::io_at("read", &path, e))
        })
        .await?
    };
    let bundle: Bundle = serde_json::from_slice(&bytes)
        .map_err(|e| BackupError::ImportInvalid(vec![format!("not a valid bundle: {e}")]))?;
    drop(bytes);
    control.check()?;

    // ---- Validate everything first. ----
    let mut problems = Problems::default();
    if bundle.format != COMPANY_EXPORT_FORMAT {
        return Err(BackupError::ImportInvalid(vec![format!(
            "unknown format {:?}",
            bundle.format
        )]));
    }
    if bundle.version == 0 || bundle.version > COMPANY_EXPORT_VERSION {
        return Err(BackupError::ImportInvalid(vec![format!(
            "bundle version {} is not supported (this build reads up to {COMPANY_EXPORT_VERSION})",
            bundle.version
        )]));
    }
    if !is_uuid(&bundle.company_id) {
        problems.add("company_id is not a UUID".into());
    }
    for name in bundle.tables.keys() {
        if find_table(name).is_none() {
            problems.add(format!("table {name:?} is not part of the bundle format"));
        }
    }
    match bundle.tables.get("companies").map(Vec::as_slice) {
        Some([row]) => {
            if row.get("id").and_then(Value::as_str) != Some(bundle.company_id.as_str()) {
                problems.add("the companies row does not match company_id".into());
            }
        }
        Some(rows) => problems.add(format!(
            "expected exactly one company, found {}",
            rows.len()
        )),
        None => problems.add("the bundle has no companies table".into()),
    }

    let mut schema: HashMap<&'static str, (Vec<ColumnInfo>, Vec<ForeignKey>)> = HashMap::new();
    for spec in COMPANY_TABLES {
        if bundle.tables.get(spec.name).is_none_or(Vec::is_empty) {
            continue;
        }
        let columns = load_columns(pool, spec.name).await?;
        if columns.is_empty() {
            problems.add(format!("this database has no table {:?}", spec.name));
            continue;
        }
        schema.insert(
            spec.name,
            (columns, load_foreign_keys(pool, spec.name).await?),
        );
    }

    // Ids defined by the bundle: old -> new.
    let mut id_map: HashMap<String, String> = HashMap::new();
    for spec in COMPANY_TABLES {
        let (Some(id_column), Some(rows)) = (spec.id_column, bundle.tables.get(spec.name)) else {
            continue;
        };
        for (i, row) in rows.iter().enumerate() {
            match row.get(id_column).and_then(Value::as_str) {
                Some(id) if is_uuid(id) => {
                    if id_map
                        .insert(id.to_ascii_lowercase(), uuid::Uuid::now_v7().to_string())
                        .is_some()
                    {
                        problems.add(format!("{}[{i}]: duplicate id {id}", spec.name));
                    }
                }
                Some(id) => problems.add(format!(
                    "{}[{i}]: id {:?} is not a UUID",
                    spec.name,
                    id.chars().take(60).collect::<String>()
                )),
                None => problems.add(format!("{}[{i}]: missing {id_column}", spec.name)),
            }
        }
    }

    for spec in COMPANY_TABLES {
        control.check()?;
        let (Some(rows), Some((columns, foreign_keys))) =
            (bundle.tables.get(spec.name), schema.get(spec.name))
        else {
            continue;
        };
        validate_rows(
            spec,
            rows,
            columns,
            &bundle.company_id,
            &id_map,
            &mut problems,
        );
        validate_foreign_keys(spec, rows, foreign_keys, &bundle.tables, &mut problems);
    }
    if !problems.list.is_empty() {
        return Err(BackupError::ImportInvalid(problems.finish()));
    }

    // ---- Insert, all or nothing. ----
    let source_name = bundle
        .tables
        .get("companies")
        .and_then(|r| r.first())
        .and_then(|r| r.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("Imported company");
    // Looked up before the transaction holds the connection.
    let origins_unknown = !bundle.tables.contains_key(EMPLOYEE_ORIGINS)
        && bundle
            .tables
            .get("employees")
            .is_some_and(|e| !e.is_empty())
        && !load_columns(pool, EMPLOYEE_ORIGINS).await?.is_empty();
    let mut tx = aai_storage::begin_write(pool).await?;
    let company_name = match &options.new_name {
        Some(name) if !name.trim().is_empty() => name.trim().to_string(),
        Some(_) => return Err(BackupError::Invalid("the new company name is empty".into())),
        None => {
            let taken: Option<(String,)> =
                sqlx::query_as("SELECT id FROM companies WHERE name = ?1 LIMIT 1")
                    .bind(source_name)
                    .fetch_optional(&mut *tx)
                    .await?;
            if taken.is_some() {
                format!("{source_name} (imported)")
            } else {
                source_name.to_string()
            }
        }
    };
    // Rows reference each other in cycles (departments <-> employees), so
    // constraints are checked at commit rather than per statement.
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await?;

    let mut inserted: BTreeMap<String, u64> = BTreeMap::new();
    let mut permissions_reset = false;
    // Employees the origins table speaks for, by their id in the bundle.
    let mut origin_said: HashSet<String> = HashSet::new();
    for spec in COMPANY_TABLES {
        let (Some(rows), Some((columns, _))) =
            (bundle.tables.get(spec.name), schema.get(spec.name))
        else {
            continue;
        };
        let mut count = 0u64;
        for row in rows {
            if count.is_multiple_of(512) {
                control.check()?;
            }
            let Some(object) = row.as_object() else {
                continue;
            };
            if spec.name == EMPLOYEE_ORIGINS {
                if let Some(id) = object.get("employee_id").and_then(Value::as_str) {
                    origin_said.insert(id.to_ascii_lowercase());
                }
                // No row is how "hired without a package" is stored.
                if object.get("package_id").and_then(Value::as_str) == Some(NO_PACKAGE) {
                    count += 1;
                    continue;
                }
            }
            let present: Vec<(&ColumnInfo, &Value)> = columns
                .iter()
                .filter(|c| Some(c.name.as_str()) != spec.serial_column)
                .filter_map(|c| object.get(&c.name).map(|v| (c, v)))
                .collect();
            let sql = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                quote_ident(spec.name),
                present
                    .iter()
                    .map(|(c, _)| quote_ident(&c.name))
                    .collect::<Vec<_>>()
                    .join(", "),
                vec!["?"; present.len()].join(", ")
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for (column, value) in present {
                let is_company_name = spec.name == "companies" && column.name == "name";
                query = match value {
                    Value::Null => query.bind(None::<String>),
                    Value::String(_) if is_company_name => query.bind(company_name.clone()),
                    Value::String(s) => {
                        let remapped = remap_uuids(s, &id_map).into_owned();
                        match strip_permissions(spec.name, &column.name, &remapped) {
                            Some(safe) => {
                                permissions_reset = true;
                                query.bind(safe)
                            }
                            None => query.bind(remapped),
                        }
                    }
                    Value::Number(n) => match n.as_i64() {
                        Some(i) => query.bind(i),
                        None => query.bind(n.as_f64()),
                    },
                    // Rejected by validation; unreachable for a validated bundle.
                    Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
                        return Err(BackupError::Internal(format!(
                            "unvalidated value in {}.{}",
                            spec.name, column.name
                        )));
                    }
                };
            }
            query.execute(&mut *tx).await.map_err(|e| {
                BackupError::ImportInvalid(vec![format!(
                    "{} row {count} was rejected by the database: {e}",
                    spec.name
                )])
            })?;
            count += 1;
        }
        inserted.insert(spec.name.to_string(), count);
    }
    if origins_unknown {
        // Older or edited bundle: keep every employee off the network rather
        // than drop a limit nobody was told about.
        sqlx::query(
            "INSERT INTO employee_package_origins \
             (employee_id, package_id, package_version, content_path, content_hash, hired_at) \
             SELECT id, ?1, '', '', '', created_at FROM employees WHERE company_id = ?2",
        )
        .bind(UNKNOWN_PACKAGE)
        .bind(id_map.get(&bundle.company_id.to_ascii_lowercase()))
        .execute(&mut *tx)
        .await?;
    }
    // A bundle with the table must speak for every employee. One it leaves
    // out gets the stricter limit, not "no package".
    let mut not_said = Vec::new();
    if bundle.tables.contains_key(EMPLOYEE_ORIGINS) && schema.contains_key(EMPLOYEE_ORIGINS) {
        for row in bundle.tables.get("employees").into_iter().flatten() {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            let id = id.to_ascii_lowercase();
            if origin_said.contains(&id) {
                continue;
            }
            let Some(new_id) = id_map.get(&id) else {
                continue;
            };
            sqlx::query(
                "INSERT INTO employee_package_origins \
                 (employee_id, package_id, package_version, content_path, content_hash, hired_at) \
                 SELECT id, ?1, '', '', '', created_at FROM employees WHERE id = ?2",
            )
            .bind(UNKNOWN_PACKAGE)
            .bind(new_id)
            .execute(&mut *tx)
            .await?;
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("an employee");
            not_said.push(name.to_string());
        }
    }
    tx.commit().await.map_err(|e| {
        BackupError::ImportInvalid(vec![format!("the bundle is not self-consistent: {e}")])
    })?;
    // Tables the bundle carries without rows are reported too, like an export does.
    for name in bundle.tables.keys() {
        inserted.entry(name.clone()).or_insert(0);
    }

    let new_company_id = id_map
        .get(&bundle.company_id.to_ascii_lowercase())
        .cloned()
        .ok_or_else(|| BackupError::Internal("company id was not remapped".into()))?;
    let mut warnings = Vec::new();
    if permissions_reset {
        warnings.push(PERMISSIONS_RESET_WARNING.into());
    }
    if origins_unknown {
        warnings.push(ORIGINS_UNKNOWN_WARNING.into());
    }
    if !not_said.is_empty() {
        warnings.push(format!("{ORIGIN_MISSING_WARNING}: {}", not_said.join(", ")));
    }
    Ok(ImportReport {
        company_id: new_company_id,
        company_name,
        source_company_id: bundle.company_id,
        rows: inserted,
        ids_remapped: id_map.len() as u64,
        warnings: {
            warnings.push("references to provider accounts, agent runs and repositories are not part of a bundle and may point at nothing".into());
            warnings
                .push("memory embeddings are not part of a bundle and must be recomputed".into());
            warnings
        },
    })
}

pub(crate) const ORIGINS_UNKNOWN_WARNING: &str = "this bundle does not say which employees came from a marketplace package, so none of them may reach any website";
pub(crate) const ORIGIN_MISSING_WARNING: &str = "this bundle does not say whether these employees came from a marketplace package, so they may not reach any website";
pub(crate) const PERMISSIONS_RESET_WARNING: &str = "permissions were not imported: the company's approval policy, allowed tools and hiring approval, and each employee's tool permissions and decision authority, are back to the app's defaults; grant them again if you trust this bundle";

/// Permission keys a bundle may not carry over (the bundle is untrusted).
const COMPANY_POLICY_KEYS: &[&str] = &[
    "allowed_tools",
    "approval_policy",
    "recruitment_requires_approval",
];
const EMPLOYEE_PROFILE_KEYS: &[&str] = &["tool_permissions", "decision_authority"];

/// For `companies.policy` and `employees.profile`, returns the JSON with every
/// permission key removed, so the application's defaults apply (both structs
/// use `#[serde(default)]`). Returns `None` for other columns, and for values
/// that carry no permission key. A value that is not a JSON object is replaced
/// by `{}`: all defaults.
fn strip_permissions(table: &str, column: &str, json: &str) -> Option<String> {
    let keys = match (table, column) {
        ("companies", "policy") => COMPANY_POLICY_KEYS,
        ("employees", "profile") => EMPLOYEE_PROFILE_KEYS,
        _ => return None,
    };
    let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(json) else {
        return Some("{}".into());
    };
    let before = map.len();
    for key in keys {
        map.remove(*key);
    }
    (map.len() != before).then(|| Value::Object(map).to_string())
}

#[cfg(test)]
mod permission_tests {
    use super::strip_permissions;

    #[test]
    fn company_policy_loses_permission_keys_only() {
        let out = strip_permissions(
            "companies",
            "policy",
            r#"{"max_employees":7,"allowed_tools":["shell.run"],"approval_policy":"never","recruitment_requires_approval":false}"#,
        )
        .unwrap();
        assert_eq!(out, r#"{"max_employees":7}"#);
    }

    #[test]
    fn employee_profile_loses_tools_and_authority() {
        let out = strip_permissions(
            "employees",
            "profile",
            r#"{"avatar":"AL:1","tool_permissions":["shell.run"],"decision_authority":"high"}"#,
        )
        .unwrap();
        assert_eq!(out, r#"{"avatar":"AL:1"}"#);
    }

    #[test]
    fn other_columns_and_clean_values_are_untouched() {
        assert_eq!(strip_permissions("projects", "description", "x"), None);
        assert_eq!(
            strip_permissions("employees", "profile", r#"{"avatar":"A"}"#),
            None
        );
        assert_eq!(
            strip_permissions("companies", "policy", "not json").as_deref(),
            Some("{}")
        );
    }
}

#[derive(Default)]
struct Problems {
    list: Vec<String>,
    dropped: usize,
}

impl Problems {
    fn add(&mut self, problem: String) {
        if self.list.len() < MAX_REPORTED_PROBLEMS {
            self.list.push(problem);
        } else {
            self.dropped += 1;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.dropped > 0 {
            self.list
                .push(format!("... and {} more problem(s)", self.dropped));
        }
        self.list
    }
}

async fn load_columns(pool: &SqlitePool, table: &str) -> BackupResult<Vec<ColumnInfo>> {
    let rows =
        sqlx::query("SELECT name, \"notnull\", dflt_value FROM pragma_table_info(?1) ORDER BY cid")
            .bind(table)
            .fetch_all(pool)
            .await?;
    rows.iter()
        .map(|r| {
            Ok(ColumnInfo {
                name: r.try_get("name")?,
                not_null: r.try_get::<i64, _>("notnull")? != 0,
                has_default: r.try_get::<Option<String>, _>("dflt_value")?.is_some(),
            })
        })
        .collect()
}

async fn load_foreign_keys(pool: &SqlitePool, table: &str) -> BackupResult<Vec<ForeignKey>> {
    let rows = sqlx::query(
        "SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq",
    )
    .bind(table)
    .fetch_all(pool)
    .await?;
    let mut keys: BTreeMap<i64, ForeignKey> = BTreeMap::new();
    for r in &rows {
        let id: i64 = r.try_get("id")?;
        let ref_table: String = r.try_get("table")?;
        let from: String = r.try_get("from")?;
        // A NULL "to" means "the parent's primary key"; every such key in the bundled tables is `id`.
        let to: Option<String> = r.try_get("to")?;
        let key = keys.entry(id).or_insert_with(|| ForeignKey {
            columns: Vec::new(),
            ref_table,
            ref_columns: Vec::new(),
        });
        key.columns.push(from);
        key.ref_columns.push(to.unwrap_or_else(|| "id".to_string()));
    }
    Ok(keys.into_values().collect())
}

fn validate_rows(
    spec: &CompanyTable,
    rows: &[Value],
    columns: &[ColumnInfo],
    company_id: &str,
    id_map: &HashMap<String, String>,
    problems: &mut Problems,
) {
    let known: HashSet<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    for (i, row) in rows.iter().enumerate() {
        let at = format!("{}[{i}]", spec.name);
        let Some(object) = row.as_object() else {
            problems.add(format!("{at}: not an object"));
            continue;
        };
        for (column, value) in object {
            if !known.contains(column.as_str()) {
                problems.add(format!(
                    "{at}: unknown column {column:?} (the bundle may come from a newer version)"
                ));
            }
            if !matches!(value, Value::Null | Value::String(_) | Value::Number(_)) {
                problems.add(format!(
                    "{at}.{column}: only strings, numbers and null are allowed"
                ));
            }
        }
        for column in columns {
            let serial = Some(column.name.as_str()) == spec.serial_column;
            if column.not_null
                && !column.has_default
                && !serial
                && object.get(&column.name).is_none_or(Value::is_null)
            {
                problems.add(format!(
                    "{at}: required column {:?} is missing",
                    column.name
                ));
            }
        }
        // A row may only belong to the bundle's own company...
        if spec.name != "companies"
            && let Some(value) = object.get("company_id")
            && value.as_str() != Some(company_id)
        {
            problems.add(format!(
                "{at}: company_id does not match the bundle's company"
            ));
        }
        // ...and a memory only to something the bundle itself defines.
        if spec.name == "memories" {
            let scope = object
                .get("scope_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !id_map.contains_key(&scope.to_ascii_lowercase()) {
                problems.add(format!(
                    "{at}: scope_id does not refer to anything in the bundle"
                ));
            }
        }
    }
}

/// Every foreign key of a bundled row must resolve to a row of the bundle.
fn validate_foreign_keys(
    spec: &CompanyTable,
    rows: &[Value],
    foreign_keys: &[ForeignKey],
    tables: &BTreeMap<String, Vec<Value>>,
    problems: &mut Problems,
) {
    for key in foreign_keys {
        let tuple = |row: &Value, columns: &[String]| -> Option<Vec<String>> {
            columns
                .iter()
                .map(|c| match row.get(c) {
                    Some(Value::String(s)) => Some(s.to_ascii_lowercase()),
                    Some(Value::Number(n)) => Some(n.to_string()),
                    _ => None,
                })
                .collect()
        };
        let targets: HashSet<Vec<String>> = tables
            .get(&key.ref_table)
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| tuple(r, &key.ref_columns))
                    .collect()
            })
            .unwrap_or_default();
        for (i, row) in rows.iter().enumerate() {
            // A key with a NULL part is not enforced by SQLite either.
            let Some(value) = tuple(row, &key.columns) else {
                continue;
            };
            if !targets.contains(&value) {
                problems.add(format!(
                    "{}[{i}]: {} refers to a row of {} that is not in the bundle",
                    spec.name,
                    key.columns.join("+"),
                    key.ref_table
                ));
            }
        }
    }
}
