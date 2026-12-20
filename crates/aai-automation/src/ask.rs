//! "Ask me first": putting an owner's question in front of a step.
//!
//! The question is an ordinary approval step, inserted so that every way to
//! reach the guarded step leads through it. Pure edits of a definition;
//! saving them (and who may) is the application's business.

use crate::model::{IfUnanswered, Step, StepKind, WorkflowSpec};
use serde::{Deserialize, Serialize};

pub const MAX_QUESTION_CHARS: usize = 500;
/// Longest reminder interval or deadline: 30 days.
pub const MAX_HOURS: u32 = 24 * 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskStep {
    pub question: String,
    pub if_unanswered: Unanswered,
}

/// What happens without an answer. No choice approves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Unanswered {
    /// Wait for as long as it takes.
    Wait,
    /// Wait, and ask again every `hours`.
    Remind { hours: u32 },
    /// After `hours`, take it as a no.
    Deny { hours: u32 },
}

impl Unanswered {
    fn step_fields(self) -> Result<(Option<u64>, IfUnanswered), String> {
        let (hours, policy) = match self {
            Self::Wait => return Ok((None, IfUnanswered::Deny)),
            Self::Remind { hours } => (hours, IfUnanswered::Remind),
            Self::Deny { hours } => (hours, IfUnanswered::Deny),
        };
        if !(1..=MAX_HOURS).contains(&hours) {
            return Err(format!("choose between 1 and {MAX_HOURS} hours"));
        }
        Ok((Some(u64::from(hours) * 3600), policy))
    }
}

/// The question already in front of `step`: an approval step that leads to
/// it and that every other way to `step` goes through.
pub fn before<'a>(spec: &'a WorkflowSpec, step: &str) -> Option<&'a Step> {
    if spec.entry == step {
        return None;
    }
    let mut into = spec
        .steps
        .iter()
        .filter(|s| s.exits().iter().any(|(_, to)| *to == Some(step)));
    let only = into.next()?;
    let rejection_skips = matches!(&only.kind,
        StepKind::Approval { on_reject, .. } if on_reject.as_deref() == Some(step));
    (into.next().is_none()
        && !rejection_skips
        && matches!(only.kind, StepKind::Approval { .. })
        && only.next.as_deref() == Some(step))
    .then_some(only)
}

/// Ask `ask` before `step` runs, replacing the question already there.
pub fn set(spec: &mut WorkflowSpec, step: &str, ask: &AskStep) -> Result<(), String> {
    let question = ask.question.trim();
    if question.is_empty() {
        return Err("write what you want to be asked".into());
    }
    if question.chars().count() > MAX_QUESTION_CHARS {
        return Err(format!(
            "the question is longer than {MAX_QUESTION_CHARS} characters"
        ));
    }
    let (secs, policy) = ask.if_unanswered.step_fields()?;
    match spec.step(step).map(|s| &s.kind) {
        Some(StepKind::Action { .. }) => {}
        Some(_) => return Err("only a step that does something can be asked about".into()),
        None => return Err(format!("this automation has no step \"{step}\"")),
    }

    if let Some(existing) = before(spec, step).map(|s| s.id.clone()) {
        for s in spec.steps.iter_mut().filter(|s| s.id == existing) {
            if let StepKind::Approval {
                prompt,
                timeout_secs,
                if_unanswered,
                ..
            } = &mut s.kind
            {
                *prompt = question.to_string();
                *timeout_secs = secs;
                *if_unanswered = policy;
            }
        }
        return Ok(());
    }

    let id = free_id(spec, step);
    redirect(spec, step, &id);
    let at = spec
        .steps
        .iter()
        .position(|s| s.id == step)
        .unwrap_or(spec.steps.len());
    let kind = StepKind::Approval {
        prompt: question.to_string(),
        timeout_secs: secs,
        if_unanswered: policy,
        on_reject: None,
    };
    let gate = Step::new(id, kind).named("Ask me first").then(step);
    spec.steps.insert(at, gate);
    Ok(())
}

/// Stop asking before `step`. Says whether there was a question.
pub fn remove(spec: &mut WorkflowSpec, step: &str) -> bool {
    let Some(id) = before(spec, step).map(|s| s.id.clone()) else {
        return false;
    };
    spec.steps.retain(|s| s.id != id);
    redirect(spec, &id, step);
    true
}

/// Send everything that leads to `from` to `to` instead.
fn redirect(spec: &mut WorkflowSpec, from: &str, to: &str) {
    if spec.entry == from {
        spec.entry = to.to_string();
    }
    for s in &mut spec.steps {
        let mut exits = vec![&mut s.next];
        match &mut s.kind {
            StepKind::Branch {
                then, otherwise, ..
            } => exits.extend([then, otherwise]),
            StepKind::WaitForEvent { on_timeout, .. } => exits.push(on_timeout),
            StepKind::Approval { on_reject, .. } => exits.push(on_reject),
            StepKind::Action { .. }
            | StepKind::Delay { .. }
            | StepKind::WaitUntil { .. }
            | StepKind::Stop { .. } => {}
        }
        for exit in exits {
            if exit.as_deref() == Some(from) {
                *exit = Some(to.to_string());
            }
        }
    }
}

/// A well-formed step id (at most 64 characters) nobody uses yet.
fn free_id(spec: &WorkflowSpec, step: &str) -> String {
    let base: String = format!("ask-{step}").chars().take(56).collect();
    let mut id = base.clone();
    let mut n = 2;
    while spec.step(&id).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
