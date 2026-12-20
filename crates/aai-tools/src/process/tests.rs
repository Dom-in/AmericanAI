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
            ("GIT_CONFIG_COUNT".into(), "1".into()),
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
            ("GIT_CONFIG_COUNT".into(), "2".into()),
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
