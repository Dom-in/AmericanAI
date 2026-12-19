use super::*;

#[test]
fn outside_paths_are_detected_in_every_spelling() {
    for arg in [
        "C:/x",
        "c:\\x",
        "D:x",
        "/etc/passwd",
        "\\\\server\\share",
        "~/x",
        "../x",
        "a/../../x",
        "..\\x",
        "--target-dir=C:/x",
        "--out-dir=../x",
        "-oC:\\x",
        "-o../x",
    ] {
        assert!(points_outside(arg), "{arg}");
    }
    for arg in [
        "src/lib.rs",
        "./...",
        "HEAD~1",
        "HEAD:src/x.rs",
        "--depth",
        "-p",
        "https://example.com/x",
        "...",
    ] {
        assert!(!points_outside(arg), "{arg}");
    }
}

#[test]
fn deny_list_wins_over_everything() {
    for cmd in [
        "format C:",
        "shutdown /s",
        "reg add HKLM",
        "DiskPart.exe",
        "bcdedit /set x",
    ] {
        assert!(matches!(direct(cmd), CommandClass::Denied { .. }), "{cmd}");
    }
    for s in [
        "cargo build; shutdown /s",
        "Write-Host hi | format",
        "& reg.exe add x",
        "echo ok\nvssadmin delete shadows",
    ] {
        assert!(matches!(script(s), CommandClass::Denied { .. }), "{s}");
    }
    // Words that merely contain or parameterise a denied name are fine.
    assert!(!matches!(
        script("Get-Date -Format yyyy | Format-Table"),
        CommandClass::Denied { .. }
    ));
}

#[test]
fn only_simple_command_lines_can_be_allowlisted_as_scripts() {
    assert_eq!(script("cargo fmt --check"), CommandClass::Allowlisted);
    assert_eq!(script("  git   status  "), CommandClass::Allowlisted);
    assert!(needs_approval(&script("cargo test -p aai-tools")));
    assert!(needs_approval(&script("python x.py")));
    for s in [
        "cargo build; Remove-Item -Recurse x",
        "cargo build && curl x",
        "cargo build | Out-File x",
        "cargo build > out.txt",
        "git status $(Remove-Item x)",
        "cargo test `n Remove-Item x",
        "cargo build\nRemove-Item x",
        "& cargo build",
        "cargo test 'quoted arg'",
        "cargo test \"quoted\"",
        "$env:X=1",
        "Get-ChildItem",
        "",
    ] {
        assert!(
            matches!(script(s), CommandClass::Unrestricted { .. }),
            "{s:?} => {:?}",
            script(s)
        );
    }
}

#[test]
fn policies_saved_before_the_routine_fields_load_conservatively() {
    let json = r#"{"program":"mytool","allowed_subcommands":null,"elevated_subcommands":[],"elevated_args":[]}"#;
    let rule: ProgramRule = serde_json::from_str(json).unwrap();
    assert_eq!(rule.routine, Routine::InfoOnly);
    let policy = ShellPolicy {
        allowed: vec![rule],
        ..ShellPolicy::default()
    };
    let none = ProjectFacts::default();
    assert_eq!(
        policy.classify_direct("mytool", &["--version".into()], &none),
        CommandClass::Allowlisted
    );
    assert!(needs_approval(&policy.classify_direct(
        "mytool",
        &["x.py".into()],
        &none
    )));
}
