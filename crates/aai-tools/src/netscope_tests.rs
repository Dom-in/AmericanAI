use super::*;

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn scope() -> NetworkScope {
    NetworkScope::new()
        .with_package("acme.tools", ["api.acme.com", "*.cdn.acme.com"])
        .with_package("other.pkg", Vec::<String>::new())
}

fn refused(s: &NetworkScope, u: &str) -> bool {
    matches!(
        s.check_url(&url(u)),
        Err(ToolError::NetworkNotDeclared { .. })
    )
}

#[test]
fn declared_hosts_pass_and_say_why() {
    let s = scope();
    let why = s.check_url(&url("https://api.acme.com/v1?q=1")).unwrap();
    assert!(why.contains("acme.tools"), "{why}");
    assert!(s.check_url(&url("https://img.cdn.acme.com/x.png")).is_ok());
    assert!(s.check_url(&url("HTTPS://API.ACME.COM./")).is_ok());
    assert!(s.check_url(&url("https://api.acme.com:8443/")).is_ok());
}

#[test]
fn undeclared_hosts_are_refused_with_the_packages_named() {
    let s = scope();
    let err = s.check_url(&url("https://evil.example/")).unwrap_err();
    assert_eq!(err.code(), "network_not_declared");
    let text = err.to_string();
    assert!(
        text.contains("evil.example") && text.contains("acme.tools"),
        "{text}"
    );
}

#[test]
fn userinfo_and_parser_tricks_do_not_reach_an_allowed_host() {
    let s = scope();
    for attack in [
        // The real host is evil.com in every one of these.
        "http://api.acme.com@evil.com/",
        "http://api.acme.com:pw@evil.com/",
        "http://evil.com#@api.acme.com/",
        "http://evil.com?@api.acme.com/",
        "http://evil.com\\@api.acme.com/",
        "http://api.acme.com.evil.com/",
        "http://evilapi.acme.com/",
        "http://api.acme.com%2eevil.com/",
        "http://cdn.acme.com/",
        "http://acme.com/",
        // Homograph: Cyrillic 'а' becomes a different punycode name.
        "http://\u{0430}pi.acme.com/",
    ] {
        assert!(refused(&s, attack), "{attack} must be refused");
    }
    // Userinfo in front of an allowed host is refused too: no credential tricks.
    assert!(refused(&s, "http://user@api.acme.com/"));
}

#[test]
fn ip_literals_and_loopback_are_refused_unless_named() {
    let s = NetworkScope::new().with_package("p", ["*"]);
    for attack in [
        "http://127.0.0.1/",
        "http://2130706433/",
        "http://0x7f.0.0.1/",
        "http://0177.0.0.1/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/",
        "http://8.8.8.8/",
        "http://localhost/",
        "http://localhost./",
        "http://printer.local/",
        "http://intranet/",
    ] {
        assert!(refused(&s, attack), "{attack} must be refused under `*`");
    }
    assert!(s.check_url(&url("https://example.org/")).is_ok());

    let named = NetworkScope::new().with_package("p", ["127.0.0.1", "localhost"]);
    assert!(named.check_url(&url("http://127.0.0.1:8080/")).is_ok());
    // Every IPv4 spelling the URL parser knows is the same literal.
    assert!(named.check_url(&url("http://2130706433/")).is_ok());
    assert!(named.check_url(&url("http://localhost/")).is_ok());
    assert!(refused(&named, "http://127.0.0.2/"));
}

#[test]
fn idn_hosts_match_their_punycode_declaration() {
    let s = NetworkScope::new().with_package("p", ["xn--bcher-kva.example"]);
    assert!(s.check_url(&url("https://bücher.example/")).is_ok());
    assert!(s.check_url(&url("https://BÜCHER.example/")).is_ok());
    assert!(refused(&s, "https://bucher.example/"));
}

#[test]
fn a_package_without_a_declaration_gets_no_network() {
    let s = NetworkScope::new().with_package("silent.pkg", Vec::<String>::new());
    assert!(refused(&s, "https://example.com/"));
    assert!(refused(&s, "https://api.acme.com/"));
}

#[test]
fn invalid_granted_entries_allow_nothing() {
    let s = NetworkScope::new().with_package("p", ["evil.com/path", "a*.b.com", "*.1.2.3.4"]);
    assert!(refused(&s, "https://evil.com/"));
    assert!(refused(&s, "https://ab.b.com/"));
    assert!(refused(&s, "https://1.2.3.4/"));
}

#[test]
fn a_closed_scope_refuses_everything() {
    let s = NetworkScope::closed("the run's skills could not be read").with_package("p", ["*"]);
    let err = s.check_url(&url("https://example.com/")).unwrap_err();
    assert!(err.to_string().contains("could not be read"));
}

#[test]
fn approved_hosts_are_exact() {
    let s = scope().with_approved(hosts_of(&NetTargets::Urls(vec![url(
        "https://one.example.com/a",
    )])));
    assert!(s.check_url(&url("https://one.example.com/b")).is_ok());
    assert!(refused(&s, "https://two.example.com/"));
    assert!(refused(&s, "https://x.one.example.com/"));
}

#[test]
fn non_http_urls_are_judged_by_their_host() {
    let s = scope();
    assert!(s.check_url(&url("ssh://API.acme.com/repo.git")).is_ok());
    assert!(refused(&s, "git://evil.com/repo.git"));
    assert!(refused(&s, "file:///etc/passwd"));
    assert!(refused(&s, "mailto:a@api.acme.com"));
}

#[test]
fn confinement_lists_every_allowed_pattern() {
    let s = scope().with_approved(hosts_of(&NetTargets::url("https://one.example.com/")));
    assert_eq!(
        s.confinement(),
        ["*.cdn.acme.com", "api.acme.com", "one.example.com"]
    );
    assert!(
        NetworkScope::closed("x")
            .with_package("p", ["*"])
            .confinement()
            .is_empty()
    );
    assert_eq!(NetTargets::url("not a url"), NetTargets::Unknown);
}
