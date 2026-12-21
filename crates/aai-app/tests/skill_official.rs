//! Official marketplace skills through the application: add to a company or
//! one employee, remove, and what happens to somebody who used a skill while
//! it was still built in.

use aai_app::AppCore;
use aai_app::extensions::skill_moved::MovedSkill;
use aai_app::extensions::skill_official::SkillTarget;
use aai_comms::NotificationFilter;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority};
use aai_skills::{
    BUILTIN_PACKAGE_ID, Fetched, Fetcher, FileEntry, Locator, Permissions, SkillError, SkillRef,
    SkillResult,
};
use aai_workforce::SkillPreparer;
use async_trait::async_trait;
use std::path::{Path, PathBuf};

const SKILL: &str = "americasm-expert";
const PACKAGE: &str = "americanai.market.americasm-expert";
const OLD_GRANT: &str = "skill.americanai.starter-skills/americasm-expert";
const NEW_GRANT: &str = "skill.americanai.market.americasm-expert/americasm-expert";

/// Serves `marketplace/skills/` of this checkout as the download.
struct Checkout;

#[async_trait]
impl Fetcher for Checkout {
    async fn fetch(&self, _: &Locator, _: &Path) -> SkillResult<Fetched> {
        Err(SkillError::Unsupported("files only".into()))
    }

    async fn fetch_document(&self, url: &str, _: u64) -> SkillResult<Vec<u8>> {
        let (_, path) = url.split_once("/marketplace/skills/").unwrap();
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../marketplace/skills")
                .join(path),
        )
        .map_err(|e| SkillError::Fetch(e.to_string()))
    }
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    ada: EmployeeId,
    bob: EmployeeId,
    _dir: tempfile::TempDir,
}

async fn hire(core: &AppCore, company: CompanyId, name: &str) -> EmployeeId {
    core.org
        .hire_employee(NewEmployee::new(
            company,
            name,
            "Engineer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let password = "Owner-long-Passw0rd";
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password)))
        .await
        .unwrap();
    let (session, _) = authority
        .login(boot.owner.id, &Secret::new(password.into()))
        .await
        .unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;
    let ada = hire(&core, company, "Ada").await;
    let bob = hire(&core, company, "Bob").await;
    World {
        owner: session.actor(),
        authority,
        core,
        company,
        ada,
        bob,
        _dir: dir,
    }
}

impl World {
    async fn download(&self) {
        let review = self
            .core
            .skill_official_stage(&self.owner, SKILL, &Checkout)
            .await
            .unwrap();
        assert_eq!(review.package.id, PACKAGE);
        assert_eq!(review.serious_findings, 0);
        self.core
            .skill_approve(
                &self.owner,
                PACKAGE,
                &review.version.version,
                &review.version.content_hash,
                Permissions::none(),
                false,
            )
            .await
            .unwrap();
    }

    /// Whether the skill's text is put into this employee's work.
    async fn gets_it(&self, employee: EmployeeId) -> bool {
        let context = SkillPreparer::new(
            self.core.skills.clone(),
            self.core.org.clone(),
            self.core.engine.store().clone(),
        )
        .context_for(employee)
        .await
        .unwrap();
        assert!(
            context.network.is_empty(),
            "an official skill does not change which hosts a run may reach"
        );
        let found = context.included.iter().find(|i| i.skill.name == SKILL);
        assert!(found.is_none_or(|i| !i.truncated), "the text is cut off");
        found.is_some()
    }

    async fn notes(&self) -> Vec<String> {
        self.core
            .notifications
            .list(&NotificationFilter::default())
            .await
            .unwrap()
            .into_iter()
            .map(|n| n.title)
            .collect()
    }

    /// Make this installation look like v0.1.1 left it: the skill in the
    /// built-in pack, on by default, and given to Ada.
    async fn as_v011(&self, with_files: bool) {
        let pool = self.core.db.pool();
        let (dir, files, manifest): (String, String, String) = sqlx::query_as(
            "SELECT install_dir, files, manifest FROM skill_package_versions WHERE package_id = ?",
        )
        .bind(BUILTIN_PACKAGE_ID)
        .fetch_one(pool)
        .await
        .unwrap();
        if with_files {
            let body = "---\nname: americasm-expert\ndescription: AmericasM docs. Use when a task mentions AmericasM.\nmetadata:\n  author: AmericanAI\n  version: \"1.0.0\"\n---\n\nRead the live documentation.\n";
            let target: PathBuf = self.core.skills.data_dir().join(&dir).join(SKILL);
            std::fs::create_dir_all(&target).unwrap();
            std::fs::write(target.join("SKILL.md"), body).unwrap();
            let mut files: Vec<FileEntry> = serde_json::from_str(&files).unwrap();
            files.push(FileEntry {
                path: format!("{SKILL}/SKILL.md"),
                size: body.len() as u64,
                sha256: aai_skills::inventory::sha256_hex(body.as_bytes()),
            });
            files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
            let hash = aai_skills::inventory::content_hash(&files);
            let mut manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
            manifest["contents"]["skills"]
                .as_array_mut()
                .unwrap()
                .push(SKILL.into());
            sqlx::query("UPDATE skill_package_versions SET files = ?, manifest = ?, content_hash = ?, approved_hash = ? WHERE package_id = ?")
                .bind(serde_json::to_string(&files).unwrap())
                .bind(manifest.to_string())
                .bind(&hash)
                .bind(&hash)
                .bind(BUILTIN_PACKAGE_ID)
                .execute(pool)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, 1, ?)")
            .bind(BUILTIN_PACKAGE_ID)
            .bind(SKILL)
            .bind("global")
            .bind("")
            .bind("2026-12-20T00:00:00Z")
            .execute(pool)
            .await
            .unwrap();
        let mut policy = self
            .core
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy;
        policy.allowed_tools.push(OLD_GRANT.into());
        self.core
            .org
            .update_company(
                self.company,
                aai_org::CompanyPatch {
                    policy: Some(policy),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut profile = self.core.org.get_employee(self.ada).await.unwrap().profile;
        profile.tool_permissions.push(OLD_GRANT.into());
        self.core
            .org
            .update_profile(self.ada, profile)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn nobody_has_it_by_default_and_it_is_added_to_one_employee_or_a_company() {
    let w = world().await;
    assert!(!w.gets_it(w.ada).await);
    // Not downloaded yet: it cannot be added.
    let to_ada = SkillTarget::Employee(w.ada);
    assert!(
        w.core
            .skill_add_to(&w.owner, PACKAGE, SKILL, to_ada)
            .await
            .is_err()
    );
    w.download().await;
    assert!(!w.gets_it(w.ada).await, "downloading gives it to nobody");
    assert!(
        w.core
            .skill_placements(&w.owner, PACKAGE, SKILL)
            .await
            .unwrap()
            .is_empty()
    );

    // Only a person can do it.
    assert!(matches!(
        w.core
            .skill_add_to(&Actor::System, PACKAGE, SKILL, to_ada)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let placed = w
        .core
        .skill_add_to(&w.owner, PACKAGE, SKILL, to_ada)
        .await
        .unwrap();
    assert_eq!(placed.len(), 1);
    assert!(!placed[0].whole_company);
    assert_eq!(placed[0].employees.len(), 1);
    assert_eq!(placed[0].total_employees, 2);
    assert!(w.gets_it(w.ada).await && !w.gets_it(w.bob).await);

    let whole = SkillTarget::Company(w.company);
    let placed = w
        .core
        .skill_add_to(&w.owner, PACKAGE, SKILL, whole)
        .await
        .unwrap();
    assert!(placed[0].whole_company && placed[0].employees.len() == 2);
    assert!(w.gets_it(w.bob).await);

    // Somebody hired later is counted, and gets it when it is added again.
    let cleo = hire(&w.core, w.company, "Cleo").await;
    let placed = w
        .core
        .skill_placements(&w.owner, PACKAGE, SKILL)
        .await
        .unwrap();
    assert_eq!(
        (placed[0].employees.len(), placed[0].total_employees),
        (2, 3)
    );
    w.core
        .skill_add_to(&w.owner, PACKAGE, SKILL, whole)
        .await
        .unwrap();
    assert!(w.gets_it(cleo).await);

    w.core
        .skill_remove_from(&w.owner, PACKAGE, SKILL, to_ada)
        .await
        .unwrap();
    assert!(!w.gets_it(w.ada).await && w.gets_it(w.bob).await);

    // Removing the download leaves no grant behind.
    assert!(
        w.core
            .skill_official_remove(&Actor::System, SKILL)
            .await
            .is_err()
    );
    w.core.skill_official_remove(&w.owner, SKILL).await.unwrap();
    assert!(!w.gets_it(w.bob).await);
    let grants = w
        .core
        .extension_grants(w.company, Some(w.bob))
        .await
        .unwrap();
    assert!(!grants.iter().any(|g| g.tool == NEW_GRANT), "{grants:?}");
}

#[tokio::test]
async fn a_manager_of_one_company_sees_only_that_company() {
    let w = world().await;
    w.download().await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let zoe = hire(&w.core, other, "Zoe").await;
    let password = "Max-long-Passw0rd";
    let max = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Max".into(),
                // Admins always cover every company.
                role: Role::Manager,
                scope: CompanyScope::only([w.company]),
                credential: NewCredential::password(password),
            },
        )
        .await
        .unwrap();
    let (session, _) = w
        .authority
        .login(max.id, &Secret::new(password.into()))
        .await
        .unwrap();
    let max = session.actor();
    let elsewhere = SkillTarget::Employee(zoe);
    w.core
        .skill_add_to(&w.owner, PACKAGE, SKILL, elsewhere)
        .await
        .unwrap();

    let seen = w.core.skill_placements(&max, PACKAGE, SKILL).await.unwrap();
    assert!(seen.is_empty(), "{seen:?}");
    for target in [elsewhere, SkillTarget::Company(other)] {
        for refused in [
            w.core.skill_add_to(&max, PACKAGE, SKILL, target).await,
            w.core.skill_remove_from(&max, PACKAGE, SKILL, target).await,
        ] {
            assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
        }
    }
    // Removing the download would take it from Zoe too.
    assert!(w.core.skill_official_remove(&max, SKILL).await.is_err());
    assert!(w.gets_it(zoe).await);
    let all = w
        .core
        .skill_placements(&w.owner, PACKAGE, SKILL)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);
    assert!(!all[0].whole_company, "a refused change leaves nothing");

    // The owner adds it to Max's company: Max sees that one only.
    w.core
        .skill_add_to(&w.owner, PACKAGE, SKILL, SkillTarget::Employee(w.ada))
        .await
        .unwrap();
    let seen = w.core.skill_placements(&max, PACKAGE, SKILL).await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].company_id, w.company);
}

#[tokio::test]
async fn somebody_who_used_the_builtin_keeps_it_without_a_download() {
    let w = world().await;
    w.as_v011(true).await;
    let moved = w.core.keep_moved_skills().await.unwrap();
    assert_eq!(
        moved,
        [MovedSkill::Kept {
            skill: SKILL.into(),
            employees: 1
        }]
    );
    assert!(w.gets_it(w.ada).await, "Ada still has it");
    assert!(!w.gets_it(w.bob).await, "and nobody new does");
    let ada = w.core.org.get_employee(w.ada).await.unwrap();
    assert!(ada.profile.tool_permissions.iter().any(|t| t == NEW_GRANT));
    assert!(!ada.profile.tool_permissions.iter().any(|t| t == OLD_GRANT));
    assert!(
        w.notes()
            .await
            .iter()
            .any(|t| t.contains("Marketplace skill"))
    );
    // Done once: the next start finds nothing to do, also after a removal.
    assert!(w.core.keep_moved_skills().await.unwrap().is_empty());
    w.core.skill_official_remove(&w.owner, SKILL).await.unwrap();
    assert!(w.core.keep_moved_skills().await.unwrap().is_empty());
    assert!(!w.gets_it(w.ada).await);
}

#[tokio::test]
async fn without_a_local_copy_the_owner_is_told_and_the_download_restores_it() {
    let w = world().await;
    w.as_v011(false).await;
    let moved = w.core.keep_moved_skills().await.unwrap();
    assert_eq!(
        moved,
        [MovedSkill::NeedsDownload {
            skill: SKILL.into(),
            employees: 1
        }]
    );
    let ada = w.core.org.get_employee(w.ada).await.unwrap();
    assert!(
        ada.profile.tool_permissions.iter().any(|t| t == OLD_GRANT),
        "nothing is taken away"
    );
    assert!(
        w.notes()
            .await
            .iter()
            .any(|t| t.starts_with("Download AmericasM Expert"))
    );
    w.download().await;
    assert!(w.gets_it(w.ada).await && !w.gets_it(w.bob).await);
}

#[tokio::test]
async fn the_default_on_alone_is_not_use() {
    let w = world().await;
    sqlx::query("INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, 1, ?)")
        .bind(BUILTIN_PACKAGE_ID)
        .bind(SKILL)
        .bind("global")
        .bind("")
        .bind("2026-12-20T00:00:00Z")
        .execute(w.core.db.pool())
        .await
        .unwrap();
    assert!(w.core.keep_moved_skills().await.unwrap().is_empty());
    let rows = w
        .core
        .skills
        .assignments(Some(BUILTIN_PACKAGE_ID))
        .await
        .unwrap();
    assert!(
        !rows
            .iter()
            .any(|a| a.skill == SkillRef::new(BUILTIN_PACKAGE_ID, SKILL))
    );
    assert!(!w.notes().await.iter().any(|t| t.contains("AmericasM")));
}

/// Downloads every listed skill from GitHub, as the app does. Needs the
/// network, so it runs by hand before a release:
/// `cargo test -p aai-app --test skill_official -- --ignored`
#[tokio::test]
#[ignore = "downloads from GitHub"]
async fn every_listed_skill_can_be_downloaded() {
    let w = world().await;
    let ids: Vec<String> = w
        .core
        .skills
        .official_index()
        .skills
        .iter()
        .map(|s| s.id.clone())
        .collect();
    assert!(!ids.is_empty());
    for id in ids {
        let review = w
            .core
            .skill_official_download(&w.owner, &id)
            .await
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(review.package.name, review.version.manifest.name);
    }
}
