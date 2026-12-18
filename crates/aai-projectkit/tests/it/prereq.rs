use crate::fixture::write_repo;
use aai_projectkit::prereq::{ProbeOutcome, at_least, version_in};
use aai_projectkit::{GitFacts, HostOs, Prober, check_prerequisites, detect_project};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;

/// Answers probes from a script and records what was asked.
#[derive(Default)]
pub struct Scripted {
    pub answers: HashMap<String, ProbeOutcome>,
    pub asked: Mutex<Vec<String>>,
}

impl Scripted {
    pub fn with(pairs: &[(&str, &str)]) -> Self {
        let mut s = Self::default();
        for (k, v) in pairs {
            s.answers.insert(
                k.to_string(),
                ProbeOutcome::Ran {
                    ok: true,
                    text: v.to_string(),
                },
            );
        }
        s
    }
}

#[async_trait]
impl Prober for Scripted {
    async fn probe(&self, program: &'static str, args: &'static [&'static str]) -> ProbeOutcome {
        let key = format!("{program} {}", args.join(" "));
        self.asked.lock().unwrap().push(key.clone());
        self.answers
            .get(&key)
            .cloned()
            .unwrap_or(ProbeOutcome::NotFound)
    }
}

fn detection() -> aai_projectkit::Detection {
    let dir = tempfile::tempdir().unwrap();
    write_repo(dir.path());
    detect_project(dir.path(), &GitFacts::default(), HostOs::Windows).unwrap()
}

#[test]
fn versions_compare_numerically() {
    assert_eq!(
        version_in("rustc 1.89.0 (29483883e 2025-08-04)").as_deref(),
        Some("1.89.0")
    );
    assert_eq!(version_in("v22.11.0").as_deref(), Some("22.11.0"));
    assert!(at_least("1.100.1", "1.89"));
    assert!(!at_least("1.88.0", "1.89"));
    assert!(at_least("22.0.0", "22"));
}

#[tokio::test]
async fn everything_present_is_ok() {
    let d = detection();
    let p = Scripted::with(&[
        ("rustc --version", "rustc 1.92.0 (abc 2026-01-01)"),
        ("cargo clippy --version", "clippy 0.1.92"),
        ("cargo fmt --version", "rustfmt 1.8.0-stable"),
        (
            "dotnet --list-sdks",
            "6.0.400 [C:\\dotnet\\sdk]\n8.0.404 [C:\\dotnet\\sdk]",
        ),
        ("node --version", "v24.1.0"),
        ("pwsh --version", "PowerShell 7.5.1"),
        ("git --version", "git version 2.50.0.windows.1"),
        ("winget --version", "v1.11.400"),
    ]);
    let r = check_prerequisites("example/sample", &d.profile, &d.plan, &p).await;
    assert!(r.missing().next().is_none(), "{:#?}", r.items);
    let ids: Vec<&str> = r.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "rust",
            "rust-clippy",
            "rust-rustfmt",
            "dotnet-sdk-8",
            "node",
            "pwsh",
            "git"
        ]
    );
    let dotnet = r.items.iter().find(|i| i.id == "dotnet-sdk-8").unwrap();
    assert_eq!(dotnet.found.as_deref(), Some("8.0.404"));
    assert_eq!(dotnet.required.as_deref(), Some("8.0.x"));
    assert_eq!(r.winget_available, cfg!(windows));
    // Only fixed probes were asked.
    for asked in p.asked.lock().unwrap().iter() {
        assert!(
            aai_projectkit::prereq::PROBES
                .iter()
                .any(|(prog, args)| format!("{prog} {}", args.join(" ")) == *asked),
            "{asked}"
        );
    }
}

#[tokio::test]
async fn missing_and_old_tools_are_reported_in_plain_words() {
    let d = detection();
    let p = Scripted::with(&[
        ("rustc --version", "rustc 1.80.0 (abc 2024-07-01)"),
        ("cargo clippy --version", "clippy 0.1.80"),
        ("dotnet --list-sdks", "6.0.400 [C:\\dotnet\\sdk]"),
        ("git --version", "git version 2.50.0"),
    ]);
    let r = check_prerequisites("example/sample", &d.profile, &d.plan, &p).await;
    let msg = |id: &str| {
        r.items
            .iter()
            .find(|i| i.id == id)
            .map(|i| (i.ok, i.message.clone()))
            .unwrap()
    };
    assert_eq!(
        msg("rust"),
        (
            false,
            "Rust 1.89 or newer is needed; this computer has 1.80.0".into()
        )
    );
    assert_eq!(
        msg("dotnet-sdk-8"),
        (
            false,
            ".NET 8 SDK is needed; this computer has 6.0.400".into()
        )
    );
    assert_eq!(
        msg("node"),
        (false, "Node.js is not installed (not found on PATH)".into())
    );
    assert_eq!(
        msg("pwsh"),
        (
            false,
            "PowerShell 7 (pwsh) is not installed (not found on PATH)".into()
        )
    );
    assert_eq!(msg("rust-rustfmt").0, false);
    assert!(msg("git").0);
    assert!(
        r.items
            .iter()
            .find(|i| i.id == "node")
            .unwrap()
            .needed_by
            .contains("example/sample")
    );
    assert!(!r.winget_available);
}

#[tokio::test]
async fn a_pinned_toolchain_that_is_not_installed_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        crate::fixture::package("solo"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.100.1\"\n",
    )
    .unwrap();
    let d = detect_project(dir.path(), &GitFacts::default(), HostOs::Windows).unwrap();
    assert_eq!(
        d.profile
            .toolchains
            .rust_toolchain
            .as_ref()
            .unwrap()
            .source
            .to_string(),
        "rust-toolchain.toml:2"
    );
    let p = Scripted::with(&[
        ("rustc --version", "rustc 1.92.0"),
        (
            "rustup toolchain list",
            "stable-x86_64-pc-windows-msvc (default)",
        ),
    ]);
    let r = check_prerequisites("solo", &d.profile, &d.plan, &p).await;
    let rust = r.items.iter().find(|i| i.id == "rust").unwrap();
    assert!(!rust.ok);
    assert!(rust.message.contains("pins Rust 1.100.1"));
}

#[tokio::test]
async fn the_system_prober_refuses_anything_but_the_fixed_probes() {
    let out = aai_projectkit::SystemProber::default()
        .probe("cargo", &["build"])
        .await;
    assert!(matches!(out, ProbeOutcome::Failed(m) if m.contains("not one of the fixed probes")));
}
