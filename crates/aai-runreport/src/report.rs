//! Assembling a [`RunReport`] from what was loaded.

use crate::analyze;
use crate::claims;
use crate::load::{self, Recorded};
use crate::model::{
    ClaimSource, Cost, EmployeeClaim, HandoverEntry, ModelLabel, ModelSection, Outcome, RunReport,
    Timing, UsageSection,
};
use aai_runtime::{HandoverReason, ModelRef};

pub(crate) const ATTRIBUTION: &str = "usage-log rows are not linked to a run; they were matched by employee, task (or no task) and the run's time window, so another run of the same employee on the same task at the same time would be counted too";

fn label(m: &ModelRef) -> ModelLabel {
    ModelLabel {
        provider: Some(m.provider.clone()),
        model_id: m.model_id.clone(),
        account_id: m.account_id.to_string(),
    }
}

fn is_fallback(r: &HandoverReason) -> bool {
    matches!(
        r,
        HandoverReason::UsageLimit { .. }
            | HandoverReason::ProviderUnavailable { .. }
            | HandoverReason::ModelIncompatible { .. }
    )
}

pub(crate) fn assemble(rec: Recorded) -> RunReport {
    let Recorded {
        run,
        executions,
        approvals,
        handovers,
        last_message,
        usage,
        models_seen,
    } = rec;
    let state = &run.state;
    let mut not_recorded = Vec::new();
    let mut truncated = Vec::new();
    let mut cap = |hit: bool, what: &str, limit: i64| {
        if hit {
            truncated.push(format!("{what}: only the first {limit} were read"));
        }
    };
    cap(executions.truncated, "tool calls", load::MAX_EXECUTIONS);
    cap(
        approvals.truncated,
        "approval requests",
        load::MAX_APPROVALS,
    );
    cap(handovers.truncated, "handover reports", load::MAX_HANDOVERS);
    cap(
        models_seen.truncated,
        "models in the usage log",
        load::MAX_MODELS,
    );

    let execs = &executions.rows;
    let (files, file_gaps) = analyze::files(execs);
    not_recorded.extend(file_gaps);
    let (commands, checks) = analyze::commands_and_checks(execs);

    // Models: each handover names the outgoing model; the next one to serve
    // the run is the next handover's outgoing model, or the last model.
    let last_model = state.current_model.as_ref().map(label);
    let hs = &handovers.rows;
    let handover_entries: Vec<HandoverEntry> = hs
        .iter()
        .enumerate()
        .map(|(i, h)| HandoverEntry {
            at: h.at,
            reason: h.reason.summary(),
            is_fallback: is_fallback(&h.reason),
            from_model: h.from_model.as_ref().map(label),
            next_model: match hs.get(i + 1) {
                Some(n) => n.from_model.as_ref().map(label),
                None => last_model.clone(),
            },
        })
        .collect();
    if last_model.is_none() && models_seen.rows.is_empty() {
        not_recorded.push("which model served the run".into());
    }

    let totals = usage.totals;
    let cost = if totals.requests == 0 {
        not_recorded.push(
            "model requests and cost: no usage-log row matched this run's employee, task and time window"
                .into(),
        );
        Cost::NotRecorded
    } else if usage.priced == 0 {
        Cost::Unpriced {
            requests: totals.requests,
        }
    } else if usage.priced < totals.requests {
        Cost::PartlyPriced {
            known_usd: usage.known_usd.unwrap_or(0.0),
            unpriced_requests: totals.requests - usage.priced,
        }
    } else {
        Cost::Priced {
            usd: usage.known_usd.unwrap_or(0.0),
        }
    };
    if state.input_tokens == 0 && state.output_tokens == 0 {
        not_recorded.push("tokens: the runtime recorded no provider token counts".into());
    }

    let employee_claim = match (&state.result, last_message) {
        (Some(text), _) => Some(EmployeeClaim {
            source: ClaimSource::FinalResult,
            text: text.clone(),
        }),
        (None, Some(text)) => Some(EmployeeClaim {
            source: ClaimSource::LastMessage,
            text,
        }),
        (None, None) => {
            not_recorded.push("a final message from the employee".into());
            None
        }
    };
    let claims_vs_evidence = claims::assess(
        employee_claim.as_ref().map(|c| c.text.as_str()),
        &checks,
        run.status,
        &state.notes.files_modified,
        &files,
    );

    let finished = run.status.is_terminal();
    if !finished {
        not_recorded.push(
            "an end time: the run has not ended, so times run to its last recorded update".into(),
        );
    }
    let end = run.finished_at.unwrap_or(run.updated_at);

    RunReport {
        run_id: run.id,
        employee_id: run.employee_id,
        employee_name: state.identity.name.clone(),
        company_id: run.company_id,
        task_id: run.task_id,
        objective: run.objective.clone(),
        outcome: Outcome {
            status: run.status,
            finished,
            stop_reason: state.status_reason.clone(),
            steps: state.steps,
        },
        timing: Timing {
            started_at: run.created_at,
            finished_at: run.finished_at,
            last_update_at: run.updated_at,
            wall_clock_secs: (end - run.created_at).num_seconds().max(0),
        },
        models: ModelSection {
            last_model,
            switches_counted: state.model_switches,
            handovers: handover_entries,
            models_seen: models_seen.rows,
        },
        usage: UsageSection {
            input_tokens: state.input_tokens,
            output_tokens: state.output_tokens,
            requests: (totals.requests > 0).then_some(totals),
            cost,
            attribution: ATTRIBUTION.into(),
        },
        tool_calls: analyze::tally(execs),
        unconfirmed: analyze::unconfirmed(execs),
        files,
        commands,
        checks,
        approvals: approvals.rows,
        employee_claim,
        claims_vs_evidence,
        not_recorded,
        truncated,
        generated_at: aai_core::now(),
    }
}
