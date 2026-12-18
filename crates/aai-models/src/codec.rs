//! Text encodings of enums for the database (their serde snake_case names),
//! and validation of owner-entered text.

use crate::error::{CatalogError, Result};
use aai_storage::StorageError;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// The serde name of a unit enum variant, e.g. `ProviderKind::OpenAi` -> "open_ai".
pub fn enum_str<T: Serialize>(v: &T) -> Result<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(CatalogError::Storage(StorageError::Corrupt(format!(
            "expected a unit enum, got {other}"
        )))),
    }
}

/// Parse a column written by [`enum_str`]. Unknown text is reported as corrupt.
pub fn parse_enum<T: DeserializeOwned>(column: &str, s: &str) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|e| CatalogError::Storage(StorageError::Corrupt(format!("{column} {s:?}: {e}"))))
}

pub const MAX_MODEL_ID: usize = 512;
pub const MAX_TEXT: usize = 2000;

/// A trimmed, non-empty model id without control characters.
pub fn model_id(raw: &str) -> Result<String> {
    let id = raw.trim();
    if id.is_empty() {
        return Err(CatalogError::Invalid("model id is required".into()));
    }
    if id.len() > MAX_MODEL_ID {
        return Err(CatalogError::Invalid(format!(
            "model id is longer than {MAX_MODEL_ID} bytes"
        )));
    }
    if id.chars().any(char::is_control) {
        return Err(CatalogError::Invalid(
            "model id contains control characters".into(),
        ));
    }
    Ok(id.to_string())
}

/// At most `max` bytes of `s`, cut at a character boundary.
pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Optional free text: trimmed, empty becomes `None`, bounded length.
pub fn opt_text(field: &str, raw: Option<&str>) -> Result<Option<String>> {
    let Some(t) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if t.len() > MAX_TEXT {
        return Err(CatalogError::Invalid(format!(
            "{field} is longer than {MAX_TEXT} bytes"
        )));
    }
    Ok(Some(t.to_string()))
}

/// A URL that cites a source: http(s) only.
pub fn opt_url(field: &str, raw: Option<&str>) -> Result<Option<String>> {
    let url = opt_text(field, raw)?;
    if let Some(u) = &url
        && !(u.starts_with("https://") || u.starts_with("http://"))
    {
        return Err(CatalogError::Invalid(format!(
            "{field} must be an http(s) URL"
        )));
    }
    Ok(url)
}

/// A price per million tokens: finite and not negative.
pub fn price(field: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v >= 0.0 {
        Ok(v)
    } else {
        Err(CatalogError::Invalid(format!(
            "{field} must be a non-negative number"
        )))
    }
}

/// ISO 4217-shaped currency code, upper-cased.
pub fn currency(raw: &str) -> Result<String> {
    let c = raw.trim().to_ascii_uppercase();
    if c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase()) {
        Ok(c)
    } else {
        Err(CatalogError::Invalid(format!(
            "currency {raw:?} is not a three-letter code"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::ProviderKind;

    #[test]
    fn enums_round_trip_and_garbage_is_corrupt() {
        let s = enum_str(&ProviderKind::OpenAi).unwrap();
        assert_eq!(
            parse_enum::<ProviderKind>("provider", &s).unwrap(),
            ProviderKind::OpenAi
        );
        assert!(matches!(
            parse_enum::<ProviderKind>("provider", "nope"),
            Err(CatalogError::Storage(StorageError::Corrupt(_)))
        ));
    }

    #[test]
    fn validation() {
        assert_eq!(model_id("  gpt-4o ").unwrap(), "gpt-4o");
        assert!(model_id("   ").is_err());
        assert!(model_id("a\nb").is_err());
        assert!(model_id(&"x".repeat(600)).is_err());
        assert_eq!(opt_text("t", Some("  ")).unwrap(), None);
        assert!(opt_url("u", Some("ftp://x")).is_err());
        assert!(price("p", -1.0).is_err());
        assert!(price("p", f64::NAN).is_err());
        assert_eq!(currency("usd").unwrap(), "USD");
        assert!(currency("dollars").is_err());
    }
}
