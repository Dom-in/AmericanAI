use super::*;

#[test]
fn launch_spec_hash_changes_with_command_args_env_and_cwd() {
    let base = StdioConfig::new("npx", ["-y", "server"]);
    let h0 = base.launch_spec_hash().unwrap();
    assert_eq!(h0, base.clone().launch_spec_hash().unwrap());

    let mut other = base.clone();
    other.args.push("--flag".into());
    assert_ne!(h0, other.launch_spec_hash().unwrap());

    let mut other = base.clone();
    other.command = "node".into();
    assert_ne!(h0, other.launch_spec_hash().unwrap());

    let mut other = base.clone();
    other
        .env
        .insert("TOKEN".into(), SecretTemplate::secret("gh"));
    assert_ne!(h0, other.launch_spec_hash().unwrap());

    let mut other = base.clone();
    other.working_dir = Some("C:/elsewhere".into());
    assert_ne!(h0, other.launch_spec_hash().unwrap());

    let mut other = base;
    other.env_passthrough.push("AWS_SECRET_ACCESS_KEY".into());
    assert_ne!(h0, other.launch_spec_hash().unwrap());
}

#[test]
fn scope_matches_company_or_employee() {
    let caller = CallScope::employee("c1", "e1");
    assert!(AccessScope::everyone().permits(&caller));
    assert!(AccessScope::company("c1").permits(&caller));
    assert!(AccessScope::employee("e1").permits(&caller));
    assert!(!AccessScope::company("c2").permits(&caller));
    assert!(!AccessScope::nobody().permits(&caller));
    assert!(!AccessScope::company("c1").permits(&CallScope::default()));
}

#[test]
fn http_urls_must_be_https_unless_loopback() {
    let http = |url: &str| McpTransport::Http(HttpConfig::new(url));
    assert!(validate("s", &http("https://example.com/mcp")).is_ok());
    assert!(validate("s", &http("http://127.0.0.1:8080/mcp")).is_ok());
    assert!(validate("s", &http("http://localhost/mcp")).is_ok());
    assert!(validate("s", &http("http://example.com/mcp")).is_err());
    assert!(validate("s", &http("ftp://example.com/mcp")).is_err());
    assert!(validate("s", &http("https://user:pw@example.com/mcp")).is_err());
    assert!(validate("", &http("https://example.com/mcp")).is_err());
}

#[test]
fn transport_lists_the_secrets_it_needs() {
    let mut stdio = StdioConfig::new("srv", [SecretTemplate::secret("b")]);
    stdio.env.insert("X".into(), SecretTemplate::secret("a"));
    stdio.env.insert("Y".into(), SecretTemplate::secret("a"));
    assert_eq!(
        McpTransport::Stdio(stdio).secret_refs(),
        vec![SecretRef::new("a"), SecretRef::new("b")]
    );
}
