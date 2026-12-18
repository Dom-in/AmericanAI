use super::*;

fn import(json: &str) -> ParsedImport {
    parse_mcp_config(
        json,
        &ImportOptions::new(AccessScope::everyone()),
        &HashSet::new(),
    )
    .unwrap()
}

const DESKTOP: &str = r#"{
      "mcpServers": {
        "github": {
          "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-github", "--user=${GH_USER}"],
          "env": {
            "GITHUB_PERSONAL_ACCESS_TOKEN": "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "API_BASE": "${env:GH_API_BASE}",
            "LOG_LEVEL": "debug"
          }
        },
        "filesystem": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\Users\\me\\Documents"]},
        "remote": {"type": "http", "url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer ${REMOTE_TOKEN}", "X-Api-Key": "literal-key-value"}},
        "broken": {"args": []},
        "insecure": {"url": "http://example.com/mcp"}
      }
    }"#;

#[test]
fn claude_desktop_shape_is_imported() {
    let parsed = import(DESKTOP);
    let names: Vec<&str> = parsed
        .servers
        .iter()
        .map(|s| s.server.name.as_str())
        .collect();
    assert_eq!(names, ["filesystem", "github", "remote"]);
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.starts_with("broken: skipped"))
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.starts_with("insecure: skipped") && w.contains("https"))
    );
    let McpTransport::Stdio(fs) = &parsed.servers[0].server.transport else {
        panic!("stdio expected")
    };
    assert_eq!(fs.command, "npx");
    assert_eq!(
        fs.args[2],
        SecretTemplate::plain("C:\\Users\\me\\Documents")
    );
}

#[test]
fn secrets_become_references_and_values_never_stay_in_the_configuration() {
    let parsed = import(DESKTOP);
    let stored =
        serde_json::to_string(&parsed.servers.iter().map(|s| &s.server).collect::<Vec<_>>())
            .unwrap();
    assert!(!stored.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
    assert!(!stored.contains("literal-key-value"));

    let github = &parsed.servers[1];
    let McpTransport::Stdio(config) = &github.server.transport else {
        panic!("stdio expected")
    };
    assert_eq!(
        config.env["GITHUB_PERSONAL_ACCESS_TOKEN"],
        SecretTemplate::secret("mcp/github/GITHUB_PERSONAL_ACCESS_TOKEN")
    );
    assert_eq!(
        config.env["API_BASE"],
        SecretTemplate::secret("mcp/github/GH_API_BASE")
    );
    assert_eq!(config.env["LOG_LEVEL"], SecretTemplate::plain("debug"));
    assert_eq!(
        config.args[2].display(),
        "--user=${secret:mcp/github/GH_USER}"
    );

    let McpTransport::Http(remote) = &parsed.servers[2].server.transport else {
        panic!("http expected")
    };
    assert_eq!(
        remote.headers["Authorization"].display(),
        "Bearer ${secret:mcp/remote/REMOTE_TOKEN}"
    );
    assert_eq!(
        remote.headers["X-Api-Key"],
        SecretTemplate::secret("mcp/remote/header/X-Api-Key")
    );

    // Literal credentials are handed back for the credential store, references without values are listed.
    let found: Vec<(&str, &str)> = parsed
        .secrets_found
        .iter()
        .map(|s| (s.reference.as_str(), s.value.expose()))
        .collect();
    assert!(found.contains(&(
        "mcp/github/GITHUB_PERSONAL_ACCESS_TOKEN",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    )));
    assert!(found.contains(&("mcp/remote/header/X-Api-Key", "literal-key-value")));
    let required: Vec<&str> = parsed
        .secrets_required
        .iter()
        .map(|r| r.reference.as_str())
        .collect();
    assert_eq!(
        required,
        [
            "mcp/github/GH_USER",
            "mcp/github/GH_API_BASE",
            "mcp/remote/REMOTE_TOKEN"
        ]
    );
    assert!(!format!("{:?}", parsed.secrets_found).contains("ghp_"));
}

#[test]
fn vs_code_shape_inputs_and_defaults_are_understood() {
    let parsed = import(
        r#"{"servers": {
                "Perplexity": {"type": "stdio", "command": "npx", "args": ["-y", "server-perplexity-ask"], "env": {"PERPLEXITY_API_KEY": "${input:perplexity-key}"}},
                "Local": {"command": "${workspaceFolder}/run", "args": []},
                "Paths": {"command": "node", "args": ["${workspaceFolder}/server.js", "${PORT:-3000}"]},
                "Old": {"type": "sse", "url": "https://old.example.com/sse", "disabled": true}
            }}"#,
    );
    let names: Vec<&str> = parsed
        .servers
        .iter()
        .map(|s| s.server.name.as_str())
        .collect();
    assert_eq!(names, ["Old", "Paths", "Perplexity"]);
    assert!(!parsed.servers[0].server.enabled);
    assert!(parsed.warnings.iter().any(|w| w.contains("HTTP+SSE")));
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.starts_with("Local: skipped"))
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("editor variable"))
    );
    assert!(parsed.warnings.iter().any(|w| w.contains("default")));
    let McpTransport::Stdio(paths) = &parsed.servers[1].server.transport else {
        panic!("stdio expected")
    };
    assert_eq!(
        paths.args[0],
        SecretTemplate::plain("${workspaceFolder}/server.js")
    );
    assert_eq!(paths.args[1], SecretTemplate::secret("mcp/paths/PORT"));
    let McpTransport::Stdio(perplexity) = &parsed.servers[2].server.transport else {
        panic!("stdio expected")
    };
    assert_eq!(
        perplexity.env["PERPLEXITY_API_KEY"],
        SecretTemplate::secret("mcp/perplexity/perplexity-key")
    );
}

#[test]
fn slugs_avoid_existing_servers_so_references_do_not_collide() {
    let taken: HashSet<String> = ["github".to_string()].into();
    let parsed = parse_mcp_config(
        r#"{"mcpServers": {"GitHub": {"command": "x", "env": {"TOKEN": "${T}"}}}}"#,
        &ImportOptions::new(AccessScope::nobody()),
        &taken,
    )
    .unwrap();
    assert_eq!(parsed.servers[0].slug, "github-2");
    assert_eq!(
        parsed.secrets_required[0].reference.as_str(),
        "mcp/github-2/T"
    );
}

#[test]
fn unusable_documents_are_rejected() {
    let options = ImportOptions::new(AccessScope::everyone());
    for bad in ["not json", "[]", "{}", r#"{"mcpServers": []}"#] {
        assert!(
            parse_mcp_config(bad, &options, &HashSet::new()).is_err(),
            "{bad}"
        );
    }
    // A bare map of servers is accepted.
    assert_eq!(import(r#"{"a": {"command": "x"}}"#).servers.len(), 1);
}
