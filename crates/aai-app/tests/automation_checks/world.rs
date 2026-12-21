use aai_app::automations::plain::ScheduledTaskDraft;
use aai_app::automations::{AutomationRunView, AutomationView, CheckSource, ModelPick};
use aai_app::{AppCore, AssembleOptions};
use aai_automation::{ManualClock, ScheduleSpec, WorkflowId};
use aai_browser::{BrowserConfig, NetworkPolicy};
use aai_core::CoreResult;
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_router::fallback::{ChainEntry, ChainTarget, FallbackChain, StepRules};
use aai_security::Actor;
use aai_storage::Db;
use aai_tasks::Task;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// A page the test rewrites.
#[derive(Clone)]
pub struct Page(Arc<Mutex<(u16, &'static str, String)>>);

impl Page {
    pub fn html(&self, body: &str) {
        *self.0.lock().unwrap() = (
            200,
            "text/html",
            format!("<html><body>{body}</body></html>"),
        );
    }
    pub fn feed(&self, titles: &[&str]) {
        let items: String = titles
            .iter()
            .map(|t| format!("<item><title>{t}</title><link>https://example.com/{t}</link><guid>{t}</guid></item>"))
            .collect();
        *self.0.lock().unwrap() = (
            200,
            "application/rss+xml",
            format!(
                "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>News</title>{items}</channel></rss>"
            ),
        );
    }
    pub fn broken(&self) {
        *self.0.lock().unwrap() = (500, "text/html", "<p>Ada was hired</p>".into());
    }
}

/// Serve the page at every address but robots.txt.
pub async fn site() -> (String, Page) {
    let page = Page(Arc::new(Mutex::new((200, "text/html", String::new()))));
    let shown = page.clone();
    let app = axum::Router::new()
        .route(
            "/robots.txt",
            axum::routing::get(|| async { StatusCode::NOT_FOUND }),
        )
        .fallback(move || {
            let (status, kind, body) = shown.0.lock().unwrap().clone();
            async move {
                (
                    StatusCode::from_u16(status).unwrap(),
                    [(header::CONTENT_TYPE, kind)],
                    body,
                )
                    .into_response()
            }
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/news", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, page)
}

pub struct World {
    pub core: AppCore,
    pub owner: Actor,
    pub company: CompanyId,
    pub clock: ManualClock,
    pub db: Db,
    pub dir: tempfile::TempDir,
}

/// Loopback pages allowed, as no real installation does.
fn local_pages() -> BrowserConfig {
    let mut c = BrowserConfig {
        network: NetworkPolicy::loopback_for_tests(),
        ..BrowserConfig::default()
    };
    c.rate.min_interval_per_host = std::time::Duration::ZERO;
    c
}

pub async fn assemble(db: &Db, dir: &Path, clock: &ManualClock, browser: BrowserConfig) -> AppCore {
    AppCore::assemble_with(
        db.clone(),
        Arc::new(MemorySecretStore::default()),
        dir.to_path_buf(),
        AssembleOptions {
            automation_clock: Arc::new(clock.clone()),
            browser,
        },
    )
    .await
    .unwrap()
}

/// 30 minutes past an hour, so an hourly automation is due soon.
fn start() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 14, 8, 30, 0).unwrap()
}

pub async fn world() -> World {
    world_with(local_pages()).await
}

pub async fn world_with(browser: BrowserConfig) -> World {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().await.unwrap();
    let clock = ManualClock::new(start());
    let core = assemble(&db, dir.path(), &clock, browser).await;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();
    let company = core
        .admin_create_company(&owner, NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    World {
        core,
        owner,
        company,
        clock,
        db,
        dir,
    }
}

impl World {
    /// Hired like the hiring form does, with the tools ticked there.
    pub async fn hire(&self, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Researcher", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core
            .admin_hire_employee(&self.owner, e)
            .await
            .unwrap()
            .id
    }

    pub fn draft(&self, who: EmployeeId, check: Option<CheckSource>) -> ScheduledTaskDraft {
        ScheduledTaskDraft {
            company_id: self.company,
            employee_id: Some(who),
            task: "Summarise what is new".into(),
            spec: ScheduleSpec::EveryHours { hours: 1 },
            timezone: "UTC".into(),
            check,
            model: None,
        }
    }

    pub async fn create(&self, draft: &ScheduledTaskDraft) -> CoreResult<WorkflowId> {
        let wf = self
            .core
            .automation_create_scheduled_task(&self.owner, draft, true)
            .await?;
        assert!(wf.spec.enabled);
        Ok(wf.id)
    }

    /// An hour later: whatever is due runs to its end.
    pub async fn hour(&self) {
        let now = self.clock.advance(Duration::hours(1));
        let report = self.core.automation.tick(now).await.unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    pub async fn view(&self, id: WorkflowId) -> AutomationView {
        let all = self.core.automations_list(None).await.unwrap();
        all.into_iter().find(|a| a.workflow.id == id).unwrap()
    }

    /// Newest first.
    pub async fn runs(&self, id: WorkflowId) -> Vec<AutomationRunView> {
        self.core.automation_runs(Some(id), 50).await.unwrap()
    }

    /// Oldest first.
    pub async fn tasks(&self) -> Vec<Task> {
        let mut all = self
            .core
            .tasks
            .list_tasks(&Default::default())
            .await
            .unwrap();
        all.sort_by_key(|t| t.created_at);
        all
    }

    pub async fn work(&self, task: TaskId) {
        self.core.start_task_work(task).await.unwrap();
        self.settle().await;
    }

    pub async fn settle(&self) {
        assert!(
            self.core
                .wait_for_idle(std::time::Duration::from_secs(20))
                .await,
            "work did not settle"
        );
    }

    /// The model everybody usually works with.
    pub async fn usual(&self, account: AccountId, model: &str) {
        let first = ChainEntry {
            target: ChainTarget {
                model_id: Some(model.into()),
                provider: None,
                account_id: Some(account),
            },
            rules: StepRules::default(),
        };
        self.core
            .router
            .set_default_fallback_chain(&FallbackChain::new(vec![first]))
            .await
            .unwrap();
    }

    /// A connected account whose only model costs `price` per million tokens.
    pub async fn account(
        &self,
        name: &str,
        priority: i64,
        price: Option<f64>,
    ) -> (AccountId, MockProvider) {
        let mut model = ModelInfo::basic(name.to_lowercase());
        model.pricing = price.map(|p| Pricing {
            input_per_mtok: p,
            output_per_mtok: p,
            source: InfoSource::Provider,
        });
        let mock = MockProvider::with_models(vec![model]);
        let a = self
            .core
            .gateway
            .add_account(NewAccount {
                provider: ProviderKind::OpenAi,
                display_name: name.into(),
                base_url: None,
                api_key: Some("test-key".into()),
                account_group: None,
                priority: Some(priority),
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        self.core
            .gateway
            .install_provider(a.id, Arc::new(mock.clone()));
        self.core.gateway.discover_models(a.id).await.unwrap();
        (a.id, mock)
    }
}

pub fn web(url: &str) -> Option<CheckSource> {
    Some(CheckSource::Web { url: url.into() })
}

pub fn path(path: &str) -> Option<CheckSource> {
    Some(CheckSource::Path { path: path.into() })
}

pub fn pick(account: AccountId, model: &str) -> ModelPick {
    ModelPick {
        account_id: account,
        model_id: model.into(),
    }
}
