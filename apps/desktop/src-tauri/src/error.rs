//! The one error shape that crosses into the webview.

use aai_core::CoreError;
use aai_gateway::GatewayError;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    /// `CoreError::code()`: not_found | invalid | conflict | permission_denied |
    /// approval_required | storage | provider | internal.
    pub code: &'static str,
    pub message: String,
    /// For `provider` errors: the classified failure (`rate_limited`, `auth`, `quota_exhausted`, ...).
    pub provider_kind: Option<&'static str>,
    pub retry_after_secs: Option<u64>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        let api = Self {
            code: e.code(),
            message: e.to_string(),
            provider_kind: None,
            retry_after_secs: None,
        };
        api.logged()
    }
}

impl From<GatewayError> for ApiError {
    fn from(e: GatewayError) -> Self {
        match e {
            GatewayError::Provider(p) => Self {
                code: "provider",
                message: p.to_string(),
                provider_kind: Some(p.kind()),
                retry_after_secs: p.retry_after().map(|d| d.as_secs()),
            }
            .logged(),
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

impl ApiError {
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
