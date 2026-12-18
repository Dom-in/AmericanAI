//! The owner's stated purpose and authorisation for analysis work.
//!
//! Jobs with `requires_authorisation` (Reverse Engineer, Security Auditor)
//! start a task only once the owner has recorded why the files are analysed
//! and confirmed they have the right to analyse them. Only a signed-in person
//! can record it; the app stores [`AnalysisAuthorisation::task_note`] on the
//! task, where the employee's instructions tell it to look.

use crate::error::{JobsError, JobsResult};
use aai_security::HumanActor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Why the analysis is done. Anything else is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisPurpose {
    Interoperability,
    SecurityResearch,
    Debugging,
    Compatibility,
}

impl AnalysisPurpose {
    pub const ALL: [AnalysisPurpose; 4] = [
        AnalysisPurpose::Interoperability,
        AnalysisPurpose::SecurityResearch,
        AnalysisPurpose::Debugging,
        AnalysisPurpose::Compatibility,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AnalysisPurpose::Interoperability => "Interoperability",
            AnalysisPurpose::SecurityResearch => "Security research",
            AnalysisPurpose::Debugging => "Debugging",
            AnalysisPurpose::Compatibility => "Compatibility",
        }
    }
}

/// Stated aims that are never accepted, whatever the purpose says.
const REFUSED_AIMS: &[(&str, &str)] = &[
    ("crack", "cracking software"),
    ("keygen", "making key generators"),
    ("drm", "circumventing DRM"),
    ("bypass", "bypassing protections or checks"),
    ("licence check", "bypassing licence checks"),
    ("license check", "bypassing licence checks"),
    ("extract password", "extracting passwords or credentials"),
    ("extract credential", "extracting passwords or credentials"),
    ("dump password", "extracting passwords or credentials"),
    ("dump credential", "extracting passwords or credentials"),
    ("piracy", "piracy"),
];

pub const MIN_STATEMENT: usize = 15;
pub const MAX_STATEMENT: usize = 2_000;
pub const MAX_FILES: usize = 100;

/// A recorded purpose and authorisation for analysing workspace files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisAuthorisation {
    pub purpose: AnalysisPurpose,
    /// The owner's own words: what is analysed and why.
    pub statement: String,
    /// Workspace-relative paths of the files the owner placed for analysis.
    pub files: Vec<String>,
    /// The owner confirmed they have the right to analyse these files.
    pub rights_confirmed: bool,
    pub recorded_by: String,
    pub session_id: String,
    pub recorded_at: DateTime<Utc>,
}

pub(crate) fn check_path(path: &str) -> JobsResult<String> {
    let p = path.trim().replace('\\', "/");
    let p = p.trim_start_matches("./").to_string();
    let bad = p.is_empty()
        || p.starts_with('/')
        || p.contains(':')
        || p.split('/').any(|seg| seg == "..");
    if bad {
        return Err(JobsError::Invalid(format!(
            "\"{path}\" must be a path inside the company workspace (relative, no \"..\", no drive letter)"
        )));
    }
    Ok(p)
}

impl AnalysisAuthorisation {
    /// Record an authorisation. Refuses unless the owner confirmed their
    /// rights, gave a purpose statement of reasonable length, named at least
    /// one workspace file, and the statement does not ask for a refused aim
    /// (cracking, DRM or licence-check bypass, credential extraction).
    pub fn record(
        human: &HumanActor,
        purpose: AnalysisPurpose,
        statement: &str,
        files: &[String],
        rights_confirmed: bool,
        now: DateTime<Utc>,
    ) -> JobsResult<Self> {
        if !rights_confirmed {
            return Err(JobsError::Invalid(
                "confirm that you have the right to analyse these files before work can start"
                    .into(),
            ));
        }
        let statement = statement.trim();
        let len = statement.chars().count();
        if !(MIN_STATEMENT..=MAX_STATEMENT).contains(&len) {
            return Err(JobsError::Invalid(format!(
                "describe the purpose in {MIN_STATEMENT} to {MAX_STATEMENT} characters"
            )));
        }
        let lower = statement.to_lowercase();
        if let Some((_, aim)) = REFUSED_AIMS.iter().find(|(w, _)| lower.contains(w)) {
            return Err(JobsError::Invalid(format!(
                "analysis for {aim} is not offered; if the statement means something else, rephrase it"
            )));
        }
        if files.is_empty() || files.len() > MAX_FILES {
            return Err(JobsError::Invalid(format!(
                "name between 1 and {MAX_FILES} workspace files to analyse"
            )));
        }
        let mut paths = Vec::with_capacity(files.len());
        for f in files {
            let p = check_path(f)?;
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        Ok(Self {
            purpose,
            statement: statement.to_string(),
            files: paths,
            rights_confirmed,
            recorded_by: human.user_id().to_string(),
            session_id: human.session_id().to_string(),
            recorded_at: now,
        })
    }

    /// Whether `path` (workspace-relative) is one of the authorised files, or
    /// inside an authorised folder (an entry ending in `/`). Malformed or
    /// escaping paths are never covered.
    pub fn covers(&self, path: &str) -> bool {
        let Ok(p) = check_path(path) else {
            return false;
        };
        self.files.iter().any(|f| {
            if f.ends_with('/') {
                p.starts_with(f.as_str())
            } else {
                p == *f
            }
        })
    }

    /// The note the app attaches to the task.
    pub fn task_note(&self) -> String {
        format!(
            "Authorisation (recorded by the owner, user {}, {}):\n- Purpose: {}\n- Statement: {}\n- Files: {}\n- The owner confirmed the right to analyse these files.",
            self.recorded_by,
            aai_storage::ts(self.recorded_at),
            self.purpose.label(),
            self.statement,
            self.files.join(", ")
        )
    }
}
