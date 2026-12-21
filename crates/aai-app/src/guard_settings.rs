//! Settings for the destructive-command guard (FG-03, `aai_tools`
//! `shell_policy::destructive`).
//!
//! The guard is always on. Recursive deletes, force-pushes, `git reset
//! --hard` and the rest of its built-in rules ask a person under every
//! approval policy, and nothing here can change that. The only adjustment
//! is the safe direction: the owner may add extra patterns that always ask
//! too. Changing them needs a signed-in person with the `policy.change`
//! permission and is put on the audit trail before it takes effect; an AI
//! employee cannot change them.

use crate::AppCore;
use aai_core::{CoreError, CoreResult, EventKind};
use aai_security::{Action, Actor, Resource};
use aai_storage::Db;
use aai_storage::sqlx::{self, Row};
use aai_tools::{ApprovalId, DestructiveKind, HELD_BY_GUARD, parse_patterns};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The settings key the extra patterns are stored under.
const KEY: &str = "destructive_guard";
/// At most this many recent holds are shown.
pub const MAX_RECENT: usize = 50;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    extra_patterns: Vec<String>,
}

/// One kind of command the guard always asks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuardRule {
    pub kind: DestructiveKind,
    pub description: &'static str,
}

/// A call the guard held for a person, from the event log.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuardHold {
    pub approval_id: String,
    pub at: DateTime<Utc>,
    /// The tool (`shell.run`, `fs.delete`), when the approval still exists.
    pub tool: Option<String>,
    /// What the call would have done, as the approval card said.
    pub note: String,
    /// `pending`, `approved`, `rejected`, `executed`; `None` if unknown.
    pub status: Option<String>,
}

/// What the settings screen shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuardOverview {
    /// Always true: there is no off switch.
    pub always_on: bool,
    pub rules: Vec<GuardRule>,
    pub extra_patterns: Vec<String>,
    pub max_patterns: usize,
    pub recent_holds: Vec<GuardHold>,
}

/// The stored extra patterns, for the shell tool at start. A stored list
/// that no longer parses is logged and skipped; the built-in rules apply
/// either way.
pub(crate) async fn stored_patterns(db: &Db) -> Vec<aai_tools::ExtraPattern> {
    let stored = match db.settings().get::<Stored>(KEY).await {
        Ok(s) => s.unwrap_or_default(),
        Err(e) => {
            tracing::error!(error = %e, "the guard's extra patterns could not be read");
            return Vec::new();
        }
    };
    match parse_patterns(&stored.extra_patterns) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, "the guard's stored extra patterns are invalid; only the built-in rules apply");
            Vec::new()
        }
    }
}

fn texts(patterns: &[aai_tools::ExtraPattern]) -> Vec<String> {
    patterns.iter().map(|p| p.text.clone()).collect()
}

impl AppCore {
    /// The guard's rules, the owner's extra patterns and the recent holds
    /// `actor` may view (`approval.view` in the held call's company).
    pub async fn guard_overview(&self, actor: &Actor, recent: usize) -> CoreResult<GuardOverview> {
        Ok(GuardOverview {
            always_on: true,
            rules: DestructiveKind::BUILT_IN
                .into_iter()
                .map(|kind| GuardRule {
                    kind,
                    description: kind.describe(),
                })
                .collect(),
            extra_patterns: texts(&self.guard_extras.get()),
            max_patterns: aai_tools::MAX_GUARD_PATTERNS,
            recent_holds: self.guard_holds(actor, recent.min(MAX_RECENT)).await?,
        })
    }

    /// Replace the extra "always ask" patterns. Only a signed-in person with
    /// `policy.change` may, and the change is audited before it applies.
    /// Returns the patterns as stored (normalised).
    pub async fn set_guard_patterns(
        &self,
        actor: &Actor,
        patterns: Vec<String>,
    ) -> CoreResult<Vec<String>> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change the destructive-command guard".into(),
            ));
        }
        let parsed = parse_patterns(&patterns).map_err(|e| CoreError::Invalid(e.to_string()))?;
        let after = texts(&parsed);
        let before = texts(&self.guard_extras.get());
        if before == after {
            return Ok(after);
        }
        self.security
            .require_and_record(
                actor,
                Action::PolicyChange,
                &Resource::App,
                json!({
                    "setting": "destructive_guard.extra_patterns",
                    "before": before,
                    "after": after,
                }),
            )
            .await?;
        self.db
            .settings()
            .set(
                KEY,
                &Stored {
                    extra_patterns: after.clone(),
                },
            )
            .await?;
        self.guard_extras.set(parsed);
        self.bus.publish(aai_core::Event::new(
            EventKind::SettingsChanged,
            "Destructive-command guard patterns updated",
            json!({"key": KEY}),
        ));
        Ok(after)
    }

    /// Calls the guard held, newest first, from their `AgentBlocked` events.
    async fn guard_holds(&self, actor: &Actor, limit: usize) -> CoreResult<Vec<GuardHold>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let kind = serde_json::to_value(EventKind::AgentBlocked)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let rows = sqlx::query(
            "SELECT at, json_extract(payload, '$.approval_id') AS approval_id,
                    json_extract(payload, '$.grant_note') AS note
             FROM events
             WHERE kind = ? AND json_valid(payload)
               AND json_extract(payload, '$.' || ?) = 1
             ORDER BY at DESC LIMIT ?",
        )
        .bind(kind)
        .bind(HELD_BY_GUARD)
        .bind(MAX_RECENT as i64)
        .fetch_all(self.db.pool())
        .await
        .map_err(|e| CoreError::Internal(format!("could not read the guard's holds: {e}")))?;
        let mut scope = self.read_scope(actor, Action::ApprovalView);
        let mut out = Vec::new();
        for r in rows {
            if out.len() == limit {
                break;
            }
            let read = |e: sqlx::Error| CoreError::Internal(format!("a guard hold: {e}"));
            let approval_id: Option<String> = r.try_get("approval_id").map_err(read)?;
            let Some(approval_id) = approval_id else {
                continue;
            };
            let at: String = r.try_get("at").map_err(read)?;
            let note: Option<String> = r.try_get("note").map_err(read)?;
            let request = match approval_id.parse() {
                Ok(uuid) => self.tools.approvals().get(ApprovalId(uuid)).await?,
                Err(_) => None,
            };
            let company = request.as_ref().and_then(|q| q.company_id);
            if !scope.shows(company).await? {
                continue;
            }
            out.push(GuardHold {
                at: aai_storage::parse_ts(&at)
                    .map_err(|e| CoreError::Internal(format!("a guard hold time: {e}")))?,
                tool: request.as_ref().map(|q| q.tool.clone()),
                status: request.as_ref().and_then(|q| {
                    serde_json::to_value(q.status)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                }),
                approval_id,
                note: note.unwrap_or_default(),
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_security::AuditQuery;

    async fn core() -> (AppCore, Actor, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let (session, _) = authority.start_unlocked_session().await.unwrap();
        (core, session.actor(), dir)
    }

    #[tokio::test]
    async fn the_guard_is_always_on_and_lists_its_rules() {
        let (core, owner, _dir) = core().await;
        let o = core.guard_overview(&owner, 10).await.unwrap();
        assert!(o.always_on);
        assert_eq!(o.rules.len(), DestructiveKind::BUILT_IN.len());
        assert!(o.rules.iter().any(|r| r.kind == DestructiveKind::ForcePush));
        assert!(o.extra_patterns.is_empty());
        assert!(o.recent_holds.is_empty());
    }

    #[tokio::test]
    async fn only_a_person_changes_the_patterns_and_the_change_is_audited() {
        let (core, owner, _dir) = core().await;
        let agent = Actor::Employee(aai_core::id::EmployeeId::new());
        assert!(matches!(
            core.set_guard_patterns(&agent, vec!["terraform destroy".into()])
                .await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(
            core.guard_overview(&owner, 0)
                .await
                .unwrap()
                .extra_patterns
                .is_empty()
        );

        assert!(matches!(
            core.set_guard_patterns(&owner, vec!["* destroy".into()])
                .await,
            Err(CoreError::Invalid(_))
        ));
        let stored = core
            .set_guard_patterns(
                &owner,
                vec![
                    "Terraform  destroy".into(),
                    " ".into(),
                    "terraform destroy".into(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(stored, ["terraform destroy"]);
        assert_eq!(
            core.guard_overview(&owner, 0).await.unwrap().extra_patterns,
            ["terraform destroy"]
        );
        assert_eq!(stored_patterns(&core.db).await.len(), 1);

        let q = AuditQuery {
            action: Some("policy.change".into()),
            ..Default::default()
        };
        let trail = core.security.audit().query(&q).await.unwrap().entries;
        let entry = trail
            .iter()
            .find(|e| e.details["setting"] == "destructive_guard.extra_patterns")
            .expect("the change is on the audit trail");
        assert_eq!(entry.details["after"], json!(["terraform destroy"]));

        // A held destructive call shows up as a recent hold.
        // The field says so, not the wording of the card: a card that only
        // reads like one is not a guard hold.
        for (id, held, note) in [
            ("ev-1", Some(true), "Runs `rm -rf build`."),
            (
                "ev-2",
                Some(false),
                "Destructive action: not from the guard.",
            ),
            ("ev-3", None, "Destructive action: no field."),
        ] {
            let mut payload =
                json!({"approval_id": ApprovalId::new().to_string(), "grant_note": note});
            if let Some(held) = held {
                payload[HELD_BY_GUARD] = json!(held);
            }
            let kind = serde_json::to_value(EventKind::AgentBlocked).unwrap();
            sqlx::query(
                "INSERT INTO events (id, kind, at, summary, payload) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(kind.as_str().unwrap())
            .bind(aai_storage::ts(Utc::now()))
            .bind("Approval needed")
            .bind(payload.to_string())
            .execute(core.db.pool())
            .await
            .unwrap();
        }
        let holds = core.guard_overview(&owner, 10).await.unwrap().recent_holds;
        assert_eq!(holds.len(), 1);
        assert!(holds[0].note.contains("rm -rf build"));
        assert_eq!(holds[0].status, None, "the approval is not in the store");

        // Clearing them is allowed: the built-in rules stay either way.
        assert!(
            core.set_guard_patterns(&owner, vec![])
                .await
                .unwrap()
                .is_empty()
        );
    }
}
