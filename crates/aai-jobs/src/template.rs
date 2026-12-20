//! Writing an agent profile file (the format [`parse_package_agent`] reads)
//! from an employee's job, so the owner can share it as a template.
//!
//! The text given here must already be free of secrets and company data
//! (aai-bundle does that). A file names a model class only, always starts at
//! "ask for high-risk actions" and is checked by reading it back exactly as
//! another installation would.

use crate::error::JobsResult;
use crate::market::{
    AGENT_FILE_FORMAT, AGENT_FILE_KIND, NETWORK_TOOLS, OTHER_CATEGORY, parse_package_agent,
};
use crate::skill::{JobSkill, normalize_name};
use crate::tier::MinTier;
use crate::tools::{is_known_tool, normalize};
use serde_json::json;

/// What an employee's job consists of, as plain parts.
#[derive(Debug, Clone, Default)]
pub struct EmployeeJob {
    pub title: String,
    /// The employee's standing instructions.
    pub instructions: String,
    pub duties: Vec<String>,
    pub skills: Vec<JobSkill>,
    pub tools: Vec<String>,
    /// `ModelPolicy::preferred_tier` (1-5).
    pub preferred_tier: u8,
    pub needs_vision: bool,
}

/// An agent profile file and what a reader should know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTemplate {
    pub title: String,
    pub summary: String,
    /// The file's text.
    pub json: String,
    /// Tools the package asks for in its manifest. The network tools stay out:
    /// an agent from a package never gets them.
    pub requested_tools: Vec<String>,
    pub notes: Vec<String>,
}

/// Build the agent file for an employee's job.
pub fn agent_template(job: EmployeeJob) -> JobsResult<AgentTemplate> {
    let mut notes = Vec::new();
    let title = job.title.trim().to_string();
    let parts = split_instructions(&title, &job.instructions);
    let duties = if job.duties.is_empty() {
        notes.push("duties: none were listed, so the file points to the instructions".to_string());
        vec!["Do the work described in the instructions.".to_string()]
    } else {
        job.duties
    };
    let mut skills: Vec<JobSkill> = Vec::new();
    for s in job.skills {
        if !skills
            .iter()
            .any(|k| normalize_name(&k.name) == normalize_name(&s.name))
        {
            skills.push(s);
        }
    }
    if skills.is_empty() {
        notes.push("skills: none were listed, so the title is used at level 3".to_string());
        skills.push(JobSkill::new(title.clone(), 3));
    }
    let (tools, other): (Vec<String>, Vec<String>) = normalize(job.tools)
        .into_iter()
        .partition(|t| is_known_tool(t));
    if !other.is_empty() {
        notes.push(format!(
            "tools: {} set up only in this installation left out",
            other.len()
        ));
    }
    let min_tier = MinTier::ALL
        .into_iter()
        .find(|t| t.preferred_tier() <= job.preferred_tier)
        .unwrap_or(MinTier::Light);
    let value = json!({
        "format": AGENT_FILE_FORMAT,
        "kind": AGENT_FILE_KIND,
        "title": title,
        "summary": parts.summary,
        "duties": duties,
        "skills": skills,
        "tools": tools,
        "approval_policy": "ask_for_high_risk",
        "min_tier": min_tier,
        "needs_vision": job.needs_vision,
        "instructions": parts.instructions,
        "deliverable": parts.deliverable,
        "category": OTHER_CATEGORY,
    });
    let json = serde_json::to_string_pretty(&value)
        .map_err(|e| crate::JobsError::Storage(format!("agent file: {e}")))?;
    let read = parse_package_agent(json.as_bytes(), "template 1.0.0")?;
    Ok(AgentTemplate {
        title: read.spec.title,
        summary: read.spec.summary,
        requested_tools: read
            .spec
            .tools
            .into_iter()
            .filter(|t| !NETWORK_TOOLS.contains(&t.as_str()))
            .collect(),
        json,
        notes,
    })
}

struct Parts {
    summary: String,
    instructions: String,
    deliverable: String,
}

/// Take [`employee_instructions`](crate::employee_instructions) apart again.
/// Instructions the owner wrote in another shape are kept whole.
fn split_instructions(title: &str, text: &str) -> Parts {
    let text = text.trim();
    let mut parts = Parts {
        summary: format!("{title}."),
        instructions: if text.is_empty() {
            format!("Do the work of a {title}.")
        } else {
            text.to_string()
        },
        deliverable: "The finished work, with what was checked and what is still open.".into(),
    };
    let Some((summary, body)) = text
        .strip_prefix(&format!("You are the company's {title}. "))
        .and_then(|rest| rest.split_once("\n\n"))
    else {
        return parts;
    };
    let (body, deliverable) = match body.rsplit_once("\n\n## Deliverable\n") {
        Some((b, d)) => (b, Some(d)),
        None => (body, None),
    };
    if summary.trim().is_empty() || body.trim().is_empty() {
        return parts;
    }
    parts.summary = summary.trim().to_string();
    parts.instructions = body.trim().to_string();
    if let Some(d) = deliverable.map(str::trim).filter(|d| !d.is_empty()) {
        parts.deliverable = d.to_string();
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{builtin_profile, employee_instructions};

    #[test]
    fn a_hire_from_a_profile_goes_back_to_the_same_job() {
        let spec = builtin_profile("builtin:release_manager").unwrap().spec;
        let t = agent_template(EmployeeJob {
            title: spec.title.clone(),
            instructions: employee_instructions(&spec),
            duties: spec.duties.clone(),
            skills: spec.skills.clone(),
            tools: [spec.tools.clone(), vec!["mcp.crm.read".into()]].concat(),
            preferred_tier: spec.min_tier.preferred_tier(),
            needs_vision: spec.needs_vision,
        })
        .unwrap();
        let read = parse_package_agent(t.json.as_bytes(), "x 1.0.0").unwrap();
        assert_eq!(read.spec.title, spec.title);
        assert_eq!(read.spec.summary, spec.summary);
        assert_eq!(read.spec.duties, spec.duties);
        assert_eq!(read.spec.skills, spec.skills);
        assert_eq!(read.spec.min_tier, spec.min_tier);
        assert_eq!(read.spec.deliverable, spec.deliverable);
        assert!(read.spec.instructions.contains(spec.instructions.trim()));
        assert_eq!(t.json.matches("## Deliverable").count(), 0);
        assert_eq!(
            read.spec.approval_policy,
            aai_core::ApprovalPolicy::AskForHighRisk
        );
        assert!(!t.json.contains("mcp.crm.read"));
        assert_eq!(t.notes.len(), 1, "{:?}", t.notes);
        assert!(
            t.requested_tools
                .iter()
                .all(|t| !NETWORK_TOOLS.contains(&t.as_str()))
        );
    }

    #[test]
    fn an_employee_hired_by_hand_still_makes_a_valid_file() {
        let t = agent_template(EmployeeJob {
            title: "Support Lead".into(),
            instructions: "Answer customers kindly.".into(),
            preferred_tier: 1,
            ..EmployeeJob::default()
        })
        .unwrap();
        assert!(t.json.contains("Answer customers kindly."));
        assert!(t.json.contains("\"min_tier\": \"light\""));
        assert_eq!(t.notes.len(), 2);
    }
}
