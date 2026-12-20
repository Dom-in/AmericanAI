//! Going back to an earlier approved version of a skill through the
//! application: the owner is shown what changes, the decision is bound to it,
//! it is a person's, and it is audited.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_security::{Actor, AuditOutcome, AuditQuery};
use aai_skills::Permissions;

const ID: &str = "acme.tools";

async fn world() -> (AppCore, Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

/// Stage and approve one version of the package with `hosts` granted.
async fn install(
    core: &AppCore,
    owner: &Actor,
    dir: &tempfile::TempDir,
    version: &str,
    hosts: &[&str],
) {
    let folder = dir.path().join("incoming").join(version);
    let skill = folder.join("skills").join("review");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        format!("---\nname: review\ndescription: Review things.\n---\n\nVersion {version}.\n"),
    )
    .unwrap();
    std::fs::write(
        folder.join("aai-package.toml"),
        format!(
            "format = 1\nid = \"{ID}\"\nname = \"Acme\"\nversion = \"{version}\"\npublisher = \"Acme Ltd\"\nlicense = \"MIT\"\ndescription = \"A test package.\"\n\n[contents]\nskills = [\"skills/review\"]\n\n[permissions]\nnetwork_hosts = [\"api.example.com\"]\n"
        ),
    )
    .unwrap();
    let review = core
        .skill_stage(owner, &folder.to_string_lossy())
        .await
        .unwrap();
    core.skill_approve(
        owner,
        ID,
        version,
        &review.version.content_hash,
        granted(hosts),
        true,
    )
    .await
    .unwrap();
}

fn granted(hosts: &[&str]) -> Permissions {
    Permissions {
        network_hosts: hosts.iter().map(|h| h.to_string()).collect(),
        ..Permissions::none()
    }
}

#[tokio::test]
async fn the_owner_goes_back_to_an_earlier_version_and_its_permissions() {
    let (core, owner, dir) = world().await;
    install(&core, &owner, &dir, "1.0.0", &["api.example.com"]).await;
    install(&core, &owner, &dir, "2.0.0", &[]).await;

    let versions = core.skill_versions(ID).await.unwrap();
    let names: Vec<&str> = versions.iter().map(|v| v.version.as_str()).collect();
    assert_eq!(names, ["2.0.0", "1.0.0"]);
    assert!(versions[0].installed && !versions[0].restorable);
    let one = &versions[1];
    assert!(one.restorable && !one.installed);
    assert_eq!(one.regained, granted(&["api.example.com"]));
    assert!(one.lost.is_empty());
    assert_eq!(one.skills, ["review"]);

    // Not what was shown, or not a person: refused, and nothing changes.
    let wrong = core
        .skill_version_restore(&owner, ID, "1.0.0", &one.content_hash, granted(&[]))
        .await;
    assert!(matches!(wrong, Err(CoreError::Conflict(_))), "{wrong:?}");
    let system = core
        .skill_version_restore(
            &Actor::System,
            ID,
            "1.0.0",
            &one.content_hash,
            one.granted.clone(),
        )
        .await;
    assert!(
        matches!(system, Err(CoreError::PermissionDenied(_))),
        "{system:?}"
    );
    assert!(
        core.skills
            .granted_permissions(ID)
            .await
            .unwrap()
            .is_empty()
    );

    let pkg = core
        .skill_version_restore(&owner, ID, "1.0.0", &one.content_hash, one.granted.clone())
        .await
        .unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("1.0.0"));
    assert_eq!(
        core.skills.granted_permissions(ID).await.unwrap(),
        granted(&["api.example.com"])
    );
    // And the version left behind can be restored in turn.
    let versions = core.skill_versions(ID).await.unwrap();
    let two = versions.iter().find(|v| v.version == "2.0.0").unwrap();
    assert!(two.restorable);
    assert_eq!(two.lost, granted(&["api.example.com"]));

    let failed = core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("package.install".into()),
            outcome: Some(AuditOutcome::Failed),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(failed.len(), 1, "the restore that was not what was shown");
}

#[tokio::test]
async fn built_in_skills_have_nothing_to_go_back_to() {
    let (core, _owner, _dir) = world().await;
    let versions = core
        .skill_versions(aai_skills::BUILTIN_PACKAGE_ID)
        .await
        .unwrap();
    assert!(!versions.is_empty());
    assert!(versions.iter().all(|v| !v.restorable));
}
