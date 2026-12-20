//! "Describe the job": one sentence in, a job draft out, for the owner to
//! change and accept.
//!
//! * [`draft_from_description`] needs no model: it takes the closest job in
//!   the library (built-in or the owner's own) and adds the owner's words, or
//!   gives a plain helper with few tools when nothing fits. [`JobDraft::basis`]
//!   says which, so the screen can say it too.
//! * [`model_prompt`] and [`draft_from_model_reply`] are the two pure halves of
//!   a draft written by a model; the app makes the call. The reply is
//!   untrusted: unknown tools are dropped (and listed), the approval stance and
//!   the analysis authorisation are ours, and every field is cut to its limit.
//!
//! A draft is only text. It is not stored, hires nobody and grants nothing:
//! the owner saves it as a profile and hires from that, where the company's
//! policy still withholds tools it does not allow.

mod hints;
mod reply;

pub use reply::{draft_from_model_reply, model_prompt};

use crate::builtin::COMMON_RULES;
use crate::error::{JobsError, JobsResult};
use crate::matching::{PROPOSE_MIN_SCORE, matching_profiles_in};
use crate::profile::{
    JobProfile, JobSpec, MAX_INSTRUCTIONS, MAX_LINE, MAX_SUMMARY, MAX_TITLE, title_key,
    validate_spec,
};
use crate::skill::JobSkill;
use crate::tier::MinTier;
use crate::tools::builtin::{DOCS_WRITE, WEB_SEARCH};
use aai_core::ApprovalPolicy;
use serde::{Deserialize, Serialize};

/// Longest description accepted, in characters.
pub const MAX_DESCRIPTION: usize = 2_000;

/// What a draft was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DraftBasis {
    /// The closest job in the library. No model was used.
    Template { profile_id: String, title: String },
    /// Nothing in the library fits: a plain helper. No model was used.
    General,
    /// Written by a model.
    Model,
}

/// A job for the owner to review. Nothing is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDraft {
    /// Passes [`validate_spec`]; its title is free in the library.
    pub spec: JobSpec,
    pub basis: DraftBasis,
    /// Tools the model asked for that do not exist here; left out.
    pub unknown_tools: Vec<String>,
}

/// The description, trimmed; an error when it is empty or too long.
pub fn check_description(description: &str) -> JobsResult<&str> {
    let d = description.trim();
    if !d.chars().any(char::is_alphanumeric) {
        return Err(JobsError::Invalid(
            "describe the job in a few words first".into(),
        ));
    }
    if d.chars().count() > MAX_DESCRIPTION {
        return Err(JobsError::Invalid(format!(
            "the description is longer than {MAX_DESCRIPTION} characters"
        )));
    }
    Ok(d)
}

/// The job in `profiles` closest to `description`, if any is close at all.
/// Understands plain words in the app's languages (see `hints`). A job that
/// needs the owner's analysis authorisation takes stronger evidence.
pub fn closest_profile<'a>(
    profiles: &'a [JobProfile],
    description: &str,
) -> Option<&'a JobProfile> {
    let hinted: Vec<JobProfile> = profiles
        .iter()
        .map(|p| {
            let mut p = p.clone();
            let words = hints::for_profile(&p.id).iter().map(|w| (*w).to_string());
            p.spec.keywords.extend(words);
            p
        })
        .collect();
    matching_profiles_in(&hinted, description, &[])
        .into_iter()
        .find_map(|m| {
            let p = profiles.iter().find(|p| p.id == m.profile_id)?;
            (!p.spec.requires_authorisation || m.score >= PROPOSE_MIN_SCORE).then_some(p)
        })
}

/// Draft a job without any model. `profiles` is the whole library: the source
/// of the closest job, and of the titles already taken.
pub fn draft_from_description(profiles: &[JobProfile], description: &str) -> JobsResult<JobDraft> {
    let description = check_description(description)?;
    let (mut spec, basis) = match closest_profile(profiles, description) {
        Some(p) => (
            p.spec.clone(),
            DraftBasis::Template {
                profile_id: p.id.clone(),
                title: p.spec.title.clone(),
            },
        ),
        None => (general_helper(description), DraftBasis::General),
    };
    // The owner's own words lead: first duty, and in full in the instructions.
    if basis != DraftBasis::General {
        spec.duties.insert(0, one_line(description, MAX_LINE));
        spec.duties.truncate(crate::profile::MAX_DUTIES);
    }
    let asked = format!("\n\n## What the owner asked for\n{description}");
    let room = MAX_INSTRUCTIONS.saturating_sub(asked.chars().count());
    spec.instructions = format!("{}{asked}", cut(&spec.instructions, room));
    spec.title = free_title(profiles, &spec.title);
    Ok(JobDraft {
        spec: validate_spec(spec)?,
        basis,
        unknown_tools: Vec::new(),
    })
}

fn general_helper(description: &str) -> JobSpec {
    JobSpec {
        title: "Assistant".into(),
        summary: one_line(description, MAX_SUMMARY),
        duties: vec![one_line(description, MAX_LINE)],
        skills: vec![JobSkill::new("Communication", 3)],
        tools: vec![DOCS_WRITE.into(), WEB_SEARCH.into()],
        approval_policy: ApprovalPolicy::AskForHighRisk,
        min_tier: MinTier::Standard,
        needs_vision: false,
        instructions: format!(
            "## How you work\n\
             - Start from what the owner asked for and give a useful result, not a plan for one.\n\
             - Use plain words and the language the owner writes in.\n\
             - Ask one clear question when you cannot go on without the answer.\n\n{COMMON_RULES}"
        ),
        deliverable: "The finished result in plain words, with a short note on anything left open."
            .into(),
        keywords: Vec::new(),
        requires_authorisation: false,
    }
}

/// `base`, or "base 2", "base 3", ... when a job already has that title.
fn free_title(profiles: &[JobProfile], base: &str) -> String {
    let taken = |t: &str| {
        profiles
            .iter()
            .any(|p| title_key(p.title()) == title_key(t))
    };
    let base = one_line(base, MAX_TITLE);
    if !taken(&base) {
        return base;
    }
    // One more number than there are jobs: one of them is always free.
    (2..=profiles.len() + 2)
        .map(|n| format!("{} {n}", cut(&base, MAX_TITLE - 8).trim_end()))
        .find(|t| !taken(t))
        .unwrap_or(base)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Whitespace collapsed, cut to `max` characters with an ellipsis.
fn one_line(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    format!("{}…", cut(&line, max - 1).trim_end())
}
