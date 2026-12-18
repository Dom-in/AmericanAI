use super::*;

const FULL: &str = r#"
format = 1
id = "acme.code-tools"
name = "Acme code tools"
version = "1.2.0"
publisher = "Acme Ltd"
license = "MIT"
description = "Review helpers."

[contents]
skills = ["skills/code-review", "./skills\\triage"]
role_templates = ["roles/reviewer.json"]
prompt_packs = ["prompts/pack.md"]

[permissions]
tools = ["fs.read", "Bash(git:*)"]
network_hosts = ["api.github.com", "*.example.com"]
scripts = true

[[permissions.filesystem]]
path = "workspace"
access = "read"
"#;

#[test]
fn parses_a_full_manifest_and_normalises_paths() {
    let m = PackageManifest::parse(FULL).unwrap();
    assert_eq!(m.id, "acme.code-tools");
    assert_eq!(m.semver().unwrap(), Version::new(1, 2, 0));
    assert_eq!(m.contents.skills, ["skills/code-review", "skills/triage"]);
    assert_eq!(m.contents.files().len(), 2);
    assert!(m.permissions.scripts);
    assert!(m.permissions.tools.contains("Bash(git:*)"));
    assert_eq!(
        m.permissions.filesystem.iter().next().unwrap().access,
        FsAccess::Read
    );
}

fn rejected(replace: (&str, &str)) -> String {
    let text = FULL.replace(replace.0, replace.1);
    assert_ne!(text, FULL, "replacement {replace:?} did not apply");
    PackageManifest::parse(&text)
        .expect_err("manifest should be rejected")
        .to_string()
}

#[test]
fn rejects_invalid_manifests_with_reasons() {
    assert!(rejected(("format = 1", "format = 2")).contains("format 2 is not supported"));
    assert!(rejected(("acme.code-tools", "Acme Tools")).contains("lowercase ASCII"));
    assert!(rejected(("acme.code-tools", "acme..tools")).contains("two separators"));
    assert!(rejected(("acme.code-tools", "nul")).contains("reserved Windows device name"));
    assert!(rejected(("1.2.0", "1.2")).contains("not a semantic version"));
    assert!(rejected(("skills/code-review", "../outside")).contains("'..' is not allowed"));
    assert!(rejected(("skills/code-review", "C:/skills")).contains("drive letters"));
    assert!(
        rejected(("./skills\\\\triage", "skills/code-review")).contains("listed more than once")
    );
    assert!(rejected(("api.github.com", "https://api.github.com/x")).contains("not a host name"));
    assert!(
        rejected(("publisher = \"Acme Ltd\"", "publisher = \"\""))
            .contains("publisher must not be empty")
    );
    assert!(rejected(("scripts = true", "scripts = true\nroot = true")).contains("unknown field"));
    assert!(rejected(("license = \"MIT\"", "")).contains("license"));
    let e = rejected(("version = \"1.2.0\"", "version = "));
    assert!(e.contains("line"), "{e}");
}

#[test]
fn a_package_must_contain_something() {
    let text = "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\npublisher = \"p\"\nlicense = \"MIT\"\ndescription = \"d\"\n";
    assert!(
        PackageManifest::parse(text)
            .unwrap_err()
            .to_string()
            .contains("contents is empty")
    );
}

#[test]
fn permission_subset_and_difference() {
    let requested = PackageManifest::parse(FULL).unwrap().permissions;
    let mut granted = Permissions::none();
    assert!(granted.is_subset_of(&requested));
    granted.tools.insert("fs.read".into());
    assert!(granted.is_subset_of(&requested));
    let missing = requested.minus(&granted);
    assert!(
        missing.scripts
            && missing.tools.contains("Bash(git:*)")
            && !missing.tools.contains("fs.read")
    );
    granted.tools.insert("shell.run".into());
    assert!(!granted.is_subset_of(&requested));
    assert_eq!(granted.minus(&requested).describe(), "tools [shell.run]");
    assert_eq!(Permissions::none().describe(), "nothing");
}
