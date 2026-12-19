use super::*;
use aai_gateway::{InfoSource, ModelOverrides, NewAccount, ProviderKind};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_storage::sqlx;
use aai_tasks::NewTask;

fn price(input: f64, output: f64) -> Pricing {
    Pricing {
        input_per_mtok: input,
        output_per_mtok: output,
        source: InfoSource::Provider,
    }
}

#[test]
fn one_call_ranges_from_the_prompt_alone_to_the_full_output_reserve() {
    let basis = TokenBasis::OneCall {
        input_tokens: 2_000,
        output_reserve: 1_000,
    };
    let r = cost_range(&price(3.0, 15.0), &basis).unwrap();
    assert!((r.low_usd - 0.006).abs() < 1e-12, "{r:?}");
    assert!((r.high_usd - 0.021).abs() < 1e-12, "{r:?}");
}

#[test]
fn past_tasks_range_from_the_fewest_to_the_most_tokens() {
    let basis = TokenBasis::PastTasks {
        tasks: 3,
        input_low: 1_000_000,
        input_high: 4_000_000,
        output_low: 100_000,
        output_high: 200_000,
        requests_low: 2,
        requests_high: 9,
    };
    let r = cost_range(&price(1.0, 10.0), &basis).unwrap();
    assert_eq!((r.low_usd, r.high_usd), (2.0, 6.0));
}

#[test]
fn a_zero_price_stays_a_price_of_zero_not_unknown() {
    let basis = TokenBasis::OneCall {
        input_tokens: 10,
        output_reserve: 10,
    };
    let r = cost_range(&price(0.0, 0.0), &basis).unwrap();
    assert_eq!((r.low_usd, r.high_usd), (0.0, 0.0));
}

#[test]
fn the_prompt_estimate_counts_instructions_and_task_text() {
    let bare = prompt_estimate("", "Write the brief");
    let with_role = prompt_estimate(&"x".repeat(400), "Write the brief");
    assert!(with_role >= bare + 100, "{bare} -> {with_role}");
}

struct Setup {
    core: AppCore,
    task: TaskId,
}

async fn setup(assign: bool) -> Setup {
    let core = AppCore::open_in_memory().await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let task = core
        .owner_tasks()
        .create_task(NewTask::new(company, "Write the brief"))
        .await
        .unwrap()
        .id;
    if assign {
        core.tasks.assign(task, ada).await.unwrap();
    }
    Setup { core, task }
}

async fn mock_account(core: &AppCore) -> AccountId {
    let a = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway.discover_models(a.id).await.unwrap();
    a.id
}

async fn usage(core: &AppCore, task: TaskId, account: AccountId, row: (i64, i64, Option<f64>)) {
    sqlx::query(
        "INSERT INTO model_usage (id, at, account_id, model_id, task_id, input_tokens, output_tokens,
                                  cache_read_tokens, cache_write_tokens, cost_usd, latency_ms, success)
         VALUES (?, ?, ?, 'mock-fast', ?, ?, ?, 40, 8, ?, 10, 1)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(aai_storage::ts(aai_core::now()))
    .bind(account.to_string())
    .bind(task.to_string())
    .bind(row.0)
    .bind(row.1)
    .bind(row.2)
    .execute(core.db.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn an_unassigned_task_has_a_basis_but_no_model_or_cost() {
    let s = setup(false).await;
    let p = s.core.task_cost_preview(s.task).await.unwrap();
    assert!(p.model.is_none() && p.cost.is_none() && p.pricing.is_none());
    assert!(p.no_model.is_some());
    assert!(
        matches!(p.basis, TokenBasis::OneCall { output_reserve, .. } if output_reserve == OUTPUT_RESERVE)
    );
}

#[tokio::test]
async fn a_priced_model_gets_a_range_and_an_unpriced_one_says_unknown() {
    let s = setup(true).await;
    let account = mock_account(&s.core).await;
    for model in ["mock-fast", "mock-smart"] {
        s.core
            .gateway
            .set_model_overrides(
                account,
                model,
                &ModelOverrides {
                    pricing: Some(price(3.0, 15.0)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    let p = s.core.task_cost_preview(s.task).await.unwrap();
    let model = p.model.as_ref().expect("a model was picked");
    assert_eq!(model.account_id, account);
    // An override is the owner's price, and says so.
    let set = Pricing {
        source: InfoSource::User,
        ..price(3.0, 15.0)
    };
    assert_eq!(p.pricing, Some(set));
    let range = p.cost.expect("priced");
    assert!(
        range.low_usd > 0.0 && range.high_usd > range.low_usd,
        "{range:?}"
    );

    // Remove every price the registry knows: the preview must not invent one.
    sqlx::query("UPDATE models SET info = json_remove(info, '$.pricing'), overrides = '{}'")
        .execute(s.core.db.pool())
        .await
        .unwrap();
    let p = s.core.task_cost_preview(s.task).await.unwrap();
    assert!(p.model.is_some());
    assert_eq!(p.pricing, None);
    assert_eq!(p.cost, None, "no price, no figure");
}

#[tokio::test]
async fn the_meter_reads_recorded_spend_with_cache_tokens_and_the_caps() {
    let s = setup(true).await;
    let account = mock_account(&s.core).await;
    usage(&s.core, s.task, account, (1_000, 200, None)).await;
    let m = s.core.task_spend_meter(s.task).await.unwrap();
    assert_eq!(m.spend.requests, 1);
    assert_eq!((m.spend.input_tokens, m.spend.output_tokens), (1_000, 200));
    assert_eq!(
        (m.spend.cache_read_tokens, m.spend.cache_write_tokens),
        (40, 8)
    );
    // The mock model is local: no per-token charge, not "unpriced".
    assert_eq!(m.spend.local_requests, 1);
    assert_eq!(m.spend.unpriced_requests, 0);
    assert!(m.caps.is_empty());
    assert_eq!(m.warn_pct, WARN_PCT);
}
