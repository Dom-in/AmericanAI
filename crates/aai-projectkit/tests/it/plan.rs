use crate::fixture::{CI, write_repo};
use aai_projectkit::plan::InvocationShape;
use aai_projectkit::{
    BuildEnv, GitFacts, HostOs, PrereqKind, StepKind, StepShell, Trigger, detect_project,
    parse_workflow,
};
use std::path::PathBuf;

fn windows_plan() -> aai_projectkit::CheckPlan {
    let dir = tempfile::tempdir().unwrap();
    write_repo(dir.path());
    detect_project(dir.path(), &GitFacts::default(), HostOs::Windows)
        .unwrap()
        .plan
}

#[test]
fn windows_plan_merges_ci_and_contributing_in_order() {
    let plan = windows_plan();
    let cmds: Vec<&str> = plan.steps.iter().map(|s| s.command.as_str()).collect();
    assert_eq!(
        cmds,
        vec![
            "dotnet build dotnet/Runtime -c Release -o target/dotnet",
            "dotnet build dotnet/Fixture -c Release -o target/dotnet-fixture",
            "cargo fmt --all",
            "cargo clippy --locked --workspace --all-targets -- -D warnings",
            "cargo test --locked --workspace -- --test-threads=1",
            "cargo run --locked -p sample-cli -- validate content",
            "cargo run --locked -p sample-cli -- conflicts content",
            "cargo run --locked -p sample-cli -- publish-check",
            "$hits = Get-ChildItem -Path content -Recurse -File | Select-String -Pattern \"gradient\\(\"\nif ($hits) { exit 1 }",
        ]
    );
    let ids: Vec<&str> = plan.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids[0], "check-1");
    assert_eq!(ids[8], "check-9");

    let test = &plan.steps[4];
    assert_eq!(test.kind, StepKind::Test);
    assert_eq!(
        test.env.get("SAMPLE_CS_TESTS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        test.env.get("CARGO_TERM_COLOR").map(String::as_str),
        Some("always")
    );
    assert_eq!(test.test_args, vec!["--test-threads=1"]);
    assert_eq!(
        test.derived_from(),
        vec![
            "derived from CONTRIBUTING.md:27",
            "derived from .github/workflows/ci.yml:50"
        ]
    );
    assert_eq!(plan.required_test_args(), vec!["--test-threads=1"]);

    let fmt = &plan.steps[2];
    assert_eq!(fmt.kind, StepKind::Format);
    assert_eq!(fmt.derived_from(), vec!["derived from CONTRIBUTING.md:25"]);
    assert!(fmt.env.is_empty());

    let validate = &plan.steps[5];
    assert_eq!(
        validate.trigger,
        Trigger::PathsChanged {
            globs: vec!["content/**".into()]
        }
    );
    assert_eq!(validate.sources.len(), 2);
    assert!(
        validate
            .applies_to(&["content/ui/main.lua".into()])
            .unwrap()
    );
    assert!(
        !validate
            .applies_to(&["crates/a/src/lib.rs".into()])
            .unwrap()
    );

    let publish = &plan.steps[7];
    assert!(!publish.enabled);
    assert!(
        publish
            .needs_review
            .as_deref()
            .unwrap()
            .contains("github.event_name")
    );

    let lint = &plan.steps[8];
    assert_eq!(lint.shell, StepShell::Pwsh);
    assert!(lint.enabled);
    assert_eq!(
        lint.derived_from(),
        vec!["derived from .github/workflows/ci.yml:60"]
    );
    assert_eq!(
        plan.steps[0].derived_from(),
        vec!["derived from .github/workflows/ci.yml:42"]
    );
}

#[test]
fn steps_for_a_change_respect_path_triggers() {
    let plan = windows_plan();
    let rust_only = plan
        .steps_for(&["crates/sample-proto/src/lib.rs".into()])
        .unwrap();
    assert!(rust_only.iter().all(|s| !s.command.contains("validate")));
    assert!(rust_only.iter().all(|s| s.enabled));
    let content = plan.steps_for(&["content\\ui\\main.lua".into()]).unwrap();
    assert!(
        content
            .iter()
            .any(|s| s.command.contains("validate content"))
    );
}

#[test]
fn skipped_jobs_and_prerequisites_are_recorded() {
    let plan = windows_plan();
    let reasons: Vec<String> = plan
        .skipped
        .iter()
        .map(|s| format!("{}: {}", s.what, s.reason))
        .collect();
    assert!(
        reasons
            .iter()
            .any(|r| r.starts_with("job node-runtime: runs on Linux")),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|r| r.starts_with("job unix: runs on Linux and macOS")),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("release.yml") && r.contains("release")),
        "{reasons:?}"
    );
    let kinds: Vec<&PrereqKind> = plan.prerequisites.iter().map(|p| &p.kind).collect();
    assert!(kinds.contains(&&PrereqKind::Dotnet {
        version: Some("8.0.x".into())
    }));
    assert!(kinds.contains(&&PrereqKind::Rust {
        toolchain: Some("stable".into()),
        components: vec!["clippy".into()],
        targets: vec![]
    }));
    assert!(
        plan.prerequisites
            .iter()
            .all(|p| p.source.file == ".github/workflows/ci.yml")
    );
}

#[test]
fn linux_host_expands_the_matrix_and_evaluates_runner_os() {
    let r = parse_workflow(".github/workflows/ci.yml", CI, HostOs::Linux).unwrap();
    let cmds: Vec<&str> = r.steps.iter().map(|s| s.command.as_str()).collect();
    assert_eq!(
        cmds.iter().filter(|c| c.contains("sample-node")).count(),
        1,
        "same command for both Node versions"
    );
    assert!(cmds.contains(&"cargo test --locked --target x86_64-unknown-linux-gnu -p sample-server -- --test-threads=1"));
    assert!(cmds.contains(&"sh tools/gen-api.sh --check"));
    assert!(
        !cmds.iter().any(|c| c.contains("aarch64")),
        "macOS combination is skipped on Linux"
    );
    assert!(
        !cmds.iter().any(|c| c.contains("dotnet")),
        "the Windows job is skipped"
    );
    let nodes: Vec<_> = r
        .prereqs
        .iter()
        .filter(|p| matches!(p.kind, PrereqKind::Node { .. }))
        .collect();
    assert_eq!(nodes.len(), 2);
    let on_mac = parse_workflow("ci.yml", CI, HostOs::Macos).unwrap();
    assert!(
        on_mac
            .steps
            .iter()
            .any(|s| s.command.contains("aarch64-apple-darwin"))
    );
    assert!(
        !on_mac.steps.iter().any(|s| s.command.contains("gen-api")),
        "runner.os == 'Linux' is false"
    );
}

#[test]
fn shell_run_calls_carry_env_and_shared_target_dir() {
    let plan = windows_plan();
    let none = BuildEnv::default();
    let fmt = plan.steps[2]
        .shell_run_call(HostOs::Windows, &none, None)
        .unwrap();
    assert_eq!(fmt.shape, InvocationShape::Command);
    assert_eq!(fmt.args, serde_json::json!({"command": "cargo fmt --all"}));

    let shared = BuildEnv {
        cargo_target_dir: Some(PathBuf::from("D:\\builds\\sample")),
    };
    let test = plan.steps[4]
        .shell_run_call(HostOs::Windows, &shared, Some(1800))
        .unwrap();
    let script = test.args["command"].as_str().unwrap();
    assert!(script.contains("$env:CARGO_TARGET_DIR = 'D:\\builds\\sample'\n"));
    assert!(script.contains("$env:SAMPLE_CS_TESTS = '1'\n"));
    assert!(script.ends_with("cargo test --locked --workspace -- --test-threads=1"));
    assert_eq!(test.args["timeout_secs"], 1800);
    // dotnet steps do not get CARGO_TARGET_DIR.
    let dotnet = plan.steps[0].effective_env(&shared);
    assert!(!dotnet.contains_key("CARGO_TARGET_DIR"));

    let linux = plan.steps[4]
        .shell_run_call(HostOs::Linux, &none, None)
        .unwrap();
    assert!(
        linux.args["command"]
            .as_str()
            .unwrap()
            .contains("export SAMPLE_CS_TESTS='1'\n")
    );
}

#[test]
fn env_values_are_quoted_not_interpreted() {
    let mut step = windows_plan().steps[2].clone();
    step.env
        .insert("X".into(), "a'; Remove-Item C:\\ -Recurse; '".into());
    let call = step
        .shell_run_call(HostOs::Windows, &BuildEnv::default(), None)
        .unwrap();
    assert!(
        call.preview
            .contains("$env:X = 'a''; Remove-Item C:\\ -Recurse; '''")
    );
    // Typographic quotes would end a PowerShell literal: refused, not quoted.
    step.env.insert(
        "X".into(),
        "abc\u{2019}; Remove-Item -Recurse ~\\Documents; \u{2018}".into(),
    );
    let err = step
        .shell_run_call(HostOs::Windows, &BuildEnv::default(), None)
        .unwrap_err();
    assert!(err.to_string().contains("U+2019"), "{err}");
    let mut edited = windows_plan();
    edited.steps[2].env = step.env.clone();
    assert!(
        edited.validate().is_err(),
        "an owner edit cannot store it either"
    );
    step.env.remove("X");
    step.env.insert("BAD NAME".into(), "1".into());
    assert!(
        step.shell_run_call(HostOs::Windows, &BuildEnv::default(), None)
            .is_err()
    );
}

#[test]
fn owner_edits_are_validated() {
    let mut plan = windows_plan();
    assert!(plan.validate().is_ok());
    plan.steps[1].id = plan.steps[0].id.clone();
    assert!(plan.validate().is_err());
    let mut plan = windows_plan();
    plan.steps[0].working_directory = Some("../outside".into());
    assert!(plan.validate().is_err());
    let mut plan = windows_plan();
    plan.steps[0].trigger = Trigger::PathsChanged {
        globs: vec!["[".into()],
    };
    assert!(plan.validate().is_err());
}
