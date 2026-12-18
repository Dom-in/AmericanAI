//! The typed foundation every figure is built on.
//!
//! A number without provenance is not a measurement. [`Measured`] carries the
//! value (or its absence), how it was obtained ([`Basis`]) and how complete
//! the inputs were ([`Coverage`]). Nothing in this crate returns a bare number
//! for something that could be unknown.

use serde::{Deserialize, Serialize};

/// How a figure was obtained.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Basis {
    /// Taken verbatim from a provider response that was recorded.
    ProviderReported,
    /// Computed by this crate from `records` stored rows.
    Computed { records: u64 },
    /// A value the user typed in (budgets, limits).
    UserEntered,
    /// Not known, with the reason.
    Unknown { reason: String },
}

/// How complete the inputs of a figure were: `known` of `total` `unit`s
/// carried the value that was needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub known: u64,
    pub total: u64,
    /// What is being counted, plural: "requests", "tasks", "seconds".
    pub unit: String,
    /// Anything else a reader needs to interpret the figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Coverage {
    pub fn new(known: u64, total: u64, unit: &str) -> Self {
        Self {
            known,
            total,
            unit: unit.to_string(),
            note: None,
        }
    }

    /// Every one of `total` inputs was usable.
    pub fn complete(total: u64, unit: &str) -> Self {
        Self::new(total, total, unit)
    }

    /// There were no inputs at all.
    pub fn none(unit: &str) -> Self {
        Self::new(0, 0, unit)
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// True when at least one input existed and none was missing.
    pub fn is_complete(&self) -> bool {
        self.total > 0 && self.known == self.total
    }

    /// Share of inputs that were usable; `None` when there were no inputs.
    pub fn fraction(&self) -> Option<f64> {
        (self.total > 0).then(|| self.known as f64 / self.total as f64)
    }

    /// "known for 41 of 57 requests".
    pub fn describe(&self) -> String {
        let base = format!("known for {} of {} {}", self.known, self.total, self.unit);
        match &self.note {
            Some(n) => format!("{base}; {n}"),
            None => base,
        }
    }
}

/// A figure together with its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measured<T> {
    /// `None` when the figure is unknown. Never a placeholder.
    pub value: Option<T>,
    pub basis: Basis,
    pub coverage: Coverage,
    /// The value is a subtotal over the inputs that were known: the true
    /// figure is at least this, not equal to it.
    #[serde(default)]
    pub lower_bound: bool,
}

impl<T> Measured<T> {
    /// Computed from `records` rows, all of which were usable.
    pub fn computed(value: T, records: u64, unit: &str) -> Self {
        Self {
            value: Some(value),
            basis: Basis::Computed { records },
            coverage: Coverage::complete(records, unit),
            lower_bound: false,
        }
    }

    /// Computed from the `coverage.known` usable rows out of `coverage.total`.
    pub fn computed_with(value: T, coverage: Coverage) -> Self {
        Self {
            value: Some(value),
            basis: Basis::Computed {
                records: coverage.known,
            },
            coverage,
            lower_bound: false,
        }
    }

    pub fn user_entered(value: T) -> Self {
        Self {
            value: Some(value),
            basis: Basis::UserEntered,
            coverage: Coverage::complete(1, "settings"),
            lower_bound: false,
        }
    }

    pub fn provider_reported(value: T) -> Self {
        Self {
            value: Some(value),
            basis: Basis::ProviderReported,
            coverage: Coverage::complete(1, "provider responses"),
            lower_bound: false,
        }
    }

    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::unknown_with(reason, Coverage::none("records"))
    }

    pub fn unknown_with(reason: impl Into<String>, coverage: Coverage) -> Self {
        Self {
            value: None,
            basis: Basis::Unknown {
                reason: reason.into(),
            },
            coverage,
            lower_bound: false,
        }
    }

    pub fn is_known(&self) -> bool {
        self.value.is_some()
    }

    /// The reason the figure is unknown, if it is.
    pub fn unknown_reason(&self) -> Option<&str> {
        match &self.basis {
            Basis::Unknown { reason } => Some(reason),
            _ => None,
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Measured<U> {
        Measured {
            value: self.value.map(f),
            basis: self.basis,
            coverage: self.coverage,
            lower_bound: self.lower_bound,
        }
    }
}

impl<T> Measured<T> {
    /// A sum where some inputs may be missing.
    ///
    /// * no inputs at all            -> unknown (a sum of nothing is not "0")
    /// * inputs exist, none usable   -> unknown, coverage says 0 of N
    /// * some usable                 -> the known subtotal, flagged as a lower bound
    /// * all usable                  -> the exact total
    pub fn sum(subtotal: T, coverage: Coverage, what: &str) -> Self {
        if coverage.total == 0 {
            let reason = format!("no {} recorded in this selection", coverage.unit);
            return Self::unknown_with(reason, coverage);
        }
        if coverage.known == 0 {
            let reason = format!(
                "{what} was not recorded for any of the {} {}",
                coverage.total, coverage.unit
            );
            return Self::unknown_with(reason, coverage);
        }
        let lower_bound = coverage.known < coverage.total;
        Self {
            value: Some(subtotal),
            basis: Basis::Computed {
                records: coverage.known,
            },
            coverage,
            lower_bound,
        }
    }
}

impl Measured<u64> {
    /// A count of stored rows. Zero rows is a real answer ("none recorded"),
    /// and is labelled as computed from zero records.
    pub fn count(n: u64, unit: &str) -> Self {
        Self::computed(n, n, unit)
    }
}

impl Measured<f64> {
    /// `numerator / denominator` over `denominator` records; unknown when the
    /// denominator is zero (never 0%, never a division by zero).
    pub fn ratio(numerator: u64, denominator: u64, unit: &str) -> Self {
        if denominator == 0 {
            return Self::unknown_with(
                format!("no {unit} recorded in this selection"),
                Coverage::none(unit),
            );
        }
        Self::computed(numerator as f64 / denominator as f64, denominator, unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sum_of_nothing_is_unknown_not_zero() {
        let m = Measured::sum(0.0, Coverage::none("requests"), "cost");
        assert_eq!(m.value, None);
        assert!(
            m.unknown_reason()
                .is_some_and(|r| r.contains("no requests"))
        );
        assert!(!m.lower_bound);
    }

    #[test]
    fn sum_with_no_usable_input_is_unknown_with_coverage() {
        let m = Measured::sum(0.0, Coverage::new(0, 7, "requests"), "cost");
        assert_eq!(m.value, None);
        assert_eq!(m.coverage.total, 7);
        assert!(
            m.unknown_reason()
                .is_some_and(|r| r.contains("any of the 7"))
        );
    }

    #[test]
    fn partial_sum_is_a_lower_bound() {
        let m = Measured::sum(12.5, Coverage::new(41, 57, "requests"), "cost");
        assert_eq!(m.value, Some(12.5));
        assert!(m.lower_bound);
        assert_eq!(m.basis, Basis::Computed { records: 41 });
        assert_eq!(m.coverage.describe(), "known for 41 of 57 requests");
    }

    #[test]
    fn full_sum_is_exact() {
        let m = Measured::sum(3.0, Coverage::new(5, 5, "requests"), "cost");
        assert_eq!(m.value, Some(3.0));
        assert!(!m.lower_bound);
        assert!(m.coverage.is_complete());
    }

    #[test]
    fn ratio_never_divides_by_zero() {
        assert_eq!(Measured::ratio(0, 0, "requests").value, None);
        assert_eq!(Measured::ratio(1, 4, "requests").value, Some(0.25));
    }

    #[test]
    fn coverage_fraction_and_completeness() {
        assert_eq!(Coverage::none("x").fraction(), None);
        assert!(!Coverage::none("x").is_complete());
        assert_eq!(Coverage::new(1, 2, "x").fraction(), Some(0.5));
    }

    #[test]
    fn serializes_with_tagged_basis() {
        let m: Measured<f64> = Measured::unknown("not recorded");
        let j = serde_json::to_value(&m).unwrap();
        assert_eq!(j["basis"]["kind"], "unknown");
        assert_eq!(j["value"], serde_json::Value::Null);
    }
}
