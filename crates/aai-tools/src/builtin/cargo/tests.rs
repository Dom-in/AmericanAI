use super::*;
use crate::descriptor::PermissionSet;
use crate::workspace::Workspace;
use aai_core::id::{EmployeeId, RunId};

#[test]
fn parses_cargo_test_totals_across_binaries() {
    let text = "\
running 3 tests
test a::ok ... ok
test a::broken ... FAILED
test a::skipped ... ignored

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 2 tests
test b ... ok
test c ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s
";
    let s = parse_test_output(text);
    assert_eq!((s.passed, s.failed, s.ignored), (3, 1, 1));
    assert_eq!(s.failed_tests, vec!["a::broken"]);
}

#[test]
fn counts_diagnostics_without_double_counting_roll_ups() {
    let text = "\
warning: unused variable: `x`
 --> src/lib.rs:1:5
warning[E0000]: something
error[E0308]: mismatched types
error: expected one of `!` or `::`
warning: `demo` (lib) generated 2 warnings
error: could not compile `demo` (lib) due to 2 previous errors; 2 warnings emitted
error: aborting due to 2 previous errors
  = note: the text error: inside a note is not a diagnostic
";
    assert_eq!(parse_diagnostics(text), (2, 2));
    assert_eq!(
        parse_diagnostics("   Compiling x\n    Finished dev\n"),
        (0, 0)
    );
}

#[test]
fn counts_unformatted_files_once_each() {
    let text = "Diff in \\\\?\\C:\\p\\src\\lib.rs:1:\n-a\n+b\nDiff in \\\\?\\C:\\p\\src\\lib.rs:9:\nDiff in \\\\?\\C:\\p\\src\\other.rs:2:\nDiff in /p/src/main.rs at line 3:\n";
    assert_eq!(parse_fmt_check(text), 3);
    assert_eq!(parse_fmt_check(""), 0);
}

#[test]
fn argument_lists_are_fixed_shape_and_validated() {
    let test = CargoTool::new(CargoKind::Test);
    assert_eq!(
        test.cargo_args(&json!({"package": "my-crate", "release": true, "filter": "parses_"}))
            .unwrap(),
        vec![
            "test",
            "--color",
            "never",
            "-p",
            "my-crate",
            "--release",
            "parses_"
        ]
    );
    assert!(
        test.cargo_args(&json!({"package": "x --config evil"}))
            .is_err()
    );
    assert!(
        test.cargo_args(&json!({"filter": "--target-dir=C:/x"}))
            .is_err()
    );
    assert!(test.cargo_args(&json!({"filter": "a b"})).is_err());

    let clippy = CargoTool::new(CargoKind::Clippy);
    assert_eq!(
        clippy
            .cargo_args(&json!({"workspace": true, "all_targets": true, "deny_warnings": true}))
            .unwrap(),
        vec![
            "clippy",
            "--color",
            "never",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings"
        ]
    );
    let fmt = CargoTool::new(CargoKind::Fmt);
    assert_eq!(
        fmt.cargo_args(&json!({"workspace": true, "check": true}))
            .unwrap(),
        vec!["fmt", "--all", "--check"]
    );
}

#[test]
fn compiling_or_testing_project_code_is_high_risk_unless_the_owner_trusts_builds() {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let permissions: PermissionSet = [perm::BUILD_CARGO].into_iter().collect();
    let ctx = ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);
    let risk = |tool: &CargoTool| tool.assess(&ctx, &json!({})).unwrap().risk;

    for kind in [CargoKind::Build, CargoKind::Test, CargoKind::Clippy] {
        assert_eq!(risk(&CargoTool::new(kind)), RiskLevel::High, "{kind:?}");
        assert_eq!(
            risk(&CargoTool::with_trust(kind, true)),
            RiskLevel::Medium,
            "{kind:?}"
        );
    }
    assert_eq!(risk(&CargoTool::new(CargoKind::Fmt)), RiskLevel::Medium);

    // Project files that redirect cargo itself override even the owner's trust.
    std::fs::create_dir(dir.path().join(".cargo")).unwrap();
    std::fs::write(
        dir.path().join(".cargo/config.toml"),
        "[alias]\nfmt = \"run\"\n",
    )
    .unwrap();
    for kind in CargoKind::ALL {
        assert_eq!(
            risk(&CargoTool::with_trust(kind, true)),
            RiskLevel::High,
            "{kind:?}"
        );
    }
    std::fs::remove_dir_all(dir.path().join(".cargo")).unwrap();
    std::fs::write(
        dir.path().join("rust-toolchain.toml"),
        "[toolchain]\npath = \"tc\"\n",
    )
    .unwrap();
    assert_eq!(risk(&CargoTool::new(CargoKind::Fmt)), RiskLevel::High);
}

/// End to end against a real cargo project: slow (compiles a tiny crate) but
/// proves the process runner, environment scrubbing and parsing work together.
#[tokio::test]
async fn cargo_test_reports_real_pass_and_fail_counts() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"aai_tools_probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n")
        .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/lib.rs"),
        "pub fn two() -> u32 { 2 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn passes() { assert_eq!(super::two(), 2); }\n    #[test]\n    fn fails() { assert_eq!(super::two(), 3); }\n}\n",
    )
    .unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let permissions: PermissionSet = [perm::BUILD_CARGO].into_iter().collect();
    let ctx = ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);

    let out = CargoTool::new(CargoKind::Test)
        .execute(&ctx, json!({}))
        .await
        .unwrap();
    assert_eq!(out.data["success"], false, "{}", out.content);
    assert_eq!(out.data["passed"], 1, "{}", out.content);
    assert_eq!(out.data["failed"], 1, "{}", out.content);
    assert_eq!(out.data["failed_tests"], json!(["tests::fails"]));
    assert!(
        out.content
            .starts_with("cargo test --color never: FAILED - 1 passed, 1 failed, 0 ignored"),
        "{}",
        out.content
    );

    let out = CargoTool::new(CargoKind::Build)
        .execute(&ctx, json!({}))
        .await
        .unwrap();
    assert_eq!(out.data["success"], true, "{}", out.content);
    assert_eq!(out.data["errors"], 0);
}
