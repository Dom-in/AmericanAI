//! The handles a bundle export or import works through.

use crate::limits::Limits;
use aai_automation::AutomationService;
use aai_mcp::McpManager;
use aai_org::OrgService;
use aai_skills::SkillService;

/// The subsystems a bundle touches. Only the organisation is required: a
/// missing subsystem is left out of an export (with a note) and its section
/// of an import is skipped (with a warning).
///
/// Everything is read and written through the subsystems' public APIs, so
/// their own validation, events and audit records apply. This crate issues
/// no SQL of its own.
#[derive(Clone)]
pub struct BundleServices {
    pub org: OrgService,
    pub skills: Option<SkillService>,
    pub automation: Option<AutomationService>,
    pub mcp: Option<McpManager>,
    pub limits: Limits,
}

impl BundleServices {
    /// Organisation only; add the other subsystems with the `with_*` methods.
    pub fn new(org: OrgService) -> Self {
        Self {
            org,
            skills: None,
            automation: None,
            mcp: None,
            limits: Limits::default(),
        }
    }

    pub fn with_skills(mut self, skills: SkillService) -> Self {
        self.skills = Some(skills);
        self
    }

    pub fn with_automation(mut self, automation: AutomationService) -> Self {
        self.automation = Some(automation);
        self
    }

    pub fn with_mcp(mut self, mcp: McpManager) -> Self {
        self.mcp = Some(mcp);
        self
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}
