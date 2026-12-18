//! A job profile: what a kind of employee does, knows, may use and delivers.

use crate::error::{JobsError, JobsResult};
use crate::org::CompanyFacts;
use crate::skill::{JobSkill as Skill, normalize_name as normalize_skill_name};
use crate::tier::MinTier;
use crate::tools::{is_known_tool, known_tools};
use aai_core::ApprovalPolicy;
use serde::{Deserialize, Serialize};

pub const MAX_TITLE: usize = 80;
pub const MAX_SUMMARY: usize = 600;
pub const MAX_LINE: usize = 400;
pub const MAX_DUTIES: usize = 20;
pub const MAX_SKILLS: usize = 16;
pub const MAX_KEYWORDS: usize = 60;
pub const MAX_INSTRUCTIONS: usize = 12_000;
pub const MAX_DELIVERABLE: usize = 4_000;

/// Where a profile comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileOrigin {
    /// Shipped with the app; read-only (clone it to change it).
    BuiltIn,
    /// Made by the owner.
    Custom,
}

/// The editable content of a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSpec {
    pub title: String,
    pub summary: String,
    pub duties: Vec<String>,
    pub skills: Vec<Skill>,
    /// Tool ids (see [`crate::tools::is_known_tool`]).
    pub tools: Vec<String>,
    /// The approval stance the employee starts with.
    pub approval_policy: ApprovalPolicy,
    pub min_tier: MinTier,
    /// Needs a model that accepts images.
    pub needs_vision: bool,
    /// The system-prompt section: how this job is done, and its rules.
    pub instructions: String,
    /// What the finished work looks like.
    pub deliverable: String,
    /// Words and phrases that make a task look like this job. Lower-case
    /// words; a word ending in `*` matches any word starting with it.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Work needs the owner's recorded purpose and confirmation of rights
    /// before it starts (see [`crate::AnalysisAuthorisation`]).
    #[serde(default)]
    pub requires_authorisation: bool,
}

/// A profile in the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobProfile {
    /// `builtin:<slug>` or `custom:<uuid>`.
    pub id: String,
    pub origin: ProfileOrigin,
    /// The profile this one was cloned from, if any.
    pub cloned_from: Option<String>,
    /// Edit counter, for optimistic concurrency; always 1 for built-ins.
    pub version: i64,
    pub spec: JobSpec,
}

impl JobProfile {
    pub fn title(&self) -> &str {
        &self.spec.title
    }

    pub fn is_builtin(&self) -> bool {
        self.origin == ProfileOrigin::BuiltIn
    }

    /// What in this profile goes beyond what `policy` allows.
    pub fn policy_flags(&self, policy: &CompanyFacts) -> Vec<PolicyFlag> {
        policy_flags(&self.spec, policy)
    }
}

/// Something in a profile a company's policy does not allow. A flag, not an
/// error: the profile stays valid, and a hire proposal withholds the tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PolicyFlag {
    /// The tool is not in the company's `allowed_tools`.
    ToolNotAllowed { tool: String, reason: String },
    /// The profile's approval stance asks less often than the company's.
    LooserApproval { reason: String },
}

impl PolicyFlag {
    pub fn reason(&self) -> &str {
        match self {
            PolicyFlag::ToolNotAllowed { reason, .. } | PolicyFlag::LooserApproval { reason } => {
                reason
            }
        }
    }
}

/// Strictness of an approval stance: higher asks more often.
fn strictness(p: ApprovalPolicy) -> u8 {
    match p {
        ApprovalPolicy::AlwaysAsk => 2,
        ApprovalPolicy::AskForHighRisk => 1,
        ApprovalPolicy::AllowWithinLimits => 0,
    }
}

pub fn policy_flags(spec: &JobSpec, policy: &CompanyFacts) -> Vec<PolicyFlag> {
    let mut flags: Vec<PolicyFlag> = spec
        .tools
        .iter()
        .filter(|t| !policy.allows_tool(t))
        .map(|t| PolicyFlag::ToolNotAllowed {
            tool: t.clone(),
            reason: if crate::tools::retools::ALL.contains(&t.as_str()) {
                format!(
                    "\"{t}\" is a reverse-engineering tool (aai-retools, in progress) that the company policy does not allow yet"
                )
            } else {
                format!("the company policy does not allow \"{t}\"")
            },
        })
        .collect();
    if strictness(spec.approval_policy) < strictness(policy.approval_policy) {
        flags.push(PolicyFlag::LooserApproval {
            reason: format!(
                "the profile's approval stance ({:?}) asks less often than the company's ({:?}); the company's applies",
                spec.approval_policy, policy.approval_policy
            ),
        });
    }
    flags
}

fn text(field: &str, value: &str, max: usize) -> JobsResult<String> {
    let v = value.trim();
    if v.is_empty() {
        return Err(JobsError::Invalid(format!("{field} must not be empty")));
    }
    if v.chars().count() > max {
        return Err(JobsError::Invalid(format!(
            "{field} is longer than {max} characters"
        )));
    }
    Ok(v.to_string())
}

fn lines(field: &str, values: &[String], max_items: usize) -> JobsResult<Vec<String>> {
    let out: Vec<String> = values
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if out.len() > max_items {
        return Err(JobsError::Invalid(format!(
            "at most {max_items} {field} are allowed, got {}",
            out.len()
        )));
    }
    for l in &out {
        if l.chars().count() > MAX_LINE {
            return Err(JobsError::Invalid(format!(
                "each of the {field} must be at most {MAX_LINE} characters"
            )));
        }
    }
    Ok(out)
}

/// Canonical keyword: lower-case words separated by single spaces.
fn keyword(raw: &str) -> JobsResult<String> {
    let k = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let k = k.to_lowercase();
    if k.is_empty() {
        return Err(JobsError::Invalid("keywords must not be blank".into()));
    }
    for word in k.split(' ') {
        let stem = word.strip_suffix('*').unwrap_or(word);
        let ok_chars = stem
            .chars()
            .all(|c| c.is_alphanumeric() || c == '+' || c == '#');
        if !ok_chars || stem.is_empty() {
            return Err(JobsError::Invalid(format!(
                "keyword \"{raw}\": use letters, digits, + and #, with an optional * at the end of a word"
            )));
        }
        if word.ends_with('*') && stem.chars().count() < 3 {
            return Err(JobsError::Invalid(format!(
                "keyword \"{raw}\": a word ending in * needs at least 3 letters before it"
            )));
        }
    }
    Ok(k)
}

/// Validate and normalise a profile's content.
///
/// Rejects blank or over-long text, missing duties or skills, skill levels
/// outside 1-5, duplicate skills, malformed keywords and - with a message
/// listing the valid ones - unknown tool ids. Tools above a company's policy
/// are not errors here; see [`policy_flags`].
pub fn validate_spec(spec: JobSpec) -> JobsResult<JobSpec> {
    let title = text("title", &spec.title, MAX_TITLE)?;
    let summary = text("summary", &spec.summary, MAX_SUMMARY)?;
    let instructions = text("working instructions", &spec.instructions, MAX_INSTRUCTIONS)?;
    let deliverable = text("deliverable format", &spec.deliverable, MAX_DELIVERABLE)?;
    let duties = lines("duties", &spec.duties, MAX_DUTIES)?;
    if duties.is_empty() {
        return Err(JobsError::Invalid("a job needs at least one duty".into()));
    }

    if spec.skills.is_empty() || spec.skills.len() > MAX_SKILLS {
        return Err(JobsError::Invalid(format!(
            "a job needs between 1 and {MAX_SKILLS} skills, got {}",
            spec.skills.len()
        )));
    }
    let mut seen: Vec<String> = Vec::new();
    let mut skills = Vec::with_capacity(spec.skills.len());
    for s in &spec.skills {
        let name = text("skill name", &s.name, MAX_TITLE)?;
        if !(Skill::MIN_LEVEL..=Skill::MAX_LEVEL).contains(&s.level) {
            return Err(JobsError::Invalid(format!(
                "skill \"{name}\" has level {}; levels range from {} to {}",
                s.level,
                Skill::MIN_LEVEL,
                Skill::MAX_LEVEL
            )));
        }
        let key = normalize_skill_name(&name);
        if seen.contains(&key) {
            return Err(JobsError::Invalid(format!(
                "skill \"{name}\" is listed more than once"
            )));
        }
        seen.push(key);
        skills.push(Skill::new(name, s.level));
    }

    let tools = crate::tools::normalize(spec.tools.clone());
    let unknown: Vec<&str> = tools
        .iter()
        .map(String::as_str)
        .filter(|t| !is_known_tool(t))
        .collect();
    if !unknown.is_empty() {
        return Err(JobsError::Invalid(format!(
            "unknown tool id(s): {}. Known tool ids are: {}",
            unknown.join(", "),
            known_tools().join(", ")
        )));
    }

    let mut keywords = Vec::new();
    for k in &spec.keywords {
        let k = keyword(k)?;
        if !keywords.contains(&k) {
            keywords.push(k);
        }
    }
    if keywords.len() > MAX_KEYWORDS {
        return Err(JobsError::Invalid(format!(
            "at most {MAX_KEYWORDS} keywords are allowed, got {}",
            keywords.len()
        )));
    }

    Ok(JobSpec {
        title,
        summary,
        duties,
        skills,
        tools,
        approval_policy: spec.approval_policy,
        min_tier: spec.min_tier,
        needs_vision: spec.needs_vision,
        instructions,
        deliverable,
        keywords,
        requires_authorisation: spec.requires_authorisation,
    })
}

/// Key used to keep titles unique (case, punctuation and spacing ignored).
pub fn title_key(title: &str) -> String {
    normalize_skill_name(title)
}
