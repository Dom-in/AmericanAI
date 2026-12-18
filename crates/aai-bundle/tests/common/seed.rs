//! The seeded source company: an organisation, skills, automations and MCP
//! servers full of things that must not leave the installation.

use super::*;
use aai_automation::{Schedule, Step, Trigger, WorkflowSpec};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_mcp::{
    AccessScope, HttpAuth, HttpConfig, McpTransport, NewMcpServer, SecretRef, SecretTemplate,
    StdioConfig,
};
use aai_org::{
    CompanyPolicy, EmployeeProfile, ModelPolicy, NewCompany, NewDepartment, NewEmployee, RoleKind,
    Skill,
};
use aai_skills::{Scope, SkillRef};
use serde_json::json;

/// Ids of the seeded source company.
pub struct Seeded {
    pub company: CompanyId,
    pub other_company: CompanyId,
    pub engineering: DepartmentId,
    pub ceo: EmployeeId,
    pub manager: EmployeeId,
    pub dev: EmployeeId,
    pub account_id: String,
    pub webhook_token: String,
}

pub async fn seed(src: &Install) -> Seeded {
    let org = &src.org;
    let mut nc = NewCompany::named("Acme Labs");
    nc.description = format!("Builds tools. Repo at {}", LOCAL_PATHS[0]);
    nc.mission = "Ship useful software".into();
    nc.monthly_budget_usd = Some(250.0);
    nc.policy = CompanyPolicy {
        approval_policy: aai_core::ApprovalPolicy::AllowWithinLimits,
        recruitment_requires_approval: false,
        allowed_tools: {
            let mut t = aai_org::tools::standard_set();
            t.push(CUSTOM_TOOL.into());
            t
        },
        ..CompanyPolicy::default()
    };
    let company = org.create_company(nc).await.expect("company");
    let other = org
        .create_company(NewCompany::named("Other Co"))
        .await
        .expect("other company");

    let mut ceo = NewEmployee::new(company.id, "Ada Lovelace", "Chief Executive", RoleKind::Ceo);
    ceo.description = format!(
        "Lead the company. Keep notes in {}. Use key {ANTHROPIC_KEY} for calls.",
        LOCAL_PATHS[3]
    );
    let ceo = org.hire_employee(ceo).await.expect("ceo");
    let eng = org
        .create_department(NewDepartment::new(company.id, "Engineering"))
        .await
        .expect("department");
    let mut mgr = NewEmployee::new(
        company.id,
        "Grace Hopper",
        "Engineering Manager",
        RoleKind::Manager,
    );
    mgr.department_id = Some(eng.id);
    mgr.manager_id = Some(ceo.id);
    let mgr = org.hire_employee(mgr).await.expect("manager");
    org.set_department_head(eng.id, Some(mgr.id))
        .await
        .expect("head");
    let account_id = uuid::Uuid::now_v7().to_string();
    let mut dev = NewEmployee::new(company.id, "Linus T", "Developer", RoleKind::Specialist);
    dev.department_id = Some(eng.id);
    dev.manager_id = Some(mgr.id);
    dev.description = "Write Rust with tests.".into();
    dev.profile = EmployeeProfile {
        skills: vec![Skill::new("Rust", 5)],
        responsibilities: vec!["Code review".into()],
        tool_permissions: vec!["shell.run".into(), "fs.write".into()],
        decision_authority: aai_core::RiskLevel::High,
        model_policy: ModelPolicy {
            preferred_models: vec!["claude-sonnet-4-5".into(), format!("{account_id}/gpt-4o")],
            ..ModelPolicy::default()
        },
        ..EmployeeProfile::default()
    };
    let dev = org.hire_employee(dev).await.expect("dev");
    let _other_emp = org
        .hire_employee(NewEmployee::new(other.id, "Outsider", "CEO", RoleKind::Ceo))
        .await
        .expect("other employee");

    // Skills: two test packages, one skill per scope.
    src.install_test_skills().await;
    src.skills
        .assign(
            &SkillRef::new(SKILL_A.0, SKILL_A.1),
            &Scope::Company(company.id.to_string()),
            true,
        )
        .await
        .expect("assign company skill");
    src.skills
        .assign(
            &SkillRef::new(SKILL_B.0, SKILL_B.1),
            &Scope::Employee(dev.id.to_string()),
            true,
        )
        .await
        .expect("assign employee skill");
    src.skills
        .assign(
            &SkillRef::new(SKILL_A.0, SKILL_A.1),
            &Scope::Company(other.id.to_string()),
            true,
        )
        .await
        .expect("assign other company skill");

    // Automations.
    let mut morning = WorkflowSpec::new(
        "Morning research",
        Trigger::Schedule {
            schedule: Schedule::daily_at("09:00"),
        },
        vec![
            Step::action(
                "research",
                "agent.run",
                json!({"employee_id": dev.id.to_string(),
                       "instructions": format!("Summarise the news into {}", LOCAL_PATHS[3])}),
            )
            .then("retry"),
            Step::action(
                "retry",
                "tasks.retry_queued",
                json!({"account_id": account_id}),
            )
            .then("tell"),
            Step::action(
                "tell",
                "notify.owner",
                json!({"title": "Done", "body": format!("token {GITHUB_TOKEN}")}),
            ),
        ],
    );
    morning.company = Some(company.id);
    src.automation
        .create(morning)
        .await
        .expect("morning workflow");
    let mut hook = WorkflowSpec::new(
        "On issue",
        Trigger::Webhook {
            token: String::new(),
            secret_ref: Some(SECRET_REFS[3].into()),
        },
        vec![Step::action(
            "t",
            "task.create",
            json!({"title": "{{ payload.title }}"}),
        )],
    );
    hook.company = Some(company.id);
    let hook = src.automation.create(hook).await.expect("webhook workflow");
    let webhook_token = match hook.spec.trigger {
        Trigger::Webhook { token, .. } => token,
        _ => unreachable!(),
    };

    // MCP servers.
    let mut files = StdioConfig::new(
        LOCAL_PATHS[2],
        [
            "--root".to_string(),
            LOCAL_PATHS[1].to_string(),
            format!("--token={GITHUB_TOKEN}"),
            "--api-key".to_string(),
            PLAIN_SECRET_ARG.to_string(),
            POSITIONAL_SECRET.to_string(),
        ],
    );
    files.env.insert(
        "GITHUB_TOKEN".into(),
        SecretTemplate::secret(SECRET_REFS[0]),
    );
    files
        .env
        .insert("LOG_LEVEL".into(), SecretTemplate::plain("debug"));
    files.working_dir = Some(LOCAL_PATHS[0].into());
    src.mcp
        .add_server(NewMcpServer::new(
            "Files",
            McpTransport::Stdio(files),
            AccessScope::company(company.id.to_string()),
        ))
        .await
        .expect("files server");
    let mut remote = HttpConfig::new(format!("https://{URL_CREDENTIALS}example.com/mcp?key=abc"));
    remote.headers.insert(
        "Authorization".into(),
        SecretTemplate::secret(SECRET_REFS[1]),
    );
    remote.auth = HttpAuth::Bearer {
        token: SecretRef::new(SECRET_REFS[2]),
    };
    src.mcp
        .add_server(NewMcpServer::new(
            "Remote",
            McpTransport::Http(remote),
            AccessScope::employee(dev.id.to_string()),
        ))
        .await
        .expect("remote server");
    src.mcp
        .add_server(NewMcpServer::new(
            "Hooked",
            McpTransport::Http(HttpConfig::new(format!(
                "https://hooks.example.com/mcp/{URL_PATH_TOKEN}/sse"
            ))),
            AccessScope::company(company.id.to_string()),
        ))
        .await
        .expect("hooked server");
    src.mcp
        .add_server(NewMcpServer::new(
            "GitHub",
            McpTransport::Stdio(StdioConfig::new(
                "npx",
                ["-y", "@modelcontextprotocol/server-github"],
            )),
            AccessScope::everyone(),
        ))
        .await
        .expect("github server");
    src.mcp
        .add_server(NewMcpServer::new(
            "Elsewhere",
            McpTransport::Stdio(StdioConfig::new("uvx", ["other"])),
            AccessScope::company(other.id.to_string()),
        ))
        .await
        .expect("other company server");

    Seeded {
        company: company.id,
        other_company: other.id,
        engineering: eng.id,
        ceo: ceo.id,
        manager: mgr.id,
        dev: dev.id,
        account_id,
        webhook_token,
    }
}
