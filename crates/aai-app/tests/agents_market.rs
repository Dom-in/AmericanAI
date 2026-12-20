//! The Marketplace's Agents tab through the application: official agents,
//! an agent package going through the skills review gate, and hiring
//! options that only a signed-in owner changes.

use aai_app::AppCore;
use aai_app::extensions::skill_market::MarketAdd;
use aai_app::jobs::market::AgentMarketplace;
use aai_app::jobs::{HireModelRef, HireOutcome, HiringOrigin, ProfileHire};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_gateway::{NewAccount, ProviderKind};
use aai_jobs::{ProfileOrigin, WithheldReason};
use aai_org::NewCompany;
use aai_security::{
    Actor, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret, SessionAuthority,
};
use aai_skills::{FindingKind, MarketState, Permissions, Severity, SourceKind};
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
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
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
        Some("package:acme.agents@1.0.0:agents/reviewer.json")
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
    }
}

#[tokio::test]
async fn every_command_is_limited_to_the_persons_companies() {
    let w = world().await;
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
    let password = Secret::new("Mona-long-Passw0rd");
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
    assert!(
        err.to_string().contains("not installed and enabled"),
        "{err}"
    );
    assert!(
        w.core
            .job_hire_preview(&opt.profile.id, w.company, None)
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
    assert!(w.core.job_hire_confirm(&w.owner, &hire).await.is_err());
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
    }

    // Beta still has the 1.0.0 profile, whose git tool is no longer granted.
    let err = w
        .core
        .job_hire_preview(&first.id, other, None)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("no longer allowed to use git"),
        "{err}"
    );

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
