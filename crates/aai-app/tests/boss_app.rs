//! A boss who works in a coding app with the owner's own sign-in (the fake
//! Claude Code): it plans through the app and never through a model, a
//! usage limit or a lost sign-in is a plain planning failure, an app that
//! cannot answer by itself (Freebuff) cannot be the boss, and only the owner
//! chooses.

use aai_app::AppCore;
use aai_app::boss_app::BossAppBlock;
use aai_app::cli_chat::{CliChatEnd, CliChatRequest};
use aai_app::staffing::{CompanyBasics, CreateCompanyRequest, draft_employee_id};
use aai_budget::Origin;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::{CancellationToken, ExternalAgentSpec, presets};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind, Skill};
use aai_planner::SessionStatus;
use aai_security::Actor;
use aai_staffing::{BossSetupMode, Chain};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");

struct World {
    core: AppCore,
    mock: MockProvider,
    owner: Actor,
    company: CompanyId,
    ceo: EmployeeId,
    writer: EmployeeId,
    replies: PathBuf,
    _dir: tempfile::TempDir,
}

fn claude_spec(exe: &std::path::Path) -> ExternalAgentSpec {
    let mut s = presets::claude_code_subscription();
    s.executable = exe.to_string_lossy().into_owned();
    s
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    // A model the router could use: it must never be asked.
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();

    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();

    let claude = dir
        .path()
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    if std::fs::hard_link(FAKE, &claude).is_err() {
        std::fs::copy(FAKE, &claude).unwrap();
    }
    let replies = dir.path().join("replies");
    std::fs::create_dir_all(&replies).unwrap();
    core.ext_agent_save(&owner, claude_spec(&claude))
        .await
        .unwrap();
    core.ext_agent_save(&owner, presets::freebuff())
        .await
        .unwrap();

    let company = core
        .org
        .create_company(NewCompany::named("Docs Co"))
        .await
        .unwrap()
        .id;
    let ceo = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Cora",
            "Chief Executive",
            RoleKind::Ceo,
        ))
        .await
        .unwrap()
        .id;
    let mut w = NewEmployee::new(company, "Wren", "Technical Writer", RoleKind::Specialist);
    w.profile.skills = vec![Skill {
        name: "technical writing".into(),
        level: 4,
    }];
    let writer = core.org.hire_employee(w).await.unwrap().id;
    World {
        core,
        mock,
        owner,
        company,
        ceo,
        writer,
        replies,
        _dir: dir,
    }
}

impl World {
    /// The fake app's next answers, in order.
    fn queue(&self, answers: &[String]) {
        for (i, a) in answers.iter().enumerate() {
            std::fs::write(self.replies.join(format!("{i:03}.txt")), a).unwrap();
        }
    }

    fn left(&self) -> usize {
        std::fs::read_dir(&self.replies).unwrap().count()
    }

    async fn boss_on_claude(&self) {
        self.core
            .boss_app_set(&self.owner, self.company, Some("claude-code"))
            .await
            .unwrap();
    }
}

fn plan(writer: EmployeeId) -> Value {
    let task = |key: &str, title: &str, deps: &[&str]| {
        json!({
            "key": key, "title": title,
            "description": format!("{title} for the command-line tool."),
            "kind": "documentation",
            "acceptance_criteria": [format!("The file docs/{key}.md exists and covers each command flag")],
            "required_skills": ["technical writing"], "required_tools": [],
            "priority": "normal", "estimate": null, "depends_on": deps, "milestone": "docs",
            "suggested_owner": {"employee_id": writer, "role": null, "skills": [], "reason": "Writes our docs"},
            "needs_human_approval": false, "approval_reason": null
        })
    };
    json!({
        "project_name": "CLI documentation",
        "summary": "Write a reference and a getting-started guide for the command-line tool.",
        "assumptions": [], "open_questions": [], "risks": [],
        "milestones": [{"key": "docs", "title": "Docs published", "description": "Both documents written", "exit_criteria": ["Both files exist in docs/ and are linked from README.md"]}],
        "tasks": [task("reference", "Write the command reference", &[]), task("guide", "Write the getting-started guide", &["reference"])],
        "staffing_gaps": []
    })
}

fn critique() -> String {
    json!({"findings": [], "verdict": "accept"}).to_string()
}

#[tokio::test]
async fn a_boss_in_claude_code_plans_through_it_and_no_model_is_asked() {
    let w = world().await;
    w.boss_on_claude().await;
    assert_eq!(
        w.core.boss_app_of(w.ceo).await.unwrap().as_deref(),
        Some("claude-code")
    );
    // The first answer is not a plan: the planner asks again, as with a model.
    w.queue(&[
        "Here is my plan, in words.".into(),
        format!("```json\n{}\n```", plan(w.writer)),
        critique(),
    ]);
    let session = w
        .core
        .plan_start(&w.owner, w.company, "scenario:queued Document the tool")
        .await
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        session.failure_reason
    );
    assert_eq!(w.left(), 0, "every queued answer was used");
    assert!(w.mock.requests().is_empty(), "no model was asked");
    let applied = w.core.plan_approve(&w.owner, session.id).await.unwrap();
    assert_eq!(applied.session.status, SessionStatus::Applied);
}

#[tokio::test]
async fn a_usage_limit_is_a_plain_failure_and_nothing_else_is_tried() {
    let w = world().await;
    w.boss_on_claude().await;
    let err = w
        .core
        .plan_start(&w.owner, w.company, "scenario:limit Document the tool")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Claude Code reached its limit until "),
        "{err}"
    );
    // The reported reset is remembered: the next try does not even start.
    let again = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        again.contains("Claude Code reached its limit until "),
        "{again}"
    );
    assert!(w.mock.requests().is_empty(), "no other model was used");
}

#[tokio::test]
async fn a_signed_out_app_is_said_in_words() {
    let w = world().await;
    w.boss_on_claude().await;
    let err = w
        .core
        .plan_start(&w.owner, w.company, "scenario:signed-out Document the tool")
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Claude Code is not signed in"), "{err}");
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn freebuff_cannot_be_the_boss_whoever_asks_and_however() {
    let w = world().await;
    let why = "Freebuff only opens in a terminal you drive, so it cannot plan or answer by itself";
    let r = w
        .core
        .boss_app_set(&w.owner, w.company, Some("freebuff"))
        .await;
    assert!(
        matches!(&r, Err(CoreError::Invalid(m)) if m.contains(why)),
        "{r:?}"
    );
    // Not through the agent-app staffing either.
    let r = w
        .core
        .ext_agent_set_staffing(&w.owner, w.ceo, Some("freebuff"))
        .await;
    assert!(
        matches!(&r, Err(CoreError::Invalid(m)) if m.contains(why)),
        "{r:?}"
    );
    assert_eq!(w.core.boss_app_of(w.ceo).await.unwrap(), None);

    let choices = w.core.boss_app_choices().await.unwrap();
    let freebuff = choices.iter().find(|c| c.agent_id == "freebuff").unwrap();
    assert!(!freebuff.can_be_boss);
    assert_eq!(freebuff.block, Some(BossAppBlock::TerminalOnly));
    assert_eq!(freebuff.reason.as_deref(), Some(why));
    let claude = choices
        .iter()
        .find(|c| c.agent_id == "claude-code")
        .unwrap();
    assert!(claude.can_be_boss, "{claude:?}");
    assert_eq!(claude.app, "Claude Code");
    assert_eq!(claude.plan_of.as_deref(), Some("Claude"));
}

#[tokio::test]
async fn only_the_owner_puts_the_boss_on_a_coding_app() {
    let w = world().await;
    for someone in [Actor::Employee(w.ceo), Actor::System] {
        let r = w
            .core
            .boss_app_set(&someone, w.company, Some("claude-code"))
            .await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    assert_eq!(w.core.boss_app_of(w.ceo).await.unwrap(), None);
}

#[tokio::test]
async fn the_boss_answers_in_chat_through_its_app_and_can_go_back() {
    let w = world().await;
    w.boss_on_claude().await;
    let answer = w
        .core
        .cli_chat_answer(
            CliChatRequest {
                employee: w.ceo,
                conversation: Vec::new(),
                message: "hi".into(),
                instructions: None,
                model: None,
                origin: Origin::Owner,
                cancel: CancellationToken::new(),
                reply: None,
            },
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    assert_eq!(answer.end, CliChatEnd::Done, "{answer:?}");
    assert_eq!(answer.text, "Hello");

    w.core
        .boss_app_set(&w.owner, w.company, None)
        .await
        .unwrap();
    assert_eq!(w.core.boss_app_of(w.ceo).await.unwrap(), None);
}

#[tokio::test]
async fn a_new_company_can_start_with_its_boss_in_claude_code() {
    let w = world().await;
    let request = |app: &str| CreateCompanyRequest {
        basics: CompanyBasics {
            name: "Acme".into(),
            mission: String::new(),
            template_id: None,
        },
        boss: None,
        boss_app: Some(app.into()),
        boss_chain: Chain {
            version: 1,
            employee_id: draft_employee_id(),
            steps: Vec::new(),
        },
        boss_staffing_mode: BossSetupMode::Off,
        accept_warnings: true,
        boss_title: None,
    };
    let r = w
        .core
        .create_company_with_boss(&w.owner, &request("freebuff"))
        .await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");
    let r = w
        .core
        .create_company_with_boss(&Actor::Employee(w.ceo), &request("claude-code"))
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    let companies = w.core.org.list_companies().await.unwrap().len();
    assert_eq!(companies, 1, "nothing was created by a refused request");

    let made = w
        .core
        .create_company_with_boss(&w.owner, &request("claude-code"))
        .await
        .unwrap();
    assert_eq!(
        w.core.boss_app_of(made.ceo_id).await.unwrap().as_deref(),
        Some("claude-code")
    );
}

#[tokio::test]
async fn autopilot_plans_through_the_bosss_app() {
    let w = world().await;
    w.boss_on_claude().await;
    w.queue(&[plan(w.writer).to_string(), critique()]);
    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "scenario:queued Document the tool",
            aai_app::autopilot::AutopilotLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        report.state,
        aai_app::autopilot::AutopilotState::Running,
        "{report:?}"
    );
    assert!(report.project_id.is_some(), "the plan was applied");
    assert_eq!(w.left(), 0);
    // The writer's work may use the model; the boss's planning never did.
    assert!(
        !w.mock
            .requests()
            .iter()
            .any(|r| format!("{r:?}").contains("How to plan for autopilot")),
        "the plan was not drafted by a model"
    );
    assert!(
        w.core
            .wait_for_idle(std::time::Duration::from_secs(20))
            .await
    );
}

/// The boss's app was removed, or no longer answers by itself: planning says
/// so and never falls back to a model.
#[tokio::test]
async fn a_boss_whose_app_cannot_answer_any_more_does_not_plan_on_a_model() {
    let w = world().await;
    w.boss_on_claude().await;
    let mut spec = w
        .core
        .ext_agents
        .store
        .get_spec("claude-code")
        .await
        .unwrap()
        .unwrap()
        .spec;
    spec.output_format = aai_extagent::OutputFormat::PlainText;
    w.core.ext_agents.store.save_spec(&spec).await.unwrap();
    let err = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Claude Code cannot plan"), "{err}");
    w.core
        .ext_agents
        .store
        .delete_spec("claude-code")
        .await
        .unwrap();
    let err = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("claude-code cannot plan"), "{err}");
    assert!(w.mock.requests().is_empty(), "no model was asked");
}

async fn started<T: std::fmt::Debug>(
    beat: &std::path::Path,
    running: &mut tokio::task::JoinHandle<T>,
) {
    for _ in 0..600 {
        if beat.exists() {
            return;
        }
        if running.is_finished() {
            panic!("ended before the app started: {:?}", running.await);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the app was not started");
}

async fn stays_still(beat: &std::path::Path) {
    let size = std::fs::metadata(beat).unwrap().len();
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert_eq!(
        std::fs::metadata(beat).unwrap().len(),
        size,
        "it was stopped"
    );
}

/// The emergency stop stops the app mid-plan; so does stopping the planning
/// step itself (its future dropped).
#[tokio::test]
async fn stopping_planning_stops_the_app() {
    let w = world().await;
    w.boss_on_claude().await;
    let beat = w._dir.path().join("beat");
    let objective = format!(
        "scenario:hang {}",
        beat.to_string_lossy().replace('\\', "/")
    );
    let (core, owner, company) = (w.core.clone(), w.owner.clone(), w.company);
    let o = objective.clone();
    let mut running = tokio::spawn(async move { core.plan_start(&owner, company, &o).await });
    started(&beat, &mut running).await;
    w.core.set_emergency_stop(true).await.unwrap();
    let err = running.await.unwrap().unwrap_err().to_string();
    assert!(err.contains("Claude Code was stopped"), "{err}");
    stays_still(&beat).await;
    w.core.set_emergency_stop(false).await.unwrap();

    std::fs::remove_file(&beat).unwrap();
    let (core, owner, company) = (w.core.clone(), w.owner.clone(), w.company);
    let mut running =
        tokio::spawn(async move { core.plan_start(&owner, company, &objective).await });
    started(&beat, &mut running).await;
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    stays_still(&beat).await;
    assert!(w.mock.requests().is_empty());
}
