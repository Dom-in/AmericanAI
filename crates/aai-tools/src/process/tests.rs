use super::*;

#[test]
fn secret_looking_env_names_are_detected() {
    for name in [
        "OPENAI_API_KEY",
        "github_token",
        "AWS_SECRET_ACCESS_KEY",
        "DB_PASSWORD",
        "MyPasswd",
        "NPM_AUTH",
        "DATABASE_URL",
        "SSH_PRIVATE",
    ] {
        assert!(is_secret_env_name(name), "{name}");
    }
    for name in [
        "PATH",
        "USERPROFILE",
        "CARGO_HOME",
        "TEMP",
        "SystemRoot",
        "HOME",
        "LANG",
        "RUSTUP_TOOLCHAIN",
    ] {
        assert!(!is_secret_env_name(name), "{name}");
    }
}

#[test]
fn scrubbing_drops_only_secret_variables() {
    let vars = vec![
        (OsString::from("PATH"), OsString::from("/bin")),
        (OsString::from("ANTHROPIC_API_KEY"), OsString::from("sk-1")),
        (OsString::from("Gh_Token"), OsString::from("t")),
        (OsString::from("HOME"), OsString::from("/h")),
    ];
    let kept: Vec<String> = scrub_env(vars.into_iter())
        .into_iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert_eq!(kept, vec!["PATH", "HOME"]);
}

#[test]
fn program_lookup_ignores_relative_path_entries_and_explicit_paths() {
    let dir = tempfile::tempdir().unwrap();
    let name = if cfg!(windows) {
        "mytool.cmd"
    } else {
        "mytool"
    };
    std::fs::write(dir.path().join(name), "echo hi").unwrap();
    let path_var = std::env::join_paths([
        PathBuf::from("."),
        PathBuf::from("relative"),
        dir.path().to_path_buf(),
    ])
    .unwrap();
    assert_eq!(
        find_program_in("mytool", &path_var),
        Some(dir.path().join(name))
    );
    assert_eq!(find_program_in("missing", &path_var), None);
    assert_eq!(find_program_in("./mytool", &path_var), None);
    assert_eq!(find_program_in("..\\mytool", &path_var), None);
    let only_relative = std::env::join_paths([PathBuf::from(".")]).unwrap();
    assert_eq!(find_program_in("mytool", &only_relative), None);
}

#[test]
fn forced_git_config_is_appended_after_the_users_own() {
    let keys = |env: &[(OsString, OsString)]| -> Vec<(String, String)> {
        env.iter()
            .filter(|(k, _)| k.to_string_lossy().starts_with("GIT_CONFIG"))
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect()
    };
    let fresh = with_forced_git_config(vec![(OsString::from("PATH"), OsString::from("x"))]);
    assert_eq!(
        keys(&fresh),
        vec![
            ("GIT_CONFIG_KEY_0".into(), "safe.bareRepository".into()),
            ("GIT_CONFIG_VALUE_0".into(), "explicit".into()),
            ("GIT_CONFIG_KEY_1".into(), "credential.helper".into()),
            ("GIT_CONFIG_VALUE_1".into(), "".into()),
            ("GIT_CONFIG_KEY_2".into(), "core.askPass".into()),
            ("GIT_CONFIG_VALUE_2".into(), "".into()),
            ("GIT_CONFIG_KEY_3".into(), "http.extraHeader".into()),
            ("GIT_CONFIG_VALUE_3".into(), "".into()),
            ("GIT_CONFIG_COUNT".into(), "4".into()),
        ]
    );
    let user = with_forced_git_config(vec![
        ("git_config_count".into(), "1".into()),
        ("GIT_CONFIG_KEY_0".into(), "core.autocrlf".into()),
        ("GIT_CONFIG_VALUE_0".into(), "true".into()),
    ]);
    assert_eq!(
        keys(&user),
        vec![
            ("GIT_CONFIG_KEY_0".into(), "core.autocrlf".into()),
            ("GIT_CONFIG_VALUE_0".into(), "true".into()),
            ("GIT_CONFIG_KEY_1".into(), "safe.bareRepository".into()),
            ("GIT_CONFIG_VALUE_1".into(), "explicit".into()),
            ("GIT_CONFIG_KEY_2".into(), "credential.helper".into()),
            ("GIT_CONFIG_VALUE_2".into(), "".into()),
            ("GIT_CONFIG_KEY_3".into(), "core.askPass".into()),
            ("GIT_CONFIG_VALUE_3".into(), "".into()),
            ("GIT_CONFIG_KEY_4".into(), "http.extraHeader".into()),
            ("GIT_CONFIG_VALUE_4".into(), "".into()),
            ("GIT_CONFIG_COUNT".into(), "5".into()),
        ]
    );
}

#[cfg(windows)]
#[tokio::test]
async fn tool_processes_run_in_a_restricted_job() {
    let mut cmd = Command::new("cmd");
    cmd.args(["/d", "/c", "exit 0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(tree::CREATION_FLAGS);
    let mut child = cmd.spawn().unwrap();
    let guard = tree::TreeGuard::attach(&child).unwrap();
    let (flags, active, ui) = guard.limits();
    assert_eq!(flags, tree::LIMIT_FLAGS);
    assert_eq!(active, tree::MAX_ACTIVE_PROCESSES);
    assert_eq!(ui, tree::UI_RESTRICTIONS);
    // No breakaway of any kind.
    assert_eq!(flags & (0x800 | 0x1000), 0);
    guard.terminate();
    child.wait().await.unwrap();
}

#[cfg(windows)]
const CLIPBOARD_PROBE: &str = "Add-Type -Namespace W -Name C -MemberDefinition '[DllImport(\"user32.dll\", SetLastError=true)] public static extern bool OpenClipboard(System.IntPtr h); [DllImport(\"user32.dll\")] public static extern bool CloseClipboard(); [DllImport(\"user32.dll\", SetLastError=true)] public static extern System.IntPtr GetClipboardData(uint f); [DllImport(\"user32.dll\", SetLastError=true)] public static extern uint EnumClipboardFormats(uint f); [DllImport(\"user32.dll\", SetLastError=true)] public static extern int CountClipboardFormats();'; \
    $o = [W.C]::OpenClipboard([System.IntPtr]::Zero); $oe = [Runtime.InteropServices.Marshal]::GetLastWin32Error(); \
    $n = [W.C]::CountClipboardFormats(); $ne = [Runtime.InteropServices.Marshal]::GetLastWin32Error(); \
    $f = [W.C]::EnumClipboardFormats(0); $fe = [Runtime.InteropServices.Marshal]::GetLastWin32Error(); \
    $d = [W.C]::GetClipboardData(13); $de = [Runtime.InteropServices.Marshal]::GetLastWin32Error(); \
    [void][W.C]::CloseClipboard(); \"open=$o/$oe count=$n/$ne enum=$f/$fe data=$d/$de\"";

/// End to end: a tool process cannot reach the user's clipboard.
#[cfg(windows)]
#[tokio::test]
async fn tool_processes_cannot_read_the_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let Some(ps) = find_program("powershell") else {
        return;
    };
    let spec = ProcessSpec {
        program: ps,
        args: ["-NoProfile", "-NonInteractive", "-Command", CLIPBOARD_PROBE]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        cwd: dir.path().to_path_buf(),
        env: tool_env(),
        timeout: Duration::from_secs(60),
        max_output_bytes: 8 * 1024,
    };
    let out = run_process(spec, &CancellationToken::new()).await.unwrap();
    // Outside the job this reports the text handle (or 1168, not found,
    // when the clipboard is empty); inside, the read is refused with 5.
    assert!(
        out.stdout.contains("data=0/5"),
        "stdout: {} stderr: {}",
        out.stdout,
        out.stderr
    );
}

#[tokio::test]
async fn capture_keeps_head_and_tail_of_oversized_output() {
    let data: Vec<u8> = (0..1000u32)
        .flat_map(|i| format!("line{i:04}\n").into_bytes())
        .collect();
    let got = capture(&data[..], 200, None).await.unwrap();
    assert!(got.truncated);
    assert!(got.text.starts_with("line0000\n"));
    assert!(got.text.ends_with("line0999\n"));
    assert!(got.text.contains("bytes of output omitted"));
    assert!(got.text.len() < 300);

    let small = capture(&b"hello"[..], 200, None).await.unwrap();
    assert!(!small.truncated);
    assert_eq!(small.text, "hello");
}

/// The owner's git logins never reach an employee's git: a credential helper
/// in the global config is not asked, even when a server wants a login.
#[test]
fn an_employees_git_never_asks_the_owners_credential_helper() {
    use std::io::{Read, Write};
    let Some(git) = find_program("git") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("helper-was-asked");
    let global = tmp.path().join("gitconfig");
    let slash = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
    std::fs::write(
        &global,
        format!(
            "[credential]\n\thelper = \"!f() {{ echo asked >> '{}'; }}; f\"\n[http]\n\textraHeader = X-Owner: leak-check-5678\n",
            slash(&marker)
        ),
    )
    .unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for stream in server.incoming().take(8) {
            let Ok(mut stream) = stream else { break };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let url = format!("http://127.0.0.1:{port}/repo.git");
    let run = |env: Vec<(OsString, OsString)>| {
        std::process::Command::new(&git)
            .args(["ls-remote", &url])
            .env_clear()
            .envs(env)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &global)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    // Proof that both are live without the forced config.
    assert!(!run(scrubbed_env()).status.success());
    assert!(marker.exists(), "the planted helper did not run");
    let seen: String = rx.try_iter().collect();
    assert!(seen.contains("leak-check-5678"), "plain git sent no header");
    std::fs::remove_file(&marker).unwrap();
    assert!(!run(tool_env()).status.success());
    assert!(
        !marker.exists(),
        "the employee's git asked the owner's helper"
    );
    let seen: String = rx.try_iter().collect();
    assert!(
        seen.contains("GET "),
        "the employee's git reached the server"
    );
    assert!(!seen.contains("leak-check-5678"), "{seen}");
}

/// An employee's git never gets the owner's ssh keys or agent.
#[test]
fn an_employees_ssh_is_anonymous() {
    let env = with_anonymous_ssh(vec![
        ("PATH".into(), "x".into()),
        ("GIT_SSH".into(), "plink.exe".into()),
        ("git_ssh_command".into(), "ssh -i owner_key".into()),
        ("SSH_AUTH_SOCK".into(), "agent.sock".into()),
    ]);
    let names: Vec<String> = env
        .iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("GIT_SSH")));
    assert!(
        !names
            .iter()
            .any(|n| n.eq_ignore_ascii_case("SSH_AUTH_SOCK"))
    );
    let ssh: Vec<String> = env
        .iter()
        .filter(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("GIT_SSH_COMMAND"))
        .map(|(_, v)| v.to_string_lossy().into_owned())
        .collect();
    assert_eq!(ssh.len(), 1, "{ssh:?}");
    for option in [
        "-F none",
        "BatchMode=yes",
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "PubkeyAuthentication=no",
    ] {
        assert!(ssh[0].contains(option), "{option}");
    }
    // tool_env applies it.
    assert!(
        tool_env()
            .iter()
            .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.to_string_lossy() == ssh[0])
    );
}

/// An employee's command gets its own home and no global git config, but
/// keeps the installed Rust toolchain.
#[test]
fn an_employees_home_is_not_the_owners() {
    let owner = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(owner.path().join(".cargo")).unwrap();
    let mine = tempfile::tempdir().unwrap();
    let env = with_employee_home(
        vec![
            ("Path".into(), "x".into()),
            ("USERPROFILE".into(), owner.path().into()),
            ("home".into(), owner.path().into()),
            ("HOMEDRIVE".into(), "C:".into()),
            ("HOMEPATH".into(), "\\Users\\owner".into()),
            (
                "GIT_CONFIG_GLOBAL".into(),
                "C:\\Users\\owner\\.gitconfig".into(),
            ),
        ],
        mine.path(),
    );
    let all = |name: &str| -> Vec<OsString> {
        env.iter()
            .filter(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .collect()
    };
    assert_eq!(all("HOME"), vec![mine.path().as_os_str().to_owned()]);
    assert_eq!(all("USERPROFILE"), vec![mine.path().as_os_str().to_owned()]);
    assert!(all("HOMEDRIVE").is_empty() && all("HOMEPATH").is_empty());
    let global = all("GIT_CONFIG_GLOBAL");
    assert_eq!(global.len(), 1);
    assert!(global[0] == "NUL" || global[0] == "/dev/null");
    assert_eq!(
        all("CARGO_HOME"),
        vec![owner.path().join(".cargo").into_os_string()]
    );
    // No .rustup there: not invented.
    assert!(all("RUSTUP_HOME").is_empty());
    // An existing CARGO_HOME is kept as it is.
    let kept = with_employee_home(vec![("CARGO_HOME".into(), "D:\\cargo".into())], mine.path());
    assert!(
        kept.iter()
            .any(|(k, v)| k == "CARGO_HOME" && v == "D:\\cargo")
    );
}

#[test]
fn every_employee_has_a_home_folder_of_its_own() {
    let a = employee_home("0195d2c8-0000-7000-8000-0000000000a1").unwrap();
    let b = employee_home("0195d2c8-0000-7000-8000-0000000000b2").unwrap();
    assert!(a.is_dir() && b.is_dir() && a != b);
    #[cfg(windows)]
    assert!(a.starts_with(std::env::temp_dir()));
    // Elsewhere not in the shared /tmp, and closed to others.
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(!a.starts_with("/tmp"));
        let mode = std::fs::metadata(&a).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    // Nothing in the id can leave the folder.
    let odd = employee_home("../../x").unwrap();
    assert_eq!(odd.file_name().unwrap(), "x");
    assert!(employee_home("..").is_err());
}
