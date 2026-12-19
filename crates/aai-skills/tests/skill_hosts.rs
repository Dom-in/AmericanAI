//! Network hosts have one source: the package's requested permissions.
//! `metadata.network-hosts` feeds them for a bare skill folder, and is checked
//! against them for a package with a manifest. What the owner grants from them
//! is what FG-13 enforces (see aai-workforce's `skill_network` tests).

mod common;

use aai_skills::{FindingKind, Severity};
use common::*;

#[tokio::test]
async fn a_bare_skill_requests_the_hosts_it_names() {
    let env = env().await;
    let folder = write_skill(
        &env.fixtures(),
        "fetcher",
        "Fetch the Acme status page. Use when asked about Acme's status.",
        "metadata:\n  network-hosts: \"API.acme.com, *.status.acme.com bad/host\"\n",
        "Read the status page and summarise it.",
    );
    let staged = env.svc.stage_folder(&folder).await.unwrap();
    assert!(staged.inferred);
    let hosts: Vec<&str> = staged
        .requested
        .network_hosts
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(hosts, ["*.status.acme.com", "api.acme.com"]);
    assert!(
        staged
            .scan
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::PermissionMismatch && f.message.contains("bad/host")),
        "{:#?}",
        staged.scan.findings
    );

    // Approved as requested: the grant holds exactly those hosts.
    let approved = approve_all(&env.svc, &staged).await;
    assert_eq!(
        approved.granted.unwrap().network_hosts,
        staged.requested.network_hosts
    );
}

#[tokio::test]
async fn a_skill_naming_a_host_its_manifest_does_not_request_is_reported() {
    let env = env().await;
    let dir = write_package(
        &env.fixtures(),
        "pkg",
        &PackageSpec {
            permissions: "network_hosts = [\"*.acme.com\"]",
            ..PackageSpec::default()
        },
    );
    write_file(
        &dir,
        "skills/review/SKILL.md",
        skill_md(
            "review",
            "Use when you need to review.",
            "metadata:\n  network-hosts: \"api.acme.com evil.example\"\n",
            "Review things carefully.",
        ),
    );
    let staged = env.svc.stage_folder(&dir).await.unwrap();
    let mismatches: Vec<&str> = staged
        .scan
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::PermissionMismatch && f.message.contains("network host"))
        .map(|f| {
            assert_eq!(f.severity, Severity::Medium);
            f.message.as_str()
        })
        .collect();
    // Covered by `*.acme.com`: fine. Not requested at all: reported.
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert!(mismatches[0].contains("evil.example"));
    assert!(!staged.requested.network_hosts.contains("evil.example"));
}
