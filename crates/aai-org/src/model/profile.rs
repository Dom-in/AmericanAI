//! The structured `profile` document of an employee.

use crate::error::{OrgError, OrgResult};
use crate::tools;
use aai_core::id::DepartmentId;
use aai_core::{ApprovalPolicy, RiskLevel};
use serde::{Deserialize, Serialize};

/// How an employee comes across.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Personality {
    pub communication_style: String,
    pub traits: Vec<String>,
}

/// A named skill with a proficiency level from 1 (novice) to 5 (expert).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub level: u8,
}

impl Skill {
    pub const MIN_LEVEL: u8 = 1;
    pub const MAX_LEVEL: u8 = 5;

    pub fn new(name: impl Into<String>, level: u8) -> Self {
        Self {
            name: name.into(),
            level,
        }
    }

    /// Normalised name used to compare skills.
    pub fn key(&self) -> String {
        normalize_skill_name(&self.name)
    }
}

/// Canonical form of a skill name: lower-case words separated by single spaces.
/// Punctuation separates words, except `+` and `#` which are kept so that
/// "C++" and "C#" stay distinct from "C".
pub fn normalize_skill_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '+' || c == '#' {
                c
            } else {
                ' '
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the model router should honour when picking a model for this employee.
/// Plain data: this crate never interprets it beyond range validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPolicy {
    /// Desired capability tier, 1 (cheapest, fastest) to 5 (most capable).
    pub preferred_tier: u8,
    /// The model must support tool/function calling.
    pub requires_tools: bool,
    /// The model must accept image input.
    pub requires_vision: bool,
    /// The model must have a large context window.
    pub requires_long_context: bool,
    /// Model ids to try first, in order.
    pub preferred_models: Vec<String>,
    /// Spending cap for a single task; `None` means no per-task cap.
    pub max_cost_per_task_usd: Option<f64>,
    /// Only ever use models running on the user's own machine.
    pub allow_local_only: bool,
}

impl Default for ModelPolicy {
    fn default() -> Self {
        Self {
            preferred_tier: 3,
            requires_tools: true,
            requires_vision: false,
            requires_long_context: false,
            preferred_models: Vec::new(),
            max_cost_per_task_usd: None,
            allow_local_only: false,
        }
    }
}

impl ModelPolicy {
    pub const MIN_TIER: u8 = 1;
    pub const MAX_TIER: u8 = 5;

    pub(crate) fn validate(&self) -> OrgResult<()> {
        if !(Self::MIN_TIER..=Self::MAX_TIER).contains(&self.preferred_tier) {
            return Err(OrgError::Invalid(format!(
                "model policy tier must be between {} and {}, got {}",
                Self::MIN_TIER,
                Self::MAX_TIER,
                self.preferred_tier
            )));
        }
        if let Some(cost) = self.max_cost_per_task_usd
            && (!cost.is_finite() || cost < 0.0)
        {
            return Err(OrgError::Invalid(
                "model policy max cost per task must be non-negative and finite".into(),
            ));
        }
        Ok(())
    }
}

/// Everything that defines who an employee is and what they may do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmployeeProfile {
    pub personality: Personality,
    pub skills: Vec<Skill>,
    pub responsibilities: Vec<String>,
    /// Tool ids this employee may use. Always limited by the company's `allowed_tools`.
    pub tool_permissions: Vec<String>,
    pub model_policy: ModelPolicy,
    /// The highest risk level this employee may approve on behalf of the company.
    pub decision_authority: RiskLevel,
    /// When this employee asks a person, set by the job they were hired for.
    /// It can only make the company's own policy stricter, never looser; see
    /// [`crate::OrgService::approval_policy_of`]. `None` means no
    /// rule was ever set; an owner who leaves it to the company sets the loosest.
    pub approval_policy: Option<ApprovalPolicy>,
    /// Matrix reporting: departments this employee assists without changing manager.
    pub dotted_line_departments: Vec<DepartmentId>,
    /// Avatar seed, e.g. initials plus a colour hue ("AL:217").
    pub avatar: String,
}

impl Default for EmployeeProfile {
    fn default() -> Self {
        Self {
            personality: Personality::default(),
            skills: Vec::new(),
            responsibilities: Vec::new(),
            tool_permissions: Vec::new(),
            model_policy: ModelPolicy::default(),
            decision_authority: RiskLevel::Low,
            approval_policy: None,
            dotted_line_departments: Vec::new(),
            avatar: String::new(),
        }
    }
}

impl EmployeeProfile {
    pub fn has_tool(&self, tool: &str) -> bool {
        self.tool_permissions.iter().any(|t| t == tool)
    }

    /// Validate and normalise the profile: trims text, drops blank entries,
    /// de-duplicates tools and dotted-line departments, and rejects out-of-range
    /// or duplicate skills. `employee_name` seeds the avatar when none is given.
    pub(crate) fn sanitized(mut self, employee_name: &str) -> OrgResult<Self> {
        self.model_policy.validate()?;

        let mut seen = Vec::with_capacity(self.skills.len());
        for skill in &mut self.skills {
            skill.name = skill.name.trim().to_string();
            let key = skill.key();
            if key.is_empty() {
                return Err(OrgError::Invalid("skill names must not be empty".into()));
            }
            if !(Skill::MIN_LEVEL..=Skill::MAX_LEVEL).contains(&skill.level) {
                return Err(OrgError::Invalid(format!(
                    "skill \"{}\" has level {}; levels range from {} to {}",
                    skill.name,
                    skill.level,
                    Skill::MIN_LEVEL,
                    Skill::MAX_LEVEL
                )));
            }
            if seen.contains(&key) {
                return Err(OrgError::Invalid(format!(
                    "skill \"{}\" is listed more than once",
                    skill.name
                )));
            }
            seen.push(key);
        }

        self.responsibilities = clean_lines(self.responsibilities);
        self.personality.traits = clean_lines(self.personality.traits);
        self.personality.communication_style =
            self.personality.communication_style.trim().to_string();
        self.model_policy.preferred_models = clean_lines(self.model_policy.preferred_models);
        self.tool_permissions = tools::normalize(self.tool_permissions);
        self.dotted_line_departments.sort();
        self.dotted_line_departments.dedup();
        self.avatar = self.avatar.trim().to_string();
        if self.avatar.is_empty() {
            self.avatar = avatar_seed(employee_name);
        }
        Ok(self)
    }
}

fn clean_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Deterministic avatar seed for a name: up to two initials and a colour hue
/// (0-359) derived from a stable hash, e.g. `"AL:217"`. The UI turns it into a
/// coloured monogram, so the same employee always looks the same.
pub fn avatar_seed(name: &str) -> String {
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    // FNV-1a: stable across platforms and releases, unlike `DefaultHasher`.
    let mut hash: u32 = 0x811c_9dc5;
    for b in name.trim().to_lowercase().bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    let initials = if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    };
    format!("{initials}:{}", hash % 360)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_names_normalise() {
        assert_eq!(
            normalize_skill_name("  Rust   Programming! "),
            "rust programming"
        );
        assert_eq!(normalize_skill_name("Node.js"), "node js");
        assert_eq!(normalize_skill_name("C++"), "c++");
        assert_eq!(normalize_skill_name("C#"), "c#");
        assert_eq!(normalize_skill_name("UI/UX-Design"), "ui ux design");
        assert_ne!(normalize_skill_name("C"), normalize_skill_name("C++"));
    }

    #[test]
    fn empty_json_profile_gets_defaults() {
        let p: EmployeeProfile = serde_json::from_str("{}").unwrap();
        assert_eq!(p, EmployeeProfile::default());
        assert_eq!(p.decision_authority, RiskLevel::Low);
        assert_eq!(p.model_policy.preferred_tier, 3);
    }

    #[test]
    fn sanitizing_normalises_and_seeds_avatar() {
        let p = EmployeeProfile {
            skills: vec![Skill::new(" Rust ", 4)],
            responsibilities: vec!["  ship  ".into(), " ".into()],
            tool_permissions: vec!["git".into(), "git".into(), " fs.read".into()],
            ..Default::default()
        }
        .sanitized("Ada Lovelace")
        .unwrap();
        assert_eq!(p.skills[0].name, "Rust");
        assert_eq!(p.responsibilities, vec!["ship".to_string()]);
        assert_eq!(
            p.tool_permissions,
            vec!["fs.read".to_string(), "git".to_string()]
        );
        assert!(p.avatar.starts_with("AL:"));
    }

    #[test]
    fn invalid_skills_are_rejected() {
        for skills in [
            vec![Skill::new("Rust", 0)],
            vec![Skill::new("Rust", 6)],
            vec![Skill::new("  ", 3)],
            vec![Skill::new("Rust", 3), Skill::new("rust!", 4)],
        ] {
            let p = EmployeeProfile {
                skills,
                ..Default::default()
            };
            assert!(matches!(p.sanitized("x"), Err(OrgError::Invalid(_))));
        }
    }

    #[test]
    fn invalid_model_policy_is_rejected() {
        for mp in [
            ModelPolicy {
                preferred_tier: 0,
                ..Default::default()
            },
            ModelPolicy {
                preferred_tier: 6,
                ..Default::default()
            },
            ModelPolicy {
                max_cost_per_task_usd: Some(-0.5),
                ..Default::default()
            },
        ] {
            let p = EmployeeProfile {
                model_policy: mp,
                ..Default::default()
            };
            assert!(matches!(p.sanitized("x"), Err(OrgError::Invalid(_))));
        }
    }

    #[test]
    fn avatar_seed_is_stable_and_bounded() {
        assert_eq!(avatar_seed("Ada Lovelace"), avatar_seed("  ada lovelace "));
        let seed = avatar_seed("Grace Brewster Hopper");
        let (initials, hue) = seed.split_once(':').unwrap();
        assert_eq!(initials, "GB");
        assert!(hue.parse::<u32>().unwrap() < 360);
        assert!(avatar_seed("").starts_with("?:"));
    }
}
