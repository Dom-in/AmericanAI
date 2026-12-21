//! User preferences for any front end: appearance, navigation favourites and
//! the update-check choice made in first-run setup. (The Discord presence
//! choice lives in `aai_presence::PresenceSettings`, its single source.)

use crate::AppCore;
use aai_core::{CoreResult, Event, EventKind};
use serde::{Deserialize, Serialize};

const KEY: &str = "preferences";
const MAX_PINNED: usize = 32;
const MAX_VERSION_LEN: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Follow the operating system.
    System,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    /// The product's own orange, the default since 0.1.2.
    #[default]
    Orange,
    /// Warm terracotta.
    Clay,
    Cobalt,
    Teal,
    Green,
    Amber,
    Violet,
    Rose,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: Theme,
    pub accent: Accent,
    /// Ids of pinned navigation areas, in display order.
    pub pinned: Vec<String>,
    pub nav_collapsed: bool,
    /// Every group of screens on the rail. Off by default: a new user sees
    /// five buttons and finds the rest under "More".
    pub show_all_features: bool,
    /// Check for a new signed release once at startup. `None`: never chosen
    /// (first-run setup not finished, or a document saved before 0.1.1).
    /// Checking never downloads or installs anything by itself.
    pub auto_check_updates: Option<bool>,
    /// The app version whose "What's new" the owner last closed, or the
    /// version a new install started on. `None`: never stored (a new install
    /// before its first start finished, or a build before 0.1.2).
    pub last_seen_version: Option<String>,
}

impl Preferences {
    /// Drop blank, oversized and duplicate pins while keeping order.
    fn normalised(mut self) -> Self {
        let mut seen = std::collections::HashSet::new();
        self.pinned = self
            .pinned
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty() && p.len() <= 64 && seen.insert(p.clone()))
            .take(MAX_PINNED)
            .collect();
        self.last_seen_version = self
            .last_seen_version
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty() && v.len() <= MAX_VERSION_LEN);
        self
    }
}

impl AppCore {
    /// Stored preferences, or the defaults when none were ever saved.
    pub async fn preferences(&self) -> CoreResult<Preferences> {
        Ok(self
            .db
            .settings()
            .get::<Preferences>(KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_preferences(&self, prefs: Preferences) -> CoreResult<Preferences> {
        let prefs = prefs.normalised();
        if self.preferences().await? == prefs {
            return Ok(prefs);
        }
        self.db.settings().set(KEY, &prefs).await?;
        self.bus.publish(Event::new(
            EventKind::SettingsChanged,
            "Preferences updated",
            serde_json::json!({"key": KEY}),
        ));
        Ok(prefs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preferences_default_then_persist_normalised() {
        let core = AppCore::open_in_memory().await.unwrap();
        assert_eq!(core.preferences().await.unwrap(), Preferences::default());
        assert_eq!(Preferences::default().theme, Theme::Dark);
        assert_eq!(Preferences::default().accent, Accent::Orange);

        let saved = core
            .set_preferences(Preferences {
                theme: Theme::Light,
                accent: Accent::Teal,
                pinned: vec![
                    "models".into(),
                    " ".into(),
                    "models".into(),
                    "accounts".into(),
                ],
                nav_collapsed: true,
                show_all_features: true,
                auto_check_updates: Some(false),
                last_seen_version: Some(" 0.1.2 ".into()),
            })
            .await
            .unwrap();
        assert_eq!(saved.auto_check_updates, Some(false));
        assert_eq!(saved.last_seen_version.as_deref(), Some("0.1.2"));
        assert_eq!(saved.pinned, vec!["models", "accounts"]);
        assert_eq!(core.preferences().await.unwrap(), saved);
    }

    #[tokio::test]
    async fn unchanged_preferences_do_not_emit_an_event() {
        let core = AppCore::open_in_memory().await.unwrap();
        let mut rx = core.bus.subscribe();
        core.set_preferences(Preferences::default()).await.unwrap();
        assert!(rx.try_recv().is_err());
        core.set_preferences(Preferences {
            nav_collapsed: true,
            ..Default::default()
        })
        .await
        .unwrap();
        assert_eq!(rx.try_recv().unwrap().kind, EventKind::SettingsChanged);
    }

    #[test]
    fn a_saved_accent_survives_a_new_default() {
        for (json, accent) in [
            (r#"{"accent":"cobalt"}"#, Accent::Cobalt),
            (r#"{"accent":"clay"}"#, Accent::Clay),
        ] {
            let p: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(p.accent, accent);
        }
    }

    #[test]
    fn a_blank_or_oversized_last_seen_version_is_dropped() {
        for v in ["", "   ", &"9".repeat(MAX_VERSION_LEN + 1)] {
            let p = Preferences {
                last_seen_version: Some(v.to_string()),
                ..Default::default()
            }
            .normalised();
            assert_eq!(p.last_seen_version, None);
        }
    }

    #[test]
    fn older_stored_documents_still_load() {
        let p: Preferences = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(
            p,
            Preferences {
                theme: Theme::Light,
                ..Default::default()
            }
        );
    }
}
