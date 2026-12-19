use super::*;

fn list(entries: &[&str]) -> HostAllowlist {
    let (l, rejected) = HostAllowlist::parse(entries);
    assert!(rejected.is_empty(), "{rejected:?}");
    l
}

#[test]
fn hosts_are_normalised() {
    assert_eq!(
        Host::parse(" API.Example.COM. ").unwrap(),
        Host::Name("api.example.com".into())
    );
    assert_eq!(
        Host::parse("[::1]").unwrap(),
        Host::Ip("::1".parse().unwrap())
    );
    assert_eq!(
        Host::parse("10.0.0.1").unwrap(),
        Host::Ip("10.0.0.1".parse().unwrap())
    );
    assert_eq!(
        Host::parse("xn--bcher-kva.example").unwrap().to_string(),
        "xn--bcher-kva.example"
    );
    assert_eq!(
        Host::parse("[2001:db8::1]").unwrap().to_string(),
        "[2001:db8::1]"
    );
}

#[test]
fn malformed_and_tricky_hosts_are_refused() {
    let long_label = "a".repeat(64);
    let long_name = format!("{}.com", "a.".repeat(130));
    for bad in [
        "",
        " ",
        ".",
        "allowed.com@evil.com",
        "user:pw@allowed.com",
        "allowed.com:443",
        "allowed.com/path",
        "allowed.com\\evil.com",
        "allowed.com..",
        "a..b.com",
        "-a.com",
        "a-.com",
        "bücher.example",
        "\u{0430}llowed.com",
        "allowed.com%2eevil.com",
        "allowed.com evil.com",
        "allowed.com\0",
        "[not-ip]",
        "1.2.3",
        "0x7f.1",
        "evil.0x1",
        "2130706433",
        long_label.as_str(),
        long_name.as_str(),
    ] {
        assert!(Host::parse(bad).is_err(), "{bad:?} should be refused");
    }
}

#[test]
fn exact_patterns_match_only_that_host() {
    let l = list(&["api.example.com"]);
    assert!(l.check("api.example.com").is_ok());
    assert!(l.check("API.EXAMPLE.COM.").is_ok());
    for other in [
        "example.com",
        "x.api.example.com",
        "api.example.com.evil.com",
        "evilapi.example.com",
        "api.example.co",
        "api-example.com",
    ] {
        assert!(l.check(other).is_err(), "{other}");
    }
}

#[test]
fn subdomain_wildcards_need_a_dot_boundary_and_skip_the_apex() {
    let l = list(&["*.example.com"]);
    assert!(l.check("a.example.com").is_ok());
    assert!(l.check("a.b.example.com").is_ok());
    assert!(l.check("example.com").is_err());
    assert!(l.check("evilexample.com").is_err());
    assert!(l.check("example.com.evil.com").is_err());
    assert!(l.check("a.example.com.evil.com").is_err());
}

#[test]
fn wildcards_never_cover_ip_literals_or_local_names() {
    let any = list(&["*"]);
    assert!(any.check("example.org").is_ok());
    for local in [
        "127.0.0.1",
        "10.1.2.3",
        "[::1]",
        "8.8.8.8",
        "localhost",
        "LOCALHOST.",
        "printer.local",
        "db.internal",
        "nas.home.arpa",
        "router.lan",
        "intranet",
        "x.localhost",
    ] {
        assert!(any.check(local).is_err(), "* must not cover {local}");
    }
    let sub = list(&["*.internal"]);
    assert!(sub.check("db.internal").is_err());
}

#[test]
fn ip_literals_and_local_names_are_allowed_only_when_named() {
    let l = list(&["127.0.0.1", "[::1]", "localhost", "192.168.1.20"]);
    assert!(l.check("127.0.0.1").is_ok());
    assert!(l.check("[::1]").is_ok());
    assert!(l.check("::1").is_ok());
    assert!(l.check("localhost").is_ok());
    assert!(l.check("192.168.1.20").is_ok());
    assert!(l.check("192.168.1.21").is_err());
    assert!(l.check("127.0.0.2").is_err());
    // An IPv4-mapped IPv6 spelling is a different literal and is not covered.
    assert!(l.check("[::ffff:127.0.0.1]").is_err());
}

#[test]
fn empty_list_allows_nothing() {
    let l = HostAllowlist::none();
    assert!(l.is_empty());
    assert!(l.check("example.com").is_err());
}

#[test]
fn bad_patterns_are_reported_and_allow_nothing() {
    let (l, rejected) =
        HostAllowlist::parse(["a*.example.com", "*.1.2.3.4", "**", "*.", "ok.example.com"]);
    assert_eq!(rejected.len(), 4, "{rejected:?}");
    assert_eq!(l.patterns().len(), 1);
    assert!(l.check("ok.example.com").is_ok());
    assert!(l.check("a.example.com").is_err());
}

#[test]
fn approved_hosts_can_be_added_exactly() {
    let mut l = HostAllowlist::none();
    l.allow_exact(Host::parse("one.example.com").unwrap());
    l.allow_exact(Host::parse("one.example.com").unwrap());
    assert_eq!(l.patterns().len(), 1);
    assert!(l.check("one.example.com").is_ok());
    assert!(l.check("two.example.com").is_err());
}
