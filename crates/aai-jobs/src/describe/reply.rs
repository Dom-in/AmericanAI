//! A draft written by a model: the prompt, and reading the reply.

use super::{DraftBasis, JobDraft, check_description, cut, free_title, one_line};
use crate::builtin::COMMON_RULES;
use crate::error::{JobsError, JobsResult};
use crate::profile::{
    JobProfile, JobSpec, MAX_DELIVERABLE, MAX_DUTIES, MAX_INSTRUCTIONS, MAX_LINE, MAX_SKILLS,
    MAX_SUMMARY, MAX_TITLE, validate_spec,
};
use crate::skill::JobSkill;
use crate::tier::MinTier;
use crate::tools::builtin::SECURITY_SCAN;
use crate::tools::{is_known_tool, known_tools, normalize, retools};
use aai_core::ApprovalPolicy;
use serde::Deserialize;

/// Longest tool name repeated back to the owner.
const MAX_TOOL_NAME: usize = 60;

/// (system, user) messages asking a model for a draft.
pub fn model_prompt(description: &str) -> JobsResult<(String, String)> {
    let description = check_description(description)?;
    let system = format!(
        "You write a short job profile for an AI employee from the owner's description. \
         The owner reviews and edits it; nothing you write takes effect by itself.\n\
         Write in the language of the description, in plain words.\n\
         Answer with one JSON object and nothing else:\n\
         {{\"title\": \"short job title\",\n\
         \"summary\": \"one or two sentences\",\n\
         \"duties\": [\"3 to 6 short lines\"],\n\
         \"skills\": [{{\"name\": \"...\", \"level\": 1 to 5}}],\n\
         \"tools\": [\"ids from the list below\"],\n\
         \"min_tier\": \"light\" | \"standard\" | \"strong\" | \"frontier\",\n\
         \"needs_vision\": true or false,\n\
         \"instructions\": \"how to do this job well, as short bullet points\",\n\
         \"deliverable\": \"what the finished work looks like\"}}\n\
         Tools: choose only what the job cannot be done without; an empty list is fine. \
         Allowed ids: {}.\n\
         min_tier is the least capable model that can do the job: light for simple routine \
         work, standard for most jobs, strong for demanding ones, frontier only when mistakes \
         are costly and the reasoning is hard.",
        known_tools().join(", ")
    );
    Ok((system, format!("The job:\n{description}")))
}

#[derive(Deserialize)]
struct Reply {
    title: String,
    summary: String,
    duties: Vec<String>,
    #[serde(default)]
    skills: Vec<ReplySkill>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    min_tier: Option<String>,
    #[serde(default)]
    needs_vision: bool,
    instructions: String,
    deliverable: String,
}

#[derive(Deserialize)]
struct ReplySkill {
    name: String,
    #[serde(default)]
    level: Option<f64>,
}

/// Read a model's reply as a draft. An error (in plain words) when it is not
/// a usable job; the caller then falls back to
/// [`super::draft_from_description`].
pub fn draft_from_model_reply(profiles: &[JobProfile], reply: &str) -> JobsResult<JobDraft> {
    let unusable = |why: String| JobsError::Invalid(format!("the answer was not a job: {why}"));
    let json = match (reply.find('{'), reply.rfind('}')) {
        (Some(a), Some(b)) if a < b => &reply[a..=b],
        _ => return Err(unusable("no JSON object in it".into())),
    };
    let r: Reply = serde_json::from_str(json).map_err(|e| unusable(e.to_string()))?;

    let (tools, unknown): (Vec<String>, Vec<String>) = normalize(r.tools)
        .into_iter()
        .partition(|t| is_known_tool(t));
    let mut skills: Vec<JobSkill> = Vec::new();
    for s in r.skills {
        let name = one_line(&s.name, MAX_TITLE);
        let skill = JobSkill::new(
            name,
            s.level
                .unwrap_or(3.0)
                .clamp(
                    f64::from(JobSkill::MIN_LEVEL),
                    f64::from(JobSkill::MAX_LEVEL),
                )
                .round() as u8,
        );
        let key = skill.key();
        if !key.is_empty() && skills.len() < MAX_SKILLS && skills.iter().all(|k| k.key() != key) {
            skills.push(skill);
        }
    }
    if skills.is_empty() {
        skills.push(JobSkill::new("Communication", 3));
    }
    let rules = format!("\n\n{COMMON_RULES}");
    let room = MAX_INSTRUCTIONS.saturating_sub(rules.chars().count());
    if r.title.trim().is_empty() || r.instructions.trim().is_empty() {
        return Err(unusable("the title or the instructions are empty".into()));
    }
    let spec = JobSpec {
        title: free_title(profiles, &r.title),
        summary: one_line(&r.summary, MAX_SUMMARY),
        duties: r
            .duties
            .iter()
            .map(|d| one_line(d, MAX_LINE))
            .filter(|d| !d.is_empty())
            .take(MAX_DUTIES)
            .collect(),
        skills,
        // Never the model's choice: how much is asked, and whether files need
        // the owner's recorded right to analyse them.
        approval_policy: ApprovalPolicy::AskForHighRisk,
        requires_authorisation: tools
            .iter()
            .any(|t| t == SECURITY_SCAN || retools::ALL.contains(&t.as_str())),
        tools,
        min_tier: r
            .min_tier
            .as_deref()
            .and_then(|t| MinTier::parse(t.trim()))
            .unwrap_or(MinTier::Standard),
        needs_vision: r.needs_vision,
        instructions: format!("{}{rules}", cut(r.instructions.trim(), room)),
        deliverable: cut(r.deliverable.trim(), MAX_DELIVERABLE),
        keywords: Vec::new(),
    };
    Ok(JobDraft {
        spec: validate_spec(spec)?,
        basis: DraftBasis::Model,
        unknown_tools: unknown
            .iter()
            .take(20)
            .map(|t| one_line(t, MAX_TOOL_NAME))
            .collect(),
    })
}
