//! Going back to an earlier approved version: which versions are kept, what a
//! restore puts back, and what it refuses.

mod common;

use aai_skills::{
    KEPT_VERSIONS, PackageVersion, Permissions, RestoreRequest, SkillError, VersionState,
};
use common::*;

const PERMISSIONS: &str =
    "tools = [\"fs.read\", \"shell.run\"]\nnetwork_hosts = [\"api.example.com\"]";

fn tools(list: &[&str]) -> Permissions {
    Permissions {
        tools: list.iter().map(|t| t.to_string()).collect(),
        ..Permissions::none()
    }
}

async fn approve_version(
    env: &Env,
    version: &str,
    body: &str,
    granted: Permissions,
) -> PackageVersion {
    let folder = write_package(
        &env.fixtures(),
        &format!("v{version}"),
        &PackageSpec {
            version,
            skills: &[("review", "", body)],
            permissions: PERMISSIONS,
            ..PackageSpec::default()
        },
    );
    let staged = env.svc.stage_folder(&folder).await.unwrap();
    env.svc
        .approve("acme.tools", version, approval(&staged, granted))
        .await
        .unwrap()
}

fn request(v: &PackageVersion) -> RestoreRequest {
    RestoreRequest {
        version: v.version.clone(),
        content_hash: v.content_hash.clone(),
        granted: v.granted.clone().unwrap(),
    }
}

#[tokio::test]
async fn any_kept_version_comes_back_with_the_permissions_it_had() {
    let env = env().await;
    let mut with_network = tools(&["fs.read"]);
    with_network.network_hosts.insert("api.example.com".into());
    let one = approve_version(&env, "1.0.0", "Version one.", with_network.clone()).await;
    approve_version(&env, "2.0.0", "Version two.", tools(&["fs.read"])).await;
    approve_version(&env, "3.0.0", "Version three.", tools(&["shell.run"])).await;

    // Two steps back, not only the previous one.
    let pkg = env.svc.restore("acme.tools", &request(&one)).await.unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("1.0.0"));
    assert_eq!(pkg.previous_version.as_deref(), Some("3.0.0"));
    assert_eq!(
        env.svc.granted_permissions("acme.tools").await.unwrap(),
        with_network,
        "its own grant: the network is back and shell.run is gone"
    );
    assert!(
        env.svc
            .load(&skill("acme.tools", "review"), None)
            .await
            .unwrap()
            .instructions
            .contains("Version one")
    );
    for v in ["2.0.0", "3.0.0"] {
        assert_eq!(
            env.svc.version("acme.tools", v).await.unwrap().state,
            VersionState::Superseded,
            "{v} can still be restored"
        );
    }
    let entry = &env.svc.audit_log(Some("acme.tools"), 1).await.unwrap()[0];
    assert_eq!(entry.action, "package_rolled_back");
    assert_eq!(entry.detail["from_version"], "3.0.0");
    assert_eq!(entry.detail["granted_before"]["tools"][0], "shell.run");
}

#[tokio::test]
async fn a_restore_is_bound_to_what_the_person_was_shown() {
    let env = env().await;
    let one = approve_version(&env, "1.0.0", "Version one.", tools(&["fs.read"])).await;
    let two = approve_version(&env, "2.0.0", "Version two.", Permissions::none()).await;

    let mut more = request(&one);
    more.granted = tools(&["fs.read", "shell.run"]);
    let mut other_content = request(&one);
    other_content.content_hash = two.content_hash.clone();
    for refused in [more, other_content, request(&two)] {
        assert!(matches!(
            env.svc.restore("acme.tools", &refused).await,
            Err(SkillError::Conflict(_))
        ));
    }
    let pkg = env.svc.package("acme.tools").await.unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("2.0.0"));
    assert!(
        env.svc
            .granted_permissions("acme.tools")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_version_changed_on_disk_or_never_approved_is_not_restored() {
    let env = env().await;
    let one = approve_version(&env, "1.0.0", "Version one.", Permissions::none()).await;
    approve_version(&env, "2.0.0", "Version two.", Permissions::none()).await;
    write_file(
        &installed_dir(&env, "acme.tools", "1.0.0"),
        "skills/review/SKILL.md",
        skill_md("review", "Use when reviewing.", "", "Tampered."),
    );
    assert!(matches!(
        env.svc.restore("acme.tools", &request(&one)).await,
        Err(SkillError::Quarantined { .. })
    ));
    assert_eq!(
        env.svc.version("acme.tools", "1.0.0").await.unwrap().state,
        VersionState::Quarantined
    );

    let folder = write_package(
        &env.fixtures(),
        "waiting",
        &PackageSpec {
            version: "3.0.0",
            ..PackageSpec::default()
        },
    );
    let waiting = env.svc.stage_folder(&folder).await.unwrap();
    let request = RestoreRequest {
        version: "3.0.0".into(),
        content_hash: waiting.content_hash,
        granted: Permissions::none(),
    };
    assert!(matches!(
        env.svc.restore("acme.tools", &request).await,
        Err(SkillError::Conflict(_))
    ));
    let pkg = env.svc.package("acme.tools").await.unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn only_the_newest_earlier_versions_are_kept() {
    let env = env().await;
    let last = KEPT_VERSIONS + 2;
    for n in 1..=last {
        approve_version(
            &env,
            &format!("{n}.0.0"),
            &format!("Version {n}."),
            Permissions::none(),
        )
        .await;
    }
    let mut kept: Vec<String> = env
        .svc
        .versions("acme.tools")
        .await
        .unwrap()
        .into_iter()
        .map(|v| v.version)
        .collect();
    kept.sort();
    let expected: Vec<String> = (2..=last).map(|n| format!("{n}.0.0")).collect();
    assert_eq!(kept, expected);
    assert!(!installed_dir(&env, "acme.tools", "1.0.0").exists());
    assert!(installed_dir(&env, "acme.tools", "2.0.0").exists());
}

#[tokio::test]
async fn built_in_skills_follow_the_application() {
    let env = env().await;
    let builtin = env.svc.install_builtin_skills().await.unwrap();
    let version = builtin.active_version.unwrap();
    let v = env.svc.version(&builtin.id, &version).await.unwrap();
    assert!(matches!(
        env.svc.restore(&builtin.id, &request(&v)).await,
        Err(SkillError::Conflict(m)) if m.contains("built in")
    ));
}
