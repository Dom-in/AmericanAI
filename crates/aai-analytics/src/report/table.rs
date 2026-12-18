//! Tabular report data and the cells it is made of.

use crate::measured::Measured;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// One value of a report table. The variant says what the number *is*, so
/// each renderer can format it properly (Markdown for people, CSV for tools).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v", rename_all = "snake_case")]
pub enum Cell {
    Text(String),
    Int(i64),
    Number(f64),
    /// US dollars.
    Money(f64),
    /// A fraction, 0.25 = 25%.
    Percent(f64),
    /// Seconds.
    Duration(f64),
    Bool(bool),
    Time(DateTime<Utc>),
    /// Not known. Rendered as the word "unknown", never as zero or blank.
    Unknown,
}

impl Cell {
    pub fn text(s: impl Into<String>) -> Self {
        Cell::Text(s.into())
    }

    pub fn opt_text(s: Option<impl Into<String>>) -> Self {
        s.map_or(Cell::Unknown, |s| Cell::Text(s.into()))
    }

    pub fn count(n: u64) -> Self {
        Cell::Int(i64::try_from(n).unwrap_or(i64::MAX))
    }

    pub fn measured_count(m: &Measured<u64>) -> Self {
        m.value.map_or(Cell::Unknown, Cell::count)
    }

    pub fn money(m: &Measured<f64>) -> Self {
        m.value.map_or(Cell::Unknown, Cell::Money)
    }

    pub fn percent(m: &Measured<f64>) -> Self {
        m.value.map_or(Cell::Unknown, Cell::Percent)
    }

    pub fn duration(seconds: Option<f64>) -> Self {
        seconds.map_or(Cell::Unknown, Cell::Duration)
    }

    pub fn number(v: Option<f64>) -> Self {
        v.map_or(Cell::Unknown, Cell::Number)
    }

    pub fn time(t: Option<DateTime<Utc>>) -> Self {
        t.map_or(Cell::Unknown, Cell::Time)
    }

    /// "known for 41 of 57 requests", or the reason a figure is unknown.
    pub fn coverage<T>(m: &Measured<T>) -> Self {
        match m.unknown_reason() {
            Some(reason) => Cell::Text(reason.to_string()),
            None => Cell::Text(m.coverage.describe()),
        }
    }
}

/// A named table. Every row has exactly `columns.len()` cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// Machine-friendly name, unique within its report (used for CSV files).
    pub name: String,
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    pub fn new(name: &str, title: &str, columns: &[&str]) -> Self {
        Self {
            name: name.to_string(),
            title: title.to_string(),
            columns: columns.iter().map(|c| (*c).to_string()).collect(),
            rows: Vec::new(),
        }
    }

    /// Append a row, padding with `Unknown` or truncating so that the table
    /// stays rectangular.
    pub fn push(&mut self, mut row: Vec<Cell>) {
        row.resize(self.columns.len(), Cell::Unknown);
        self.rows.push(row);
    }
}

/// "2d 3h", "4h 5m", "6m 7s", "8.2s".
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "unknown".to_string();
    }
    let total = seconds.round() as u64;
    let (d, h, m, s) = (
        total / 86_400,
        total % 86_400 / 3600,
        total % 3600 / 60,
        total % 60,
    );
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else if seconds < 10.0 {
        format!("{seconds:.1}s")
    } else {
        format!("{s}s")
    }
}

/// "$12.34"; amounts under one cent keep four decimals so they do not read as zero.
pub fn format_money(usd: f64) -> String {
    if usd != 0.0 && usd.abs() < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

pub fn format_percent(fraction: f64) -> String {
    format!("{:.1}%", fraction * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_readable() {
        assert_eq!(format_duration(8.24), "8.2s");
        assert_eq!(format_duration(75.0), "1m 15s");
        assert_eq!(format_duration(3.0 * 3600.0 + 60.0), "3h 1m");
        assert_eq!(format_duration(2.0 * 86_400.0 + 3.0 * 3600.0), "2d 3h");
        assert_eq!(format_duration(f64::NAN), "unknown");
    }

    #[test]
    fn small_amounts_do_not_read_as_zero() {
        assert_eq!(format_money(12.345), "$12.35");
        assert_eq!(format_money(0.0042), "$0.0042");
        assert_eq!(format_money(0.0), "$0.00");
    }

    #[test]
    fn unknown_measures_become_unknown_cells() {
        let m: Measured<f64> = Measured::unknown("not recorded");
        assert_eq!(Cell::money(&m), Cell::Unknown);
        assert_eq!(Cell::coverage(&m), Cell::Text("not recorded".into()));
    }

    #[test]
    fn tables_stay_rectangular() {
        let mut t = Table::new("t", "T", &["a", "b"]);
        t.push(vec![Cell::Int(1)]);
        t.push(vec![Cell::Int(1), Cell::Int(2), Cell::Int(3)]);
        assert!(t.rows.iter().all(|r| r.len() == 2));
        assert_eq!(t.rows[0][1], Cell::Unknown);
    }
}
