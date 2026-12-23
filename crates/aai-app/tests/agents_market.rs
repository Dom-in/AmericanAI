//! The Marketplace's Agents tab through the application: official agents,
//! an agent package going through the skills review gate, and hiring
//! options that only a signed-in owner changes.

use aai_app::AppCore;
use aai_app::extensions::skill_market::MarketAdd;
use aai_app::jobs::market::AgentMarketplace;
use aai_app::jobs::{HireModelRef, HireOutcome, HiringOrigin, ProfileHire};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{NewAccount, ProviderKind};
use aai_jobs::{ProfileOrigin, WithheldReason};
use aai_org::{EmploymentStatus, NewCompany};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use aai_skills::{FindingKind, MarketState, Permissions, Severity, SourceKind};
use aai_tasks::{NewTask, TaskStatus};
use std::collections::BTreeSet;
use std::path::Path;

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    world_with(None).await
}

/// `password` turns the app lock on, which more users than the owner need.
async fn world_with(password: Option<&str>) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", password.map(NewCredential::password))
        .await
        .unwrap();
    let session = match password {
        Some(p) => {
            authority
                .login(boot.owner.id, &Secret::new(p.to_string()))
                .await
        }
        None => authority.start_unlocked_session().await,
    };
    let owner = session.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;
    World {
        core,
        authority,
        owner,
        company,
        dir,
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

const AGENT: &str = r#"{
  "format": 1,
  "kind": "americanai.agent",
  "title": "Code Reviewer",
  "summary": "Reviews pull requests against the house checklist.",
  "duties": ["Review each change", "Report problems with file and line"],
  "skills": [{ "name": "Code review", "level": 4 }],
  "tools": ["fs.read", "git", "docs.write", "web.fetch"],
  "approval_policy": "allow_within_limits",
  "min_tier": "standard",
  "instructions": "Read the whole change before commenting.",
  "deliverable": "A Markdown review.",
  "keywords": ["review*"],
  "category": "quality",
  "recommended_skills": ["house-checklist", "code-review-checklist"],
  "never": "Never merges a change."
}"#;

/// A package with one skill and two agent files, one of which picks a model.
fn package(root: &Path) -> std::path::PathBuf {
    let pkg = root.join("source").join("acme-agents");
    write(
        &pkg,
        "aai-package.toml",
        r#"format = 1
id = "acme.agents"
name = "Acme agents"
version = "1.0.0"
publisher = "Acme Ltd"
license = "MIT"
description = "Review agents."

[contents]
skills = ["skills/house-checklist"]
role_templates = ["agents/reviewer.json", "agents/greedy.json"]

[permissions]
tools = ["fs.read", "git", "web.fetch"]
network_hosts = ["api.example.com"]
"#,
    );
    write(
        &pkg,
        "skills/house-checklist/SKILL.md",
        "---\nname: house-checklist\ndescription: The house review checklist. Use when reviewing a change.\n---\n\nCheck tests first.\n",
    );
    write(&pkg, "agents/reviewer.json", AGENT);
    write(
        &pkg,
        "agents/greedy.json",
        &AGENT.replace("\"Code Reviewer\"", "\"Greedy\"").replace(
            "\"format\": 1,",
            "\"format\": 1, \"model\": \"some-paid-model\",",
        ),
    );
    pkg
}

async fn market(w: &World) -> AgentMarketplace {
    w.core.agent_marketplace(&w.owner).await.unwrap()
}

#[tokio::test]
async fn official_agents_are_the_builtin_profiles() {
    let w = world().await;
    let m = market(&w).await;
    assert_eq!(m.builtins.len(), aai_jobs::builtin_profiles().len());
    assert!(m.builtins.len() >= 18);
    assert!(m.packages.is_empty());
    let release = m
        .builtins
        .iter()
        .find(|b| b.key == "builtin:release_manager")
        .unwrap();
    assert!(release.meta.featured);
    assert_eq!(release.profile.origin, ProfileOrigin::BuiltIn);
    // Every recommended skill is a real built-in skill.
    let builtin_skills: BTreeSet<String> = w
        .core
        .skill_marketplace()
        .await
        .unwrap()
        .essentials
        .skills
        .into_iter()
        .collect();
    for b in &m.builtins {
        for s in &b.meta.recommended_skills {
            assert!(builtin_skills.contains(s), "{}: {s} is not built in", b.key);
        }
    }
}

#[tokio::test]
async fn only_a_signed_in_owner_changes_hiring_options() {
    let w = world().await;
    assert!(matches!(
        w.core
            .agent_add_to_company(&Actor::System, "builtin:qa_tester", w.company)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let opt = w
        .core
        .agent_add_to_company(&w.owner, "builtin:qa_tester", w.company)
        .await
        .unwrap();
    assert_eq!(opt.origin, HiringOrigin::BuiltIn);
    assert!(opt.recommended_skills.contains(&"test-plan".to_string()));
    // Adding again is harmless.
    w.core
        .agent_add_to_company(&w.owner, "builtin:qa_tester", w.company)
        .await
        .unwrap();
    assert_eq!(
        w.core
            .company_hiring_options(&w.owner, w.company)
            .await
            .unwrap()
            .len(),
        1
    );
    let m = market(&w).await;
    let qa = m
        .builtins
        .iter()
        .find(|b| b.key == "builtin:qa_tester")
        .unwrap();
    assert_eq!(qa.added_to, vec![w.company]);
    assert!(
        w.core
            .agent_add_to_company(&w.owner, "builtin:nope", w.company)
            .await
            .is_err()
    );

    assert!(matches!(
        w.core
            .agent_remove_from_company(&Actor::System, w.company, "builtin:qa_tester")
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    w.core
        .agent_remove_from_company(&w.owner, w.company, "builtin:qa_tester")
        .await
        .unwrap();
    assert!(
        w.core
            .company_hiring_options(&w.owner, w.company)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_agent_package_goes_through_review_and_gets_only_what_was_granted() {
    let w = world().await;
    let pkg = package(w.dir.path());
    let source = w
        .core
        .skill_source_add(
            &w.owner,
            "Local",
            SourceKind::LocalFolder,
            &pkg.parent().unwrap().to_string_lossy(),
        )
        .await
        .unwrap();
    w.core
        .skill_source_refresh(&w.owner, source.id)
        .await
        .unwrap();

    // Listed, with its agent files, but nothing of it is usable yet.
    let m = market(&w).await;
    assert_eq!(m.packages.len(), 1);
    let listed = &m.packages[0];
    assert_eq!(listed.market.state, MarketState::Available);
    assert!(!listed.market.official);
    assert_eq!(listed.market.agents.len(), 2);
    assert!(listed.profiles.is_empty());
    let key = "package:acme.agents:agents/reviewer.json";
    assert!(
        w.core
            .agent_add_to_company(&w.owner, key, w.company)
            .await
            .is_err(),
        "a package agent cannot be added before its package is approved"
    );

    // Adding fetches it into the same review as any skill package.
    let MarketAdd::InReview { review } = w
        .core
        .skill_market_add(&w.owner, &listed.market.key)
        .await
        .unwrap()
    else {
        panic!("a source package must go to review");
    };
    let findings = &review.version.scan.findings;
    // The file that picks a model is flagged for the reviewer.
    assert!(findings.iter().any(|f| f.severity == Severity::High
        && f.file.as_deref() == Some("agents/greedy.json")
        && f.message.contains("model class")));
    // docs.write is asked for by the agent but not requested by the manifest.
    assert!(
        findings
            .iter()
            .any(|f| f.kind == FindingKind::PermissionMismatch
                && f.file.as_deref() == Some("agents/reviewer.json")
                && f.message.contains("docs.write"))
    );
    assert_eq!(
        review.version.requested.network_hosts,
        BTreeSet::from(["api.example.com".to_string()])
    );

    // The owner grants fs.read and web.fetch, not git.
    let granted = Permissions {
        tools: BTreeSet::from(["fs.read".to_string(), "web.fetch".to_string()]),
        network_hosts: BTreeSet::from(["api.example.com".to_string()]),
        ..Permissions::none()
    };
    w.core
        .skill_approve(
            &w.owner,
            "acme.agents",
            "1.0.0",
            &review.version.content_hash,
            granted,
            true,
        )
        .await
        .unwrap();

    let m = market(&w).await;
    let p = &m.packages[0];
    assert_eq!(p.market.state, MarketState::Added);
    assert_eq!(p.profiles.len(), 2);
    let reviewer = p.profiles.iter().find(|a| a.key == key).unwrap();
    let spec = reviewer.spec.as_ref().unwrap();
    assert_eq!(spec.tools, vec!["fs.read".to_string()]);
    let reason = |t: &str| {
        reviewer
            .tools_withheld
            .iter()
            .find(|x| x.tool == t)
            .map(|x| x.reason)
    };
    assert_eq!(reason("git"), Some(WithheldReason::NotGranted));
    assert_eq!(reason("docs.write"), Some(WithheldReason::NotGranted));
    assert_eq!(reason("web.fetch"), Some(WithheldReason::Network));
    assert!(!reviewer.meta.featured);
    let greedy = p
        .profiles
        .iter()
        .find(|a| a.path == "agents/greedy.json")
        .unwrap();
    assert!(greedy.spec.is_none());
    assert!(greedy.problem.as_deref().unwrap().contains("model class"));
    assert!(
        w.core
            .agent_add_to_company(
                &w.owner,
                "package:acme.agents:agents/greedy.json",
                w.company
            )
            .await
            .is_err()
    );

    // Added to the company: a custom profile that remembers where it came from.
    let opt = w
        .core
        .agent_add_to_company(&w.owner, key, w.company)
        .await
        .unwrap();
    assert_eq!(opt.profile.origin, ProfileOrigin::Custom);
    // "Code Reviewer" is a built-in title, so the package's name is added.
    assert_eq!(opt.profile.spec.title, "Code Reviewer (Acme agents)");
    assert_eq!(
        opt.profile.cloned_from.as_deref(),
        Some(
            format!(
                "package:acme.agents@1.0.0#{}:agents/reviewer.json",
                review.version.content_hash
            )
            .as_str()
        )
    );
    assert_eq!(opt.profile.spec.tools, vec!["fs.read".to_string()]);
    assert_eq!(
        opt.profile.spec.approval_policy,
        aai_core::ApprovalPolicy::AskForHighRisk
    );
    assert!(
        opt.profile
            .spec
            .instructions
            .contains("third-party package acme.agents 1.0.0")
    );
    assert!(matches!(opt.origin, HiringOrigin::Package { .. }));

    // A second company reuses the same library profile.
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Beta"))
        .await
        .unwrap()
        .id;
    let again = w
        .core
        .agent_add_to_company(&w.owner, key, other)
        .await
        .unwrap();
    assert_eq!(again.profile.id, opt.profile.id);
    let m = market(&w).await;
    let reviewer = m.packages[0]
        .profiles
        .iter()
        .find(|a| a.key == key)
        .unwrap();
    assert_eq!(reviewer.added_to.len(), 2);
    assert_eq!(
        reviewer.profile_id.as_deref(),
        Some(opt.profile.id.as_str())
    );
}

async fn mock_model(w: &World) -> HireModelRef {
    let a = w
        .core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Offline demo".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    w.core.gateway.discover_models(a.id).await.unwrap();
    let key = aai_staffing::ModelKey::new("mock", "mock-smart");
    w.core
        .staffing
        .set_tier(&w.owner, &key, aai_staffing::Tier::Frontier, "test")
        .await
        .unwrap();
    HireModelRef {
        provider: "mock".into(),
        model_id: "mock-smart".into(),
        account_id: a.id,
    }
}

#[tokio::test]
async fn the_model_class_maps_to_connected_models_and_a_hire_gets_the_skills() {
    let w = world().await;
    let key = "builtin:code_reviewer";
    // Nothing connected: nothing fits, and nothing is invented.
    assert!(
        w.core
            .agent_model_fit(&w.owner, key, w.company)
            .await
            .unwrap()
            .is_empty()
    );
    let model = mock_model(&w).await;
    let fit = w
        .core
        .agent_model_fit(&w.owner, key, w.company)
        .await
        .unwrap();
    let smart = fit.iter().find(|m| m.model_id == "mock-smart").unwrap();
    assert!(smart.eligible, "{:?}", smart.reason);
    // An unrated model never meets the class.
    assert!(fit.iter().any(|m| !m.eligible));

    w.core
        .agent_add_to_company(&w.owner, key, w.company)
        .await
        .unwrap();
    let outcome = w
        .core
        .job_hire_confirm(
            &w.owner,
            &ProfileHire {
                profile_id: key.into(),
                profile_version: 1,
                company_id: w.company,
                department_id: None,
                manager_id: None,
                name: Some("Rhea".into()),
                model,
                stated_purpose: None,
                accept_unrated: false,
                accept_warnings: false,
            },
        )
        .await
        .unwrap();
    let HireOutcome::Hired {
        skills_assigned,
        skills_skipped,
        ..
    } = outcome
    else {
        panic!("not hired: {outcome:?}");
    };
    assert!(
        skills_assigned
            .iter()
            .any(|s| s.ends_with("/code-review-checklist")),
        "{skills_assigned:?} {skills_skipped:?}"
    );
    assert!(skills_skipped.is_empty(), "{skills_skipped:?}");
}

const REVIEWER: &str = "package:acme.agents:agents/reviewer.json";

/// Stage the package folder and approve it with `tools`.
async fn approve(w: &World, pkg: &Path, version: &str, tools: &[&str]) {
    let review = w
        .core
        .skill_stage(&w.owner, &pkg.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(review.version.version, version);
    w.core
        .skill_approve(
            &w.owner,
            "acme.agents",
            version,
            &review.version.content_hash,
            Permissions {
                tools: tools.iter().map(|t| (*t).to_string()).collect(),
                ..Permissions::none()
            },
            true,
        )
        .await
        .unwrap();
}

fn set_version(pkg: &Path, from: &str, to: &str) {
    let manifest = pkg.join("aai-package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace(
            &format!("version = \"{from}\""),
            &format!("version = \"{to}\""),
        ),
    )
    .unwrap();
}

fn hire_of(w: &World, profile_id: &str, model: HireModelRef) -> ProfileHire {
    ProfileHire {
        profile_id: profile_id.into(),
        profile_version: 1,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: Some("Rhea".into()),
        model,
        stated_purpose: None,
        accept_unrated: false,
        accept_warnings: false,
    }
}

#[tokio::test]
async fn every_command_is_limited_to_the_persons_companies() {
    let w = world_with(Some("Olga-long-Passw0rd")).await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Beta"))
        .await
        .unwrap()
        .id;
    let key = "builtin:qa_tester";
    for c in [w.company, other] {
        w.core.agent_add_to_company(&w.owner, key, c).await.unwrap();
    }
    let password = Secret::new("Mona-long-Passw0rd".to_string());
    let user = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Mona".into(),
                role: UserRole::Manager,
                scope: CompanyScope::only([w.company]),
                credential: NewCredential::password("Mona-long-Passw0rd"),
            },
        )
        .await
        .unwrap();
    let mona = w
        .authority
        .login(user.id, &password)
        .await
        .unwrap()
        .0
        .actor();

    // Mona sees her company's options, and nothing about the other company.
    let m = w.core.agent_marketplace(&mona).await.unwrap();
    let qa = m.builtins.iter().find(|b| b.key == key).unwrap();
    assert_eq!(qa.added_to, vec![w.company]);
    assert_eq!(
        w.core
            .company_hiring_options(&mona, w.company)
            .await
            .unwrap()
            .len(),
        1
    );
    let denied =
        |r: Result<(), CoreError>| assert!(matches!(r, Err(CoreError::PermissionDenied(_))));
    denied(
        w.core
            .company_hiring_options(&mona, other)
            .await
            .map(|_| ()),
    );
    denied(w.core.agent_model_fit(&mona, key, other).await.map(|_| ()));
    // A manager changes no hiring options, in either company.
    for c in [w.company, other] {
        denied(
            w.core
                .agent_add_to_company(&mona, "builtin:researcher", c)
                .await
                .map(|_| ()),
        );
        denied(w.core.agent_remove_from_company(&mona, c, key).await);
    }
    // Without a person there is nothing to see.
    denied(w.core.agent_marketplace(&Actor::System).await.map(|_| ()));
    denied(
        w.core
            .company_hiring_options(&Actor::System, w.company)
            .await
            .map(|_| ()),
    );
    denied(
        w.core
            .agent_model_fit(&Actor::System, key, w.company)
            .await
            .map(|_| ()),
    );
}

#[tokio::test]
async fn a_disabled_or_removed_package_cannot_be_hired_from() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let opt = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    let model = mock_model(&w).await;
    let hire = hire_of(&w, &opt.profile.id, model);
    w.core
        .job_hire_preview(&opt.profile.id, w.company, None)
        .await
        .unwrap();

    w.core
        .skill_package_set_enabled(&w.owner, "acme.agents", false)
        .await
        .unwrap();
    let err = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap_err();
    assert!(err.to_string().contains("is disabled"), "{err}");
    assert!(
        w.core
            .job_hire_preview(&opt.profile.id, w.company, None)
            .await
            .is_err()
    );

    // The option is still listed, and says why it cannot be used.
    let options = w
        .core
        .company_hiring_options(&w.owner, w.company)
        .await
        .unwrap();
    assert!(
        options[0]
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("is disabled")),
        "{:?}",
        options[0].problem
    );
    // A copy of the profile carries the same text, so it is refused too.
    let copy = w
        .core
        .jobs
        .clone_profile(&w.owner, &opt.profile.id, Some("My reviewer"))
        .await
        .unwrap();
    assert!(
        w.core
            .job_hire_confirm(&w.owner, &hire_of(&w, &copy.id, hire.model.clone()))
            .await
            .is_err()
    );

    // Back on: the hire goes through, with the granted tool only and the
    // package's own skill.
    w.core
        .skill_package_set_enabled(&w.owner, "acme.agents", true)
        .await
        .unwrap();
    let HireOutcome::Hired {
        employee_id,
        skills_assigned,
        skills_skipped,
        ..
    } = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap()
    else {
        panic!("not hired");
    };
    let employee = w.core.org.get_employee(employee_id).await.unwrap();
    assert!(
        employee
            .profile
            .tool_permissions
            .iter()
            .all(|t| !["git", "docs.write", "web.fetch"].contains(&t.as_str())),
        "{:?}",
        employee.profile.tool_permissions
    );
    assert!(
        skills_assigned.contains(&"acme.agents/house-checklist".to_string()),
        "{skills_assigned:?} {skills_skipped:?}"
    );

    w.core
        .skill_uninstall(&w.owner, "acme.agents")
        .await
        .unwrap();
    let err = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap_err();
    assert!(err.to_string().contains("no longer installed"), "{err}");
}

#[tokio::test]
async fn a_tampered_package_cannot_be_hired_from() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let opt = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    let hire = hire_of(&w, &opt.profile.id, mock_model(&w).await);
    // Change the installed copy on disk, not the source folder.
    let installed = find_file(w.dir.path(), "reviewer.json", &pkg);
    std::fs::write(&installed, AGENT.replace("whole change", "first line")).unwrap();
    let err = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap_err();
    assert!(err.to_string().contains("quarantined"), "{err}");
}

/// The file called `name` under `root`, outside `not_in`.
fn find_file(root: &Path, name: &str, not_in: &Path) -> std::path::PathBuf {
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.starts_with(not_in) {
                continue;
            }
            if p.is_dir() {
                dirs.push(p);
            } else if p.file_name().is_some_and(|f| f == name) {
                return p;
            }
        }
    }
    panic!("{name} not found under {}", root.display());
}

/// Uninstalled, then the same version approved again with fewer tools, then
/// with other content.
#[tokio::test]
async fn a_reapproved_version_never_brings_back_old_tools_or_text() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read", "git"]).await;
    let old = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    assert_eq!(old.profile.spec.tools, vec!["fs.read", "git"]);
    let model = mock_model(&w).await;

    // Same content, smaller grant.
    w.core
        .skill_uninstall(&w.owner, "acme.agents")
        .await
        .unwrap();
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let narrowed = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    assert_eq!(narrowed.profile.spec.tools, vec!["fs.read"]);
    assert!(narrowed.tools_withheld.iter().any(|t| t.tool == "git"));
    let err = w
        .core
        .job_hire_confirm(&w.owner, &hire_of(&w, &old.profile.id, model.clone()))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("no longer allowed to use git"),
        "{err}"
    );

    // Other content under the same version number, same grant.
    w.core
        .skill_uninstall(&w.owner, "acme.agents")
        .await
        .unwrap();
    write(
        &pkg,
        "agents/reviewer.json",
        &AGENT.replace("the whole change", "every test"),
    );
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let changed = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    assert_ne!(changed.profile.id, narrowed.profile.id);
    assert!(
        changed
            .profile
            .spec
            .instructions
            .contains("Read every test")
    );
    let err = w
        .core
        .job_hire_confirm(&w.owner, &hire_of(&w, &narrowed.profile.id, model))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("changed since"), "{err}");

    // A profile the owner edited is not handed back as the package's agent.
    let mut spec = changed.profile.spec.clone();
    spec.tools.push("fs.write".into());
    w.core
        .jobs
        .update(&w.owner, &changed.profile.id, 1, spec)
        .await
        .unwrap();
    let again = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    assert_eq!(again.profile.spec.tools, vec!["fs.read"]);
}

/// The owner's "deny packages" policy also holds for the skills a hire
/// switches on.
#[tokio::test]
async fn a_hire_switches_no_skill_on_against_the_package_policy() {
    let w = world().await;
    let key = "builtin:code_reviewer";
    w.core
        .agent_add_to_company(&w.owner, key, w.company)
        .await
        .unwrap();
    let model = mock_model(&w).await;
    let mut policy = w.core.security.policy().await.unwrap();
    policy.package_install = aai_security::PackageInstallPolicy::Deny;
    w.core
        .security
        .set_policy(&w.owner, policy, "test")
        .await
        .unwrap();
    let HireOutcome::Hired {
        employee_id,
        skills_assigned,
        skills_skipped,
        ..
    } = w
        .core
        .job_hire_confirm(&w.owner, &hire_of(&w, key, model))
        .await
        .unwrap()
    else {
        panic!("not hired");
    };
    assert!(skills_assigned.is_empty(), "{skills_assigned:?}");
    assert!(!skills_skipped.is_empty());
    let all = w.core.skills.assignments(None).await.unwrap();
    assert!(
        !format!("{all:?}").contains(&employee_id.to_string()),
        "{all:?}"
    );
}

/// A hire from a package agent works under the package's hosts even when
/// none of the package's skills is in the run.
#[tokio::test]
async fn a_package_hires_runs_are_confined_to_the_packages_hosts() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let opt = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    let model = mock_model(&w).await;
    let HireOutcome::Hired { employee_id, .. } = w
        .core
        .job_hire_confirm(&w.owner, &hire_of(&w, &opt.profile.id, model))
        .await
        .unwrap()
    else {
        panic!("not hired");
    };
    let hosts = hosts_of_a_run(&w, w.company, employee_id).await;
    // No host was granted to the package: an empty list, not "no limit".
    assert_eq!(hosts["acme.agents"], serde_json::json!([]));
}

/// Give the employee a task, let it run, and return the recorded network
/// limit of that run: package -> hosts.
async fn hosts_of_a_run(w: &World, company: CompanyId, employee: EmployeeId) -> serde_json::Value {
    let limits = || async {
        let query = AuditQuery {
            action: Some("network_scope.recorded".into()),
            ..Default::default()
        };
        let found = w.core.security.audit().query(&query).await.unwrap();
        found
            .entries
            .into_iter()
            .map(|e| e.details["packages"].clone())
            .collect::<Vec<_>>()
    };
    let before = limits().await.len();
    let mut new = NewTask::new(company, "Review the change");
    new.status = Some(TaskStatus::Ready);
    let tasks = w.core.owner_tasks();
    let task = tasks.create_task(new).await.unwrap().id;
    tasks.assign(task, employee).await.unwrap();
    w.core.start_task_work(task).await.unwrap();
    assert!(
        w.core
            .wait_for_idle(std::time::Duration::from_secs(20))
            .await
    );
    let mut all = limits().await;
    assert!(all.len() > before, "the run had no network limit");
    // The trail lists the newest first.
    all.swap_remove(0)
}

/// The same limit holds for a copy of the employee in an imported company,
/// and an employee whose package the file does not name gets no website.
#[tokio::test]
async fn an_imported_employee_keeps_the_packages_limit() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read"]).await;
    let opt = w
        .core
        .agent_add_to_company(&w.owner, REVIEWER, w.company)
        .await
        .unwrap();
    let model = mock_model(&w).await;
    let hired = w
        .core
        .job_hire_confirm(&w.owner, &hire_of(&w, &opt.profile.id, model))
        .await
        .unwrap();
    assert!(matches!(hired, HireOutcome::Hired { .. }));
    let out = w.core.bundle.export_company(w.company).await.unwrap();
    let full = aai_bundle::to_json(&out.bundle).unwrap();
    let mut stripped: serde_json::Value = serde_json::from_str(&full).unwrap();
    stripped["integrity"] = serde_json::Value::Null;
    for e in stripped["payload"]["employees"].as_array_mut().unwrap() {
        assert!(e.as_object_mut().unwrap().remove("origin").is_some());
    }
    let owner = w.owner.human().unwrap();
    for (file, package) in [
        (full, "acme.agents"),
        (
            stripped.to_string(),
            "unknown (the employee was imported without it)",
        ),
    ] {
        let plan = w.core.bundle.preview_text(&file).await.unwrap();
        let company = w.core.bundle.apply(&plan, owner).await.unwrap().company_id;
        let copy = &w.core.org.list_employees(company, false).await.unwrap()[0];
        w.core
            .org
            .change_status(copy.id, EmploymentStatus::Available)
            .await
            .unwrap();
        let hosts = hosts_of_a_run(&w, company, copy.id).await;
        assert_eq!(hosts[package], serde_json::json!([]), "{hosts}");
    }
}

#[test]
fn the_backup_import_writes_the_same_mark_for_an_unknown_package() {
    assert_eq!(
        aai_backup::export::UNKNOWN_PACKAGE,
        aai_jobs::UNKNOWN_PACKAGE
    );
}

#[tokio::test]
async fn a_new_version_replaces_the_option_and_a_narrower_grant_blocks_the_old_profile() {
    let w = world().await;
    let pkg = package(w.dir.path());
    approve(&w, &pkg, "1.0.0", &["fs.read", "git"]).await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Beta"))
        .await
        .unwrap()
        .id;
    let mut first = None;
    for c in [w.company, other] {
        first = Some(
            w.core
                .agent_add_to_company(&w.owner, REVIEWER, c)
                .await
                .unwrap()
                .profile,
        );
    }
    let first = first.unwrap();
    assert_eq!(first.spec.tools, vec!["fs.read", "git"]);

    // Two updates, each with the same title and a narrower grant than 1.0.0.
    let mut titles = BTreeSet::from([first.spec.title.clone()]);
    for (from, to) in [("1.0.0", "1.1.0"), ("1.1.0", "1.2.0")] {
        set_version(&pkg, from, to);
        approve(&w, &pkg, to, &["fs.read"]).await;
        let opt = w
            .core
            .agent_add_to_company(&w.owner, REVIEWER, w.company)
            .await
            .unwrap();
        assert_eq!(opt.profile.spec.tools, vec!["fs.read"]);
        assert!(titles.insert(opt.profile.spec.title.clone()));
        // One option for the file, the new version.
        let options = w
            .core
            .company_hiring_options(&w.owner, w.company)
            .await
            .unwrap();
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].profile.id, opt.profile.id);

        // Beta still has the 1.0.0 profile, whose git tool is no longer
        // granted. Older approved versions are kept for going back, so the
        // reason stays the same after the second update.
        let err = w
            .core
            .job_hire_preview(&first.id, other, None)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("no longer allowed to use git"), "{to}: {err}");
    }

    // Both companies count as having the agent, and the agent's key removes
    // whichever version a company has.
    w.core
        .agent_remove_from_company(&w.owner, other, REVIEWER)
        .await
        .unwrap();
    assert!(
        w.core
            .company_hiring_options(&w.owner, other)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        w.core
            .company_hiring_options(&w.owner, w.company)
            .await
            .unwrap()
            .len(),
        1
    );
}
