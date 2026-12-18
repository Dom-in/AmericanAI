use crate::fixture::{subjects, write_repo};
use aai_projectkit::profile::{CommitStyle, NodeManager, ScopeRule};
use aai_projectkit::{GitFacts, HostOs, detect_project};

fn facts() -> GitFacts {
    GitFacts {
        remote_default_branch: Some("main".into()),
        recent_subjects: subjects(),
        head_commit: Some("abc".into()),
        notes: Vec::new(),
    }
}

#[test]
fn toolchains_and_languages_are_detected() {
    let dir = tempfile::tempdir().unwrap();
    write_repo(dir.path());
    let d = detect_project(dir.path(), &facts(), HostOs::Windows).unwrap();
    let t = &d.profile.toolchains;
    let cargo = t.cargo.as_ref().unwrap();
    assert!(cargo.is_workspace);
    assert_eq!(
        cargo.members, 4,
        "crates/* minus the excluded crate, plus tools/sample-cli"
    );
    assert_eq!(cargo.rust_version.as_deref(), Some("1.89"));
    let dotnet = t.dotnet.as_ref().unwrap();
    assert_eq!(dotnet.project_count, 2);
    assert_eq!(dotnet.target_frameworks, vec!["net8.0", "netstandard2.0"]);
    assert_eq!(t.node.len(), 1, "node_modules is not walked");
    assert_eq!(t.node[0].dir, "content/web");
    assert_eq!(t.node[0].manager, NodeManager::Pnpm);
    assert_eq!(t.node[0].engines_node.as_deref(), Some(">=22"));
    assert_eq!(t.lua_files, 2);
    assert_eq!(t.powershell_scripts, 1);
    assert_eq!(t.python.as_ref().unwrap().py_files, 1);
    assert_eq!(t.docker, vec!["docker/Dockerfile"]);
    for l in [
        "Rust",
        "C# / .NET",
        "JavaScript / Node",
        "Lua",
        "Python",
        "PowerShell",
        "Docker",
    ] {
        assert!(t.languages().contains(&l), "{l}");
    }
}

#[test]
fn branches_convention_templates_owners_and_licences() {
    let dir = tempfile::tempdir().unwrap();
    write_repo(dir.path());
    let p = detect_project(dir.path(), &facts(), HostOs::Windows)
        .unwrap()
        .profile;
    let cb = p.branches.contribution_branch.as_ref().unwrap();
    assert_eq!(cb.value, "next");
    assert_eq!(cb.source.derived_from(), "derived from CONTRIBUTING.md:16");
    assert_eq!(p.branches.default_branch.as_deref(), Some("main"));
    assert_eq!(p.branches.target_branch(), Some("next"));

    let c = &p.commit_convention;
    assert_eq!(c.style, CommitStyle::Conventional);
    assert_eq!(
        c.template.as_ref().unwrap().value,
        "type(scope): what changed"
    );
    assert_eq!(
        c.example.as_deref(),
        Some("fix(client): keep the seat when a friend joins")
    );
    assert_eq!(c.scope, ScopeRule::Expected);
    assert!(c.types.contains(&"feat".to_string()) && c.types.contains(&"fix".to_string()));
    // The merge prefix is dropped; `client: ...` reads as a type, as git history would.
    assert_eq!(c.history_match_percent, Some(100));
    assert!(c.evidence.iter().any(|e| e.contains("CONTRIBUTING.md:")));

    assert_eq!(p.pr_templates, vec![".github/pull_request_template.md"]);
    let owners = p.codeowners.as_ref().unwrap();
    assert_eq!(owners.rules.len(), 2);
    assert_eq!(owners.rules[1].owners, vec!["@ui-team", "@lead"]);

    let lic = |folder: &str| {
        p.licences
            .iter()
            .find(|l| l.folder == folder)
            .map(|l| l.licence.clone())
    };
    assert_eq!(lic("crates/").as_deref(), Some("AGPL-3.0-or-later"));
    assert_eq!(lic("dotnet/").as_deref(), Some("AGPL-3.0-or-later"));
    assert_eq!(lic("content/").as_deref(), Some("MIT"));
    assert_eq!(lic("sdk/").as_deref(), Some("MIT"));
    assert_eq!(lic("").as_deref(), Some("AGPL-3.0"), "root LICENSE file");

    assert!(
        p.style_rules
            .iter()
            .any(|r| r.value.contains("no CSS gradients in `content/`"))
    );
    assert!(
        p.contribution_rules
            .iter()
            .any(|r| r.value.contains("one change per pull request"))
    );
    let setup: Vec<&str> = p.setup_commands.iter().map(|s| s.value.as_str()).collect();
    assert!(setup.contains(&"git clone https://example.invalid/sample.git"));
    assert!(setup.contains(&"cargo install sample-helper"));
    assert!(
        p.notes.iter().any(|n| n.contains("broken.yml")),
        "{:?}",
        p.notes
    );
}

#[test]
fn freeform_history_without_contributing_is_not_conventional() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        crate::fixture::package("solo"),
    )
    .unwrap();
    let git = GitFacts {
        recent_subjects: ["Add thing", "Fix bug", "Update docs", "Tidy", "More"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        ..GitFacts::default()
    };
    let p = detect_project(dir.path(), &git, HostOs::Linux)
        .unwrap()
        .profile;
    assert_eq!(p.commit_convention.style, CommitStyle::Freeform);
    assert_eq!(p.toolchains.cargo.unwrap().members, 1);
    assert!(p.branches.target_branch().is_none());
    assert!(p.contributing_file.is_none());
}

#[cfg(unix)]
#[test]
fn symlinked_contributing_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("secret.md"),
        "Open pull requests against `leak`.",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        dir.path().join("CONTRIBUTING.md"),
    )
    .unwrap();
    let p = detect_project(dir.path(), &GitFacts::default(), HostOs::Linux)
        .unwrap()
        .profile;
    assert!(p.branches.contribution_branch.is_none());
    assert!(p.notes.iter().any(|n| n.contains("symbolic link")));
}

#[test]
fn missing_folder_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = detect_project(
        &dir.path().join("nope"),
        &GitFacts::default(),
        HostOs::Windows,
    )
    .unwrap_err();
    assert!(err.to_string().contains("not found"));
}

#[tokio::test]
async fn git_facts_read_history_and_origin_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "feat(core): first",
    ]);
    git(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "fix: second",
    ]);
    std::fs::create_dir_all(root.join(".git/refs/remotes/origin")).unwrap();
    std::fs::write(
        root.join(".git/refs/remotes/origin/HEAD"),
        "ref: refs/remotes/origin/dev\n",
    )
    .unwrap();
    let facts = aai_projectkit::read_git_facts(&aai_git::GitCli::new(), root)
        .await
        .unwrap();
    assert_eq!(
        facts.recent_subjects,
        vec!["fix: second", "feat(core): first"]
    );
    assert_eq!(facts.remote_default_branch.as_deref(), Some("dev"));
    assert!(facts.head_commit.is_some());
}

/// Detect a real checkout and print the result: set AAI_PROJECTKIT_REAL_REPO
/// to its folder and run with `--ignored --nocapture`.
#[test]
#[ignore]
fn print_a_real_checkout() {
    let Ok(root) = std::env::var("AAI_PROJECTKIT_REAL_REPO") else {
        return;
    };
    let d = detect_project(
        std::path::Path::new(&root),
        &GitFacts::default(),
        HostOs::current(),
    )
    .unwrap();
    println!("{}", serde_json::to_string_pretty(&d.profile).unwrap());
    for s in &d.plan.steps {
        println!(
            "{} [{:?}] {:?} {:?} {:?} {}",
            s.id, s.trigger, s.enabled, s.env, s.needs_review, s.command
        );
        println!("    {}", s.derived_from().join(", "));
    }
    for s in &d.plan.skipped {
        println!("skipped {}: {} ({})", s.what, s.reason, s.source);
    }
}
