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

/// The owner's deny list also reaches commands run by interpreters, script
/// hosts, schedulers and git aliases (S121).
#[test]
fn the_deny_list_reaches_commands_run_from_arguments() {
    let policy = ShellPolicy::default();
    let facts = ProjectFacts::default();
    let call = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        policy.classify_direct(program, &args, &facts)
    };
    let denied = |c: &CommandClass| matches!(c, CommandClass::Denied { .. });
    for (program, args) in [
        ("python", &["-c", "import os; os.system('format c:')"][..]),
        ("py", &["-c", "import os; os.system('diskpart')"][..]),
        (
            "node",
            &[
                "-e",
                "require('child_process').execSync('reg delete HKCU\\x')",
            ][..],
        ),
        ("node", &["--eval", "x('bcdedit')"][..]),
        ("perl", &["-e", "system('shutdown /s')"][..]),
        ("ruby", &["-e", "system('vssadmin delete shadows')"][..]),
        (
            "mshta",
            &["vbscript:Execute(\"CreateObject(\"\"WScript.Shell\"\").Run \"\"format c:\"\"\")\")"]
                [..],
        ),
        ("cscript", &["//e:jscript", "x.js", "diskpart"][..]),
        ("wscript", &["run.vbs", "shutdown"][..]),
        (
            "rundll32",
            &["shell32.dll,ShellExec_RunDLL", "cipher", "/w:c"][..],
        ),
        ("regsvr32", &["/s", "/i:reg", "scrobj.dll"][..]),
        ("forfiles", &["/c", "cmd /c takeown /f @file"][..]),
        (
            "schtasks",
            &["/create", "/tr", "fsutil file setzerodata", "/tn", "x"][..],
        ),
        ("msiexec", &["/i", "x.msi", "CUSTOM=reg"][..]),
        ("sudo", &["dd", "if=/dev/zero", "of=/dev/sda"][..]),
        ("find", &[".", "-exec", "mkfs", "{}", ";"][..]),
        ("xargs", &["shutdown"][..]),
        ("npx", &["diskpart"][..]),
        ("git", &["-c", "alias.x=!reboot", "x"][..]),
    ] {
        let class = call(program, args);
        assert!(denied(&class), "{program} {args:?}: {class:?}");
    }
    // Without inline code or -exec, the same words in arguments are data.
    for (program, args) in [
        ("npm", &["run", "format"][..]),
        ("cargo", &["fmt"][..]),
        ("python", &["format.py"][..]),
        ("node", &["scripts/format.js"][..]),
        ("find", &[".", "-name", "format.rs"][..]),
        ("git", &["log", "--grep", "format"][..]),
    ] {
        let class = call(program, args);
        assert!(!denied(&class), "{program} {args:?}: {class:?}");
    }
}

#[test]
fn config_versioned_interpreters_and_more_launchers_reach_the_deny_list() {
    let policy = ShellPolicy::default();
    let facts = ProjectFacts::default();
    let call = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        policy.classify_direct(program, &args, &facts)
    };
    let denied = |c: &CommandClass| matches!(c, CommandClass::Denied { .. });
    for (program, args) in [
        // git configuration that runs programs, not only aliases.
        ("git", &["-c", "core.pager=format c:", "log"][..]),
        ("git", &["-ccore.pager=diskpart", "log"][..]),
        (
            "git",
            &["-C", "repo", "-c", "gpg.program=reboot", "log"][..],
        ),
        ("git", &["--config-env=core.pager=X", "log", "shutdown"][..]),
        (
            "git",
            &["--config-env", "filter.x.clean=X", "add", "dd"][..],
        ),
        // Joined and bundled interpreter flags.
        ("python", &["-c\"import os; os.system('format c:')\""][..]),
        ("python", &["-Bc", "import os; os.system('diskpart')"][..]),
        ("node", &["--eval=x('bcdedit')"][..]),
        ("node", &["-pe", "x('shutdown')"][..]),
        ("perl", &["-ne", "system('shutdown')"][..]),
        ("perl", &["-le", "system('reboot')"][..]),
        ("perl", &["-pe", "system('reboot')"][..]),
        // Versioned names.
        ("python3.12", &["-c", "x('format c:')"][..]),
        ("pythonw", &["-c", "x('diskpart')"][..]),
        ("python3", &["-c", "x('reboot')"][..]),
        ("node22", &["-e", "x('cipher /w:c')"][..]),
        // More launchers.
        ("su", &["-c", "shutdown -h now"][..]),
        ("su", &["root", "--command=reboot"][..]),
        ("pkexec", &["dd", "if=/dev/zero"][..]),
        ("systemd-run", &["reboot"][..]),
        ("script", &["-c", "reboot", "/dev/null"][..]),
        ("wmic", &["process", "call", "create", "format c:"][..]),
        ("pcalua", &["-a", "diskpart"][..]),
        ("awk", &["BEGIN{system(\"reboot\")}"][..]),
        ("gawk", &["BEGIN { system(\"shutdown\") }"][..]),
    ] {
        let class = call(program, args);
        assert!(denied(&class), "{program} {args:?}: {class:?}");
    }
    for (program, args) in [
        ("git", &["log", "--grep", "format"][..]),
        ("git", &["commit", "-m", "format docs"][..]),
        ("python3.12", &["format.py"][..]),
        ("perl", &["format.pl"][..]),
        ("awk", &["{print $1}", "format.txt"][..]),
        ("script", &["reboot.log"][..]),
        ("wmic", &["os", "get", "caption"][..]),
        ("su", &["shutdown"][..]),
    ] {
        let class = call(program, args);
        assert!(!denied(&class), "{program} {args:?}: {class:?}");
    }
}

/// S127: launchers by base name, more launchers and inline-code flags, and a
/// denied program named by its full path; and no refusal for a
/// `git -c` call whose message mentions a denied word, or for `perl
/// -version`.
#[test]
fn remaining_launchers_and_fewer_false_refusals() {
    let policy = ShellPolicy::default();
    let facts = ProjectFacts::default();
    let call = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        policy.classify_direct(program, &args, &facts)
    };
    let denied = |c: &CommandClass| matches!(c, CommandClass::Denied { .. });
    for (program, args) in [
        // Versioned launcher names.
        ("pwsh7", &["-c", "format c:"][..]),
        ("bash5", &["-c", "reboot"][..]),
        // More launchers.
        ("nice", &["shutdown", "-h", "now"][..]),
        ("setsid", &["reboot"][..]),
        ("watch", &["-n", "1", "diskpart"][..]),
        ("parallel", &["reboot", ":::", "a"][..]),
        ("tmux", &["new", "-d", "shutdown"][..]),
        ("screen", &["-dm", "reboot"][..]),
        ("flock", &["/tmp/l", "reboot"][..]),
        ("stdbuf", &["-o0", "shutdown"][..]),
        ("time", &["reboot"][..]),
        // Inline code.
        ("expect", &["-c", "spawn reboot"][..]),
        ("gdb", &["-batch", "-ex", "shell reboot"][..]),
        ("gdb", &["--eval-command=shell shutdown"][..]),
        ("Rscript", &["-e", "system('reboot')"][..]),
        ("osascript", &["-e", "do shell script \"shutdown\""][..]),
        ("lua", &["-e", "os.execute('reboot')"][..]),
        ("lua5.4", &["-e", "os.execute('reboot')"][..]),
        // A denied program named by its full path.
        (r"C:\Windows\System32\diskpart.exe", &[][..]),
        ("/sbin/reboot", &[][..]),
        // git configuration still counts, alone or as an alias.
        ("git", &["-c", "core.pager=format c:", "log"][..]),
        ("git", &["config", "alias.x", "!reboot"][..]),
    ] {
        let class = call(program, args);
        assert!(denied(&class), "{program} {args:?}: {class:?}");
    }
    for (program, args) in [
        // Only the -c values are checked, not the message.
        (
            "git",
            &["-c", "user.name=x", "commit", "-m", "format the code"][..],
        ),
        (
            "git",
            &["-c", "core.autocrlf=false", "log", "--grep", "reboot"][..],
        ),
        // -version and -help end perl before any code.
        ("perl", &["-version"][..]),
        ("perl", &["-help"][..]),
        // Ordinary uses of the new names.
        ("lua", &["format.lua"][..]),
        ("gdb", &["--version"][..]),
        ("awk", &["{print $1}", "reboot.log"][..]),
    ] {
        let class = call(program, args);
        assert!(!denied(&class), "{program} {args:?}: {class:?}");
    }
    // A bundle with -e still counts for perl.
    assert!(denied(&call("perl", &["-lne", "system('reboot')"])));
}

/// S155: wrappers that run the program named in their arguments.
#[test]
fn wrappers_pass_a_denied_name_to_the_deny_list() {
    let policy = ShellPolicy::default();
    let facts = ProjectFacts::default();
    let call = |program: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        policy.classify_direct(program, &args, &facts)
    };
    let denied = |c: &CommandClass| matches!(c, CommandClass::Denied { .. });
    for (program, args) in [
        ("strace", &["-f", "reboot"][..]),
        ("chroot", &["/", "shutdown"][..]),
        ("unshare", &["-r", "reboot"][..]),
        ("nsenter", &["-t", "1", "-m", "diskpart"][..]),
        ("valgrind", &["reboot"][..]),
        ("firejail", &["shutdown"][..]),
        ("bwrap", &["--bind", "/", "/", "reboot"][..]),
        ("uvx", &["reboot"][..]),
        ("pipx", &["run", "reboot"][..]),
        ("uv", &["run", "shutdown"][..]),
        ("uv", &["--quiet", "run", "reboot"][..]),
        ("gdb", &["--args", "reboot", "now"][..]),
        // R113.
        ("uv", &["tool", "run", "reboot"][..]),
        ("uv", &["--directory", "d", "run", "shutdown"][..]),
        ("uv", &["--project", "p", "run", "reboot"][..]),
        ("ltrace", &["reboot"][..]),
        ("ionice", &["-c", "3", "shutdown"][..]),
        ("taskset", &["-c", "0", "reboot"][..]),
        ("chrt", &["-f", "1", "reboot"][..]),
        ("catchsegv", &["diskpart"][..]),
        ("gdb", &["-p", "1", "reboot"][..]),
        ("gdb", &["--pid=1", "shutdown"][..]),
    ] {
        let class = call(program, args);
        assert!(denied(&class), "{program} {args:?}: {class:?}");
    }
    for (program, args) in [
        ("pipx", &["list", "reboot"][..]),
        ("uv", &["pip", "install", "reboot-tools"][..]),
        ("gdb", &["./app", "core"][..]),
    ] {
        let class = call(program, args);
        assert!(!denied(&class), "{program} {args:?}: {class:?}");
    }
}
