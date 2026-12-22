//! The handles a bundle export or import works through.

use crate::limits::Limits;
use crate::model::OriginDef;
use aai_automation::AutomationService;
use aai_core::CoreResult;
use aai_core::id::EmployeeId;
use aai_mcp::McpManager;
use aai_memory::knowledge::KnowledgeBase;
use aai_org::OrgService;
use aai_skills::SkillService;
use std::sync::Arc;

/// Which package an employee was hired from. The application implements it:
/// the record is what confines an employee's runs to the websites the owner
/// granted that package, so it has to survive an export and an import.
#[async_trait::async_trait]
pub trait EmployeeOrigins: Send + Sync {
    /// `None` when it is not known (the employee was imported that way).
    async fn origin_of(&self, employee: EmployeeId) -> CoreResult<Option<OriginDef>>;
    /// Record a new employee's origin. `None`: not known, so no website is
    /// allowed. Never called for [`OriginDef::NoPackage`].
    async fn record_origin(
        &self,
        employee: EmployeeId,
        origin: Option<&OriginDef>,
    ) -> CoreResult<()>;
}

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
    pub knowledge: Option<KnowledgeBase>,
    /// Without it an export says nothing about origins, and an import that
    /// would have to limit an employee is refused.
    pub origins: Option<Arc<dyn EmployeeOrigins>>,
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
            knowledge: None,
            origins: None,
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

    pub fn with_knowledge(mut self, knowledge: KnowledgeBase) -> Self {
        self.knowledge = Some(knowledge);
        self
    }

    pub fn with_origins(mut self, origins: Arc<dyn EmployeeOrigins>) -> Self {
        self.origins = Some(origins);
        self
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}
