//! Money, tokens and the figures callers pass in.
//!
//! Caps are stored as integer minor units plus an ISO 4217 currency. Spend is
//! compared in *micros* (millionths of the major unit) because a single model
//! request often costs a fraction of a cent. Recorded costs
//! (`model_usage.cost_usd`) are US dollars, and no exchange rates are kept, so
//! only [`RECORDED_CURRENCY`] can be capped.

use crate::error::{BudgetError, BudgetResult};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The currency `model_usage.cost_usd` is recorded in.
pub const RECORDED_CURRENCY: &str = "USD";

/// Micros per minor unit of [`RECORDED_CURRENCY`] (cents: 10^6 / 10^2).
const MICROS_PER_MINOR: i64 = 10_000;

/// An ISO 4217 currency code: three upper-case ASCII letters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Currency(String);

impl Currency {
    pub fn new(code: &str) -> BudgetResult<Self> {
        if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
            Ok(Self(code.to_string()))
        } else {
            Err(BudgetError::Invalid(format!(
                "{code:?} is not an ISO 4217 currency code (three upper-case letters)"
            )))
        }
    }
    pub fn usd() -> Self {
        Self(RECORDED_CURRENCY.to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Micros per minor unit, for the currencies spend can be compared in.
    pub(crate) fn micros_per_minor(&self) -> BudgetResult<i64> {
        if self.0 == RECORDED_CURRENCY {
            Ok(MICROS_PER_MINOR)
        } else {
            Err(BudgetError::UnsupportedCurrency {
                requested: self.0.clone(),
                recorded: RECORDED_CURRENCY,
            })
        }
    }
}

impl TryFrom<String> for Currency {
    type Error = BudgetError;
    fn try_from(s: String) -> BudgetResult<Self> {
        Self::new(&s)
    }
}
impl From<Currency> for String {
    fn from(c: Currency) -> String {
        c.0
    }
}
impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An amount in minor units (cents for USD).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    pub minor: i64,
    pub currency: Currency,
}

impl Money {
    pub fn new(minor: i64, currency: Currency) -> BudgetResult<Self> {
        if minor < 0 {
            return Err(BudgetError::Invalid(format!(
                "an amount cannot be negative ({minor})"
            )));
        }
        Ok(Self { minor, currency })
    }
    pub fn usd_cents(cents: i64) -> BudgetResult<Self> {
        Self::new(cents, Currency::usd())
    }
    pub(crate) fn to_micros(&self) -> BudgetResult<i64> {
        // The fields are public, so a deserialised amount may skip `new`.
        if self.minor < 0 {
            return Err(BudgetError::Invalid(format!(
                "an amount cannot be negative ({})",
                self.minor
            )));
        }
        self.minor
            .checked_mul(self.currency.micros_per_minor()?)
            .ok_or_else(|| BudgetError::Invalid(format!("amount {} is too large", self.minor)))
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{:02} {}",
            self.minor / 100,
            self.minor % 100,
            self.currency
        )
    }
}

/// Convert a recorded or estimated US dollar figure to micros, rounding up so
/// spend is never under-counted.
pub fn usd_to_micros(usd: f64) -> BudgetResult<i64> {
    if !usd.is_finite() || usd < 0.0 {
        return Err(BudgetError::Invalid(format!(
            "a cost must be a finite, non-negative amount, not {usd}"
        )));
    }
    let micros = (usd * 1_000_000.0).ceil();
    if micros > i64::MAX as f64 {
        return Err(BudgetError::Invalid(format!("cost {usd} is too large")));
    }
    Ok(micros as i64)
}

/// Format micros of the recorded currency, e.g. `"12.34 USD"` (rounded up to
/// the cent so a display never understates spend).
pub fn format_micros(micros: i64) -> String {
    let cents =
        micros.div_euclid(MICROS_PER_MINOR) + i64::from(micros.rem_euclid(MICROS_PER_MINOR) != 0);
    format!("{}.{:02} {}", cents / 100, cents % 100, RECORDED_CURRENCY)
}

/// What a cap measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Money,
    /// Input plus output tokens.
    Tokens,
}

impl Metric {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Money => "money",
            Self::Tokens => "tokens",
        }
    }
    pub(crate) fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "money" => Ok(Self::Money),
            "tokens" => Ok(Self::Tokens),
            o => Err(BudgetError::Corrupt(format!("unknown metric {o:?}"))),
        }
    }
}

/// The size of a cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "metric", rename_all = "snake_case")]
pub enum Limit {
    Money { amount: Money },
    Tokens { tokens: u64 },
}

impl Limit {
    pub fn metric(&self) -> Metric {
        match self {
            Self::Money { .. } => Metric::Money,
            Self::Tokens { .. } => Metric::Tokens,
        }
    }
    /// The limit in comparison units: micros for money, tokens for tokens.
    pub(crate) fn units(&self) -> BudgetResult<i64> {
        match self {
            Self::Money { amount } => amount.to_micros(),
            Self::Tokens { tokens } => i64::try_from(*tokens)
                .map_err(|_| BudgetError::Invalid(format!("token cap {tokens} is too large"))),
        }
    }
    /// The stored integer (minor units or tokens).
    pub(crate) fn stored_amount(&self) -> BudgetResult<i64> {
        match self {
            Self::Money { amount } => Ok(amount.minor),
            Self::Tokens { .. } => self.units(),
        }
    }
    pub(crate) fn currency(&self) -> Option<&Currency> {
        match self {
            Self::Money { amount } => Some(&amount.currency),
            Self::Tokens { .. } => None,
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Money { amount } => amount.fmt(f),
            Self::Tokens { tokens } => write!(f, "{tokens} tokens"),
        }
    }
}

/// Render an amount in comparison units for messages.
pub(crate) fn format_units(metric: Metric, units: i64) -> String {
    match metric {
        Metric::Money => format_micros(units),
        Metric::Tokens => format!("{units} tokens"),
    }
}

/// What the next model call, or a whole run, is expected to cost.
///
/// `cost_micros` is `None` when the model has no known price: that is
/// *unpriced*, never zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Estimate {
    pub cost_micros: Option<i64>,
    pub tokens: u64,
}

impl Estimate {
    /// From the router's estimate (`estimated_cost_usd`, `None` = unknown price).
    pub fn from_usd(cost_usd: Option<f64>, tokens: u64) -> BudgetResult<Self> {
        Ok(Self {
            cost_micros: cost_usd.map(usd_to_micros).transpose()?,
            tokens,
        })
    }
    pub(crate) fn tokens_i64(&self) -> BudgetResult<i64> {
        i64::try_from(self.tokens).map_err(|_| {
            BudgetError::Invalid(format!("token estimate {} is too large", self.tokens))
        })
    }
    pub(crate) fn validate(&self) -> BudgetResult<()> {
        if matches!(self.cost_micros, Some(c) if c < 0) {
            return Err(BudgetError::Invalid(
                "a cost estimate cannot be negative".into(),
            ));
        }
        self.tokens_i64().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_codes_are_validated() {
        assert!(Currency::new("USD").is_ok());
        assert!(Currency::new("usd").is_err());
        assert!(Currency::new("US").is_err());
        assert!(Currency::new("EURO").is_err());
        let json = serde_json::to_string(&Currency::usd()).unwrap();
        assert_eq!(json, "\"USD\"");
        assert!(serde_json::from_str::<Currency>("\"x\"").is_err());
    }

    #[test]
    fn only_the_recorded_currency_converts() {
        assert_eq!(
            Money::usd_cents(250).unwrap().to_micros().unwrap(),
            2_500_000
        );
        let eur = Money::new(100, Currency::new("EUR").unwrap()).unwrap();
        assert!(matches!(
            eur.to_micros(),
            Err(BudgetError::UnsupportedCurrency { .. })
        ));
        assert!(Money::usd_cents(-1).is_err());
        assert!(Money::usd_cents(i64::MAX).unwrap().to_micros().is_err());
        // A deserialised amount skips `new` but is still refused.
        let neg: Limit =
            serde_json::from_str(r#"{"metric":"money","amount":{"minor":-5,"currency":"USD"}}"#)
                .unwrap();
        assert!(matches!(neg.units(), Err(BudgetError::Invalid(_))));
    }

    #[test]
    fn costs_round_up_to_the_micro() {
        assert_eq!(usd_to_micros(0.0).unwrap(), 0);
        assert_eq!(usd_to_micros(0.0000001).unwrap(), 1);
        assert_eq!(usd_to_micros(1.5).unwrap(), 1_500_000);
        assert!(usd_to_micros(-0.01).is_err());
        assert!(usd_to_micros(f64::NAN).is_err());
        assert!(usd_to_micros(f64::INFINITY).is_err());
    }

    #[test]
    fn formatting_never_understates() {
        assert_eq!(format_micros(0), "0.00 USD");
        assert_eq!(format_micros(1), "0.01 USD");
        assert_eq!(format_micros(12_340_000), "12.34 USD");
        assert_eq!(Money::usd_cents(1205).unwrap().to_string(), "12.05 USD");
        assert_eq!(format_units(Metric::Tokens, 7), "7 tokens");
    }

    #[test]
    fn estimates_keep_unknown_prices_unknown() {
        let e = Estimate::from_usd(None, 10).unwrap();
        assert_eq!(e.cost_micros, None);
        let e = Estimate::from_usd(Some(0.25), 10).unwrap();
        assert_eq!(e.cost_micros, Some(250_000));
        assert!(Estimate::from_usd(Some(-1.0), 0).is_err());
        assert!(
            Estimate {
                cost_micros: None,
                tokens: u64::MAX
            }
            .validate()
            .is_err()
        );
    }
}
