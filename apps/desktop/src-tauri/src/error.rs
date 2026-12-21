//! The one error shape that crosses into the webview.

use aai_core::CoreError;
use aai_gateway::GatewayError;
use serde::Serialize;
use serde_json::{Map, Value};
use std::borrow::Cow;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    /// `CoreError::code()`: not_found | invalid | conflict | permission_denied |
    /// approval_required | storage | provider | internal.
    pub code: &'static str,
    pub message: String,
    /// For `provider` errors: the classified failure (`rate_limited`, `auth`, `quota_exhausted`, ...).
    pub provider_kind: Option<&'static str>,
    pub retry_after_secs: Option<u64>,
    /// Stable dotted code the UI translates (docs/i18n/ERROR_CODES.md).
    /// `None`: the UI falls back to the generic `code`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<Cow<'static, str>>,
    /// Values for the translated text: short, user-facing, never secrets,
    /// ids or paths.
    #[serde(skip_serializing_if = "no_values")]
    pub params: Box<Map<String, Value>>,
    /// Ids of what a refusal is about (`task`, `employee`, `company`), so the
    /// screen can open the place where it is put right. Never shown.
    #[serde(skip_serializing_if = "no_values")]
    pub about: Box<Map<String, Value>>,
}

// The maps are boxed to keep every `ApiResult` small.
fn no_values(map: &Map<String, Value>) -> bool {
    map.is_empty()
}

pub type ApiResult<T> = Result<T, ApiError>;

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for ApiError {}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        let mut api = Self::new(e.code(), e.to_string());
        if let Some(r) = e.refusal() {
            api = api.with_key(format!("refusal.{}", r.code.as_str()));
            for (name, value) in &r.facts {
                api = api.param(name, value.clone());
            }
            for (what, id) in &r.about {
                api.about.insert((*what).to_owned(), id.clone().into());
            }
        }
        api.logged()
    }
}

impl From<GatewayError> for ApiError {
    fn from(e: GatewayError) -> Self {
        match e {
            GatewayError::Provider(p) => {
                let mut api = Self::new("provider", p.to_string());
                api.provider_kind = Some(p.kind());
                api.retry_after_secs = p.retry_after().map(|d| d.as_secs());
                let retry = api.retry_after_secs;
                match retry {
                    Some(secs) if p.kind() == "rate_limited" => api
                        .with_key("gateway.rate_limited_retry")
                        .param("seconds", secs),
                    _ => api.with_key(format!("gateway.{}", p.kind())),
                }
                .logged()
            }
            other => CoreError::from(other).into(),
        }
    }
}

impl From<aai_storage::StorageError> for ApiError {
    fn from(e: aai_storage::StorageError) -> Self {
        CoreError::from(e).into()
    }
}

impl From<aai_org::OrgError> for ApiError {
    fn from(e: aai_org::OrgError) -> Self {
        CoreError::from(e).into()
    }
}

impl From<aai_tasks::TaskError> for ApiError {
    fn from(e: aai_tasks::TaskError) -> Self {
        CoreError::from(e).into()
    }
}

impl From<aai_comms::CommsError> for ApiError {
    fn from(e: aai_comms::CommsError) -> Self {
        CoreError::from(e).into()
    }
}

// ---- integration crates (INTEGRATION_PLAN.md §0 "Error bridge") ----------
// Crates whose errors already convert into `CoreError` go through it; the
// others are mapped here onto the same stable codes.

macro_rules! via_core {
    ($($t:ty),* $(,)?) => {$(
        impl From<$t> for ApiError {
            fn from(e: $t) -> Self {
                CoreError::from(e).into()
            }
        }
    )*};
}

via_core!(
    aai_budget::BudgetError,
    aai_digest::DigestError,
    aai_router::RouterError,
    aai_security::SecurityError,
    aai_automation::AutomationError,
    aai_skills::SkillError,
    aai_runreport::ReportError,
    aai_git::GitError,
);

impl From<aai_undo::UndoError> for ApiError {
    fn from(e: aai_undo::UndoError) -> Self {
        use aai_undo::UndoError as E;
        let message = e.to_string();
        match e {
            E::PathRefused { .. } | E::TooLarge { .. } | E::EmployeeMismatch { .. } => {
                CoreError::Invalid(message)
            }
            E::NotFound(what) => CoreError::not_found("file snapshot", what),
            E::FilesChanged => CoreError::Conflict(message),
            E::NotHuman(_) => CoreError::PermissionDenied(message),
            _ => CoreError::Internal(message),
        }
        .into()
    }
}

impl From<aai_models::CatalogError> for ApiError {
    fn from(e: aai_models::CatalogError) -> Self {
        use aai_models::CatalogError as E;
        let message = e.to_string();
        match e {
            E::Storage(s) => CoreError::from(s),
            E::NotFound { model_id } => CoreError::not_found("model", model_id),
            E::Duplicate { .. } => CoreError::Conflict(message),
            _ => CoreError::Invalid(message),
        }
        .into()
    }
}

impl From<aai_staffing::StaffingError> for ApiError {
    fn from(e: aai_staffing::StaffingError) -> Self {
        use aai_staffing::StaffingError as E;
        let message = e.to_string();
        match e {
            E::Storage(s) => CoreError::from(s),
            E::PermissionDenied(_) => CoreError::PermissionDenied(message),
            E::NotFound(what) => CoreError::not_found("staffing record", what),
            E::Conflict(_) => CoreError::Conflict(message),
            _ => CoreError::Invalid(message),
        }
        .into()
    }
}

impl From<aai_jobs::JobsError> for ApiError {
    fn from(e: aai_jobs::JobsError) -> Self {
        use aai_jobs::JobsError as E;
        let message = e.to_string();
        match e {
            E::Invalid(_) | E::ReadOnly(_) => CoreError::Invalid(message),
            E::NotFound(what) => CoreError::not_found("job profile", what),
            E::Conflict(_) => CoreError::Conflict(message),
            E::PermissionDenied(_) => CoreError::PermissionDenied(message),
            _ => CoreError::Internal(message),
        }
        .into()
    }
}

impl From<aai_bundle::BundleError> for ApiError {
    fn from(e: aai_bundle::BundleError) -> Self {
        use aai_bundle::BundleError as E;
        let message = e.to_string();
        match e {
            E::Org(e) => CoreError::from(e),
            E::Skills(e) => CoreError::from(e),
            E::Automation(e) => CoreError::from(e),
            E::Forbidden(_) => CoreError::PermissionDenied(message),
            E::Rejected(_) | E::IntegrityMismatch(_) | E::NotApplicable(_) | E::Json(_) => {
                CoreError::Invalid(message)
            }
            _ => CoreError::Internal(message),
        }
        .into()
    }
}

impl ApiError {
    /// An error with a generic code and an English message, and no key yet.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            provider_kind: None,
            retry_after_secs: None,
            key: None,
            params: Box::default(),
            about: Box::default(),
        }
    }

    /// Set the dotted translation key (docs/i18n/ERROR_CODES.md).
    pub fn with_key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Add one value for the translated text.
    pub fn param(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.params.insert(name.to_owned(), value.into());
        self
    }

    /// A `CoreError` with a translation key, e.g. a command-level refusal.
    pub fn keyed(e: CoreError, key: &'static str) -> Self {
        Self::from(e).with_key(key)
    }

    fn logged(self) -> Self {
        match self.code {
            "storage" | "internal" => {
                tracing::error!(code = self.code, message = %self.message, "command failed")
            }
            _ => {
                tracing::warn!(code = self.code, kind = ?self.provider_kind, message = %self.message, "command rejected")
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::ProviderError;
    use std::time::Duration;

    #[test]
    fn provider_failures_keep_their_classification() {
        let e: ApiError = GatewayError::Provider(ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(20)),
        })
        .into();
        assert_eq!(
            (e.code, e.provider_kind, e.retry_after_secs),
            ("provider", Some("rate_limited"), Some(20))
        );
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["code"], "provider");
        assert_eq!(json["provider_kind"], "rate_limited");
        assert_eq!(json["key"], "gateway.rate_limited_retry");
        assert_eq!(json["params"]["seconds"], 20);
    }

    #[test]
    fn provider_failures_without_a_wait_use_the_kind_as_key() {
        let e: ApiError =
            GatewayError::Provider(ProviderError::RateLimited { retry_after: None }).into();
        assert_eq!(e.key.as_deref(), Some("gateway.rate_limited"));
        assert!(e.params.is_empty());
    }

    #[test]
    fn plain_errors_carry_no_key_or_params() {
        let e: ApiError = CoreError::Invalid("bad".into()).into();
        let json = serde_json::to_value(&e).unwrap();
        assert!(json.get("key").is_none());
        assert!(json.get("params").is_none());
        let keyed = ApiError::keyed(CoreError::Invalid("bad".into()), "bundle.human_only");
        assert_eq!(
            serde_json::to_value(&keyed).unwrap()["key"],
            "bundle.human_only"
        );
    }

    #[test]
    fn a_refusal_crosses_with_its_code_facts_and_ids_apart() {
        let refusal = aai_core::Refusal::new(aai_core::RefusalCode::EmployeeBusy, "busy")
            .fact("task", "Draft the letter")
            .about("task", "0198c0de-0000-7000-8000-000000000001");
        let e: ApiError = CoreError::from(refusal).into();
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["code"], "conflict");
        assert_eq!(json["key"], "refusal.employee_busy");
        assert_eq!(
            json["params"],
            serde_json::json!({ "task": "Draft the letter" })
        );
        assert_eq!(
            json["about"]["task"],
            "0198c0de-0000-7000-8000-000000000001"
        );
    }

    #[test]
    fn core_errors_map_to_their_stable_codes() {
        let e: ApiError = CoreError::PermissionDenied("emergency stop is engaged".into()).into();
        assert_eq!(e.code, "permission_denied");
        let e: ApiError = GatewayError::Invalid("display name is required".into()).into();
        assert_eq!(e.code, "invalid");
        assert_eq!(e.provider_kind, None);
    }
}
