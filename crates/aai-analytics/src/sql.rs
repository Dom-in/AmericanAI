//! A tiny statement builder.
//!
//! SQL text is assembled only from `&'static str` fragments, so no value can
//! ever reach the statement text; every value is bound. This is what makes the
//! `AssertSqlSafe` at the bottom true.

use crate::error::{AnalyticsError, AnalyticsResult};
use chrono::{DateTime, Utc};
use sqlx::sqlite::{SqliteArguments, SqliteRow};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone)]
enum Bind {
    Text(String),
    Int(i64),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Sql {
    text: String,
    binds: Vec<Bind>,
}

impl Sql {
    pub(crate) fn new(fragment: &'static str) -> Self {
        Self {
            text: fragment.to_string(),
            binds: Vec::new(),
        }
    }

    /// Append constant SQL.
    pub(crate) fn push(&mut self, fragment: &'static str) -> &mut Self {
        self.text.push(' ');
        self.text.push_str(fragment);
        self
    }

    /// Bind a text value for the next `?` that `push` introduced.
    pub(crate) fn bind(&mut self, value: impl Into<String>) -> &mut Self {
        self.binds.push(Bind::Text(value.into()));
        self
    }

    pub(crate) fn bind_int(&mut self, value: i64) -> &mut Self {
        self.binds.push(Bind::Int(value));
        self
    }

    /// Append constant SQL containing exactly one `?` and bind its value.
    pub(crate) fn push_bind(
        &mut self,
        fragment: &'static str,
        value: impl Into<String>,
    ) -> &mut Self {
        self.push(fragment).bind(value)
    }

    /// Append another builder (its fragments are constants too).
    pub(crate) fn append(&mut self, other: &Sql) -> &mut Self {
        self.text.push(' ');
        self.text.push_str(&other.text);
        self.binds.extend(other.binds.iter().cloned());
        self
    }

    fn query(&self) -> sqlx::query::Query<'_, sqlx::Sqlite, SqliteArguments> {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(self.text.clone()));
        for b in &self.binds {
            q = match b {
                Bind::Text(s) => q.bind(s.clone()),
                Bind::Int(i) => q.bind(*i),
            };
        }
        q
    }

    pub(crate) async fn fetch_all(&self, pool: &SqlitePool) -> AnalyticsResult<Vec<SqliteRow>> {
        Ok(self.query().fetch_all(pool).await?)
    }

    pub(crate) async fn fetch_one(&self, pool: &SqlitePool) -> AnalyticsResult<SqliteRow> {
        Ok(self.query().fetch_one(pool).await?)
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

/// Non-negative integer column (COUNT/SUM of counts) as `u64`.
pub(crate) fn get_u64(row: &SqliteRow, col: &str) -> AnalyticsResult<u64> {
    let v: Option<i64> = row.try_get(col)?;
    Ok(u64::try_from(v.unwrap_or(0)).unwrap_or(0))
}

pub(crate) fn get_opt_f64(row: &SqliteRow, col: &str) -> AnalyticsResult<Option<f64>> {
    Ok(row.try_get(col)?)
}

pub(crate) fn get_opt_string(row: &SqliteRow, col: &str) -> AnalyticsResult<Option<String>> {
    Ok(row.try_get(col)?)
}

pub(crate) fn get_string(row: &SqliteRow, col: &str) -> AnalyticsResult<String> {
    Ok(row.try_get(col)?)
}

/// A required timestamp column. A value that does not parse is an error.
pub(crate) fn get_ts(
    row: &SqliteRow,
    col: &str,
    table: &'static str,
) -> AnalyticsResult<DateTime<Utc>> {
    let s: String = row.try_get(col)?;
    parse_ts(&s, table)
}

pub(crate) fn get_opt_ts(
    row: &SqliteRow,
    col: &str,
    table: &'static str,
) -> AnalyticsResult<Option<DateTime<Utc>>> {
    let s: Option<String> = row.try_get(col)?;
    s.as_deref().map(|s| parse_ts(s, table)).transpose()
}

pub(crate) fn parse_ts(s: &str, table: &'static str) -> AnalyticsResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| AnalyticsError::corrupt(table, format!("timestamp {s:?}: {e}")))
}
