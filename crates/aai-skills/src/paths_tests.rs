use super::*;

#[test]
fn accepts_ordinary_relative_paths() {
    assert_eq!(
        normalize_relative("references/REFERENCE.md").unwrap(),
        "references/REFERENCE.md"
    );
    assert_eq!(
        normalize_relative("./scripts/run.py").unwrap(),
        "scripts/run.py"
    );
    assert_eq!(
        normalize_relative("assets\\logo.png").unwrap(),
        "assets/logo.png"
    );
    assert_eq!(normalize_relative(".hidden").unwrap(), ".hidden");
    assert_eq!(normalize_relative("console.md").unwrap(), "console.md");
    assert_eq!(normalize_relative("com10.txt").unwrap(), "com10.txt");
}

#[test]
fn rejects_every_traversal_variant() {
    use PathRejection::*;
    let cases: &[(&str, PathRejection)] = &[
        ("", Empty),
        (".", Empty),
        ("./", EmptyComponent),
        ("..", ParentTraversal),
        ("../secret", ParentTraversal),
        ("a/../../b", ParentTraversal),
        ("a/..", ParentTraversal),
        ("a\\..\\..\\b", ParentTraversal),
        ("..\\windows\\win.ini", ParentTraversal),
        ("/etc/passwd", Absolute),
        ("\\windows\\system32", Absolute),
        ("\\\\server\\share\\x", Absolute),
        ("\\\\?\\C:\\x", Absolute),
        ("\\\\.\\PhysicalDrive0", Absolute),
        ("//server/share", Absolute),
        ("C:\\Windows\\win.ini", DriveOrStream),
        ("C:/Windows/win.ini", DriveOrStream),
        ("C:relative.txt", DriveOrStream),
        ("notes.md:hidden", DriveOrStream),
        ("notes.md::$DATA", DriveOrStream),
        ("dir:$I30:$INDEX_ALLOCATION/x", DriveOrStream),
        ("a//b", EmptyComponent),
        ("a/b/", EmptyComponent),
        ("a/.. /b", TrailingDotOrSpace),
        ("a/.../b", TrailingDotOrSpace),
        ("SKILL.md.", TrailingDotOrSpace),
        ("SKILL.md ", TrailingDotOrSpace),
        ("a\0b", ControlCharacter),
        ("a\nb", ControlCharacter),
        ("a/b?.md", ForbiddenCharacter('?')),
        ("a/*.md", ForbiddenCharacter('*')),
        ("a<b", ForbiddenCharacter('<')),
        ("a\u{FF0F}..\u{FF0F}b", ForbiddenCharacter('\u{FF0F}')),
    ];
    for (input, want) in cases {
        assert_eq!(
            normalize_relative(input).as_ref(),
            Err(want),
            "input {input:?}"
        );
    }
    assert_eq!(
        normalize_relative("a/".repeat(40).trim_end_matches('/')),
        Err(TooDeep)
    );
    assert_eq!(normalize_relative(&"x".repeat(2000)), Err(TooLong));
}

#[test]
fn rejects_windows_device_names() {
    for name in [
        "NUL",
        "nul",
        "CON",
        "con.txt",
        "PRN",
        "AUX",
        "COM1",
        "com9.md",
        "LPT1",
        "LPT0",
        "COM\u{b9}",
        "CONIN$",
        "CONOUT$",
        "refs/NUL",
        "refs/nul.tar.gz",
        "aux.h",
    ] {
        assert!(
            matches!(normalize_relative(name), Err(PathRejection::DeviceName(_))),
            "{name} must be rejected"
        );
    }
    // "NUL " and "NUL." are caught by the trailing dot/space rule first.
    assert_eq!(
        normalize_relative("NUL "),
        Err(PathRejection::TrailingDotOrSpace)
    );
}

/// `mklink /J` creates a directory junction without needing any privilege.
#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mklink failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(windows)]
#[test]
fn junctions_cannot_be_used_to_escape_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(root.join("refs")).unwrap();
    fs::write(root.join("refs/ok.md"), "ok").unwrap();
    junction(&root.join("refs").join("link"), &outside);
    junction(&root.join("self"), &root.join("refs"));
    // The file is reachable through the junction as far as the OS is concerned...
    assert_eq!(
        fs::read_to_string(root.join("refs/link/secret.txt")).unwrap(),
        "secret"
    );
    // ...but not through read_within, whether the junction leaves the root or stays inside it.
    for path in ["refs/link/secret.txt", "refs/link", "self/ok.md"] {
        let err = read_within(&root, path, 100).unwrap_err();
        assert!(
            matches!(
                err,
                SkillError::InvalidPath {
                    reason: PathRejection::Symlink | PathRejection::ReparsePoint,
                    ..
                }
            ),
            "{path}: {err:?}"
        );
    }
    assert_eq!(read_within(&root, "refs/ok.md", 100).unwrap(), b"ok");
    // A root that is itself reached through a junction still confines reads to its target.
    junction(&tmp.path().join("alias"), &root);
    assert_eq!(
        read_within(&tmp.path().join("alias"), "refs/ok.md", 100).unwrap(),
        b"ok"
    );
    assert!(read_within(&tmp.path().join("alias"), "refs/link/secret.txt", 100).is_err());
}

#[test]
fn symlinks_cannot_be_used_to_escape_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.txt");
    fs::write(&outside, "secret").unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    let link = root.join("link.txt");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&outside, &link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&outside, &link);
    if made.is_err() {
        // Creating symbolic links on Windows needs Developer Mode or elevation; junctions are covered above.
        eprintln!("skipping: this account cannot create symbolic links");
        return;
    }
    let err = read_within(&root, "link.txt", 100).unwrap_err();
    assert!(
        matches!(
            err,
            SkillError::InvalidPath {
                reason: PathRejection::Symlink,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn read_within_enforces_size_and_kind() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("refs")).unwrap();
    fs::write(dir.path().join("refs/a.md"), b"hello").unwrap();
    assert_eq!(read_within(dir.path(), "refs/a.md", 10).unwrap(), b"hello");
    assert!(matches!(
        read_within(dir.path(), "refs/a.md", 4),
        Err(SkillError::TooLarge { .. })
    ));
    assert!(matches!(
        read_within(dir.path(), "refs", 10),
        Err(SkillError::InvalidPath {
            reason: PathRejection::NotAFile,
            ..
        })
    ));
    assert!(matches!(
        read_within(dir.path(), "refs/missing.md", 10),
        Err(SkillError::NotFound { .. })
    ));
}
