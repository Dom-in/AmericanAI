//! Secret references.
//!
//! Server configurations never contain secret values. They contain
//! [`SecretRef`]s, which are resolved through a [`SecretLookup`] only at the
//! moment a server is launched or contacted, and only into the child
//! process's environment or the outgoing request's headers.

use crate::error::{McpError, McpResult};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// Opaque name of a secret held by the application's credential store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretRef(pub String);

impl SecretRef {
    pub fn new(reference: impl Into<String>) -> Self {
        Self(reference.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Read access to the application's credential store. The application adapts
/// its own store (the OS keyring) to this trait; this crate never writes secrets.
pub trait SecretLookup: Send + Sync {
    /// `Ok(None)` when no secret is stored under the reference.
    fn lookup(&self, reference: &SecretRef) -> Result<Option<String>, String>;
}

/// In-memory secrets, for tests and for applications that resolve up front.
#[derive(Default)]
pub struct MemorySecrets {
    map: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self, reference: impl Into<String>, value: impl Into<String>) {
        self.map.lock().insert(reference.into(), value.into());
    }
}

impl SecretLookup for MemorySecrets {
    fn lookup(&self, reference: &SecretRef) -> Result<Option<String>, String> {
        Ok(self.map.lock().get(reference.as_str()).cloned())
    }
}

/// One piece of a [`SecretTemplate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TemplatePart {
    Text { text: String },
    Secret { reference: SecretRef },
}

/// A string assembled at use time from literal text and secret references,
/// e.g. `Bearer ` + secret `github-token`. What is persisted is the recipe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretTemplate(pub Vec<TemplatePart>);

impl SecretTemplate {
    /// A literal with no secret in it.
    pub fn plain(text: impl Into<String>) -> Self {
        Self(vec![TemplatePart::Text { text: text.into() }])
    }

    /// Exactly one secret.
    pub fn secret(reference: impl Into<String>) -> Self {
        Self(vec![TemplatePart::Secret {
            reference: SecretRef::new(reference),
        }])
    }

    pub fn is_plain(&self) -> bool {
        self.0
            .iter()
            .all(|p| matches!(p, TemplatePart::Text { .. }))
    }

    pub fn secret_refs(&self) -> impl Iterator<Item = &SecretRef> {
        self.0.iter().filter_map(|p| match p {
            TemplatePart::Secret { reference } => Some(reference),
            TemplatePart::Text { .. } => None,
        })
    }

    /// Human-readable form with secrets shown as `${secret:<reference>}`. Safe to display.
    pub fn display(&self) -> String {
        self.0
            .iter()
            .map(|p| match p {
                TemplatePart::Text { text } => text.clone(),
                TemplatePart::Secret { reference } => format!("${{secret:{reference}}}"),
            })
            .collect()
    }

    /// Substitute the secret values. The result must not be logged or stored.
    pub fn resolve(&self, secrets: &dyn SecretLookup) -> McpResult<String> {
        let mut out = String::new();
        for part in &self.0 {
            match part {
                TemplatePart::Text { text } => out.push_str(text),
                TemplatePart::Secret { reference } => {
                    let value = secrets
                        .lookup(reference)
                        .map_err(McpError::Secret)?
                        .ok_or_else(|| McpError::SecretMissing(reference.to_string()))?;
                    out.push_str(&value);
                }
            }
        }
        Ok(out)
    }
}

impl From<&str> for SecretTemplate {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for SecretTemplate {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_resolve_and_never_display_values() {
        let secrets = MemorySecrets::new();
        secrets.set("gh", "s3cr3t");
        let template = SecretTemplate(vec![
            TemplatePart::Text {
                text: "Bearer ".into(),
            },
            TemplatePart::Secret {
                reference: SecretRef::new("gh"),
            },
        ]);
        assert_eq!(template.resolve(&secrets).unwrap(), "Bearer s3cr3t");
        assert_eq!(template.display(), "Bearer ${secret:gh}");
        assert!(!serde_json::to_string(&template).unwrap().contains("s3cr3t"));
        assert!(!template.is_plain());
    }

    #[test]
    fn a_missing_secret_is_an_error_not_an_empty_string() {
        let secrets = MemorySecrets::new();
        let error = SecretTemplate::secret("absent")
            .resolve(&secrets)
            .unwrap_err();
        assert!(matches!(error, McpError::SecretMissing(r) if r == "absent"));
    }
}
