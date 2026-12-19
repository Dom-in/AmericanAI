//! The owner's settings for context saving, and the savings report.

use crate::caps::{OutputCap, TaskKind, default_caps};
use crate::compact::CompactionSettings;
use crate::truncate::{OutputLimit, OutputLimits};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Every technique can be switched off. Defaults are on and conservative.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextPolicy {
    pub prompt_cache: bool,
    pub trim_tools: bool,
    /// 0 = no cap on the number of tools sent.
    pub max_tools: usize,
    pub truncate_outputs: bool,
    /// Filter cargo and git output (progress, passing tests) before the
    /// byte limit is applied. Part of output truncation: off when that is.
    pub filter_commands: bool,
    pub output_limits: OutputLimits,
    pub compact_history: bool,
    /// History budget as a share of the model's context window, in percent.
    pub history_window_percent: u8,
    /// Used when the window is unknown.
    pub history_budget_fallback: u32,
    pub keep_latest_units: usize,
    pub summary_allowance: u32,
    pub dedupe_reads: bool,
    pub cap_outputs: bool,
    pub output_caps: BTreeMap<TaskKind, OutputCap>,
}

impl Default for ContextPolicy {
    fn default() -> Self {
        Self {
            prompt_cache: true,
            trim_tools: true,
            max_tools: 24,
            truncate_outputs: true,
            filter_commands: true,
            output_limits: OutputLimits::default(),
            compact_history: true,
            history_window_percent: 60,
            history_budget_fallback: 24_000,
            keep_latest_units: 6,
            summary_allowance: 1_024,
            dedupe_reads: true,
            cap_outputs: true,
            output_caps: default_caps(),
        }
    }
}

impl ContextPolicy {
    /// Compaction settings for a model with `context_window` (if known).
    pub fn compaction(&self, context_window: Option<u32>) -> CompactionSettings {
        let budget = context_window.map_or(self.history_budget_fallback, |w| {
            (u64::from(w) * u64::from(self.history_window_percent.min(100)) / 100) as u32
        });
        CompactionSettings {
            budget_tokens: budget,
            keep_latest: self.keep_latest_units,
            summary_allowance: self.summary_allowance,
        }
    }

    /// The base policy with company then employee overrides applied.
    pub fn resolve(
        &self,
        company: Option<&PolicyOverride>,
        employee: Option<&PolicyOverride>,
    ) -> ContextPolicy {
        let mut p = self.clone();
        for o in [company, employee].into_iter().flatten() {
            o.apply(&mut p);
        }
        p
    }
}

/// Fields left `None` keep the value from the level above.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PolicyOverride {
    pub prompt_cache: Option<bool>,
    pub trim_tools: Option<bool>,
    pub max_tools: Option<usize>,
    pub truncate_outputs: Option<bool>,
    pub filter_commands: Option<bool>,
    pub default_output_limit: Option<OutputLimit>,
    /// Merged into the per-tool limits.
    pub tool_output_limits: BTreeMap<String, OutputLimit>,
    pub compact_history: Option<bool>,
    pub history_window_percent: Option<u8>,
    pub history_budget_fallback: Option<u32>,
    pub keep_latest_units: Option<usize>,
    pub summary_allowance: Option<u32>,
    pub dedupe_reads: Option<bool>,
    pub cap_outputs: Option<bool>,
    /// Merged into the caps table.
    pub output_caps: BTreeMap<TaskKind, OutputCap>,
}

impl PolicyOverride {
    pub fn apply(&self, p: &mut ContextPolicy) {
        macro_rules! set {
            ($($f:ident),*) => { $( if let Some(v) = self.$f { p.$f = v; } )* };
        }
        set!(
            prompt_cache,
            trim_tools,
            max_tools,
            truncate_outputs,
            filter_commands,
            compact_history,
            history_window_percent,
            history_budget_fallback,
            keep_latest_units,
            summary_allowance,
            dedupe_reads,
            cap_outputs
        );
        if let Some(l) = self.default_output_limit {
            p.output_limits.default = l;
        }
        p.output_limits
            .per_tool
            .extend(self.tool_output_limits.iter().map(|(k, v)| (k.clone(), *v)));
        p.output_caps
            .extend(self.output_caps.iter().map(|(k, v)| (*k, *v)));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Technique {
    ToolTrimming,
    OutputTruncation,
    HistoryCompaction,
    ReadDedupe,
}

/// One saving, measured by counting the actual text before and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saving {
    pub technique: Technique,
    pub before_tokens: u32,
    pub after_tokens: u32,
}

/// Estimated tokens saved per technique. Every figure is computed from the
/// sizes of real requests with the token counter in use, and is labelled
/// an estimate unless that counter was exact for both sides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavingsReport {
    pub savings: Vec<Saving>,
    /// False if any figure came from the heuristic estimator.
    pub exact: bool,
}

impl Default for SavingsReport {
    fn default() -> Self {
        Self::new()
    }
}

impl SavingsReport {
    pub fn new() -> Self {
        Self {
            savings: Vec::new(),
            exact: true,
        }
    }

    /// Records one before/after pair. Nothing is recorded when nothing was
    /// saved. `exact` says whether both counts were exact.
    pub fn record(&mut self, technique: Technique, before: u32, after: u32, exact: bool) {
        if after >= before {
            return;
        }
        self.exact &= exact;
        self.savings.push(Saving {
            technique,
            before_tokens: before,
            after_tokens: after,
        });
    }

    pub fn saved(&self, technique: Technique) -> u64 {
        self.savings
            .iter()
            .filter(|s| s.technique == technique)
            .map(|s| u64::from(s.before_tokens - s.after_tokens))
            .sum()
    }

    pub fn total_saved(&self) -> u64 {
        self.savings
            .iter()
            .map(|s| u64::from(s.before_tokens - s.after_tokens))
            .sum()
    }

    /// Per-technique totals, for display ("about N tokens, estimated").
    pub fn by_technique(&self) -> BTreeMap<Technique, u64> {
        let mut m = BTreeMap::new();
        for s in &self.savings {
            *m.entry(s.technique).or_insert(0) += u64::from(s.before_tokens - s.after_tokens);
        }
        m
    }

    pub fn merge(&mut self, other: &SavingsReport) {
        self.exact &= other.exact;
        self.savings.extend(other.savings.iter().copied());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn employee_override_beats_company_beats_base() {
        let company = PolicyOverride {
            max_tools: Some(10),
            trim_tools: Some(false),
            ..Default::default()
        };
        let employee = PolicyOverride {
            max_tools: Some(5),
            ..Default::default()
        };
        let p = ContextPolicy::default().resolve(Some(&company), Some(&employee));
        assert_eq!(p.max_tools, 5);
        assert!(!p.trim_tools);
        assert!(p.compact_history);
    }

    #[test]
    fn policy_round_trips_and_partial_json_uses_defaults() {
        let p = ContextPolicy::default();
        let j = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<ContextPolicy>(&j).unwrap(), p);
        let partial: ContextPolicy = serde_json::from_str(r#"{"max_tools": 3}"#).unwrap();
        assert_eq!(partial.max_tools, 3);
        assert!(partial.dedupe_reads);
        let o: PolicyOverride = serde_json::from_str(
            r#"{"output_caps": {"chat": {"max_tokens": 9, "thinking_tokens": 0}}}"#,
        )
        .unwrap();
        assert_eq!(
            ContextPolicy::default().resolve(None, Some(&o)).output_caps[&TaskKind::Chat]
                .max_tokens,
            9
        );
    }

    #[test]
    fn compaction_budget_follows_window() {
        let p = ContextPolicy::default();
        assert_eq!(p.compaction(Some(100_000)).budget_tokens, 60_000);
        assert_eq!(p.compaction(None).budget_tokens, 24_000);
    }

    #[test]
    fn savings_only_from_real_reductions() {
        let mut r = SavingsReport::new();
        r.record(Technique::ToolTrimming, 1000, 400, false);
        r.record(Technique::ReadDedupe, 50, 80, true); // grew: not a saving
        r.record(Technique::ToolTrimming, 100, 90, false);
        assert_eq!(r.saved(Technique::ToolTrimming), 610);
        assert_eq!(r.total_saved(), 610);
        assert!(!r.exact);
        assert_eq!(r.by_technique().len(), 1);
    }
}
