use super::*;
use DestructiveKind::*;

fn kinds(script: &str) -> Vec<DestructiveKind> {
    in_script(script).into_iter().map(|f| f.kind).collect()
}

fn flags(script: &str, kind: DestructiveKind) {
    assert!(
        kinds(script).contains(&kind),
        "{script:?} should be {kind:?}, got {:?}",
        kinds(script)
    );
}

fn harmless(script: &str) {
    assert!(
        in_script(script).is_empty(),
        "{script:?} should be harmless, got {:?}",
        in_script(script)
    );
}

/// PowerShell's `-EncodedCommand` form of a script.
fn encode(script: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn the_plain_forms_are_found() {
    flags("rm -rf build", RecursiveDelete);
    flags("rm -r -f build", RecursiveDelete);
    flags("rm --recursive build", RecursiveDelete);
    flags("Remove-Item -Recurse -Force .\\target", RecursiveDelete);
    flags("Remove-Item .\\target -rec", RecursiveDelete);
    flags("rmdir /s /q build", RecursiveDelete);
    flags("rd /S/Q build", RecursiveDelete);
    flags("del /s *.log", RecursiveDelete);
    flags("git reset --hard", DiscardChanges);
    flags("git reset --hard origin/dev", DiscardChanges);
    flags("git clean -fdx", CleanUntracked);
    flags("git clean -xdf", CleanUntracked);
    flags("git clean --force -d", CleanUntracked);
    flags("git push --force origin main", ForcePush);
    flags("git push -f", ForcePush);
    flags("git push --force-with-lease", ForcePush);
    flags("git push origin +main", ForcePush);
    flags("git push origin :old-branch", ForcePush);
    flags("git push --mirror backup", ForcePush);
    flags("sqlite3 app.db \"DROP TABLE users\"", DropData);
    flags("psql -c 'drop database prod'", DropData);
    flags("mysql -e \"TRUNCATE TABLE orders\"", DropData);
    flags("sqlite3 app.db 'DELETE FROM users'", DropData);
    flags("rails db:drop", DropData);
    flags("format D: /q", Format);
    flags("Format-Volume -DriveLetter D", Format);
    flags("mkfs.ext4 /dev/sdb1", Format);
    flags("diskpart /s wipe.txt", Format);
}

#[test]
fn many_files_at_once() {
    flags("rm *.rs", ManyFiles);
    flags("del *.*", ManyFiles);
    flags("Remove-Item -Path src -Include *.tmp", ManyFiles);
    flags("Get-ChildItem -Recurse *.log | Remove-Item", ManyFiles);
    flags("find . -name '*.o' -delete", ManyFiles);
    flags("find . -type f -exec rm {} +", ManyFiles);
    flags("ls | xargs rm", ManyFiles);
    flags("robocopy empty target /MIR", ManyFiles);
    flags("git rm -r src", RecursiveDelete);
}

#[test]
fn ordinary_commands_are_left_alone() {
    harmless("rm notes.txt");
    harmless("Remove-Item -Force old.txt");
    harmless("del out.txt");
    harmless("rmdir empty");
    harmless("git status");
    harmless("git reset HEAD~1");
    harmless("git reset --soft HEAD~1");
    harmless("git clean -n");
    harmless("git clean -nfd");
    harmless("git push origin main");
    harmless("git push -u origin feature");
    harmless("git checkout -b feature");
    harmless("git restore --staged src/lib.rs");
    harmless("cargo test -p mycrate");
    harmless("sqlite3 app.db \"DELETE FROM users WHERE id = 3\"");
    harmless("echo format is fine");
    harmless("foreach ($f in $files) { Write-Output $f }");
    harmless("$x = 5; if ($x -gt 3) { Write-Output big }");
    harmless("(cd sub && make)");
}

#[test]
fn quoting_and_escapes_do_not_hide_a_command() {
    flags("r\"m\" -rf build", RecursiveDelete);
    flags("'rm' -rf build", RecursiveDelete);
    flags("r''m -rf build", RecursiveDelete);
    flags("r`m -rf build", RecursiveDelete);
    flags("r^m^d^i^r /s /q build", RecursiveDelete);
    flags("\\rm -rf build", RecursiveDelete);
    flags("Remove-Item -R`ecurse build", RecursiveDelete);
    flags("echo hi;rm -rf build", RecursiveDelete);
    flags("echo hi&&rm -rf build", RecursiveDelete);
    flags("echo hi\nrm -rf build", RecursiveDelete);
    flags("git reset \"--hard\"", DiscardChanges);
    flags("git rese`t --hard", DiscardChanges);
    flags(
        "C:\\Windows\\System32\\cmd.exe /c rmdir /s /q build",
        RecursiveDelete,
    );
    flags("/bin/rm -rf build", RecursiveDelete);
    flags("RM.EXE -RF build", RecursiveDelete);
}

#[test]
fn wrappers_are_followed() {
    flags("cmd /c \"rmdir /s /q build\"", RecursiveDelete);
    flags("cmd.exe /s /c rd /s /q build", RecursiveDelete);
    flags(
        "powershell -NoProfile -Command \"Remove-Item -Recurse build\"",
        RecursiveDelete,
    );
    flags("pwsh -c 'git push --force'", ForcePush);
    flags(
        "powershell -ExecutionPolicy Bypass Remove-Item build -Recurse",
        RecursiveDelete,
    );
    flags("bash -c 'rm -rf build'", RecursiveDelete);
    flags("sh -lc \"git clean -fdx\"", CleanUntracked);
    flags("sudo rm -rf /var/data", RecursiveDelete);
    flags("sudo -u root rm -rf /var/data", RecursiveDelete);
    flags("env FOO=1 rm -rf build", RecursiveDelete);
    flags("FOO=1 rm -rf build", RecursiveDelete);
    flags("nohup rm -rf build", RecursiveDelete);
    flags("timeout 5 git reset --hard", DiscardChanges);
    flags("Invoke-Expression 'rm -rf build'", RecursiveDelete);
    flags("iex \"git reset --hard\"", DiscardChanges);
    flags(
        "Start-Process cmd -ArgumentList '/c','rd /s /q build'",
        RecursiveDelete,
    );
    flags(
        "Invoke-Command -ScriptBlock { Remove-Item -Recurse build }",
        RecursiveDelete,
    );
    flags("$out = $(rm -rf build)", RecursiveDelete);
    flags("echo `rm -rf build`", RecursiveDelete);
    flags("git -C ../other reset --hard", DiscardChanges);
    flags("git --git-dir .git --work-tree . clean -fd", CleanUntracked);
    flags("wsl rm -rf /mnt/c/work", RecursiveDelete);
    flags("cmd /c cmd /c cmd /c rd /s /q build", RecursiveDelete);
}

#[test]
fn encoded_commands_are_decoded() {
    let encoded = encode("Remove-Item -Recurse -Force C:\\work");
    flags(
        &format!("powershell -EncodedCommand {encoded}"),
        RecursiveDelete,
    );
    flags(&format!("pwsh -enc {encoded}"), RecursiveDelete);
    flags(&format!("powershell.exe -e {encoded}"), RecursiveDelete);
    // Undecodable: cannot be read, so it asks.
    flags("powershell -EncodedCommand !!notbase64!!", Unreadable);
    // A harmless encoded command stays harmless.
    let fine = encode("Get-ChildItem");
    harmless(&format!("powershell -EncodedCommand {fine}"));
}

#[test]
fn aliases_defined_in_the_script_are_followed() {
    flags(
        "Set-Alias zap Remove-Item; zap -Recurse build",
        RecursiveDelete,
    );
    flags(
        "Set-Alias -Name zap -Value Remove-Item; zap build -Recurse",
        RecursiveDelete,
    );
    flags("New-Alias nuke rm; nuke -rf build", RecursiveDelete);
    flags("alias nuke='rm -rf'; nuke build", RecursiveDelete);
    flags("doskey nuke=rd /s /q $*\nnuke build", RecursiveDelete);
    flags("git -c alias.nuke='reset --hard' nuke", DiscardChanges);
    flags("git -c 'alias.wipe=!rm -rf build' wipe", RecursiveDelete);
    // A function body is checked where it is defined.
    flags(
        "function zap { Remove-Item -Recurse $args }; zap build",
        RecursiveDelete,
    );
    // PowerShell's built-in aliases of Remove-Item.
    flags("ri -r build", RecursiveDelete);
    flags("erase /s build", RecursiveDelete);
}

#[test]
fn what_cannot_be_read_asks() {
    flags("$x = 'rm'; & $x -rf build", Unreadable);
    flags("& $tool -rf build", Unreadable);
    flags("& ('Remove'+'-Item') -Recurse build", Unreadable);
    flags("X=rm; $X -rf build", Unreadable);
    flags("$(echo rm) -rf build", Unreadable);
    flags("iex $payload", Unreadable);
    flags("Get-Content cmd.txt | iex", Unreadable);
    flags("[scriptblock]::Create($s).Invoke()", Unreadable);
    flags(". $script", Unreadable);
    flags("git $sub --hard", Unreadable);
    flags("powershell -Command -", Unreadable);
    let deep = "cmd /c ".repeat(10) + "echo hi";
    flags(&deep, Unreadable);
}

#[test]
fn library_calls_that_delete_trees() {
    flags(
        "[System.IO.Directory]::Delete('build', $true)",
        RecursiveDelete,
    );
    flags(
        "python -c \"import shutil; shutil.rmtree('build')\"",
        RecursiveDelete,
    );
    flags(
        "node -e \"require('fs').rmSync('build', {recursive: true})\"",
        RecursiveDelete,
    );
    flags("npx rimraf build", RecursiveDelete);
}

#[test]
fn findings_name_their_targets() {
    let f = &in_script("rm -rf build dist")[0];
    assert_eq!(f.targets, ["build", "dist"]);
    assert!(!f.whole_tree);
    assert!(f.summary().contains("deletes a folder"), "{}", f.summary());
    let g = &in_script("git clean -fdx")[0];
    assert!(g.whole_tree);
    assert!(g.summary().contains("whole working folder"));
    let d = &in_script("sqlite3 data/app.db 'drop table t'")[0];
    assert_eq!(d.targets, ["data/app.db"]);
}

#[test]
fn direct_invocations_are_checked_too() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        in_direct("git", &args(&["reset", "--hard"]))[0].kind,
        DiscardChanges
    );
    assert_eq!(
        in_direct("cmd", &args(&["/c", "rd /s /q build"]))[0].kind,
        RecursiveDelete
    );
    assert!(in_direct("git", &args(&["status"])).is_empty());
    // A direct argument is one word: quotes in it are not shell syntax.
    assert!(in_direct("echo", &args(&["rm -rf build"])).is_empty());
}

#[test]
fn base64_round_trips() {
    assert_eq!(lex::base64_decode("aGVsbG8=").unwrap(), b"hello");
    assert!(lex::base64_decode("a*b").is_none());
    assert_eq!(
        lex::decode_encoded_command(&encode("git status")).as_deref(),
        Some("git status")
    );
}

#[test]
fn package_managers_removing_software() {
    flags("winget uninstall --id Git.Git -e", Uninstall);
    flags("winget.exe remove Git.Git", Uninstall);
    flags("choco uninstall nodejs -y", Uninstall);
    flags("scoop uninstall python", Uninstall);
    flags("sudo apt-get purge -y nginx", Uninstall);
    flags("pacman -Rns vim", Uninstall);
    flags("brew uninstall node", Uninstall);
    harmless("winget install --id Git.Git -e");
    harmless("winget list");
    harmless("choco upgrade all -y");
    harmless("apt-get install -y curl");
}

fn with(script: &str, cx: &Context) -> Vec<DestructiveKind> {
    in_script_with(script, cx)
        .into_iter()
        .map(|f| f.kind)
        .collect()
}

#[test]
fn repository_git_aliases_are_followed_and_only_add() {
    let cx = Context {
        git_aliases: gitconfig::parse_aliases(
            "[alias]\n tidy = clean -fdx\n nuke = !rm -rf build\n self = self\n push = status\n",
        ),
        ..Context::default()
    };
    assert!(with("git tidy", &cx).contains(&CleanUntracked));
    assert!(with("git -C sub nuke", &cx).contains(&RecursiveDelete));
    // git ignores an alias that shadows its own command; so does the guard.
    assert!(with("git push --force", &cx).contains(&ForcePush));
    // An alias of itself ends instead of looping.
    assert!(with("git self", &cx).is_empty());
    assert!(with("git status", &cx).is_empty());
    // `-c` aliases that shadow a command no longer hide it either.
    flags("git -c alias.push=status push --force", ForcePush);
}

#[test]
fn extra_patterns_match_after_wrappers_and_aliases() {
    let cx = Context {
        extra: Arc::new(
            parse_patterns(&[
                "terraform destroy".into(),
                "kubectl delete * ".into(),
                "  ".into(),
                "Terraform  DESTROY".into(),
            ])
            .unwrap(),
        ),
        ..Context::default()
    };
    assert_eq!(cx.extra.len(), 2, "blank dropped, duplicate merged");
    for cmd in [
        "terraform destroy",
        "C:\\tools\\terraform.exe -chdir=x destroy",
        "sudo terraform destroy",
        "cmd /c \"terraform destroy\"",
        "Set-Alias tf terraform; tf destroy",
        "kubectl -n prod delete pod web",
    ] {
        assert!(with(cmd, &cx).contains(&OwnerPattern), "{cmd}");
    }
    for cmd in ["terraform plan", "kubectl delete", "destroy terraform"] {
        assert!(!with(cmd, &cx).contains(&OwnerPattern), "{cmd}");
    }
    let f = in_script_with("terraform destroy", &cx);
    assert!(f[0].summary().contains("`terraform destroy`"));
    // Built-in rules still apply alongside.
    assert!(with("rm -rf build", &cx).contains(&RecursiveDelete));
}

#[test]
fn bad_patterns_are_refused() {
    use extra::PatternError::*;
    let p = |s: &str| ExtraPattern::parse(s).unwrap_err();
    assert_eq!(p(""), Empty);
    assert_eq!(p("* destroy"), WildcardProgram);
    assert_eq!(p("a b c d e f g h i"), TooManyWords);
    assert_eq!(p(&"x".repeat(65)), WordTooLong);
    assert_eq!(p("rm\n-rf"), Control);
    let many: Vec<String> = (0..51).map(|i| format!("tool{i} go")).collect();
    assert_eq!(parse_patterns(&many).unwrap_err(), TooMany);
}
