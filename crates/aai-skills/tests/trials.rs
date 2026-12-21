//! Saved test inputs: what is kept, the limits, and what goes when.

mod common;

use aai_skills::{
    KEPT_VERSIONS, SkillError, SkillTestInput, TEST_INPUT_MAX_CHARS, TESTS_PER_SKILL, TestVerdict,
    check_expects,
};
use common::*;

fn input(name: &str, expects: &[&str]) -> SkillTestInput {
    SkillTestInput {
        name: name.into(),
        input: "Review this change.".into(),
        expects: expects.iter().map(|e| e.to_string()).collect(),
    }
}

async fn installed(env: &Env, version: &str) {
    let folder = write_package(
        &env.fixtures(),
        &format!("v{version}"),
        &PackageSpec {
            version,
            ..PackageSpec::default()
        },
    );
    install(&env.svc, &folder).await;
}

#[tokio::test]
async fn tests_and_tries_survive_updates_and_go_with_the_package() {
    let env = env().await;
    let review = skill("acme.tools", "review");
    assert!(
        env.svc.add_test(&review, input("a", &[])).await.is_err(),
        "nothing is installed yet"
    );
    installed(&env, "1.0.0").await;
    let test = env
        .svc
        .add_test(
            &review,
            input(" Small change ", &["Risk", " ", "Risk", "tests"]),
        )
        .await
        .unwrap();
    assert_eq!(test.name, "Small change");
    assert_eq!(test.expects, ["Risk", "tests"], "blank and repeated go");
    let run = env
        .svc
        .record_test_run(&test, "1.0.0", "task-1", "ada")
        .await
        .unwrap();

    // Every version the try was made with is eventually pruned; the test and its try stay.
    for n in 2..=KEPT_VERSIONS + 2 {
        installed(&env, &format!("{n}.0.0")).await;
    }
    assert!(env.svc.version("acme.tools", "1.0.0").await.is_err());
    env.svc
        .update_test(&test.id, input("Small change", &["verdict"]))
        .await
        .unwrap();
    let runs = env.svc.test_runs(&test.id, 10).await.unwrap();
    assert_eq!(runs, std::slice::from_ref(&run));
    assert_eq!(runs[0].expects, ["Risk", "tests"], "as it was started");

    let judged = env
        .svc
        .judge_test_run(&run.id, Some(TestVerdict::Bad))
        .await
        .unwrap();
    assert_eq!(judged.verdict, Some(TestVerdict::Bad));
    assert_eq!(
        env.svc.judge_test_run(&run.id, None).await.unwrap().verdict,
        None
    );

    env.svc.uninstall("acme.tools").await.unwrap();
    assert!(matches!(
        env.svc.test(&test.id).await,
        Err(SkillError::NotFound { .. })
    ));
    assert!(env.svc.test_run(&run.id).await.is_err());
}

#[tokio::test]
async fn limits_are_enforced() {
    let env = env().await;
    installed(&env, "1.0.0").await;
    let review = skill("acme.tools", "review");
    let long = SkillTestInput {
        input: "x".repeat(TEST_INPUT_MAX_CHARS + 1),
        ..input("a", &[])
    };
    let many = SkillTestInput {
        expects: (0..11).map(|n| n.to_string()).collect(),
        ..input("a", &[])
    };
    for refused in [long, many, input("  ", &[])] {
        assert!(matches!(
            env.svc.add_test(&review, refused).await,
            Err(SkillError::Invalid(_))
        ));
    }
    for n in 0..TESTS_PER_SKILL {
        env.svc
            .add_test(&review, input(&format!("t{n}"), &[]))
            .await
            .unwrap();
    }
    assert!(env.svc.add_test(&review, input("more", &[])).await.is_err());
    let first = env.svc.tests(&review).await.unwrap().remove(0);
    env.svc.delete_test(&first.id).await.unwrap();
    assert!(env.svc.delete_test(&first.id).await.is_err());
    assert_eq!(
        env.svc.tests(&review).await.unwrap().len(),
        TESTS_PER_SKILL - 1
    );
}

#[test]
fn expected_texts_are_found_without_regard_to_case() {
    let checks = check_expects(
        &["Żółty".into(), "missing".into()],
        "The label is żółty today.",
    );
    assert!(checks[0].found);
    assert!(!checks[1].found);
}
