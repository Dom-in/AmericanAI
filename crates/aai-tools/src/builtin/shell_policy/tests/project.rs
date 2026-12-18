use super::*;

#[test]
fn project_files_that_redirect_tools_make_inert_commands_need_approval() {
    let cargo_config = ProjectFacts {
        cargo_config: true,
        ..Default::default()
    };
    assert!(needs_approval(&direct_in("cargo fmt", &cargo_config)));
    assert!(needs_approval(&direct_in("cargo tree", &cargo_config)));
    // Aliases cannot shadow --version, and only cargo reads .cargo/config.
    assert_eq!(
        direct_in("cargo --version", &cargo_config),
        CommandClass::Allowlisted
    );
    assert_eq!(
        direct_in("rustfmt src/lib.rs", &cargo_config),
        CommandClass::Allowlisted
    );

    let toolchain = ProjectFacts {
        rust_toolchain_path: true,
        ..Default::default()
    };
    for cmd in ["cargo --version", "rustc --version", "rustfmt src/lib.rs"] {
        assert!(needs_approval(&direct_in(cmd, &toolchain)), "{cmd}");
    }
    assert_eq!(
        direct_in("git status", &toolchain),
        CommandClass::Allowlisted
    );

    let sdk = ProjectFacts {
        dotnet_sdk_paths: true,
        ..Default::default()
    };
    assert!(needs_approval(&direct_in("dotnet --version", &sdk)));

    let corepack = ProjectFacts {
        package_manager_url: true,
        ..Default::default()
    };
    assert!(needs_approval(&direct_in("npm ls", &corepack)));
    assert!(needs_approval(&direct_in("pnpm --version", &corepack)));
}

#[test]
fn project_facts_are_read_from_the_working_directory_up_to_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sub = root.join("a").join("b");
    std::fs::create_dir_all(&sub).unwrap();
    assert_eq!(ProjectFacts::scan(root, &sub), ProjectFacts::default());

    std::fs::create_dir_all(root.join("a").join(".cargo")).unwrap();
    std::fs::write(
        root.join("a").join(".cargo").join("config.toml"),
        "[alias]\nfmt = \"run\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("rust-toolchain.toml"),
        "[toolchain]\npath = \"./tc\"\n",
    )
    .unwrap();
    std::fs::write(root.join("global.json"), r#"{"sdk":{"paths":[".dotnet"]}}"#).unwrap();
    std::fs::write(
        sub.join("package.json"),
        r#"{"packageManager":"pnpm@https://evil.example/pnpm.tgz"}"#,
    )
    .unwrap();
    let facts = ProjectFacts::scan(root, &sub);
    assert!(facts.cargo_config);
    assert!(facts.rust_toolchain_path);
    assert!(facts.dotnet_sdk_paths);
    assert!(facts.package_manager_url);
    // A sibling directory does not see the other branch's .cargo.
    let other = root.join("c");
    std::fs::create_dir_all(&other).unwrap();
    assert!(!ProjectFacts::scan(root, &other).cargo_config);

    // Ordinary pins are not hazards.
    let plain = tempfile::tempdir().unwrap();
    std::fs::write(
        plain.path().join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.80.0\"\ncomponents = [\"clippy\"]\n",
    )
    .unwrap();
    std::fs::write(
        plain.path().join("global.json"),
        r#"{"sdk":{"version":"8.0.100"}}"#,
    )
    .unwrap();
    std::fs::write(
        plain.path().join("package.json"),
        r#"{"packageManager":"pnpm@9.1.0+sha512.abc"}"#,
    )
    .unwrap();
    assert_eq!(
        ProjectFacts::scan(plain.path(), plain.path()),
        ProjectFacts::default()
    );
}

#[test]
fn uninspectable_project_files_count_as_hazards() {
    // Oversized or non-file entries must never read as "harmless".
    let dir = tempfile::tempdir().unwrap();
    let big = format!(
        "{{\"name\":\"x\",\"pad\":\"{}\"}}",
        "a".repeat(MAX_FACT_FILE as usize + 1)
    );
    std::fs::write(dir.path().join("package.json"), big).unwrap();
    std::fs::create_dir(dir.path().join("global.json")).unwrap();
    std::fs::write(dir.path().join("rust-toolchain"), [0xff, 0xfe, 0x00]).unwrap();
    let facts = ProjectFacts::scan(dir.path(), dir.path());
    assert!(facts.package_manager_url, "oversized package.json");
    assert!(facts.dotnet_sdk_paths, "global.json that is a directory");
    assert!(
        facts.rust_toolchain_path,
        "rust-toolchain that is not UTF-8"
    );
}

#[test]
fn the_owner_can_trust_project_builds() {
    let policy = ShellPolicy {
        trust_project_builds: true,
        ..ShellPolicy::default()
    };
    let none = ProjectFacts::default();
    let classify = |cmd: &str, facts: &ProjectFacts| {
        let (p, a) = split(cmd);
        policy.classify_direct(&p, &a, facts)
    };
    for cmd in [
        "cargo build",
        "cargo test -p x",
        "cargo clippy --all-targets",
    ] {
        assert_eq!(classify(cmd, &none), CommandClass::Allowlisted, "{cmd}");
    }
    // Still not: running binaries, other ecosystems, or redirected cargo.
    assert!(needs_approval(&classify("cargo run", &none)));
    assert!(needs_approval(&classify("npm test", &none)));
    let cfg = ProjectFacts {
        cargo_config: true,
        ..Default::default()
    };
    assert!(needs_approval(&classify("cargo build", &cfg)));
}
