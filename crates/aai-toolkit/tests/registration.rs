//! Every descriptor registers, permissions are the documented ones, and
//! families appear only when their service is present.

mod common;

use aai_browser::{BrowserConfig, BrowserService};
use aai_core::EventBus;
use aai_core::RiskLevel;
use aai_git::{DefaultProviderFactory, GitCli, GitService, MemoryTokenStore, WorktreeManager};
use aai_storage::Db;
use aai_tasks::TaskService;
use aai_toolkit::{GitTools, ToolkitServices, perm, register_toolkit};
use aai_tools::{Effect, PermissionSet, ToolRegistry};
use common::{Extra, Fx};
use std::collections::HashSet;
use std::sync::Arc;

fn git_tools(db: &Db, root: &std::path::Path) -> GitTools {
    let cli = GitCli::new().hermetic(root.join("gitconfig"));
    let tokens = Arc::new(MemoryTokenStore::default());
    let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
    GitTools::new(
        GitService::new(db, tokens, providers, cli.clone()),
        WorktreeManager::new(db.pool().clone(), cli, root.join("worktrees")),
    )
}

async fn full() -> Fx {
    Fx::with(|db, ws| Extra {
        git: Some(git_tools(db, ws)),
        browser: Some(
            BrowserService::new(db.clone(), EventBus::new(16), BrowserConfig::default()).unwrap(),
        ),
        ..Extra::default()
    })
    .await
}

const EXPECTED: [(&str, &str, RiskLevel, Effect); 32] = [
    ("git.status", perm::GIT_READ, RiskLevel::Low, Effect::Read),
    ("git.diff", perm::GIT_READ, RiskLevel::Low, Effect::Read),
    ("git.log", perm::GIT_READ, RiskLevel::Low, Effect::Read),
    (
        "git.branch",
        perm::GIT_WRITE,
        RiskLevel::Medium,
        Effect::Write,
    ),
    (
        "git.commit",
        perm::GIT_WRITE,
        RiskLevel::Medium,
        Effect::Write,
    ),
    (
        "git.push",
        perm::GIT_PUSH,
        RiskLevel::High,
        Effect::External,
    ),
    (
        "git.open_pull_request",
        perm::GIT_PR,
        RiskLevel::High,
        Effect::External,
    ),
    (
        "web.search",
        perm::WEB_SEARCH,
        RiskLevel::Low,
        Effect::External,
    ),
    ("web.fetch", perm::WEB_FETCH, RiskLevel::Low, Effect::Read),
    (
        "research.start",
        perm::WEB_FETCH,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "research.search",
        perm::WEB_SEARCH,
        RiskLevel::Low,
        Effect::External,
    ),
    (
        "research.fetch",
        perm::WEB_FETCH,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "research.cite",
        perm::WEB_FETCH,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "research.citations",
        perm::WEB_FETCH,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "research.finish",
        perm::WEB_FETCH,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "memory.remember",
        perm::MEMORY_WRITE,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "memory.search",
        perm::MEMORY_READ,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "knowledge.search",
        perm::MEMORY_READ,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "knowledge.read",
        perm::MEMORY_READ,
        RiskLevel::Low,
        Effect::Read,
    ),
    ("task.get", perm::TASK_READ, RiskLevel::Low, Effect::Read),
    ("task.list", perm::TASK_READ, RiskLevel::Low, Effect::Read),
    ("task.search", perm::TASK_READ, RiskLevel::Low, Effect::Read),
    (
        "task.update_progress",
        perm::TASK_WRITE,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "task.add_link",
        perm::TASK_WRITE,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "task.record_result",
        perm::TASK_WRITE,
        RiskLevel::Medium,
        Effect::Write,
    ),
    (
        "task.propose",
        perm::TASK_PROPOSE,
        RiskLevel::Medium,
        Effect::Write,
    ),
    (
        "task.comment",
        perm::TASK_WRITE,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "message.send",
        perm::MESSAGE_SEND,
        RiskLevel::Low,
        Effect::External,
    ),
    (
        "message.read_inbox",
        perm::MESSAGE_READ,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "message.read_channel",
        perm::MESSAGE_READ,
        RiskLevel::Low,
        Effect::Read,
    ),
    (
        "message.mark_handled",
        perm::MESSAGE_READ,
        RiskLevel::Low,
        Effect::Write,
    ),
    (
        "message.escalate",
        perm::MESSAGE_SEND,
        RiskLevel::Low,
        Effect::External,
    ),
];

#[tokio::test]
async fn every_descriptor_registers_with_the_documented_contract() {
    let fx = full().await;
    let ids: HashSet<&str> = fx.registered.iter().map(String::as_str).collect();
    assert_eq!(fx.registered.len(), EXPECTED.len());
    assert_eq!(ids.len(), EXPECTED.len(), "ids are unique");
    let known: HashSet<&str> = perm::ALL.into_iter().collect();
    for (id, permission, risk, effect) in EXPECTED {
        let tool = fx
            .registry
            .get(id)
            .unwrap_or_else(|| panic!("{id} registered"));
        let d = tool.descriptor();
        assert_eq!(d.permission, permission, "{id}");
        assert_eq!(d.risk, risk, "{id}");
        assert_eq!(d.effect, effect, "{id}");
        assert!(known.contains(d.permission.as_str()), "{id}");
        assert!(!d.description.is_empty() && !d.output_description.is_empty());
        assert!(!d.timeout.is_zero());
        // Every schema is a closed object, so unknown arguments (a company id,
        // a path, an employee id where none is expected) are refused.
        assert_eq!(d.input_schema["type"], "object", "{id}");
        assert_eq!(d.input_schema["additionalProperties"], false, "{id}");
        assert!(
            fx.registry.get(&d.model_name()).is_some(),
            "{id} by model name"
        );
    }
    // Nothing merges, deletes branches or force-pushes.
    assert!(
        ids.iter()
            .all(|id| !id.contains("merge") && !id.contains("delete"))
    );
}

#[tokio::test]
async fn tools_are_offered_only_for_held_permissions() {
    let fx = full().await;
    assert!(fx.registry.specs_for(&PermissionSet::default()).is_empty());
    let all: PermissionSet = perm::ALL.into_iter().collect();
    assert_eq!(fx.registry.specs_for(&all).len(), EXPECTED.len());
    let read_only: PermissionSet = [perm::GIT_READ].into_iter().collect();
    let names: Vec<String> = fx
        .registry
        .specs_for(&read_only)
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

#[tokio::test]
async fn registering_twice_fails() {
    let db = Db::open_in_memory().await.unwrap();
    let mut registry = ToolRegistry::new(db.pool().clone());
    let tasks = TaskService::new(db.clone(), EventBus::new(16));
    let mut services = ToolkitServices::new(db.clone());
    services.tasks = Some(tasks.clone());
    register_toolkit(&mut registry, services).unwrap();
    let mut again = ToolkitServices::new(db.clone());
    again.tasks = Some(tasks);
    assert!(register_toolkit(&mut registry, again).is_err());
}

#[tokio::test]
async fn families_follow_the_services_given() {
    let db = Db::open_in_memory().await.unwrap();
    let mut registry = ToolRegistry::new(db.pool().clone());
    assert!(
        register_toolkit(&mut registry, ToolkitServices::new(db.clone()))
            .unwrap()
            .is_empty()
    );

    let mut registry = ToolRegistry::new(db.pool().clone());
    let mut services = ToolkitServices::new(db.clone());
    services.tasks = Some(TaskService::new(db.clone(), EventBus::new(16)));
    let ids = register_toolkit(&mut registry, services).unwrap();
    assert_eq!(ids.len(), 7);
    assert!(ids.iter().all(|i| i.starts_with("task.")));
    assert!(
        !ids.iter().any(|i| i == "task.comment"),
        "task.comment needs comms"
    );
}
