//! Rendering a [`Report`] to Markdown, CSV and JSON.
//!
//! Renderers only format what the report holds. They add no numbers and no
//! claims of their own.

use super::table::{Cell, Table, format_duration, format_money, format_percent};
use super::{Report, ReportSection};
use crate::error::AnalyticsResult;
use chrono::SecondsFormat;
use serde::{Deserialize, Serialize};

/// One CSV document, for one table of a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvFile {
    /// `<section>_<table>.csv`
    pub name: String,
    pub content: String,
}

/// The complete report as pretty-printed JSON (structured data, per-section
/// notes on basis and coverage, and the definition it was built from).
pub fn to_json(report: &Report) -> AnalyticsResult<String> {
    Ok(serde_json::to_string_pretty(report)?)
}

fn md_cell(cell: &Cell) -> String {
    let raw = match cell {
        Cell::Text(s) => s.clone(),
        Cell::Int(i) => i.to_string(),
        Cell::Number(n) => trim_number(*n, 2),
        Cell::Money(m) => format_money(*m),
        Cell::Percent(p) => format_percent(*p),
        Cell::Duration(s) => format_duration(*s),
        Cell::Bool(b) => if *b { "yes" } else { "no" }.to_string(),
        Cell::Time(t) => t.format("%Y-%m-%d %H:%M UTC").to_string(),
        Cell::Unknown => "unknown".to_string(),
    };
    escape_md(&raw)
}

/// Escape what would break a Markdown table cell.
pub fn escape_md(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

fn trim_number(n: f64, decimals: usize) -> String {
    let s = format!("{n:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn md_table(out: &mut String, t: &Table) {
    out.push_str(&format!("**{}**\n\n", escape_md(&t.title)));
    if t.rows.is_empty() {
        out.push_str("_No rows: nothing was recorded for this table in the selection._\n\n");
        return;
    }
    let header: Vec<String> = t.columns.iter().map(|c| escape_md(c)).collect();
    out.push_str(&format!("| {} |\n", header.join(" | ")));
    out.push_str(&format!("|{}\n", " --- |".repeat(t.columns.len())));
    for row in &t.rows {
        let cells: Vec<String> = row.iter().map(md_cell).collect();
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    out.push('\n');
}

fn md_section(out: &mut String, s: &ReportSection) {
    out.push_str(&format!("## {}\n\n", s.title));
    for line in &s.narrative {
        out.push_str(line);
        out.push_str("\n\n");
    }
    for t in &s.tables {
        md_table(out, t);
    }
    if !s.notes.is_empty() {
        out.push_str("_Basis and coverage_\n\n");
        for n in &s.notes {
            out.push_str(&format!("- {n}\n"));
        }
        out.push('\n');
    }
}

pub fn to_markdown(report: &Report) -> String {
    let mut out = format!("# {}\n\n", report.title);
    out.push_str(&format!(
        "Period: {}  \nGenerated: {}\n\n",
        report.range.label(),
        report.generated_at.format("%Y-%m-%d %H:%M UTC")
    ));
    out.push_str(
        "Every figure below is computed from recorded data. \"unknown\" means the value was not \
         recorded; \"at least\" marks a subtotal over the records that carry a value.\n\n",
    );
    for s in &report.sections {
        md_section(&mut out, s);
    }
    out
}

fn csv_cell(cell: &Cell) -> String {
    match cell {
        Cell::Text(s) => s.clone(),
        Cell::Int(i) => i.to_string(),
        Cell::Number(n) | Cell::Money(n) | Cell::Percent(n) | Cell::Duration(n) => {
            trim_number(*n, 6)
        }
        Cell::Bool(b) => b.to_string(),
        Cell::Time(t) => t.to_rfc3339_opts(SecondsFormat::Secs, true),
        Cell::Unknown => "unknown".to_string(),
    }
}

/// RFC 4180 field escaping: a field containing a quote, comma, CR or LF is
/// wrapped in quotes with inner quotes doubled. A text field that a
/// spreadsheet would run as a formula (leading `=`, `+`, `-`, `@`, tab or CR)
/// is prefixed with an apostrophe.
pub fn escape_csv(field: &str, is_text: bool) -> String {
    let guarded;
    let field = if is_text && field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        guarded = format!("'{field}");
        guarded.as_str()
    } else {
        field
    };
    if field.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

pub fn table_to_csv(t: &Table) -> String {
    let mut out = String::new();
    let header: Vec<String> = t.columns.iter().map(|c| escape_csv(c, true)).collect();
    out.push_str(&header.join(","));
    out.push_str("\r\n");
    for row in &t.rows {
        let cells: Vec<String> = row
            .iter()
            .map(|c| escape_csv(&csv_cell(c), matches!(c, Cell::Text(_))))
            .collect();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out
}

/// One CSV file per table of the report.
pub fn to_csv(report: &Report) -> Vec<CsvFile> {
    report
        .sections
        .iter()
        .flat_map(|s| {
            s.tables.iter().map(move |t| CsvFile {
                name: format!("{}_{}.csv", s.kind.code(), t.name),
                content: table_to_csv(t),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escaping_follows_rfc_4180() {
        assert_eq!(escape_csv("plain", true), "plain");
        assert_eq!(escape_csv("a,b", true), "\"a,b\"");
        assert_eq!(escape_csv("say \"hi\"", true), "\"say \"\"hi\"\"\"");
        assert_eq!(escape_csv("line1\nline2", true), "\"line1\nline2\"");
        assert_eq!(escape_csv("cr\rhere", true), "\"cr\rhere\"");
        assert_eq!(escape_csv("", true), "");
    }

    #[test]
    fn csv_text_cannot_become_a_formula_but_numbers_stay_numbers() {
        assert_eq!(escape_csv("=SUM(A1:A9)", true), "'=SUM(A1:A9)");
        assert_eq!(escape_csv("@cmd", true), "'@cmd");
        assert_eq!(escape_csv("-12.5", false), "-12.5");
        assert_eq!(escape_csv("+1,\"x\"", true), "\"'+1,\"\"x\"\"\"");
    }

    #[test]
    fn csv_table_has_header_rows_and_unknowns() {
        let mut t = Table::new("usage", "Usage", &["model", "cost, usd", "share"]);
        t.push(vec![
            Cell::text("gpt \"x\", large"),
            Cell::Money(1.5),
            Cell::Percent(0.25),
        ]);
        t.push(vec![
            Cell::text("local\nmodel"),
            Cell::Unknown,
            Cell::Unknown,
        ]);
        let csv = table_to_csv(&t);
        assert_eq!(
            csv,
            "model,\"cost, usd\",share\r\n\"gpt \"\"x\"\", large\",1.5,0.25\r\n\"local\nmodel\",unknown,unknown\r\n"
        );
    }

    #[test]
    fn markdown_cells_are_escaped_and_formatted() {
        assert_eq!(md_cell(&Cell::text("a|b\nc")), "a\\|b c");
        assert_eq!(md_cell(&Cell::Money(3.0)), "$3.00");
        assert_eq!(md_cell(&Cell::Percent(0.125)), "12.5%");
        assert_eq!(md_cell(&Cell::Unknown), "unknown");
        assert_eq!(md_cell(&Cell::Number(2.50)), "2.5");
        assert_eq!(md_cell(&Cell::Int(100)), "100");
    }
}
