//! Reading columns. A missing or mistyped column, or a timestamp that does
//! not parse, is an error: nothing is defaulted.

use crate::error::{DigestError, DigestResult};
use crate::model::{Count, Named};
use aai_storage::sqlx::Row;
use aai_storage::sqlx::sqlite::SqliteRow;
use chrono::{DateTime, Utc};

pub fn text(row: &SqliteRow, col: &str) -> DigestResult<String> {
    Ok(row.try_get::<String, _>(col)?)
}

pub fn opt_text(row: &SqliteRow, col: &str) -> DigestResult<Option<String>> {
    Ok(row.try_get::<Option<String>, _>(col)?)
}

pub fn opt_i64(row: &SqliteRow, col: &str) -> DigestResult<Option<i64>> {
    Ok(row.try_get::<Option<i64>, _>(col)?)
}

pub fn opt_f64(row: &SqliteRow, col: &str) -> DigestResult<Option<f64>> {
    Ok(row.try_get::<Option<f64>, _>(col)?)
}

/// A non-negative integer count.
pub fn count(row: &SqliteRow, col: &str) -> DigestResult<u64> {
    let n = row.try_get::<i64, _>(col)?;
    u64::try_from(n).map_err(|_| DigestError::Corrupt(format!("negative count {n} in {col}")))
}

pub fn time(row: &SqliteRow, col: &str) -> DigestResult<DateTime<Utc>> {
    Ok(aai_storage::parse_ts(&text(row, col)?)?)
}

/// A company or employee from an id column and a name column.
pub fn named(row: &SqliteRow, id_col: &str, name_col: &str) -> DigestResult<Option<Named>> {
    let name = opt_text(row, name_col)?;
    Ok(opt_text(row, id_col)?.map(|id| Named { id, name }))
}

/// A count of `n` rows read with a `LIMIT cap`.
pub fn capped(n: u64, cap: u32) -> Count {
    Count {
        count: n,
        capped: n >= u64::from(cap),
    }
}

/// The first line of a text, at most `max` characters, for titles.
pub fn headline(s: &str, max: usize) -> String {
    let line = s.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        return line.to_string();
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headline_keeps_the_first_line_and_cuts_on_characters() {
        assert_eq!(headline("  hello\nworld", 80), "hello");
        assert_eq!(headline("ééééé", 3), "éé…");
        assert_eq!(headline("", 10), "");
    }

    #[test]
    fn a_count_at_its_cap_is_marked() {
        assert!(capped(10, 10).capped);
        assert!(!capped(9, 10).capped);
    }
}
