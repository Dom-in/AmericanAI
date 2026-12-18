use super::*;

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn strict() -> NetworkPolicy {
    NetworkPolicy::default()
}

fn blocked(s: &str) -> BlockReason {
    check_url(&u(s), &strict()).expect_err(s)
}

#[test]
fn public_addresses_pass() {
    for s in [
        "http://93.184.216.34/",
        "https://example.com/a?b=c",
        "https://[2606:2800:220:1:248:1893:25c8:1946]/",
        "http://8.8.8.8:80/",
    ] {
        assert_eq!(check_url(&u(s), &strict()), Ok(()), "{s}");
    }
}

#[test]
fn loopback_is_blocked_in_every_spelling() {
    for s in [
        "http://127.0.0.1/",
        "http://127.1.2.3/",
        "http://localhost/",
        "http://LOCALHOST./",
        "http://foo.localhost/",
        "http://[::1]/",
        "http://2130706433/", // decimal
        "http://0x7f000001/", // hex
        "http://0x7f.1/",     // mixed short form
        "http://0177.0.0.1/", // octal
    ] {
        assert_eq!(blocked(s), BlockReason::Loopback, "{s}");
    }
}

#[test]
fn private_ranges_are_blocked() {
    for s in [
        "http://10.0.0.1/",
        "http://10.255.255.255/",
        "http://172.16.0.1/",
        "http://172.31.255.254/",
        "http://192.168.1.1/",
    ] {
        assert_eq!(blocked(s), BlockReason::Private, "{s}");
    }
    // Just outside 172.16/12.
    assert_eq!(check_url(&u("http://172.32.0.1/"), &strict()), Ok(()));
    assert_eq!(check_url(&u("http://172.15.0.1/"), &strict()), Ok(()));
    for s in [
        "http://[fc00::1]/",
        "http://[fd12:3456:789a::1]/",
        "http://[fec0::1]/",
    ] {
        assert_eq!(blocked(s), BlockReason::Private, "{s}");
    }
}

#[test]
fn link_local_cgnat_multicast_unspecified_broadcast() {
    assert_eq!(blocked("http://169.254.1.1/"), BlockReason::LinkLocal);
    assert_eq!(blocked("http://[fe80::1]/"), BlockReason::LinkLocal);
    assert_eq!(blocked("http://100.64.0.1/"), BlockReason::Cgnat);
    assert_eq!(blocked("http://100.127.255.254/"), BlockReason::Cgnat);
    assert_eq!(check_url(&u("http://100.128.0.1/"), &strict()), Ok(()));
    assert_eq!(blocked("http://224.0.0.1/"), BlockReason::Multicast);
    assert_eq!(blocked("http://239.255.255.250/"), BlockReason::Multicast);
    assert_eq!(blocked("http://[ff02::1]/"), BlockReason::Multicast);
    assert_eq!(blocked("http://0.0.0.0/"), BlockReason::Unspecified);
    assert_eq!(blocked("http://0.1.2.3/"), BlockReason::Unspecified);
    assert_eq!(blocked("http://[::]/"), BlockReason::Unspecified);
    assert_eq!(blocked("http://255.255.255.255/"), BlockReason::Broadcast);
    assert_eq!(blocked("http://240.0.0.1/"), BlockReason::Reserved);
    assert_eq!(blocked("http://198.18.0.1/"), BlockReason::Reserved);
    assert_eq!(blocked("http://192.0.2.1/"), BlockReason::Documentation);
    assert_eq!(blocked("http://[2001:db8::1]/"), BlockReason::Documentation);
}

#[test]
fn ipv4_mapped_and_transition_addresses_are_blocked() {
    assert_eq!(
        blocked("http://[::ffff:127.0.0.1]/"),
        BlockReason::Ipv4Mapped
    );
    assert_eq!(
        blocked("http://[::ffff:10.0.0.1]/"),
        BlockReason::Ipv4Mapped
    );
    // Even a mapped public address: mapped form is refused outright.
    assert_eq!(blocked("http://[::ffff:8.8.8.8]/"), BlockReason::Ipv4Mapped);
    assert_eq!(
        blocked("http://[::7f00:1]/"),
        BlockReason::TransitionAddress
    );
    assert_eq!(
        blocked("http://[64:ff9b::7f00:1]/"),
        BlockReason::TransitionAddress
    );
    assert_eq!(
        blocked("http://[2002:7f00:1::1]/"),
        BlockReason::TransitionAddress
    );
    assert_eq!(
        blocked("http://[2001:0:4136:e378:8000:63bf:3fff:fdd2]/"),
        BlockReason::TransitionAddress
    );
}

#[test]
fn cloud_metadata_is_blocked_by_address_and_name() {
    for s in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.170.2/",
        "http://100.100.100.200/",
        "http://192.0.0.192/",
        "http://[fd00:ec2::254]/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://Metadata.Google.Internal./",
    ] {
        assert_eq!(blocked(s), BlockReason::CloudMetadata, "{s}");
    }
}

#[test]
fn schemes_credentials_and_ports() {
    assert_eq!(
        blocked("ftp://example.com/"),
        BlockReason::Scheme("ftp".into())
    );
    assert_eq!(
        blocked("file:///etc/passwd"),
        BlockReason::Scheme("file".into())
    );
    assert_eq!(
        blocked("gopher://example.com/"),
        BlockReason::Scheme("gopher".into())
    );
    assert_eq!(
        blocked("data:text/plain,hi"),
        BlockReason::Scheme("data".into())
    );
    assert_eq!(
        blocked("javascript:alert(1)"),
        BlockReason::Scheme("javascript".into())
    );
    assert_eq!(
        blocked("http://user:pass@example.com/"),
        BlockReason::Credentials
    );
    assert_eq!(
        blocked("http://user@example.com/"),
        BlockReason::Credentials
    );
    assert_eq!(blocked("http://example.com:8080/"), BlockReason::Port(8080));
    assert_eq!(blocked("http://example.com:22/"), BlockReason::Port(22));
    assert_eq!(
        blocked("https://example.com:6379/"),
        BlockReason::Port(6379)
    );
    let with_port = NetworkPolicy {
        extra_ports: vec![8080],
        ..NetworkPolicy::default()
    };
    assert_eq!(
        check_url(&u("http://example.com:8080/"), &with_port),
        Ok(())
    );
    assert_eq!(
        check_url(&u("http://example.com:8081/"), &with_port),
        Err(BlockReason::Port(8081))
    );
}

#[test]
fn internal_hostnames_are_blocked() {
    for s in [
        "http://intranet/",
        "http://db.internal/",
        "http://printer.local/",
        "http://nas.lan/",
        "http://router.home.arpa/",
    ] {
        assert_eq!(blocked(s), BlockReason::InternalHostname, "{s}");
    }
}

#[test]
fn loopback_switch_permits_loopback_only() {
    let p = NetworkPolicy::loopback_for_tests();
    assert_eq!(check_url(&u("http://127.0.0.1:4567/"), &p), Ok(()));
    assert_eq!(check_url(&u("http://localhost:4567/"), &p), Ok(()));
    assert_eq!(check_url(&u("http://[::1]:4567/"), &p), Ok(()));
    assert_eq!(
        check_url(&u("http://10.0.0.1/"), &p),
        Err(BlockReason::Private)
    );
    assert_eq!(
        check_url(&u("http://169.254.169.254/"), &p),
        Err(BlockReason::CloudMetadata)
    );
    assert_eq!(
        check_url(&u("http://[::ffff:127.0.0.1]/"), &p),
        Err(BlockReason::Ipv4Mapped)
    );
    assert_eq!(
        check_url(&u("http://0.0.0.0/"), &p),
        Err(BlockReason::Unspecified)
    );
    assert_eq!(
        check_url(&u("http://user:pw@127.0.0.1/"), &p),
        Err(BlockReason::Credentials)
    );
    assert_eq!(
        check_url(&u("file:///c:/x"), &p),
        Err(BlockReason::Scheme("file".into()))
    );
}

struct Fixed(Vec<IpAddr>);

#[async_trait]
impl Resolver for Fixed {
    async fn resolve(&self, _host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn names_resolving_to_blocked_addresses_are_refused() {
    let cases: Vec<(IpAddr, BlockReason)> = vec![
        ("127.0.0.1".parse().unwrap(), BlockReason::Loopback),
        ("10.1.2.3".parse().unwrap(), BlockReason::Private),
        (
            "169.254.169.254".parse().unwrap(),
            BlockReason::CloudMetadata,
        ),
        ("100.64.0.9".parse().unwrap(), BlockReason::Cgnat),
        ("::1".parse().unwrap(), BlockReason::Loopback),
        (
            "::ffff:192.168.0.1".parse().unwrap(),
            BlockReason::Ipv4Mapped,
        ),
        ("fe80::1".parse().unwrap(), BlockReason::LinkLocal),
        ("0.0.0.0".parse().unwrap(), BlockReason::Unspecified),
    ];
    for (ip, want) in cases {
        let err = resolve_and_check(
            &u("https://innocent.example.com/"),
            &strict(),
            &Fixed(vec![ip]),
        )
        .await
        .unwrap_err();
        match err {
            BrowserError::Blocked { reason, .. } => assert_eq!(reason, want, "{ip}"),
            other => panic!("expected Blocked for {ip}, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn one_blocked_record_among_public_ones_rejects_the_name() {
    let r = Fixed(vec![
        "93.184.216.34".parse().unwrap(),
        "10.0.0.5".parse().unwrap(),
    ]);
    let err = resolve_and_check(&u("https://mixed.example.com/"), &strict(), &r)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        BrowserError::Blocked {
            reason: BlockReason::Private,
            ..
        }
    ));
}

#[tokio::test]
async fn public_resolution_is_pinned_with_the_url_port() {
    let r = Fixed(vec!["93.184.216.34".parse().unwrap()]);
    let t = resolve_and_check(&u("https://example.com/x"), &strict(), &r)
        .await
        .unwrap();
    assert_eq!(t.addrs, vec!["93.184.216.34:443".parse().unwrap()]);
    assert!(!t.ip_literal);
    let empty = resolve_and_check(&u("https://example.com/x"), &strict(), &Fixed(vec![]))
        .await
        .unwrap_err();
    assert!(matches!(
        empty,
        BrowserError::Blocked {
            reason: BlockReason::NoAddresses,
            ..
        }
    ));
}
