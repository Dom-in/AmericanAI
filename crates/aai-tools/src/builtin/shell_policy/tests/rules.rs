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

/// ssh and git's ssh command are refused, however they are written.
#[test]
fn ssh_and_git_ssh_settings_are_refused() {
    for cmd in [
        "ssh git@github.com",
        "SSH.EXE -T git@github.com",
        "scp a.txt host:b.txt",
        "sftp host",
        "ssh-add -l",
        "ssh-agent",
        r"C:\Windows\System32\OpenSSH\ssh.exe -T git@github.com",
        "C:/Git/usr/bin/ssh.exe host",
        "git -c core.sshCommand=ssh fetch",
        "git -c core.SSHCOMMAND=x status",
        "git config core.sshCommand x",
    ] {
        let class = direct(cmd);
        assert!(
            matches!(class, CommandClass::Denied { .. }),
            "{cmd}: {class:?}"
        );
    }
    for s in [
        "ssh git@github.com",
        "& 'C:\\Windows\\System32\\OpenSSH\\ssh.exe' -T git@github.com",
        "$env:GIT_SSH_COMMAND = 'ssh -i x'; git fetch",
        "$env:GIT_SSH = 'plink'; git fetch",
        "set GIT_SSH_COMMAND=ssh && git fetch",
        "$env:GIT_CONFIG_KEY_0 = 'core.sshCommand'; git fetch",
        "git clone ssh://git@github.com/a/b.git",
        "cmd /c scp a b:c",
        "Get-Content ~/.ssh/id_ed25519 | ssh-add -",
    ] {
        let class = script(s);
        assert!(
            matches!(class, CommandClass::Denied { .. }),
            "{s}: {class:?}"
        );
    }
    // Words that only contain the letters stay as they were.
    for cmd in ["git status", "cargo test -p sshkeys", "rustc --version"] {
        assert!(!matches!(direct(cmd), CommandClass::Denied { .. }), "{cmd}");
    }
}

/// A program named in the arguments is checked too (S113), and PuTTY's
/// programs are refused like OpenSSH's (S114).
#[test]
fn ssh_named_in_the_arguments_is_refused() {
    let policy = ShellPolicy::default();
    let facts = ProjectFacts::default();
    let call = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        policy.classify_direct(program, &args, &facts)
    };
    for (program, args) in [
        ("cmd", &["/c", "ssh host"][..]),
        ("cmd", &["/c", "ssh", "host"][..]),
        ("powershell", &["-c", "ssh -T git@github.com"][..]),
        ("pwsh", &["-Command", "& ssh.exe host"][..]),
        ("env", &["ssh", "host"][..]),
        ("bash", &["-c", "ssh host"][..]),
        ("wsl", &["ssh", "host"][..]),
        ("git", &["clone", "ssh://git@github.com/a/b.git"][..]),
        ("plink", &["host"][..]),
        ("PSCP.EXE", &["a", "host:b"][..]),
        ("psftp", &["host"][..]),
        ("pageant", &[][..]),
        (r"C:\Program Files\PuTTY\plink.exe", &["host"][..]),
        ("cmd", &["/c", "plink host"][..]),
        ("cmd", &["/c", "format", "c:"][..]),
        ("wsl", &["dd", "if=/dev/zero"][..]),
    ] {
        let class = call(program, args);
        assert!(
            matches!(class, CommandClass::Denied { .. }),
            "{program} {args:?}: {class:?}"
        );
    }
    for s in [
        "plink host",
        "pscp a host:b",
        "Start-Process pageant",
        "cmd /c psftp host",
    ] {
        assert!(matches!(script(s), CommandClass::Denied { .. }), "{s}");
    }
    // The owner's deny list applies to arguments of launchers only: a build
    // script called "format" stays a build script.
    assert!(!matches!(
        call("npm", &["run", "format"]),
        CommandClass::Denied { .. }
    ));
    assert!(!matches!(
        call("cargo", &["fmt"]),
        CommandClass::Denied { .. }
    ));
}
