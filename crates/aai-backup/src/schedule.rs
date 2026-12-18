//! Backup schedule and retention: persisted settings and the pure decision
//! functions the application's scheduler calls. There are no timers here and
//! no hidden clock - every function takes "now" as an argument.

use chrono::{DateTime, Datelike, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::error::{BackupError, BackupResult};
use crate::manifest::BackupKind;

/// Key under which [`ScheduleSettings`] are stored in the settings table.
pub const SCHEDULE_SETTINGS_KEY: &str = "backup.schedule";

/// Which automatic backups to keep. A backup is kept if **any** rule keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionPolicy {
    /// Keep the N most recent scheduled backups.
    pub keep_last: u32,
    /// Keep the newest scheduled backup of each of the D most recent days that have one.
    pub keep_daily: u32,
    /// Keep the newest scheduled backup of each of the W most recent ISO weeks that have one.
    pub keep_weekly: u32,
    /// Keep the N most recent safety and pre-migration backups (0 keeps all of them).
    pub keep_safety_last: u32,
    /// Upper bound on the total size of automatic backups. When exceeded, the
    /// oldest scheduled backups are deleted first - but never the newest
    /// backup and never the newest verified one, even if the bound stays exceeded.
    pub max_total_bytes: Option<u64>,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            keep_last: 7,
            keep_daily: 7,
            keep_weekly: 4,
            keep_safety_last: 5,
            max_total_bytes: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSettings {
    pub enabled: bool,
    /// Hours between scheduled backups (at least 1).
    pub interval_hours: u32,
    /// Folder scheduled backups are written to. Scheduling is inactive without one.
    pub destination_dir: Option<PathBuf>,
    /// Data roots to include; `None` means all.
    #[serde(default)]
    pub include_roots: Option<Vec<String>>,
    #[serde(default)]
    pub retention: RetentionPolicy,
}

impl Default for ScheduleSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 24,
            destination_dir: None,
            include_roots: None,
            retention: RetentionPolicy::default(),
        }
    }
}

impl ScheduleSettings {
    pub fn validate(&self) -> BackupResult<()> {
        if self.interval_hours == 0 {
            return Err(BackupError::Invalid(
                "the backup interval must be at least one hour".into(),
            ));
        }
        if self.enabled && self.destination_dir.is_none() {
            return Err(BackupError::Invalid(
                "a destination folder is required to enable scheduled backups".into(),
            ));
        }
        if let Some(dir) = &self.destination_dir
            && !dir.is_absolute()
        {
            return Err(BackupError::Invalid(
                "the destination folder must be an absolute path".into(),
            ));
        }
        Ok(())
    }

    fn interval(&self) -> Duration {
        Duration::hours(i64::from(self.interval_hours.max(1)))
    }
}

/// Whether a scheduled backup should run now.
///
/// `last_success` is the completion time of the most recent successful
/// scheduled backup. A last success that lies in the future (the clock was
/// set back) does not count as recent.
pub fn due_now(
    settings: &ScheduleSettings,
    last_success: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    if !settings.enabled || settings.destination_dir.is_none() {
        return false;
    }
    match last_success {
        None => true,
        Some(last) if last > now => true,
        Some(last) => now - last >= settings.interval(),
    }
}

/// When the next scheduled backup becomes due, or `None` if scheduling is inactive.
pub fn next_due(
    settings: &ScheduleSettings,
    last_success: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    if !settings.enabled || settings.destination_dir.is_none() {
        return None;
    }
    Some(match last_success {
        Some(last) if last <= now => (last + settings.interval()).max(now),
        _ => now,
    })
}

/// A backup considered by retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneCandidate {
    pub id: String,
    pub kind: BackupKind,
    pub created_at: DateTime<Utc>,
    pub size_bytes: u64,
    /// Whether the archive passed a full verification.
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptBackup {
    pub id: String,
    /// Every rule that keeps it.
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrunePlan {
    /// Newest first.
    pub keep: Vec<KeptBackup>,
    /// Ids to delete, oldest first.
    pub delete: Vec<String>,
    pub kept_bytes: u64,
    pub freed_bytes: u64,
}

/// Decide which backups retention keeps and which it deletes.
///
/// Guarantees, whatever the policy:
/// - manual backups are never deleted;
/// - the most recent backup is never deleted;
/// - if any candidate is verified, the newest verified one is never deleted
///   (so pruning can never remove the only verified backup);
/// - a backup dated in the future is never deleted;
/// - a policy with `keep_last`, `keep_daily` and `keep_weekly` all zero
///   deletes no scheduled backup (an empty policy means "no pruning", not
///   "delete everything").
pub fn plan_prune<'a>(
    candidates: &'a [PruneCandidate],
    policy: &RetentionPolicy,
    now: DateTime<Utc>,
) -> PrunePlan {
    fn keep<'a>(
        reasons: &mut BTreeMap<&'a str, Vec<String>>,
        c: &'a PruneCandidate,
        reason: String,
    ) {
        reasons.entry(c.id.as_str()).or_default().push(reason);
    }

    let mut sorted: Vec<&'a PruneCandidate> = candidates.iter().collect();
    sorted.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });

    let mut reasons: BTreeMap<&'a str, Vec<String>> = BTreeMap::new();
    let mut protected: BTreeSet<&str> = BTreeSet::new();

    if let Some(newest) = sorted.first() {
        keep(&mut reasons, newest, "most recent backup".into());
        protected.insert(newest.id.as_str());
    }
    if let Some(verified) = sorted.iter().find(|c| c.verified) {
        keep(&mut reasons, verified, "newest verified backup".into());
        protected.insert(verified.id.as_str());
    }
    for c in &sorted {
        if c.kind == BackupKind::Manual {
            keep(&mut reasons, c, "manual backup".into());
            protected.insert(c.id.as_str());
        }
        if c.created_at > now {
            keep(&mut reasons, c, "dated in the future".into());
            protected.insert(c.id.as_str());
        }
    }

    let scheduled: Vec<&PruneCandidate> = sorted
        .iter()
        .copied()
        .filter(|c| c.kind == BackupKind::Scheduled)
        .collect();
    if policy.keep_last == 0 && policy.keep_daily == 0 && policy.keep_weekly == 0 {
        for c in &scheduled {
            keep(&mut reasons, c, "no retention rule configured".into());
        }
    } else {
        for c in scheduled.iter().take(policy.keep_last as usize) {
            keep(
                &mut reasons,
                c,
                format!("among the last {}", policy.keep_last),
            );
        }
        let mut days = BTreeSet::new();
        for c in &scheduled {
            let day = c.created_at.date_naive();
            if days.len() < policy.keep_daily as usize && days.insert(day) {
                keep(&mut reasons, c, format!("daily backup for {day}"));
            }
        }
        let mut weeks = BTreeSet::new();
        for c in &scheduled {
            let week = c.created_at.iso_week();
            let key = (week.year(), week.week());
            if weeks.len() < policy.keep_weekly as usize && weeks.insert(key) {
                keep(
                    &mut reasons,
                    c,
                    format!("weekly backup for {}-W{:02}", key.0, key.1),
                );
            }
        }
    }

    let protective: Vec<&PruneCandidate> = sorted
        .iter()
        .copied()
        .filter(|c| matches!(c.kind, BackupKind::Safety | BackupKind::PreMigration))
        .collect();
    for (i, c) in protective.iter().enumerate() {
        if policy.keep_safety_last == 0 {
            keep(&mut reasons, c, "safety copies are not limited".into());
        } else if i < policy.keep_safety_last as usize {
            keep(
                &mut reasons,
                c,
                format!("among the last {} safety copies", policy.keep_safety_last),
            );
        }
    }

    // Size bound: give up the oldest unprotected scheduled backups first.
    if let Some(max) = policy.max_total_bytes {
        let automatic_kept = |reasons: &BTreeMap<&str, Vec<String>>| -> u64 {
            sorted
                .iter()
                .filter(|c| c.kind != BackupKind::Manual && reasons.contains_key(c.id.as_str()))
                .map(|c| c.size_bytes)
                .sum()
        };
        for c in scheduled.iter().rev() {
            if automatic_kept(&reasons) <= max {
                break;
            }
            if !protected.contains(c.id.as_str()) {
                reasons.remove(c.id.as_str());
            }
        }
    }

    let mut plan = PrunePlan::default();
    for c in &sorted {
        match reasons.remove(c.id.as_str()) {
            Some(r) => {
                plan.kept_bytes += c.size_bytes;
                plan.keep.push(KeptBackup {
                    id: c.id.clone(),
                    reasons: r,
                });
            }
            None => {
                plan.freed_bytes += c.size_bytes;
                plan.delete.push(c.id.clone());
            }
        }
    }
    plan.delete.reverse();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn settings(interval_hours: u32) -> ScheduleSettings {
        ScheduleSettings {
            enabled: true,
            interval_hours,
            destination_dir: Some(std::env::temp_dir()),
            ..Default::default()
        }
    }

    fn cand(id: &str, kind: BackupKind, at: &str, verified: bool) -> PruneCandidate {
        PruneCandidate {
            id: id.into(),
            kind,
            created_at: t(at),
            size_bytes: 100,
            verified,
        }
    }

    fn ids(list: &[KeptBackup]) -> Vec<&str> {
        list.iter().map(|k| k.id.as_str()).collect()
    }

    #[test]
    fn due_now_follows_the_interval() {
        let s = settings(24);
        let now = t("2026-05-10T12:00:00Z");
        assert!(due_now(&s, None, now), "never backed up");
        assert!(!due_now(&s, Some(t("2026-05-10T00:00:00Z")), now));
        assert!(!due_now(&s, Some(t("2026-05-09T12:00:01Z")), now));
        assert!(
            due_now(&s, Some(t("2026-05-09T12:00:00Z")), now),
            "exactly one interval ago"
        );
        assert!(due_now(&s, Some(t("2026-05-01T00:00:00Z")), now));
        assert!(
            due_now(&s, Some(t("2026-06-01T00:00:00Z")), now),
            "a last success in the future is not trusted"
        );
    }

    #[test]
    fn disabled_or_unconfigured_schedules_are_never_due() {
        let now = t("2026-05-10T12:00:00Z");
        let mut s = settings(1);
        s.enabled = false;
        assert!(!due_now(&s, None, now));
        assert_eq!(next_due(&s, None, now), None);
        let mut s = settings(1);
        s.destination_dir = None;
        assert!(!due_now(&s, None, now));
    }

    #[test]
    fn next_due_is_last_plus_interval_but_never_in_the_past() {
        let s = settings(6);
        let now = t("2026-05-10T12:00:00Z");
        assert_eq!(
            next_due(&s, Some(t("2026-05-10T09:00:00Z")), now),
            Some(t("2026-05-10T15:00:00Z"))
        );
        assert_eq!(
            next_due(&s, Some(t("2026-05-09T09:00:00Z")), now),
            Some(now)
        );
        assert_eq!(next_due(&s, None, now), Some(now));
    }

    #[test]
    fn settings_validation() {
        assert!(ScheduleSettings::default().validate().is_ok());
        assert!(settings(24).validate().is_ok());
        assert!(settings(0).validate().is_err());
        let mut s = settings(24);
        s.destination_dir = None;
        assert!(s.validate().is_err(), "enabled without a destination");
        let mut s = settings(24);
        s.destination_dir = Some(PathBuf::from("relative/dir"));
        assert!(s.validate().is_err());
        let json = serde_json::to_string(&settings(12)).unwrap();
        assert_eq!(
            serde_json::from_str::<ScheduleSettings>(&json).unwrap(),
            settings(12)
        );
    }

    #[test]
    fn keep_last_keeps_the_newest_n() {
        let now = t("2026-05-10T12:00:00Z");
        let c: Vec<_> = (1..=6)
            .map(|d| {
                cand(
                    &format!("s{d}"),
                    BackupKind::Scheduled,
                    &format!("2026-05-0{d}T03:00:00Z"),
                    true,
                )
            })
            .collect();
        let policy = RetentionPolicy {
            keep_last: 2,
            keep_daily: 0,
            keep_weekly: 0,
            keep_safety_last: 5,
            max_total_bytes: None,
        };
        let plan = plan_prune(&c, &policy, now);
        assert_eq!(ids(&plan.keep), vec!["s6", "s5"]);
        assert_eq!(plan.delete, vec!["s1", "s2", "s3", "s4"], "oldest first");
        assert_eq!((plan.kept_bytes, plan.freed_bytes), (200, 400));
    }

    #[test]
    fn daily_and_weekly_rules_keep_the_newest_of_each_period() {
        let now = t("2026-05-20T12:00:00Z");
        let c = vec![
            cand("mon-a", BackupKind::Scheduled, "2026-05-18T01:00:00Z", true),
            cand("mon-b", BackupKind::Scheduled, "2026-05-18T13:00:00Z", true),
            cand("sun", BackupKind::Scheduled, "2026-05-17T13:00:00Z", true),
            cand(
                "prev-week-a",
                BackupKind::Scheduled,
                "2026-05-12T13:00:00Z",
                true,
            ),
            cand(
                "prev-week-b",
                BackupKind::Scheduled,
                "2026-05-13T13:00:00Z",
                true,
            ),
            cand("old", BackupKind::Scheduled, "2026-04-01T13:00:00Z", true),
        ];
        let daily = RetentionPolicy {
            keep_last: 0,
            keep_daily: 2,
            keep_weekly: 0,
            keep_safety_last: 0,
            max_total_bytes: None,
        };
        assert_eq!(ids(&plan_prune(&c, &daily, now).keep), vec!["mon-b", "sun"]);

        // ISO weeks: 18 May is a Monday (W21); 17 May is the Sunday of W20, with 12 and 13 May.
        let weekly = RetentionPolicy {
            keep_last: 0,
            keep_daily: 0,
            keep_weekly: 2,
            keep_safety_last: 0,
            max_total_bytes: None,
        };
        let plan = plan_prune(&c, &weekly, now);
        assert_eq!(ids(&plan.keep), vec!["mon-b", "sun"]);
        assert_eq!(
            plan.delete,
            vec!["old", "prev-week-a", "prev-week-b", "mon-a"]
        );

        let combined = RetentionPolicy {
            keep_last: 1,
            keep_daily: 3,
            keep_weekly: 3,
            keep_safety_last: 0,
            max_total_bytes: None,
        };
        let plan = plan_prune(&c, &combined, now);
        assert_eq!(ids(&plan.keep), vec!["mon-b", "sun", "prev-week-b", "old"]);
        let mon_b = &plan.keep[0];
        assert!(mon_b.reasons.len() >= 3, "{:?}", mon_b.reasons);
    }

    #[test]
    fn the_only_verified_backup_is_never_deleted() {
        let now = t("2026-05-10T12:00:00Z");
        let c = vec![
            cand(
                "old-verified",
                BackupKind::Scheduled,
                "2026-01-01T00:00:00Z",
                true,
            ),
            cand(
                "new-1",
                BackupKind::Scheduled,
                "2026-05-08T00:00:00Z",
                false,
            ),
            cand(
                "new-2",
                BackupKind::Scheduled,
                "2026-05-09T00:00:00Z",
                false,
            ),
        ];
        let policy = RetentionPolicy {
            keep_last: 1,
            keep_daily: 0,
            keep_weekly: 0,
            keep_safety_last: 0,
            max_total_bytes: Some(1),
        };
        let plan = plan_prune(&c, &policy, now);
        assert_eq!(ids(&plan.keep), vec!["new-2", "old-verified"]);
        assert_eq!(plan.delete, vec!["new-1"]);
        let reasons = &plan.keep[1].reasons;
        assert!(
            reasons.iter().any(|r| r.contains("verified")),
            "{reasons:?}"
        );
    }

    #[test]
    fn manual_and_future_backups_are_never_deleted_and_safety_copies_have_their_own_limit() {
        let now = t("2026-05-10T12:00:00Z");
        let c = vec![
            cand(
                "manual-old",
                BackupKind::Manual,
                "2020-01-01T00:00:00Z",
                false,
            ),
            cand(
                "future",
                BackupKind::Scheduled,
                "2027-01-01T00:00:00Z",
                false,
            ),
            cand("s1", BackupKind::Scheduled, "2026-05-01T00:00:00Z", true),
            cand("s2", BackupKind::Scheduled, "2026-05-02T00:00:00Z", true),
            cand("safety-1", BackupKind::Safety, "2026-04-01T00:00:00Z", true),
            cand("safety-2", BackupKind::Safety, "2026-04-02T00:00:00Z", true),
            cand(
                "premig",
                BackupKind::PreMigration,
                "2026-04-03T00:00:00Z",
                true,
            ),
        ];
        let policy = RetentionPolicy {
            keep_last: 1,
            keep_daily: 0,
            keep_weekly: 0,
            keep_safety_last: 2,
            max_total_bytes: None,
        };
        let plan = plan_prune(&c, &policy, now);
        // keep_last counts the future-dated one as newest; s2 survives as the newest verified.
        assert_eq!(plan.delete, vec!["safety-1", "s1"]);
        let kept = ids(&plan.keep);
        for id in ["manual-old", "future", "s2", "safety-2", "premig"] {
            assert!(kept.contains(&id), "{id} must be kept: {kept:?}");
        }
    }

    #[test]
    fn size_bound_drops_oldest_first_but_keeps_the_protected_ones() {
        let now = t("2026-05-10T12:00:00Z");
        let c: Vec<_> = (1..=5)
            .map(|d| {
                cand(
                    &format!("s{d}"),
                    BackupKind::Scheduled,
                    &format!("2026-05-0{d}T03:00:00Z"),
                    d == 2,
                )
            })
            .collect();
        let policy = RetentionPolicy {
            keep_last: 5,
            keep_daily: 0,
            keep_weekly: 0,
            keep_safety_last: 0,
            max_total_bytes: Some(250),
        };
        let plan = plan_prune(&c, &policy, now);
        // 500 bytes kept by keep_last; the bound removes s1, then (s2 is the newest verified: protected) s3, s4.
        assert_eq!(ids(&plan.keep), vec!["s5", "s2"]);
        assert_eq!(plan.delete, vec!["s1", "s3", "s4"]);

        let impossible = RetentionPolicy {
            max_total_bytes: Some(0),
            ..policy
        };
        let plan = plan_prune(&c, &impossible, now);
        assert_eq!(
            ids(&plan.keep),
            vec!["s5", "s2"],
            "the bound never removes the newest or the newest verified backup"
        );
    }

    #[test]
    fn an_empty_policy_prunes_nothing_and_no_candidates_is_fine() {
        let now = t("2026-05-10T12:00:00Z");
        let c: Vec<_> = (1..=3)
            .map(|d| {
                cand(
                    &format!("s{d}"),
                    BackupKind::Scheduled,
                    &format!("2026-05-0{d}T03:00:00Z"),
                    false,
                )
            })
            .collect();
        let none = RetentionPolicy {
            keep_last: 0,
            keep_daily: 0,
            keep_weekly: 0,
            keep_safety_last: 0,
            max_total_bytes: None,
        };
        assert!(plan_prune(&c, &none, now).delete.is_empty());
        assert_eq!(
            plan_prune(&[], &RetentionPolicy::default(), now),
            PrunePlan::default()
        );
    }

    #[test]
    fn every_candidate_is_either_kept_or_deleted_exactly_once() {
        let now = t("2026-05-10T12:00:00Z");
        let kinds = [
            BackupKind::Scheduled,
            BackupKind::Manual,
            BackupKind::Safety,
            BackupKind::PreMigration,
        ];
        let c: Vec<_> = (0..40)
            .map(|i| {
                cand(
                    &format!("b{i:02}"),
                    kinds[i % 4],
                    &format!("2026-0{}-{:02}T0{}:00:00Z", 1 + i % 5, 1 + i % 27, i % 9),
                    i % 3 == 0,
                )
            })
            .collect();
        for policy in [
            RetentionPolicy::default(),
            RetentionPolicy {
                keep_last: 1,
                keep_daily: 1,
                keep_weekly: 1,
                keep_safety_last: 1,
                max_total_bytes: Some(300),
            },
        ] {
            let plan = plan_prune(&c, &policy, now);
            let mut all: Vec<&str> = plan
                .keep
                .iter()
                .map(|k| k.id.as_str())
                .chain(plan.delete.iter().map(String::as_str))
                .collect();
            all.sort();
            let mut expected: Vec<&str> = c.iter().map(|x| x.id.as_str()).collect();
            expected.sort();
            assert_eq!(all, expected);
            assert!(
                plan.keep
                    .iter()
                    .any(|k| c.iter().any(|x| x.id == k.id && x.verified)),
                "a verified backup survives"
            );
            assert!(!plan.delete.iter().any(|id| {
                c.iter()
                    .any(|x| &x.id == id && x.kind == BackupKind::Manual)
            }));
        }
    }
}
