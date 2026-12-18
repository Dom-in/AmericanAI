//! Plain Markdown rendering of a [`RunReport`]. Recorded text (objective,
//! commands, the employee's words) is escaped or fenced so it cannot change
//! the report's structure.

mod text;

use crate::model::{CheckVerdict, ClaimSource, Cost, RunReport, Support};
use std::fmt::Write;
use text::{change, check_kind, claim_kind, code, duration, fenced, model, outcome, plain, snake};

impl RunReport {
    /// The report as plain Markdown, for a task result or the run screen.
    pub fn to_markdown(&self) -> String {
        let mut s = String::new();
        self.write_markdown(&mut s)
            .expect("writing to a String cannot fail");
        s
    }

    fn write_markdown(&self, s: &mut String) -> std::fmt::Result {
        writeln!(s, "# Run report: {}\n", plain(&self.objective))?;
        let task = self.task_id.map(|t| code(&t.to_string()));
        writeln!(
            s,
            "Run {} by {} ({}). Task: {}.\n",
            code(&self.run_id.to_string()),
            plain(&self.employee_name),
            code(&self.employee_id.to_string()),
            task.as_deref().unwrap_or("none")
        )?;
        writeln!(
            s,
            "Built from recorded data only; generated {}.\n",
            self.generated_at.to_rfc3339()
        )?;

        let o = &self.outcome;
        writeln!(s, "## Outcome\n")?;
        let ended = if o.finished { "ended" } else { "has not ended" };
        writeln!(s, "- Status: {} (the run {ended})", snake(&o.status))?;
        match &o.stop_reason {
            Some(r) => writeln!(s, "- Reason recorded: {}", plain(r))?,
            None => writeln!(s, "- Reason recorded: none")?,
        }
        writeln!(s, "- Model steps: {}", o.steps)?;
        let t = &self.timing;
        writeln!(s, "- Started: {}", t.started_at.to_rfc3339())?;
        match t.finished_at {
            Some(f) => writeln!(s, "- Ended: {}", f.to_rfc3339())?,
            None => writeln!(
                s,
                "- Ended: not recorded (last update {})",
                t.last_update_at.to_rfc3339()
            )?,
        }
        writeln!(
            s,
            "- Wall-clock time: {} (includes waiting)\n",
            duration(t.wall_clock_secs)
        )?;

        self.write_models(s)?;
        self.write_work(s)?;
        self.write_claims(s)
    }

    fn write_models(&self, s: &mut String) -> std::fmt::Result {
        let m = &self.models;
        writeln!(s, "## Model and usage\n")?;
        match &m.last_model {
            Some(l) => writeln!(s, "- Last model: {}", model(l))?,
            None => writeln!(s, "- Last model: not recorded")?,
        }
        writeln!(
            s,
            "- Model switches counted by the runtime: {}",
            m.switches_counted
        )?;
        for h in &m.handovers {
            let from = h
                .from_model
                .as_ref()
                .map(model)
                .unwrap_or_else(|| "no model".into());
            let next = h
                .next_model
                .as_ref()
                .map(model)
                .unwrap_or_else(|| "not recorded".into());
            let kind = if h.is_fallback {
                "fallback"
            } else {
                "handover"
            };
            writeln!(
                s,
                "  - {} {kind}: {} -> {} ({})",
                h.at.to_rfc3339(),
                from,
                next,
                plain(&h.reason)
            )?;
        }
        if !m.models_seen.is_empty() {
            writeln!(s, "- Models in the usage log:")?;
            for u in &m.models_seen {
                writeln!(
                    s,
                    "  - {}: {} request(s), {} failed",
                    model(&u.model),
                    u.requests,
                    u.failed_requests
                )?;
            }
        }
        let u = &self.usage;
        writeln!(
            s,
            "- Tokens (provider-reported, summed by the runtime): {} in, {} out",
            u.input_tokens, u.output_tokens
        )?;
        match &u.requests {
            Some(r) => writeln!(
                s,
                "- Requests in the usage log: {} ({} failed)",
                r.requests, r.failed
            )?,
            None => writeln!(s, "- Requests in the usage log: not recorded")?,
        }
        let cost = match &u.cost {
            Cost::NotRecorded => "not recorded".to_string(),
            Cost::Unpriced { requests } => {
                format!("unpriced ({requests} request(s), no known price)")
            }
            Cost::PartlyPriced {
                known_usd,
                unpriced_requests,
            } => format!(
                "at least ${known_usd:.4} ({unpriced_requests} request(s) unpriced, not included)"
            ),
            Cost::Priced { usd } => format!("${usd:.4}"),
        };
        writeln!(s, "- Cost: {cost}")?;
        writeln!(s, "- Note: {}\n", u.attribution)
    }

    fn write_work(&self, s: &mut String) -> std::fmt::Result {
        let t = &self.tool_calls;
        writeln!(s, "## Tool calls\n")?;
        writeln!(
            s,
            "{} recorded: {} succeeded, {} failed, {} uncertain, {} cancelled, {} awaiting approval, {} started and never finished.\n",
            t.total,
            t.succeeded,
            t.failed,
            t.uncertain,
            t.cancelled,
            t.awaiting_approval,
            t.started
        )?;

        writeln!(s, "## Files\n")?;
        if self.files.is_empty() {
            writeln!(s, "No file changes were recorded.\n")?;
        } else {
            for f in &self.files {
                let changes: Vec<&str> = f.changes.iter().map(|c| change(*c)).collect();
                writeln!(
                    s,
                    "- {}: {} (by {})",
                    code(&f.path),
                    changes.join(", "),
                    plain(&f.sources.join(", "))
                )?;
            }
            writeln!(s)?;
        }

        writeln!(s, "## Commands\n")?;
        if self.commands.is_empty() {
            writeln!(s, "No commands were recorded.\n")?;
        } else {
            for c in &self.commands {
                let took = c
                    .duration_ms
                    .map(|d| format!(", {d} ms"))
                    .unwrap_or_default();
                writeln!(
                    s,
                    "- {}: {}{took} [{} {}]",
                    code(&c.command),
                    outcome(&c.outcome),
                    plain(&c.tool),
                    code(&c.call_id)
                )?;
            }
            writeln!(s)?;
        }

        writeln!(s, "## Checks\n")?;
        if self.checks.is_empty() {
            writeln!(
                s,
                "No tests, builds, lints or format checks were recorded.\n"
            )?;
        } else {
            for c in &self.checks {
                let verdict = match c.verdict {
                    CheckVerdict::Passed => "PASSED",
                    CheckVerdict::Failed => "FAILED",
                    CheckVerdict::Unknown => "RESULT UNKNOWN",
                };
                let counts = match (c.passed, c.failed, c.ignored) {
                    (Some(p), Some(f), Some(i)) => {
                        format!(" ({p} passed, {f} failed, {i} ignored)")
                    }
                    _ => String::new(),
                };
                writeln!(
                    s,
                    "- {} {}: {verdict}{counts}; basis: {}",
                    check_kind(c.kind),
                    code(&c.command),
                    plain(&c.basis)
                )?;
            }
            writeln!(s)?;
        }

        writeln!(s, "## Approvals\n")?;
        if self.approvals.is_empty() {
            writeln!(s, "No approvals were requested.\n")?;
        } else {
            for a in &self.approvals {
                let by = a
                    .decided_by
                    .as_deref()
                    .map(|b| format!(" by {}", plain(b)))
                    .unwrap_or_default();
                let note = a
                    .decision_note
                    .as_deref()
                    .map(|n| format!("; note: {}", plain(n)))
                    .unwrap_or_default();
                let ran = a
                    .outcome
                    .as_deref()
                    .map(|o| format!("; execution outcome: {}", plain(o)))
                    .unwrap_or_default();
                writeln!(
                    s,
                    "- {} ({} risk): {}{by}{note}{ran}. {}",
                    code(&a.tool),
                    plain(&a.risk),
                    plain(&a.status),
                    plain(&a.summary)
                )?;
            }
            writeln!(s)?;
        }

        if !self.unconfirmed.is_empty() {
            writeln!(s, "## Operations with an unconfirmed outcome\n")?;
            writeln!(
                s,
                "These calls could change something and their outcome is not recorded as finished. Check the real state before relying on them.\n"
            )?;
            for u in &self.unconfirmed {
                writeln!(
                    s,
                    "- {} {} [{}]: {}",
                    code(&u.tool),
                    code(&u.arguments),
                    code(&u.call_id),
                    snake(&u.status)
                )?;
            }
            writeln!(s)?;
        }
        Ok(())
    }

    fn write_claims(&self, s: &mut String) -> std::fmt::Result {
        writeln!(s, "## The employee's claim (not evidence)\n")?;
        match &self.employee_claim {
            Some(c) => {
                let what = match c.source {
                    ClaimSource::FinalResult => "the final answer the run delivered",
                    ClaimSource::LastMessage => {
                        "the employee's last message (no final answer was delivered)"
                    }
                };
                writeln!(
                    s,
                    "Below is {what}, as the employee wrote it. It is the employee's claim, not a verified fact.\n"
                )?;
                writeln!(s, "{}", fenced(&c.text))?;
            }
            None => writeln!(s, "Not recorded.\n")?,
        }

        writeln!(s, "## Claims vs evidence\n")?;
        if self.claims_vs_evidence.is_empty() {
            writeln!(
                s,
                "No claim of passing tests, builds, lint or completion was found to check.\n"
            )?;
        } else {
            for c in &self.claims_vs_evidence {
                let tag = match c.support {
                    Support::Supported => "SUPPORTED",
                    Support::Contradicted => "CONTRADICTED",
                    Support::Unsupported => "NO EVIDENCE",
                };
                writeln!(
                    s,
                    "- {tag}: {} (\"{}\"): {}",
                    claim_kind(c.kind),
                    plain(&c.quote),
                    plain(&c.explanation)
                )?;
            }
            writeln!(s)?;
        }

        if !self.not_recorded.is_empty() {
            writeln!(s, "## Not recorded\n")?;
            for n in &self.not_recorded {
                writeln!(s, "- {}", plain(n))?;
            }
            writeln!(s)?;
        }
        if !self.truncated.is_empty() {
            writeln!(s, "## Incomplete lists\n")?;
            for n in &self.truncated {
                writeln!(s, "- {}", plain(n))?;
            }
            writeln!(s)?;
        }
        Ok(())
    }
}
