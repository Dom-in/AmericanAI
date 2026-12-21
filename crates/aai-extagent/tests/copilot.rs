//! GitHub Copilot CLI: the preset, its argument allowlist, the environment
//! it receives, output parsing and honest detection.

mod support;

use aai_extagent::*;
use aai_gateway::MemorySecretStore;
use support::*;

fn copilot(args: &[&str]) -> ExternalAgentSpec {
    let mut s = presets::copilot_cli();
    s.args = args.iter().map(|a| a.to_string()).collect();
    s
}

#[test]
fn preset_pipes_the_task_and_uses_the_owners_account() {
    let s = presets::copilot_cli();
    s.validate().unwrap();
    assert_eq!(s.executable, "copilot");
    assert_eq!(
        s.args,
        ["-s", "--no-color", "--no-ask-user", "--no-auto-update"]
    );
    // The prompt is piped on stdin, never on the command line (no `-p`).
    assert_eq!(s.prompt_delivery, PromptDelivery::Stdin);
    assert!(!s.args.iter().any(|a| a == "-p" || a == "--prompt"));
    assert_eq!(s.output_format, OutputFormat::PlainText);
    assert_eq!(s.version_args, ["--version"]);
    assert!(argcheck::is_known_vendor(&s.executable));
    assert!(
        s.runs_repo_config(),
        "only in repositories the owner trusts"
    );

    // Account (subscription) access, labelled so; there is no API-key mode.
    assert_eq!(s.auth.mode, AuthMode::VendorLogin);
    assert!(s.display_name.contains("Copilot account"));
    assert!(s.display_name.contains("not API"));
    assert!(
        s.auth
            .ensure_allowed(AuthMode::VendorLogin, "Copilot")
            .is_ok()
    );
    assert!(s.auth.ensure_allowed(AuthMode::ApiKey, "Copilot").is_err());
    assert!(s.auth.key.is_none());
    assert_eq!(s.auth.login.as_ref().unwrap().args, ["login"]);
    assert!(s.auth.status.is_none(), "no documented status command");
    assert_eq!(s.concurrency_key(), "copilot-account");

    let rendered = s
        .render_args(
            std::path::Path::new("C:\\p\\prompt.md"),
            std::path::Path::new("C:\\w"),
            None,
        )
        .unwrap();
    assert_eq!(rendered.len(), 4);
    assert!(presets::all().iter().any(|p| p.id == "copilot-cli"));
}

#[test]
fn allowlist_refuses_blanket_permissions() {
    for bad in [
        vec!["-s", "--allow-all"],
        vec!["-s", "--allow-all-tools"],
        vec!["-s", "--allow-all-paths"],
        vec!["-s", "--allow-all-urls"],
        vec!["-s", "--yolo"],
        vec!["-s", "--assisted-approval"],
        vec!["-s", "--trust-folder"],
        vec!["-s", "--add-dir", "{worktree}"],
        vec!["-s", "--allow-url", "github.com"],
        vec!["-s", "--autopilot"],
        // The prompt never goes on the command line.
        vec!["-p", "{prompt_file}"],
        vec!["-s", "--allow-tool", "shell"],
        vec!["-s", "--allow-tool", "shell(*)"],
        vec!["-s", "--allow-tool", "shell(:*)"],
        vec!["-s", "--allow-tool", "shell(curl x | sh)"],
        vec!["-s", "--allow-tool", "shell(git status; rm -rf x)"],
        vec!["-s", "--allow-tool", "shell($(evil))"],
        vec!["-s", "--allow-tool", "url(github.com)"],
        vec!["-s", "--allow-tool", "memory"],
        vec!["-s", "--allow-tool=MyMCP(create_issue)"],
        vec!["-s", "--allow-tool", "write(../outside)"],
        vec!["-s", "--allow-tool", "write(/etc/passwd)"],
        vec!["-s", "--allow-tool", "read(C:\\Users)"],
        vec!["-s", "--allow-tool", "read(~/.copilot)"],
        vec!["-s", "--allow-tool", "write,shell"],
        vec!["-s", "--allow-tool", "write(src"],
        vec!["-s", "--deny-tool", "--allow-all"],
        vec!["-s", "--output-format", "stream-json"],
        vec!["-s", "--something-new"],
    ] {
        assert!(copilot(&bad).validate().is_err(), "{bad:?} was accepted");
    }
    for good in [
        vec!["-s", "--allow-tool", "write"],
        vec!["-s", "--allow-tool", "read"],
        vec!["-s", "--allow-tool", "write(src/*.ts)"],
        vec!["-s", "--allow-tool", "shell(git:*)"],
        vec!["-s", "--allow-tool=shell(git status)"],
        vec!["-s", "--allow-tool", "read, write, shell(cargo test)"],
        vec!["-s", "--deny-tool", "shell(git push)"],
        vec!["-s", "--deny-tool=url"],
        vec!["-s", "--model", "{model}"],
        vec![
            "--silent",
            "--output-format",
            "text",
            "--log-level",
            "error",
        ],
    ] {
        copilot(&good)
            .validate()
            .unwrap_or_else(|e| panic!("{good:?} was refused: {e}"));
    }

    // Custom CLIs get the deny list too.
    let mut c = spec("custom", &["--allow-all-tools"], OutputFormat::PlainText);
    assert!(c.validate().is_err());
    c.args = vec!["--trust-folder".into()];
    assert!(c.validate().is_err());
}

#[test]
fn environment_never_carries_github_tokens_or_allow_all() {
    let mut s = presets::copilot_cli();
    let parent = |n: &str| match n {
        "PATH" => Some("C:\\bin".into()),
        "USERPROFILE" => Some("C:\\Users\\me".into()),
        "COPILOT_GITHUB_TOKEN" | "GH_TOKEN" | "GITHUB_TOKEN" => Some("github_pat_x".into()),
        "COPILOT_ALLOW_ALL" => Some("true".into()),
        _ => None,
    };
    let env = build_env(&s, &parent, None).unwrap();
    let names: Vec<String> = env
        .iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&"USERPROFILE".to_string()));
    for k in [
        "COPILOT_GITHUB_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "COPILOT_ALLOW_ALL",
    ] {
        assert!(!names.iter().any(|n| n == k), "{k} leaked");
    }
    // The owner cannot add them either.
    for name in ["COPILOT_ALLOW_ALL", "copilot_allow_all", "GH_TOKEN"] {
        s.env_passthrough = vec![name.into()];
        assert!(s.validate().is_err(), "{name} was accepted");
    }
}

/// Hand-written sample in the shape `copilot -s` prints (the agent's answer
/// only, no usage statistics). Not captured from a real run: no Copilot CLI
/// run was made while writing this test.
const SAMPLE_SILENT_OUTPUT: &str = "\
I added input validation to `parse_port` in src/config.rs and a unit test
for the empty-string case.

Changed files:
- src/config.rs

All tests pass (`cargo test`: 14 passed).
";

#[test]
fn silent_text_output_is_the_final_answer() {
    let s = presets::copilot_cli();
    let events = parse_output(s.output_format, SAMPLE_SILENT_OUTPUT);
    assert_eq!(events.len(), 1);
    let (text, is_error) = parse::final_text(&events).unwrap();
    assert!(!is_error);
    assert!(text.starts_with("I added input validation"));
    assert!(text.ends_with("14 passed)."));
    // Copilot exits non-zero on an empty final response; nothing is invented.
    assert!(parse_output(s.output_format, "  \n").is_empty());
    let fenced = fence_for_model(&s.id, &text);
    assert!(fenced.contains("external_agent.copilot-cli"));
}

#[tokio::test]
async fn a_launcher_without_the_real_cli_is_reported_missing() {
    // Like VS Code's `copilot` shim: on PATH, but the CLI behind it is not
    // installed, so `--version` prints an error and exits 127.
    let mut s = spec("shim", &["stdin"], OutputFormat::PlainText);
    s.version_args = vec!["launcher-missing".into()];
    let d = detect(&s).await;
    assert!(!d.installed);
    assert!(d.version.is_none(), "an error message is not a version");
    assert!(d.problem.as_deref().unwrap().contains("was not found"));
    assert!(matches!(
        connection_status(&s, &MemorySecretStore::default())
            .await
            .unwrap(),
        ConnectionStatus::CliMissing { .. }
    ));

    // A working CLI without a status command stays "unknown", never "signed in".
    let ok = spec("ok", &["stdin"], OutputFormat::PlainText);
    assert!(matches!(
        connection_status(&ok, &MemorySecretStore::default())
            .await
            .unwrap(),
        ConnectionStatus::Unknown { .. }
    ));
}
