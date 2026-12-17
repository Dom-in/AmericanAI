//! Routing policies: named, serialisable presets a user attaches to an
//! employee or a company ("local only", "cheapest capable", ...).
//!
//! A policy compiles down to an [`Objective`] plus [`ModelPreferences`]. The
//! built-in presets always exist; users add their own, which are stored as
//! JSON in the settings store.

use crate::error::RouterError;
use crate::request::{ModelPreferences, Objective, RoutingRequest};
use aai_storage::Settings;
use serde::{Deserialize, Serialize};

/// Settings key under which custom policies are stored (a JSON array).
pub const POLICIES_SETTINGS_KEY: &str = "router.policies";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingPolicy {
    /// Stable identifier: lower-case letters, digits, `_` and `-`.
    pub id: String,
    /// Name shown in the UI.
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub objective: Objective,
    #[serde(default)]
    pub preferences: ModelPreferences,
    /// Built-in presets cannot be changed or deleted.
    #[serde(default)]
    pub builtin: bool,
}

impl RoutingPolicy {
    pub const BALANCED: &'static str = "balanced";
    pub const LOCAL_ONLY: &'static str = "local_only";
    pub const CHEAPEST_CAPABLE: &'static str = "cheapest_capable";
    pub const BEST_AVAILABLE: &'static str = "best_available";
    pub const FASTEST: &'static str = "fastest";

    /// A custom (non built-in) policy.
    pub fn custom(
        id: impl Into<String>,
        name: impl Into<String>,
        objective: Objective,
        preferences: ModelPreferences,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            objective,
            preferences,
            builtin: false,
        }
    }

    /// The built-in presets.
    pub fn presets() -> Vec<RoutingPolicy> {
        let preset =
            |id: &str, name: &str, description: &str, objective, preferences| RoutingPolicy {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
                objective,
                preferences,
                builtin: true,
            };
        vec![
            preset(
                Self::BALANCED,
                "Balanced",
                "Weigh quality, cost, speed and reliability evenly.",
                Objective::Balanced,
                ModelPreferences::default(),
            ),
            preset(
                Self::LOCAL_ONLY,
                "Local only",
                "Use only models running on this machine or your own servers. Nothing is sent to a cloud provider.",
                Objective::Balanced,
                ModelPreferences {
                    local_only: true,
                    ..Default::default()
                },
            ),
            preset(
                Self::CHEAPEST_CAPABLE,
                "Cheapest capable",
                "Use the lowest-cost model that meets the request's requirements.",
                Objective::Cheapest,
                ModelPreferences::default(),
            ),
            preset(
                Self::BEST_AVAILABLE,
                "Best available",
                "Use the strongest, most reliable model regardless of cost.",
                Objective::Best,
                ModelPreferences::default(),
            ),
            preset(
                Self::FASTEST,
                "Fastest",
                "Use the model with the lowest measured latency.",
                Objective::Fastest,
                ModelPreferences::default(),
            ),
        ]
    }

    /// Look up a built-in preset by id.
    pub fn preset(id: &str) -> Option<RoutingPolicy> {
        Self::presets().into_iter().find(|p| p.id == id)
    }

    /// Apply this policy to a request: the policy's objective replaces the
    /// request's, and its preferences are merged with the request's own so
    /// that every restriction of both holds (the request's pin and preferred
    /// models take precedence; see [`ModelPreferences::merged_with`]).
    pub fn apply(&self, mut request: RoutingRequest) -> RoutingRequest {
        request.objective = self.objective;
        request.preferences = self.preferences.merged_with(&request.preferences);
        request
    }

    fn validate(&self) -> Result<(), RouterError> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !id_ok {
            return Err(RouterError::InvalidPolicy(
                "id must be 1-64 characters of a-z, 0-9, '_' or '-'".into(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(RouterError::InvalidPolicy("name is required".into()));
        }
        if self
            .preferences
            .max_cost_per_request_usd
            .is_some_and(|c| !c.is_finite() || c < 0.0)
        {
            return Err(RouterError::InvalidPolicy(
                "cost cap must be a non-negative number".into(),
            ));
        }
        if self
            .preferences
            .max_tier
            .is_some_and(|t| !(1..=5).contains(&t))
        {
            return Err(RouterError::InvalidPolicy(
                "max tier must be between 1 and 5".into(),
            ));
        }
        Ok(())
    }
}

/// Built-in presets plus the user's custom policies.
#[derive(Clone)]
pub struct PolicyStore {
    settings: Settings,
}

impl PolicyStore {
    pub fn new(settings: Settings) -> Self {
        Self { settings }
    }

    async fn custom(&self) -> Result<Vec<RoutingPolicy>, RouterError> {
        Ok(self
            .settings
            .get::<Vec<RoutingPolicy>>(POLICIES_SETTINGS_KEY)
            .await?
            .unwrap_or_default())
    }

    /// Presets first, then custom policies in the order they were created.
    pub async fn list(&self) -> Result<Vec<RoutingPolicy>, RouterError> {
        let mut all = RoutingPolicy::presets();
        all.extend(self.custom().await?);
        Ok(all)
    }

    pub async fn get(&self, id: &str) -> Result<RoutingPolicy, RouterError> {
        if let Some(p) = RoutingPolicy::preset(id) {
            return Ok(p);
        }
        self.custom()
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| RouterError::PolicyNotFound(id.to_string()))
    }

    /// Create or replace a custom policy. Built-in ids are reserved.
    pub async fn save(&self, policy: RoutingPolicy) -> Result<RoutingPolicy, RouterError> {
        policy.validate()?;
        if RoutingPolicy::preset(&policy.id).is_some() {
            return Err(RouterError::InvalidPolicy(format!(
                "\"{}\" is a built-in policy and cannot be replaced",
                policy.id
            )));
        }
        let policy = RoutingPolicy {
            builtin: false,
            name: policy.name.trim().to_string(),
            ..policy
        };
        let mut custom = self.custom().await?;
        match custom.iter_mut().find(|p| p.id == policy.id) {
            Some(existing) => *existing = policy.clone(),
            None => custom.push(policy.clone()),
        }
        self.settings.set(POLICIES_SETTINGS_KEY, &custom).await?;
        Ok(policy)
    }

    /// Delete a custom policy.
    pub async fn delete(&self, id: &str) -> Result<(), RouterError> {
        if RoutingPolicy::preset(id).is_some() {
            return Err(RouterError::InvalidPolicy(format!(
                "\"{id}\" is a built-in policy and cannot be deleted"
            )));
        }
        let mut custom = self.custom().await?;
        let before = custom.len();
        custom.retain(|p| p.id != id);
        if custom.len() == before {
            return Err(RouterError::PolicyNotFound(id.to_string()));
        }
        self.settings.set(POLICIES_SETTINGS_KEY, &custom).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::{ChatRequest, Message};
    use aai_storage::Db;

    fn request() -> RoutingRequest {
        RoutingRequest::new(
            ChatRequest {
                messages: vec![Message::user("hi")],
                ..Default::default()
            },
            "chat",
        )
    }

    #[test]
    fn presets_compile_to_objective_and_preferences() {
        let ids: Vec<String> = RoutingPolicy::presets().into_iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            vec![
                "balanced",
                "local_only",
                "cheapest_capable",
                "best_available",
                "fastest"
            ]
        );
        assert!(
            RoutingPolicy::presets()
                .iter()
                .all(|p| p.builtin && p.validate().is_ok())
        );

        let local = RoutingPolicy::preset(RoutingPolicy::LOCAL_ONLY)
            .unwrap()
            .apply(request());
        assert!(local.preferences.local_only);
        assert_eq!(
            RoutingPolicy::preset(RoutingPolicy::CHEAPEST_CAPABLE)
                .unwrap()
                .apply(request())
                .objective,
            Objective::Cheapest
        );
        assert_eq!(
            RoutingPolicy::preset(RoutingPolicy::BEST_AVAILABLE)
                .unwrap()
                .apply(request())
                .objective,
            Objective::Best
        );
    }

    #[test]
    fn applying_a_policy_keeps_the_requests_own_restrictions() {
        let mut req = request();
        req.preferences.excluded_models = vec!["m".into()];
        req.preferences.pinned_model = Some("mine".into());
        let policy = RoutingPolicy::custom(
            "p",
            "P",
            Objective::Cheapest,
            ModelPreferences {
                max_cost_per_request_usd: Some(0.1),
                pinned_model: Some("theirs".into()),
                ..Default::default()
            },
        );
        let applied = policy.apply(req);
        assert_eq!(applied.preferences.excluded_models, vec!["m".to_string()]);
        assert_eq!(applied.preferences.max_cost_per_request_usd, Some(0.1));
        assert_eq!(applied.preferences.pinned_model.as_deref(), Some("mine"));
    }

    #[tokio::test]
    async fn custom_policies_persist_and_presets_are_protected() {
        let db = Db::open_in_memory().await.unwrap();
        let store = PolicyStore::new(db.settings());
        assert_eq!(store.list().await.unwrap().len(), 5);

        let frugal = RoutingPolicy::custom(
            "frugal-eu",
            " Frugal ",
            Objective::Cheapest,
            ModelPreferences {
                max_cost_per_request_usd: Some(0.02),
                ..Default::default()
            },
        );
        let saved = store
            .save(RoutingPolicy {
                builtin: true,
                ..frugal.clone()
            })
            .await
            .unwrap();
        assert!(!saved.builtin, "a saved policy is never marked built-in");
        assert_eq!(saved.name, "Frugal");

        // A second store over the same database sees it: it is persisted, not cached.
        let again = PolicyStore::new(db.settings());
        assert_eq!(again.get("frugal-eu").await.unwrap(), saved);
        assert_eq!(again.list().await.unwrap().len(), 6);

        // Saving again replaces rather than duplicates.
        store
            .save(RoutingPolicy {
                objective: Objective::Fastest,
                ..frugal.clone()
            })
            .await
            .unwrap();
        assert_eq!(store.list().await.unwrap().len(), 6);
        assert_eq!(
            store.get("frugal-eu").await.unwrap().objective,
            Objective::Fastest
        );

        assert!(matches!(
            store
                .save(RoutingPolicy {
                    id: "balanced".into(),
                    ..frugal.clone()
                })
                .await,
            Err(RouterError::InvalidPolicy(_))
        ));
        assert!(matches!(
            store
                .save(RoutingPolicy {
                    id: "Bad Id".into(),
                    ..frugal.clone()
                })
                .await,
            Err(RouterError::InvalidPolicy(_))
        ));
        assert!(matches!(
            store
                .save(RoutingPolicy {
                    name: "  ".into(),
                    ..frugal.clone()
                })
                .await,
            Err(RouterError::InvalidPolicy(_))
        ));
        assert!(matches!(
            store.delete("balanced").await,
            Err(RouterError::InvalidPolicy(_))
        ));
        assert!(matches!(
            store.delete("nope").await,
            Err(RouterError::PolicyNotFound(_))
        ));
        assert!(matches!(
            store.get("nope").await,
            Err(RouterError::PolicyNotFound(_))
        ));

        store.delete("frugal-eu").await.unwrap();
        assert_eq!(store.list().await.unwrap().len(), 5);
        assert_eq!(
            store.get(RoutingPolicy::LOCAL_ONLY).await.unwrap().id,
            "local_only"
        );
    }

    #[test]
    fn policies_roundtrip_through_json() {
        let p = RoutingPolicy::custom(
            "p1",
            "P",
            Objective::Best,
            ModelPreferences {
                local_only: true,
                ..Default::default()
            },
        );
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<RoutingPolicy>(&json).unwrap(), p);
        // Older or hand-written JSON with missing fields still loads.
        let minimal: RoutingPolicy = serde_json::from_str(r#"{"id":"x","name":"X"}"#).unwrap();
        assert_eq!(minimal.objective, Objective::Balanced);
    }
}
