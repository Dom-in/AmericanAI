//! Router errors.

use crate::fallback::{NoEligibleOption, OptionsExhausted};
use crate::router::Attempt;
use crate::selection::NoRoute;
use aai_core::{CoreError, Refusal, RefusalCode};
use aai_gateway::{GatewayError, ProviderError};
use aai_storage::StorageError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Why the router stopped trying before any candidate succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExhaustedReason {
    /// Every candidate was tried (or skipped) and none succeeded.
    AllCandidatesFailed,
    /// The global cap on attempts per request was reached.
    AttemptCap,
    /// The overall deadline for the request passed.
    Deadline,
}

impl fmt::Display for ExhaustedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllCandidatesFailed => "every candidate model failed",
            Self::AttemptCap => "the attempt limit was reached",
            Self::Deadline => "the routing deadline passed",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RouterError {
    /// No model passed the filters. The message says which filters removed them.
    #[error(transparent)]
    NoRoute(#[from] NoRoute),

    /// The provider rejected the request itself. Another model would reject it
    /// too, so no fallback was attempted after this error.
    #[error("request rejected: {error}")]
    Fatal {
        error: ProviderError,
        attempts: Vec<Attempt>,
    },

    /// Fallback ran out of options. `attempts` lists everything that was tried.
    #[error("{reason} after {} attempt(s){}", attempts.len(), last_error.as_ref().map(|e| format!("; last error: {e}")).unwrap_or_default())]
    Exhausted {
        reason: ExhaustedReason,
        attempts: Vec<Attempt>,
        last_error: Option<String>,
    },

    /// An employee's fallback walk found nothing usable. Lists each option
    /// and why it is out.
    #[error(transparent)]
    OptionsExhausted(#[from] OptionsExhausted),

    /// Usable options exist but the employee's candidate filter refused them
    /// all: the run waits for the owner instead of using a refused model.
    #[error(transparent)]
    NoEligibleOption(#[from] NoEligibleOption),

    /// The emergency stop is on, or was turned on while the model answered.
    #[error("everything was stopped, so the request to the model was ended")]
    Stopped,

    #[error("invalid routing request: {0}")]
    InvalidRequest(String),

    #[error("invalid routing policy: {0}")]
    InvalidPolicy(String),

    #[error("routing policy not found: {0}")]
    PolicyNotFound(String),

    /// A gateway failure that is not about one provider call (e.g. storage).
    #[error(transparent)]
    Gateway(#[from] GatewayError),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl RouterError {
    /// The attempts made before the error, when the error carries them.
    pub fn attempts(&self) -> &[Attempt] {
        match self {
            Self::Fatal { attempts, .. } | Self::Exhausted { attempts, .. } => attempts,
            _ => &[],
        }
    }

    /// The shortest wait any failed attempt's provider asked for (a rate
    /// limit's `retry-after`): the earliest moment one of the models tried may
    /// accept the request again. `None` when no provider said.
    pub fn retry_after(&self) -> Option<std::time::Duration> {
        self.attempts()
            .iter()
            .filter_map(Attempt::retry_after)
            .min()
    }
}

/// No model could take the request: none is registered, or none is usable now.
fn no_model(none_registered: bool, message: String) -> CoreError {
    let code = if none_registered {
        RefusalCode::NoAi
    } else {
        RefusalCode::AiUnavailable
    };
    Refusal::new(code, message).into()
}

impl From<RouterError> for CoreError {
    fn from(e: RouterError) -> Self {
        match e {
            RouterError::Fatal {
                error: ProviderError::InvalidRequest(message),
                ..
            } => Self::Invalid(message),
            RouterError::InvalidRequest(message) | RouterError::InvalidPolicy(message) => {
                Self::Invalid(message)
            }
            RouterError::Stopped => Self::PermissionDenied(e.to_string()),
            RouterError::PolicyNotFound(id) => Self::not_found("routing policy", id),
            RouterError::Gateway(g) => g.into(),
            RouterError::Storage(s) => s.into(),
            RouterError::NoEligibleOption(e) => {
                Refusal::new(RefusalCode::AiNotAllowed, e.to_string()).into()
            }
            RouterError::NoRoute(e) => no_model(e.exclusions.is_empty(), e.to_string()),
            RouterError::OptionsExhausted(e) => no_model(e.options.is_empty(), e.to_string()),
            other @ (RouterError::Fatal { .. } | RouterError::Exhausted { .. }) => {
                Self::Provider(other.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_core_errors_with_fitting_codes() {
        let no_route: CoreError = RouterError::NoRoute(NoRoute { exclusions: vec![] }).into();
        assert_eq!(no_route.code(), "provider");
        assert!(no_route.to_string().contains("no models are registered"));

        let fatal: CoreError = RouterError::Fatal {
            error: ProviderError::InvalidRequest("bad field".into()),
            attempts: vec![],
        }
        .into();
        assert_eq!(fatal.code(), "invalid");

        let missing: CoreError = RouterError::PolicyNotFound("x".into()).into();
        assert_eq!(missing.code(), "not_found");

        let exhausted = RouterError::Exhausted {
            reason: ExhaustedReason::AttemptCap,
            attempts: vec![],
            last_error: Some("rate limited".into()),
        };
        assert_eq!(
            exhausted.to_string(),
            "the attempt limit was reached after 0 attempt(s); last error: rate limited"
        );
        assert_eq!(CoreError::from(exhausted).code(), "provider");
    }
}
