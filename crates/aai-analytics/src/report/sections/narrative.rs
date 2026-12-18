//! Shared sentence and cell helpers used by several sections.

use super::*;

pub(super) fn describe_basis<T>(label: &str, m: &Measured<T>) -> String {
    let how = match &m.basis {
        Basis::ProviderReported => "reported by the provider".to_string(),
        Basis::Computed { records } => format!("computed from {records} record(s)"),
        Basis::UserEntered => "entered by the user".to_string(),
        Basis::Unknown { reason } => return format!("{label}: unknown - {reason}."),
    };
    let bound = if m.lower_bound {
        "; a lower bound, not a total"
    } else {
        ""
    };
    format!("{label}: {how}; {}{bound}.", m.coverage.describe())
}

/// "Recorded cost: at least $12.34 (known for 41 of 57 requests)."
pub(super) fn say_money(label: &str, m: &Measured<f64>) -> String {
    match (m.value, m.unknown_reason()) {
        (Some(v), _) if m.lower_bound => format!(
            "{label}: at least {} - a lower bound, because the value is {}.",
            format_money(v),
            m.coverage.describe()
        ),
        (Some(v), _) => format!("{label}: {} ({}).", format_money(v), m.coverage.describe()),
        (None, Some(reason)) => format!("{label}: unknown - {reason}."),
        (None, None) => format!("{label}: unknown."),
    }
}

pub(super) fn completion_cells(c: &Measured<Completion>) -> [Cell; 2] {
    match &c.value {
        Some(c) => [
            Cell::Percent(c.percent / 100.0),
            Cell::text(basis_label(c.basis)),
        ],
        None => [Cell::Unknown, Cell::Unknown],
    }
}

pub(super) fn basis_label(b: ProgressBasis) -> &'static str {
    match b {
        ProgressBasis::Effort => "effort-weighted",
        ProgressBasis::TaskCount => "task count",
    }
}

pub(super) fn say_completion(subject: &str, c: &Measured<Completion>) -> String {
    match (&c.value, c.unknown_reason()) {
        (Some(v), _) => format!(
            "{subject}: {} complete ({} of {} by {}).",
            format_percent(v.percent / 100.0),
            trim(v.done),
            trim(v.total),
            basis_label(v.basis)
        ),
        (None, reason) => format!(
            "{subject}: no completion percentage - {}.",
            reason.unwrap_or("nothing to measure")
        ),
    }
}

pub(super) fn trim(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n:.2}")
    }
}

pub(super) fn say_projection(label: &str, p: &Projection) -> String {
    let fmt = |v: f64| {
        if p.unit == "usd" {
            format_money(v)
        } else {
            format!("{v:.1} {}", p.unit)
        }
    };
    match (p.value, &p.withheld) {
        (Some(v), _) => {
            let range = match (p.low, p.high) {
                (Some(lo), Some(hi)) => format!(", range {} to {}", fmt(lo), fmt(hi)),
                (Some(lo), None) => format!(", range from {} with no upper bound", fmt(lo)),
                _ => String::new(),
            };
            let bound = if p.inputs_are_lower_bound {
                " It is built on a lower bound and understates."
            } else {
                ""
            };
            format!(
                "{label}: {}{range}. This is a projection, not a measurement (method: {}; {} complete period(s) observed).{bound}",
                fmt(v),
                p.method,
                p.samples
            )
        }
        (None, Some(why)) => format!("{label}: no projection - {why}."),
        (None, None) => format!("{label}: no projection - the observed rate is zero."),
    }
}

pub(super) fn usage_columns(first: &str) -> Vec<&str> {
    vec![
        first,
        "requests",
        "failed",
        "error_rate",
        "input_tokens",
        "output_tokens",
        "cost_usd",
        "cost_is_lower_bound",
        "cost_coverage",
        "local_model_requests",
    ]
}

pub(super) fn usage_cells(label: Cell, f: &UsageFigures) -> Vec<Cell> {
    vec![
        label,
        Cell::measured_count(&f.requests),
        Cell::measured_count(&f.failed),
        Cell::percent(&f.error_rate),
        Cell::measured_count(&f.input_tokens),
        Cell::measured_count(&f.output_tokens),
        Cell::money(&f.cost_usd),
        Cell::Bool(f.cost_usd.lower_bound),
        Cell::coverage(&f.cost_usd),
        Cell::measured_count(&f.local_requests),
    ]
}

pub(super) fn row_label(r: &UsageRow, none: &str) -> Cell {
    let base = r
        .label
        .clone()
        .or_else(|| r.key.clone())
        .unwrap_or_else(|| none.to_string());
    match &r.model {
        Some(m) => Cell::Text(format!("{base} / {m}")),
        None => Cell::Text(base),
    }
}

pub(super) fn usage_notes(b: &mut Builder, f: &UsageFigures) {
    b.basis("Requests", &f.requests);
    b.basis("Input tokens", &f.input_tokens);
    b.basis("Output tokens", &f.output_tokens);
    b.basis("Cost", &f.cost_usd);
    if f.local_requests.value.unwrap_or(0) > 0 {
        b.note(format!(
            "{} request(s) went to local models and are recorded with no API cost. Hardware and \
             electricity are not tracked, so this is not a statement that they were free.",
            f.local_requests.value.unwrap_or(0)
        ));
    }
}

pub(super) fn say_usage(b: &mut Builder, f: &UsageFigures) {
    let requests = f.requests.value.unwrap_or(0);
    if requests == 0 {
        b.say("No model requests were recorded in this selection.");
        return;
    }
    let failed = f.failed.value.unwrap_or(0);
    let rate = f
        .error_rate
        .value
        .map_or_else(String::new, |r| format!(" ({})", format_percent(r)));
    b.say(format!(
        "{requests} model request(s) were recorded; {failed} failed{rate}."
    ));
    b.say(say_money("Recorded cost", &f.cost_usd));
}
