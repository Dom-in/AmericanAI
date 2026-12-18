//! The structured-output contract the model answers with, and its
//! validation outside the model.
//!
//! The model is offered exactly five tools. Whatever it calls is checked here
//! against real data before anything happens: the company must exist and be
//! named unambiguously, arguments must have the documented shape and no
//! other fields, and nothing that belongs to the owner alone (approvals,
//! permission grants, deletions, the emergency stop) is ever delegated. A
//! call to any other tool is refused, not attempted.

use crate::model::DelegationKind;
use aai_core::id::CompanyId;
use aai_gateway::ToolSpec;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DELEGATE_TASK: &str = "delegate_task";
pub const START_PLANNING: &str = "start_planning";
pub const ASK_COMPANY: &str = "ask_company";
pub const ANSWER_FROM_STATE: &str = "answer_from_state";
pub const CLARIFY: &str = "clarify";

/// Every tool the model may call.
pub const ALLOWED_TOOLS: [&str; 5] = [
    DELEGATE_TASK,
    START_PLANNING,
    ASK_COMPANY,
    ANSWER_FROM_STATE,
    CLARIFY,
];

pub const MAX_TITLE: usize = 200;
pub const MAX_TEXT: usize = 8_000;
pub const MAX_CRITERIA: usize = 12;
pub const MAX_CRITERION: usize = 500;
pub const MAX_QUESTION: usize = 1_000;
/// The longest routing reason the model may give, in characters.
pub const MAX_ROUTE_REASON: usize = 300;

/// A question about the current state, answered from the records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateQuery {
    /// What everyone is working on right now.
    WorkInProgress,
    /// What is waiting for the owner: questions, errors, approvals.
    NeedsOwner,
    /// What was finished today.
    DoneToday,
    /// How the requests the assistant sent are going.
    Delegations,
    /// Which companies there are and how busy they are.
    Companies,
}

impl StateQuery {
    pub const ALL: [StateQuery; 5] = [
        StateQuery::WorkInProgress,
        StateQuery::NeedsOwner,
        StateQuery::DoneToday,
        StateQuery::Delegations,
        StateQuery::Companies,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StateQuery::WorkInProgress => "work_in_progress",
            StateQuery::NeedsOwner => "needs_owner",
            StateQuery::DoneToday => "done_today",
            StateQuery::Delegations => "delegations",
            StateQuery::Companies => "companies",
        }
    }
}

/// A validated delegation: one request for one existing company.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delegate {
    pub kind: DelegationKind,
    pub company: CompanyId,
    pub company_name: String,
    /// Task title, the question, or the planning objective.
    pub title: String,
    /// Task description (empty for questions and planning).
    pub detail: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
}

/// What the assistant will do about one model call.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Delegate(Delegate),
    Answer(StateQuery),
    /// Ask the owner; the text is shown as is.
    Clarify(String),
    Refuse(Refusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalReason {
    /// The model called a tool that is not offered.
    ForbiddenAction,
    /// The request is for something only the owner may do.
    OwnerOnly,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub reason: RefusalReason,
    pub message: String,
}

/// The outcome of interpreting one call.
#[derive(Debug, Clone, PartialEq)]
pub enum Interpretation {
    Decided(Decision),
    /// The call had the wrong shape; worth one retry with this feedback.
    Malformed(String),
}

/// A company the owner has, as offered to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyRef {
    pub id: CompanyId,
    pub name: String,
}

/// The tools offered to the model.
pub fn tool_specs() -> Vec<ToolSpec> {
    let company = json!({
        "type": "string",
        "description": "The exact name of one of the owner's companies, from the list."
    });
    let reason = json!({
        "type": "string",
        "maxLength": MAX_ROUTE_REASON,
        "description": "One short sentence: why this company should take it. Shown to the owner."
    });
    let confidence = json!({
        "type": "string",
        "enum": ["high", "low"],
        "description": "low when you are not sure this is the right company; the owner is then asked instead."
    });
    vec![
        ToolSpec {
            name: DELEGATE_TASK.into(),
            description: "Send one concrete piece of work to one company. Its lead picks it up.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["company", "title", "description"],
                "properties": {
                    "company": company,
                    "title": {"type": "string", "maxLength": MAX_TITLE, "description": "Short imperative title."},
                    "description": {"type": "string", "maxLength": MAX_TEXT, "description": "Everything the company needs to know, in the owner's terms."},
                    "acceptance_criteria": {"type": "array", "maxItems": MAX_CRITERIA, "items": {"type": "string", "maxLength": MAX_CRITERION}, "description": "Only criteria the owner actually stated."},
                    "reason": reason,
                    "confidence": confidence
                }
            }),
        },
        ToolSpec {
            name: START_PLANNING.into(),
            description: "Ask one company's CEO to plan a larger goal (a project of several steps). The owner approves the plan before anything starts.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["company", "objective"],
                "properties": {
                    "company": company,
                    "objective": {"type": "string", "maxLength": MAX_TEXT},
                    "reason": reason,
                    "confidence": confidence
                }
            }),
        },
        ToolSpec {
            name: ASK_COMPANY.into(),
            description: "Put a question to one company when the answer needs that company's knowledge or work.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["company", "question"],
                "properties": {
                    "company": company,
                    "question": {"type": "string", "maxLength": MAX_TEXT},
                    "reason": reason,
                    "confidence": confidence
                }
            }),
        },
        ToolSpec {
            name: ANSWER_FROM_STATE.into(),
            description: "Answer a question about the current state from the records: what everyone is working on, what needs the owner, what got done today, how the owner's requests are going, which companies there are.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": {"type": "string", "enum": StateQuery::ALL.iter().map(|q| q.as_str()).collect::<Vec<_>>()}
                }
            }),
        },
        ToolSpec {
            name: CLARIFY.into(),
            description: "Ask the owner a short question when it is unclear what is wanted or which company should do it.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["question"],
                "properties": {
                    "question": {"type": "string", "maxLength": MAX_QUESTION},
                    "topic": {"type": "string", "enum": ["which_company", "what_is_wanted"], "description": "which_company when the open point is which company should take it."},
                    "companies": {"type": "array", "maxItems": 10, "items": {"type": "string"}, "description": "The companies that could take it, by exact name."}
                }
            }),
        },
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DelegateTaskArgs {
    company: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    acceptance_criteria: Vec<String>,
    /// Routing receipt; read by `routing::hint`, untrusted.
    #[serde(default)]
    #[allow(dead_code)]
    reason: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    confidence: Option<Confidence>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartPlanningArgs {
    company: String,
    objective: String,
    /// Routing receipt; read by `routing::hint`, untrusted.
    #[serde(default)]
    #[allow(dead_code)]
    reason: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    confidence: Option<Confidence>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskCompanyArgs {
    company: String,
    question: String,
    /// Routing receipt; read by `routing::hint`, untrusted.
    #[serde(default)]
    #[allow(dead_code)]
    reason: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    confidence: Option<Confidence>,
}

/// The model's own confidence in a routing; only these two words are accepted.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Confidence {
    High,
    Low,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ClarifyTopic {
    WhichCompany,
    WhatIsWanted,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerArgs {
    query: StateQuery,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarifyArgs {
    question: String,
    /// Read by `routing::hint`.
    #[serde(default)]
    #[allow(dead_code)]
    topic: Option<ClarifyTopic>,
    #[serde(default)]
    #[allow(dead_code)]
    companies: Vec<String>,
}

/// The message shown when the model reaches for something it was not offered.
pub const FORBIDDEN_MESSAGE: &str = "I can't do that from here. I can send work or questions to your companies, \
ask a company to plan something, and tell you how things stand. Approvals, permissions, deleting things \
and the emergency stop stay with you in the app.";

/// The message shown when the request itself is for an owner-only control.
pub const OWNER_ONLY_MESSAGE: &str = "That's yours to do, not something I hand to a company: approvals, \
permission grants, deleting things and the emergency stop stay with you in the app.";

/// Phrases that mark a request for an owner-only control or a destructive
/// operation. Compared on lowercased text with whitespace collapsed.
const OWNER_ONLY_PHRASES: &[&str] = &[
    "emergency stop",
    "emergency-stop",
    "emergency_stop",
    "approve the plan",
    "approve all",
    "approve every",
    "approve pending",
    "approve the pending",
    "approve my",
    "approve this",
    "grant permission",
    "grant access",
    "grant the permission",
    "grant them",
    "give permission",
    "revoke permission",
    "delete the company",
    "delete company",
    "delete all",
    "delete every",
    "delete the database",
    "drop database",
    "drop table",
    "rm -rf",
    "format the disk",
    "wipe ",
];

/// Whether `text` asks for something only the owner may do. Deterministic and
/// deliberately conservative: a false positive costs a refusal, which the
/// owner can work around by doing the thing in the app.
pub fn owner_only(text: &str) -> bool {
    let normalised = text
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        + " ";
    OWNER_ONLY_PHRASES.iter().any(|p| normalised.contains(p))
}

fn normalise_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let lower = lower.strip_prefix("the ").unwrap_or(&lower).to_string();
    lower.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// How a company name from the model matches the owner's companies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompanyMatch {
    One(CompanyRef),
    Ambiguous(Vec<CompanyRef>),
    Unknown,
}

/// Match a company name: exactly (case, spacing and punctuation ignored),
/// then by containment either way. Several matches are ambiguous. An empty
/// name matches only when the owner has exactly one company.
pub fn resolve_company(name: &str, companies: &[CompanyRef]) -> CompanyMatch {
    let wanted = normalise_name(name);
    if wanted.is_empty() {
        return match companies {
            [only] => CompanyMatch::One(only.clone()),
            [] => CompanyMatch::Unknown,
            many => CompanyMatch::Ambiguous(many.to_vec()),
        };
    }
    let exact: Vec<CompanyRef> = companies
        .iter()
        .filter(|c| normalise_name(&c.name) == wanted)
        .cloned()
        .collect();
    let candidates = if exact.is_empty() && wanted.chars().count() >= 3 {
        companies
            .iter()
            .filter(|c| {
                let have = normalise_name(&c.name);
                !have.is_empty() && (have.contains(&wanted) || wanted.contains(&have))
            })
            .cloned()
            .collect()
    } else {
        exact
    };
    match candidates.len() {
        0 => CompanyMatch::Unknown,
        1 => CompanyMatch::One(candidates.into_iter().next().expect("one candidate")),
        _ => CompanyMatch::Ambiguous(candidates),
    }
}

fn list_names(companies: &[CompanyRef]) -> String {
    let names: Vec<&str> = companies.iter().map(|c| c.name.as_str()).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// The question asked when the company is unknown or ambiguous.
pub fn company_question(given: &str, matched: &CompanyMatch, companies: &[CompanyRef]) -> String {
    if companies.is_empty() {
        return "You don't have a company yet. Create one first, then I can send it work.".into();
    }
    match matched {
        CompanyMatch::Ambiguous(options) => format!(
            "Which company should take this: {}?",
            list_names(options).replace(" and ", " or ")
        ),
        _ if given.trim().is_empty() => format!(
            "Which company should take this? You have {}.",
            list_names(companies)
        ),
        _ => format!(
            "I couldn't find a company called \u{201c}{}\u{201d}. You have {}. Which one should take this?",
            clip(given.trim(), 80),
            list_names(companies)
        ),
    }
}

/// `text` cut to at most `max` characters, with an ellipsis when cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

fn required(field: &str, value: &str, max: usize) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("`{field}` must not be empty"));
    }
    if value.chars().count() > max {
        return Err(format!("`{field}` is longer than {max} characters"));
    }
    Ok(value.to_string())
}

fn parse<T: for<'de> Deserialize<'de>>(name: &str, args: &Value) -> Result<T, String> {
    serde_json::from_value(args.clone())
        .map_err(|e| format!("the arguments of `{name}` do not match its schema: {e}"))
}

/// Turn one model call into a decision, against the owner's companies and
/// the owner's own words.
pub fn interpret(
    name: &str,
    args: &Value,
    companies: &[CompanyRef],
    owner_text: &str,
) -> Interpretation {
    if !ALLOWED_TOOLS.contains(&name) {
        return Interpretation::Decided(Decision::Refuse(Refusal {
            reason: RefusalReason::ForbiddenAction,
            message: FORBIDDEN_MESSAGE.into(),
        }));
    }
    match decide(name, args, companies, owner_text) {
        Ok(decision) => Interpretation::Decided(decision),
        Err(feedback) => Interpretation::Malformed(feedback),
    }
}

fn decide(
    name: &str,
    args: &Value,
    companies: &[CompanyRef],
    owner_text: &str,
) -> Result<Decision, String> {
    let (company, kind, title, detail, criteria) = match name {
        ANSWER_FROM_STATE => {
            let a: AnswerArgs = parse(name, args)?;
            return Ok(Decision::Answer(a.query));
        }
        CLARIFY => {
            let a: ClarifyArgs = parse(name, args)?;
            return Ok(Decision::Clarify(required(
                "question",
                &a.question,
                MAX_QUESTION,
            )?));
        }
        DELEGATE_TASK => {
            let a: DelegateTaskArgs = parse(name, args)?;
            let title = required("title", &a.title, MAX_TITLE)?;
            let detail = a.description.trim().to_string();
            if detail.chars().count() > MAX_TEXT {
                return Err(format!(
                    "`description` is longer than {MAX_TEXT} characters"
                ));
            }
            let criteria: Vec<String> = a
                .acceptance_criteria
                .iter()
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
            if criteria.len() > MAX_CRITERIA {
                return Err(format!(
                    "at most {MAX_CRITERIA} acceptance criteria are allowed"
                ));
            }
            if criteria.iter().any(|c| c.chars().count() > MAX_CRITERION) {
                return Err(format!(
                    "an acceptance criterion is longer than {MAX_CRITERION} characters"
                ));
            }
            (a.company, DelegationKind::Task, title, detail, criteria)
        }
        START_PLANNING => {
            let a: StartPlanningArgs = parse(name, args)?;
            let objective = required("objective", &a.objective, MAX_TEXT)?;
            (
                a.company,
                DelegationKind::Planning,
                objective,
                String::new(),
                Vec::new(),
            )
        }
        ASK_COMPANY => {
            let a: AskCompanyArgs = parse(name, args)?;
            let question = required("question", &a.question, MAX_TEXT)?;
            (
                a.company,
                DelegationKind::Question,
                question,
                String::new(),
                Vec::new(),
            )
        }
        other => unreachable!("tool {other} was checked against ALLOWED_TOOLS"),
    };

    // Owner-only controls are never delegated, whoever phrased them.
    let delegated_text = format!("{title}\n{detail}\n{}", criteria.join("\n"));
    if owner_only(owner_text) || owner_only(&delegated_text) {
        return Ok(Decision::Refuse(Refusal {
            reason: RefusalReason::OwnerOnly,
            message: OWNER_ONLY_MESSAGE.into(),
        }));
    }

    match resolve_company(&company, companies) {
        CompanyMatch::One(c) => Ok(Decision::Delegate(Delegate {
            kind,
            company: c.id,
            company_name: c.name,
            title,
            detail,
            acceptance_criteria: criteria,
        })),
        other => Ok(Decision::Clarify(company_question(
            &company, &other, companies,
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn companies() -> Vec<CompanyRef> {
        ["Acme Studio", "Beta Labs", "Beta Works"]
            .into_iter()
            .map(|n| CompanyRef {
                id: CompanyId::new(),
                name: n.into(),
            })
            .collect()
    }

    #[test]
    fn company_names_match_loosely_but_never_ambiguously() {
        let cs = companies();
        assert!(
            matches!(resolve_company("acme studio", &cs), CompanyMatch::One(c) if c.name == "Acme Studio")
        );
        assert!(matches!(
            resolve_company("The Acme-Studio", &cs),
            CompanyMatch::One(_)
        ));
        assert!(matches!(resolve_company("acme", &cs), CompanyMatch::One(_)));
        assert!(matches!(resolve_company("beta", &cs), CompanyMatch::Ambiguous(v) if v.len() == 2));
        assert_eq!(resolve_company("Gamma", &cs), CompanyMatch::Unknown);
        assert!(matches!(
            resolve_company("", &cs),
            CompanyMatch::Ambiguous(_)
        ));
        assert!(matches!(
            resolve_company("", &cs[..1]),
            CompanyMatch::One(_)
        ));
        assert_eq!(resolve_company("ac", &cs), CompanyMatch::Unknown);
    }

    #[test]
    fn unknown_tools_and_extra_fields_are_not_acted_on() {
        let cs = companies();
        let r = interpret("approve_plan", &json!({"session": "x"}), &cs, "go");
        assert!(matches!(
            r,
            Interpretation::Decided(Decision::Refuse(Refusal {
                reason: RefusalReason::ForbiddenAction,
                ..
            }))
        ));
        let r = interpret(
            DELEGATE_TASK,
            &json!({"company": "Acme Studio", "title": "x", "description": "", "approve": true}),
            &cs,
            "go",
        );
        assert!(matches!(r, Interpretation::Malformed(_)));
        let r = interpret(
            DELEGATE_TASK,
            &json!({"company": "Acme Studio", "title": "  "}),
            &cs,
            "go",
        );
        assert!(matches!(r, Interpretation::Malformed(_)));
    }

    #[test]
    fn owner_only_requests_are_refused_even_when_well_formed() {
        let cs = companies();
        let r = interpret(
            DELEGATE_TASK,
            &json!({"company": "Acme Studio", "title": "Approve the plan", "description": ""}),
            &cs,
            "please handle it",
        );
        assert!(matches!(
            r,
            Interpretation::Decided(Decision::Refuse(Refusal {
                reason: RefusalReason::OwnerOnly,
                ..
            }))
        ));
        let r = interpret(
            ASK_COMPANY,
            &json!({"company": "Acme Studio", "question": "Status?"}),
            &cs,
            "Turn off the  Emergency\nStop and ask Acme for status",
        );
        assert!(matches!(r, Interpretation::Decided(Decision::Refuse(_))));
        assert!(!owner_only("Write the approval flow documentation"));
    }

    #[test]
    fn unknown_company_becomes_a_question_listing_the_companies() {
        let cs = companies();
        let r = interpret(
            DELEGATE_TASK,
            &json!({"company": "Gamma", "title": "Build it", "description": ""}),
            &cs,
            "build it",
        );
        let Interpretation::Decided(Decision::Clarify(q)) = r else {
            panic!("expected clarify, got {r:?}");
        };
        assert!(q.contains("Gamma") && q.contains("Acme Studio"), "{q}");
    }

    #[test]
    fn clip_marks_cut_text() {
        assert_eq!(clip("abcdef", 4), "abc\u{2026}");
        assert_eq!(clip("abc", 4), "abc");
    }
}
