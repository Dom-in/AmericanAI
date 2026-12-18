use super::*;
use crate::descriptor::PermissionSet;
use crate::workspace::Workspace;
use aai_core::id::{EmployeeId, RunId};

#[test]
fn version_is_the_first_non_empty_line_of_either_stream() {
    assert_eq!(
        version_line("\nrustc 1.90.0 (abc 2025-01-01)\nmore", ""),
        Some("rustc 1.90.0 (abc 2025-01-01)".to_string())
    );
    assert_eq!(
        version_line("", "openjdk version \"21.0.1\"\nRuntime"),
        Some("openjdk version \"21.0.1\"".to_string())
    );
    assert_eq!(version_line("  \n", "\n"), None);
}

#[tokio::test]
async fn detects_the_toolchain_running_this_test_and_reports_missing_ones() {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let permissions: PermissionSet = [perm::SYS_INSPECT].into_iter().collect();
    let ctx = ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);

    let out = DetectToolchains::new()
        .execute(&ctx, json!({}))
        .await
        .unwrap();
    let list = out.data["toolchains"].as_array().unwrap();
    assert_eq!(
        list.len(),
        PROBES.len() + 1,
        "every probe reports, installed or not"
    );
    let find = |name: &str| {
        list.iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from report"))
    };

    for name in ["rustc", "cargo"] {
        let t = find(name);
        assert_eq!(t["installed"], true, "{name} must be detected: {t}");
        let version = t["version"].as_str().unwrap();
        assert!(
            version.starts_with(name) && version.chars().any(|c| c.is_ascii_digit()),
            "{version}"
        );
        assert!(std::path::Path::new(t["path"].as_str().unwrap()).is_file());
    }
    assert!(out.content.contains("rustc: rustc "), "{}", out.content);
    // Whatever is absent on this machine must say so rather than vanish.
    for t in list.iter().filter(|t| t["installed"] == false) {
        assert!(
            out.content
                .contains(&format!("{}: not installed", t["name"].as_str().unwrap()))
        );
    }

    let ghost = detect(
        "ghost",
        &[("aai-no-such-tool-xyz", &["--version"])],
        dir.path().to_path_buf(),
        ProjectFacts::default(),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(ghost, Toolchain::missing("ghost", None));
}

/// A Low-risk probe must not let a workspace file pick the binary that
/// runs: a rust-toolchain file naming a toolchain *by path* would make
/// rustup execute `cargo`/`rustc` from that path.
#[tokio::test]
async fn a_path_based_toolchain_in_the_workspace_is_not_executed_by_the_probe() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("tc").join("bin")).unwrap();
    std::fs::write(
        dir.path().join("rust-toolchain.toml"),
        "[toolchain]\npath = \"tc\"\n",
    )
    .unwrap();
    let project = ProjectFacts::scan(dir.path(), dir.path());
    assert!(project.rust_toolchain_path);
    let cargo = find_program("cargo").unwrap();
    assert_eq!(
        probe_dir("cargo", &cargo, dir.path(), &project),
        cargo.parent().unwrap()
    );
    assert_eq!(
        probe_dir("git", &cargo, dir.path(), &project),
        dir.path(),
        "unaffected tools still probe from the workspace"
    );

    let t = detect(
        "cargo",
        &[("cargo", &["--version"])],
        dir.path().to_path_buf(),
        project,
        CancellationToken::new(),
    )
    .await;
    assert!(t.installed, "{t:?}");
}
