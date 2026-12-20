use crate::common::human_owner;
use aai_jobs::{JobLibrary, JobSpec, JobsError, ProfileOrigin, RESEARCHER, builtin_profile};
use aai_storage::Db;

async fn library() -> JobLibrary {
    JobLibrary::new(&Db::open_in_memory().await.expect("db"))
}

fn spec(title: &str) -> JobSpec {
    let mut s = builtin_profile(RESEARCHER).unwrap().spec;
    s.title = title.into();
    s.keywords = vec!["patent*".into(), "prior art".into()];
    s
}

#[tokio::test]
async fn create_get_list_update_delete() {
    let lib = library().await;
    let owner = human_owner().await;
    let p = lib.create(&owner, spec("  Patent Analyst ")).await.unwrap();
    assert_eq!(p.spec.title, "Patent Analyst");
    assert_eq!(p.origin, ProfileOrigin::Custom);
    assert!(p.id.starts_with("custom:"));
    assert_eq!(p.version, 1);
    assert_eq!(lib.get(&p.id).await.unwrap(), p);

    let all = lib.list().await.unwrap();
    assert_eq!(all.len(), aai_jobs::builtin_profiles().len() + 1);
    assert_eq!(all.last().unwrap().id, p.id);

    let mut edited = p.spec.clone();
    edited.summary = "Finds prior art.".into();
    let p2 = lib.update(&owner, &p.id, 1, edited).await.unwrap();
    assert_eq!(p2.version, 2);
    assert_eq!(p2.spec.summary, "Finds prior art.");

    // A stale editor cannot overwrite the newer version.
    let err = lib
        .update(&owner, &p.id, 1, p.spec.clone())
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::Conflict(_)), "{err}");
    let err = lib.delete(&owner, &p.id, 1).await.unwrap_err();
    assert!(matches!(err, JobsError::Conflict(_)), "{err}");

    lib.delete(&owner, &p.id, 2).await.unwrap();
    assert!(matches!(lib.get(&p.id).await, Err(JobsError::NotFound(_))));
    assert!(matches!(
        lib.delete(&owner, &p.id, 2).await,
        Err(JobsError::NotFound(_))
    ));
}

#[tokio::test]
async fn unknown_tools_are_rejected_with_the_valid_list() {
    let lib = library().await;
    let owner = human_owner().await;
    let mut s = spec("Patent Analyst");
    s.tools.push("crypto.mine".into());
    let err = lib.create(&owner, s).await.unwrap_err();
    let JobsError::Invalid(msg) = err else {
        panic!("expected Invalid, got {err}");
    };
    assert!(msg.contains("crypto.mine"), "{msg}");
    assert!(msg.contains("web.search"), "{msg}");
    assert!(lib.custom().await.unwrap().is_empty());
}

/// One way to spoil a valid job spec.
type Spoil = Box<dyn Fn(&mut JobSpec)>;

#[tokio::test]
async fn invalid_content_is_rejected() {
    let lib = library().await;
    let owner = human_owner().await;
    let cases: Vec<Spoil> = vec![
        Box::new(|s| s.title = "  ".into()),
        Box::new(|s| s.duties.clear()),
        Box::new(|s| s.skills.clear()),
        Box::new(|s| s.skills[0].level = 6),
        Box::new(|s| {
            let dup = s.skills[0].clone();
            s.skills.push(dup)
        }),
        Box::new(|s| s.instructions = String::new()),
        Box::new(|s| s.deliverable = " ".into()),
        Box::new(|s| s.keywords = vec!["ab*".into()]),
        Box::new(|s| s.keywords = vec!["no-dashes".into()]),
    ];
    for (i, mutate) in cases.iter().enumerate() {
        let mut s = spec("Patent Analyst");
        mutate(&mut s);
        let err = lib.create(&owner, s).await.unwrap_err();
        assert!(matches!(err, JobsError::Invalid(_)), "case {i}: {err}");
    }
}

#[tokio::test]
async fn titles_are_unique_including_builtins() {
    let lib = library().await;
    let owner = human_owner().await;
    let err = lib.create(&owner, spec("researcher")).await.unwrap_err();
    assert!(matches!(err, JobsError::Conflict(_)), "{err}");
    lib.create(&owner, spec("Patent Analyst")).await.unwrap();
    let err = lib
        .create(&owner, spec("patent  analyst!"))
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::Conflict(_)), "{err}");
}

#[tokio::test]
async fn builtins_are_read_only_but_can_be_cloned() {
    let lib = library().await;
    let owner = human_owner().await;
    let r = lib.get(RESEARCHER).await.unwrap();
    assert!(matches!(
        lib.update(&owner, RESEARCHER, 1, r.spec.clone()).await,
        Err(JobsError::ReadOnly(_))
    ));
    assert!(matches!(
        lib.delete(&owner, RESEARCHER, 1).await,
        Err(JobsError::ReadOnly(_))
    ));

    let c1 = lib.clone_profile(&owner, RESEARCHER, None).await.unwrap();
    assert_eq!(c1.spec.title, "Researcher (copy)");
    assert_eq!(c1.cloned_from.as_deref(), Some(RESEARCHER));
    assert_eq!(c1.spec.tools, r.spec.tools);
    let c2 = lib.clone_profile(&owner, RESEARCHER, None).await.unwrap();
    assert_eq!(c2.spec.title, "Researcher (copy 2)");
    let c3 = lib
        .clone_profile(&owner, &c1.id, Some("Market Researcher"))
        .await
        .unwrap();
    assert_eq!(c3.cloned_from.as_deref(), Some(c1.id.as_str()));
    assert!(matches!(
        lib.clone_profile(&owner, "custom:missing", None).await,
        Err(JobsError::NotFound(_))
    ));
}

#[tokio::test]
async fn only_a_signed_in_person_may_change_profiles() {
    let lib = library().await;
    let system = aai_security::Actor::System;
    let err = lib
        .create(&system, spec("Patent Analyst"))
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");
    let err = lib
        .clone_profile(&system, RESEARCHER, None)
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");
    assert!(lib.custom().await.unwrap().is_empty());
}

#[tokio::test]
async fn library_matching_includes_custom_profiles() {
    let lib = library().await;
    let owner = human_owner().await;
    let p = lib.create(&owner, spec("Patent Analyst")).await.unwrap();
    let ranked = lib
        .matching("Search for prior art on this patent", &[])
        .await
        .unwrap();
    assert_eq!(ranked[0].profile_id, p.id);
}
