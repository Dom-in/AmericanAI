//! Cargo convenience tools: `cargo.build`, `cargo.test`, `cargo.clippy`, `cargo.fmt`.
//!
//! All four: permission `build.cargo`, effect External. They run cargo
//! through the same confined process runner as `shell.run`, with a fixed
//! argument shape (no free-form flags), and add a parsed pass/fail summary in
//! front of the raw output.
//!
//! Risk: `cargo.fmt` is Medium. `cargo.build`, `cargo.test` and
//! `cargo.clippy` are High - held for a person under the default policy -
//! because compiling runs `build.rs` scripts and proc macros (the
//! employee's own and those of any dependency it adds to `Cargo.toml`) and
//! testing runs the tests it wrote: arbitrary code as the user. Detecting a
//! `build.rs` is not enough (dependencies, proc macros, test code), so the
//! safe default is unconditional; an owner can lower it with
//! [`ShellPolicy::trust_project_builds`](super::ShellPolicy::trust_project_builds).
//! A `.cargo/config` or a path-based `rust-toolchain` file between the
//! working directory and the workspace root (aliases, wrappers, runners, a
//! substituted cargo) makes every kind High regardless.

use super::shell::{render_process_output, timeout_error};
use super::shell_policy::ProjectFacts;
use super::{describe, opt_bool, opt_str, opt_u64};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::process::{ProcessSpec, find_program, run_process, tool_env};
use crate::tool::{CallAssessment, Tool};
use crate::workspace::Access;
use aai_core::RiskLevel;
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::time::Duration;

const DEFAULT_TIMEOUT_SECS: u64 = 600;
const MAX_TIMEOUT_SECS: u64 = 1800;
const MAX_OUTPUT_BYTES: usize = 48 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CargoKind {
    Build,
    Test,
    Clippy,
    Fmt,
}

impl CargoKind {
    pub const ALL: [CargoKind; 4] = [
        CargoKind::Build,
        CargoKind::Test,
        CargoKind::Clippy,
        CargoKind::Fmt,
    ];

    fn subcommand(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::Clippy => "clippy",
            Self::Fmt => "fmt",
        }
    }
}

pub struct CargoTool {
    kind: CargoKind,
    descriptor: ToolDescriptor,
    /// Owner opt-in that makes build/test/clippy routine (see the module docs).
    trust_project_builds: bool,
}

impl CargoTool {
    /// The default: compiling and testing project code needs approval.
    pub fn new(kind: CargoKind) -> Self {
        Self::with_trust(kind, false)
    }

    /// `trust_project_builds` = [`ShellPolicy::trust_project_builds`](super::ShellPolicy::trust_project_builds).
    pub fn with_trust(kind: CargoKind, trust_project_builds: bool) -> Self {
        let mut props = Map::new();
        props.insert("package".into(), json!({"type": "string", "minLength": 1, "maxLength": 100, "description": "Only this package (-p)."}));
        props.insert(
            "workspace".into(),
            json!({"type": "boolean", "description": "Apply to every workspace member."}),
        );
        props.insert("cwd".into(), json!({"type": "string", "minLength": 1, "description": "Workspace-relative directory containing the Cargo project (default: workspace root)."}));
        props.insert("timeout_secs".into(), json!({"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_SECS, "description": "Kill cargo after this many seconds (default 600)."}));
        let (name, description) = match kind {
            CargoKind::Build => {
                props.insert(
                    "release".into(),
                    json!({"type": "boolean", "description": "Build with optimisations."}),
                );
                props.insert("all_targets".into(), json!({"type": "boolean", "description": "Also build tests, examples and benches."}));
                (
                    "Cargo build",
                    "Compile the Rust project with `cargo build` and report errors and warnings.",
                )
            }
            CargoKind::Test => {
                props.insert(
                    "release".into(),
                    json!({"type": "boolean", "description": "Test with optimisations."}),
                );
                props.insert("filter".into(), json!({"type": "string", "minLength": 1, "maxLength": 200, "description": "Only run tests whose name contains this."}));
                (
                    "Cargo test",
                    "Run the Rust project's tests with `cargo test` and report how many passed and failed.",
                )
            }
            CargoKind::Clippy => {
                props.insert("all_targets".into(), json!({"type": "boolean", "description": "Also lint tests, examples and benches."}));
                props.insert(
                    "deny_warnings".into(),
                    json!({"type": "boolean", "description": "Fail on any warning (-D warnings)."}),
                );
                ("Cargo clippy", "Lint the Rust project with `cargo clippy`.")
            }
            CargoKind::Fmt => {
                props.insert("check".into(), json!({"type": "boolean", "description": "Only report unformatted files; do not rewrite them (default false)."}));
                (
                    "Cargo fmt",
                    "Format the Rust project's source files with `cargo fmt` (or just check them with check=true).",
                )
            }
        };
        let mut descriptor = describe(
            &format!("cargo.{}", kind.subcommand()),
            name,
            description,
            json!({"type": "object", "additionalProperties": false, "properties": Value::Object(props)}),
            "A one-line pass/fail summary followed by cargo's output; data holds the parsed counts.",
            perm::BUILD_CARGO,
            ExecEnvironment::Process,
            Duration::from_secs(MAX_TIMEOUT_SECS + 30),
            RiskLevel::Medium,
            Effect::External,
        );
        descriptor.limits.max_output_bytes = MAX_OUTPUT_BYTES * 2 + 4096;
        Self {
            kind,
            descriptor,
            trust_project_builds,
        }
    }

    /// Why this call executes project or downloaded code, if it does.
    fn runs_project_code(&self, project: &ProjectFacts) -> Option<String> {
        if let Some(hazard) = project.hazard_for("cargo", false) {
            return Some(hazard.to_string());
        }
        match self.kind {
            CargoKind::Fmt => None,
            _ if self.trust_project_builds => None,
            CargoKind::Build | CargoKind::Clippy => Some(
                "compiling runs build scripts and proc macros of the project and its dependencies"
                    .to_string(),
            ),
            CargoKind::Test => {
                Some("testing compiles the project and runs its test code".to_string())
            }
        }
    }

    /// Build the fixed cargo argument list from validated options.
    fn cargo_args(&self, args: &Value) -> Result<Vec<String>, ToolError> {
        let mut argv = vec![self.kind.subcommand().to_string()];
        if self.kind != CargoKind::Fmt {
            argv.extend(["--color".to_string(), "never".to_string()]);
        }
        if let Some(package) = opt_str(args, "package") {
            if !package
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err(ToolError::InvalidArguments(
                    "package may only contain letters, digits, '-' and '_'".into(),
                ));
            }
            argv.extend(["-p".to_string(), package.to_string()]);
        }
        if opt_bool(args, "workspace", false) {
            argv.push(
                if self.kind == CargoKind::Fmt {
                    "--all"
                } else {
                    "--workspace"
                }
                .to_string(),
            );
        }
        if opt_bool(args, "release", false) {
            argv.push("--release".to_string());
        }
        if opt_bool(args, "all_targets", false) {
            argv.push("--all-targets".to_string());
        }
        if opt_bool(args, "check", false) {
            argv.push("--check".to_string());
        }
        if let Some(filter) = opt_str(args, "filter") {
            if filter.starts_with('-')
                || filter.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(ToolError::InvalidArguments(
                    "filter must be a test name fragment without spaces or a leading '-'".into(),
                ));
            }
            argv.push(filter.to_string());
        }
        if opt_bool(args, "deny_warnings", false) {
            argv.extend(["--".to_string(), "-D".to_string(), "warnings".to_string()]);
        }
        Ok(argv)
    }
}

/// Totals parsed from `cargo test` output.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TestSummary {
    pub passed: u64,
    pub failed: u64,
    pub ignored: u64,
    pub failed_tests: Vec<String>,
}

pub(crate) fn parse_test_output(text: &str) -> TestSummary {
    let mut summary = TestSummary::default();
    let count_before = |line: &str, label: &str| -> u64 {
        line.split(';')
            .filter_map(|part| part.trim().strip_suffix(label).map(str::trim))
            .filter_map(|n| n.rsplit(' ').next().and_then(|n| n.parse::<u64>().ok()))
            .next()
            .unwrap_or(0)
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("test result:") {
            summary.passed += count_before(line, " passed");
            summary.failed += count_before(line, " failed");
            summary.ignored += count_before(line, " ignored");
        } else if let Some(rest) = line.strip_prefix("test ")
            && let Some(name) = rest.strip_suffix(" ... FAILED")
        {
            summary.failed_tests.push(name.to_string());
        }
    }
    summary
}

/// (errors, warnings) counted from rustc/clippy diagnostics.
pub(crate) fn parse_diagnostics(text: &str) -> (u64, u64) {
    let mut errors = 0;
    let mut warnings = 0;
    for line in text.lines() {
        let line = line.trim_start();
        let is = |kind: &str| {
            line.strip_prefix(kind)
                .is_some_and(|rest| rest.starts_with(": ") || rest.starts_with('['))
        };
        // Cargo's own roll-up lines repeat what was already counted.
        let roll_up = line.contains("could not compile")
            || line.contains("aborting due to")
            || line.contains(" generated ");
        if roll_up {
            continue;
        }
        if is("error") {
            errors += 1;
        } else if is("warning") {
            warnings += 1;
        }
    }
    (errors, warnings)
}

/// File named by a rustfmt `Diff in <file>:<line>:` (or older `Diff in <file> at line <n>:`) header.
fn unformatted_file(rest: &str) -> &str {
    let rest = rest.trim().trim_end_matches(':');
    match rest.split_once(" at line ") {
        Some((file, _)) => file,
        None => match rest.rsplit_once(':') {
            Some((file, line)) if line.chars().all(|c| c.is_ascii_digit()) => file,
            _ => rest,
        },
    }
}

/// Number of files `cargo fmt --check` reported as unformatted.
pub(crate) fn parse_fmt_check(text: &str) -> u64 {
    let mut files: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("Diff in "))
        .map(unformatted_file)
        .collect();
    files.sort_unstable();
    files.dedup();
    files.len() as u64
}

#[async_trait]
impl Tool for CargoTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let argv = self.cargo_args(args)?;
        let cwd = ctx.workspace.resolve_checked(
            opt_str(args, "cwd").unwrap_or("."),
            Access::Read,
            &ctx.permissions,
        )?;
        let project = ProjectFacts::scan(ctx.workspace.root(), cwd.abs());
        Ok(match self.runs_project_code(&project) {
            None => CallAssessment {
                risk: self.descriptor.risk,
                extra_permissions: Vec::new(),
                summary: format!("run: cargo {}", argv.join(" ")),
            },
            Some(reason) => CallAssessment {
                risk: RiskLevel::High,
                extra_permissions: Vec::new(),
                summary: format!(
                    "run cargo {} - executes project or downloaded code as the user ({reason})",
                    argv.join(" ")
                ),
            },
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let argv = self.cargo_args(&args)?;
        let cwd = ctx.workspace.resolve_checked(
            opt_str(&args, "cwd").unwrap_or("."),
            Access::Read,
            &ctx.permissions,
        )?;
        if !cwd.abs().is_dir() {
            return Err(ToolError::InvalidArguments(format!(
                "cwd {} is not a directory",
                cwd.display()
            )));
        }
        let cargo = find_program("cargo")
            .ok_or_else(|| ToolError::Execution("cargo was not found on PATH".into()))?;
        let limit = Duration::from_secs(
            opt_u64(&args, "timeout_secs")
                .unwrap_or(DEFAULT_TIMEOUT_SECS)
                .clamp(1, MAX_TIMEOUT_SECS),
        );
        let command_line = format!("cargo {}", argv.join(" "));

        let spec = ProcessSpec {
            program: cargo,
            args: argv,
            cwd: cwd.abs().to_path_buf(),
            env: tool_env(),
            timeout: limit,
            max_output_bytes: MAX_OUTPUT_BYTES,
        };
        let out = run_process(spec, &ctx.cancel).await?;
        if out.timed_out {
            return Err(timeout_error(&out, limit));
        }

        let success = out.exit_code == Some(0);
        let verdict = if success { "PASSED" } else { "FAILED" };
        let combined = format!("{}\n{}", out.stdout, out.stderr);
        let mut data = json!({
            "command": command_line,
            "success": success,
            "exit_code": out.exit_code,
            "duration_ms": u64::try_from(out.duration.as_millis()).unwrap_or(u64::MAX),
        });
        let headline = match self.kind {
            CargoKind::Test => {
                let t = parse_test_output(&combined);
                let (errors, _) = parse_diagnostics(&combined);
                data["passed"] = json!(t.passed);
                data["failed"] = json!(t.failed);
                data["ignored"] = json!(t.ignored);
                data["failed_tests"] = json!(t.failed_tests);
                data["compile_errors"] = json!(errors);
                let mut line = format!(
                    "{command_line}: {verdict} - {} passed, {} failed, {} ignored",
                    t.passed, t.failed, t.ignored
                );
                if !success && t.passed + t.failed == 0 {
                    line.push_str(&format!(" (tests did not run; {errors} compile error(s))"));
                }
                if !t.failed_tests.is_empty() {
                    line.push_str(&format!("\nfailed tests: {}", t.failed_tests.join(", ")));
                }
                line
            }
            CargoKind::Build | CargoKind::Clippy => {
                let (errors, warnings) = parse_diagnostics(&combined);
                data["errors"] = json!(errors);
                data["warnings"] = json!(warnings);
                format!("{command_line}: {verdict} - {errors} error(s), {warnings} warning(s)")
            }
            CargoKind::Fmt if opt_bool(&args, "check", false) => {
                let unformatted = parse_fmt_check(&combined);
                data["unformatted_files"] = json!(unformatted);
                format!("{command_line}: {verdict} - {unformatted} file(s) need formatting")
            }
            CargoKind::Fmt => {
                format!("{command_line}: {verdict} - source files were formatted in place")
            }
        };

        let truncated = out.stdout_truncated || out.stderr_truncated;
        Ok(
            ToolOutput::text(format!("{headline}\n{}", render_process_output(&out)))
                .with_data(data)
                .untrusted()
                .truncated(truncated),
        )
    }
}

#[cfg(test)]
mod tests {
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
        let ctx =
            ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);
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
        let ctx =
            ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);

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
}
