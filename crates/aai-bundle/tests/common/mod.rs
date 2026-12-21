//! Shared fixtures: two independent installations (source and target), each
//! with its own database, plus a seeded source company.
//!
//! The databases are file-backed (a real multi-connection pool). The
//! in-memory test database has exactly one connection, and code that holds a
//! connection while asking for another would hang on it.
#![allow(dead_code)]

mod seed;
#[allow(unused_imports)] // Not every test file uses the seeded company.
pub use seed::{Seeded, seed};

use aai_automation::{
    ActionCall, ActionCatalog, ActionExecutor, ActionOutcome, AutomationService, RunContext,
};
use aai_bundle::{BundleServices, EmployeeOrigins, OriginDef};
use aai_core::id::EmployeeId;
use aai_core::{CoreResult, EventBus};
use aai_mcp::{McpConfig, McpManager, MemorySecrets};
use aai_org::OrgService;
use aai_security::{Actor, HumanActor, MemoryKeyProvider, SecurityService};
use aai_skills::{Approval, Permissions, SkillService};
use aai_storage::Db;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

pub const GITHUB_TOKEN: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
pub const ANTHROPIC_KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
pub const PLAIN_SECRET_ARG: &str = "plainvalue123";
pub const SECRET_REFS: [&str; 4] = [
    "gh-token",
    "remote-key",
    "remote-bearer",
    "github-hook-secret",
];
pub const LOCAL_PATHS: [&str; 4] = [
    r"C:\Users\dom",
    r"D:\Work\secret-project",
    r"C:\Tools\mcp\files.exe",
    r"E:\notes\daily.md",
];
/// Test skills as `(package id, skill name)`; bare skill folders get the id `local.<name>`.
pub const SKILL_A: (&str, &str) = ("local.release-notes", "release-notes");
pub const SKILL_B: (&str, &str) = ("local.handover-memo", "handover-memo");
/// A positional argument with no known secret format.
pub const POSITIONAL_SECRET: &str = "x9Fq2LmZ7pR4tW8yK3vB";
/// A token in a URL path.
pub const URL_PATH_TOKEN: &str = "Zq8Kp3Rt7Vw2Xy6Nm4Bc";
/// A tool outside the standard set.
pub const CUSTOM_TOOL: &str = "custom.danger";

struct NoopExecutor;

#[async_trait::async_trait]
impl ActionExecutor for NoopExecutor {
    async fn execute(&self, _action: &ActionCall, _ctx: &RunContext) -> ActionOutcome {
        ActionOutcome::NothingToReport
    }
}

/// The application's record of hires: no entry means "no package", an entry
/// without an origin means "not known".
#[derive(Default)]
pub struct Origins(pub Mutex<HashMap<EmployeeId, Option<OriginDef>>>);

#[async_trait::async_trait]
impl EmployeeOrigins for Origins {
    async fn origin_of(&self, employee: EmployeeId) -> CoreResult<Option<OriginDef>> {
        let all = self.0.lock().unwrap();
        Ok(all
            .get(&employee)
            .cloned()
            .unwrap_or(Some(OriginDef::NoPackage)))
    }

    async fn record_origin(
        &self,
        employee: EmployeeId,
        origin: Option<&OriginDef>,
    ) -> CoreResult<()> {
        assert_ne!(origin, Some(&OriginDef::NoPackage));
        self.0.lock().unwrap().insert(employee, origin.cloned());
        Ok(())
    }
}

pub struct Install {
    pub db: Db,
    pub org: OrgService,
    pub skills: SkillService,
    pub automation: AutomationService,
    pub mcp: McpManager,
    pub bundle: BundleServices,
    pub security: SecurityService,
    pub origins: Arc<Origins>,
    _dir: TempDir,
}

impl Install {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Db::open(&dir.path().join("app.db"))
            .await
            .expect("database");
        let bus = EventBus::new(4096);
        let org = OrgService::new(db.clone(), bus.clone());
        let skills =
            SkillService::new(db.clone(), bus.clone(), dir.path().join("skills")).expect("skills");
        let catalog = ActionCatalog::new();
        for action in aai_automation::templates::suggested_actions() {
            catalog.register(action);
        }
        let automation =
            AutomationService::builder(db.clone(), bus.clone(), Arc::new(NoopExecutor))
                .catalog(catalog)
                .build();
        let mcp = McpManager::new(
            &db,
            bus.clone(),
            Arc::new(MemorySecrets::new()),
            McpConfig::default(),
        );
        let security = SecurityService::new(db.clone(), bus, Arc::new(MemoryKeyProvider::new()));
        let origins = Arc::new(Origins::default());
        let bundle = BundleServices::new(org.clone())
            .with_skills(skills.clone())
            .with_automation(automation.clone())
            .with_mcp(mcp.clone())
            .with_origins(origins.clone());
        Self {
            db,
            org,
            skills,
            automation,
            mcp,
            bundle,
            security,
            origins,
            _dir: dir,
        }
    }

    /// Stage and approve the two test skills (bare skill folders, no permissions).
    pub async fn install_test_skills(&self) {
        for (_, name) in [SKILL_A, SKILL_B] {
            let folder = self._dir.path().join("skill-src").join(name);
            std::fs::create_dir_all(&folder).expect("skill folder");
            std::fs::write(
                folder.join("SKILL.md"),
                format!(
                    "---\nname: {name}\ndescription: Test skill {name} used by the bundle tests.\n---\n\n# {name}\n\nWrite clearly and briefly.\n"
                ),
            )
            .expect("SKILL.md");
            let staged = self
                .skills
                .stage_folder(&folder)
                .await
                .expect("stage skill");
            self.skills
                .approve(
                    &staged.package_id,
                    &staged.version,
                    Approval {
                        content_hash: staged.content_hash.clone(),
                        granted: Permissions::default(),
                        approved_by: "test".into(),
                        acknowledge_findings: true,
                    },
                )
                .await
                .expect("approve skill");
        }
    }

    /// The owner of an unlocked installation, as a verified human actor.
    pub async fn owner(&self) -> HumanActor {
        let authority = self
            .security
            .take_session_authority()
            .expect("session authority");
        authority
            .bootstrap_owner("Owner", None)
            .await
            .expect("bootstrap");
        let (session, _token) = authority
            .start_unlocked_session()
            .await
            .expect("unlocked session");
        match session.actor() {
            Actor::Human(h) => h,
            other => panic!("expected a human actor, got {other:?}"),
        }
    }
}

/// Supply a plausible value for every input of a plan. Returns what was set.
pub fn fill_all(plan: &mut aai_bundle::ImportPlan) -> std::collections::HashMap<String, String> {
    use aai_bundle::PlaceholderKind as K;
    let mut set = std::collections::HashMap::new();
    for input in plan.inputs() {
        let p = input.placeholder;
        let value = match p.kind {
            K::LocalPath => format!(r"C:\Imported\{}", p.key),
            K::SecretReference => format!("imported-secret-{}", p.key),
            K::SensitiveValue | K::Value => format!("value-{}", p.key),
            K::Url => "https://example.org/mcp".to_string(),
            K::ExternalId => uuid::Uuid::now_v7().to_string(),
        };
        plan.set_value(&p.key, value.clone()).expect("set value");
        set.insert(p.key, value);
    }
    set
}
