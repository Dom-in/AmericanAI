use super::*;
use std::fs;

fn ws() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    (dir, ws)
}

fn rejected(ws: &Workspace, path: &str) -> String {
    match ws.resolve(path) {
        Err(ToolError::PathRejected { reason, .. }) => reason,
        other => panic!("{path:?} must be rejected, got {other:?}"),
    }
}

/// A directory junction needs no privilege on Windows, unlike a symlink.
#[cfg(windows)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[test]
fn resolves_relative_paths_with_either_separator() {
    let (_d, ws) = ws();
    let p = ws.resolve("src/main.rs").unwrap();
    assert_eq!(p.rel(), "src/main.rs");
    assert!(p.abs().is_file());
    assert_eq!(ws.resolve("src\\main.rs").unwrap().abs(), p.abs());
    assert_eq!(ws.resolve("./src//main.rs").unwrap().abs(), p.abs());
    assert!(ws.resolve(".").unwrap().is_root());
    assert_eq!(ws.resolve(".").unwrap().abs(), ws.root());
}

#[test]
fn resolves_paths_that_do_not_exist_yet() {
    let (_d, ws) = ws();
    let p = ws.resolve("new/deep/file.txt").unwrap();
    assert_eq!(p.rel(), "new/deep/file.txt");
    assert!(p.abs().starts_with(ws.root()));
}

#[test]
fn accepts_absolute_paths_inside_the_root() {
    let (_d, ws) = ws();
    let abs = ws.root().join("src").join("main.rs");
    assert_eq!(
        ws.resolve(&abs.to_string_lossy()).unwrap().rel(),
        "src/main.rs"
    );
    let forward = abs.to_string_lossy().replace('\\', "/");
    assert_eq!(ws.resolve(&forward).unwrap().rel(), "src/main.rs");
    assert!(ws.resolve(&ws.root().to_string_lossy()).unwrap().is_root());
}

#[test]
fn rejects_parent_traversal() {
    let (_d, ws) = ws();
    for p in [
        "..",
        "../x",
        "src/../../x",
        "src\\..\\..\\x",
        "src/..",
        "a/b/../../../etc/passwd",
        "..\\..\\Windows\\win.ini",
    ] {
        assert!(rejected(&ws, p).contains(".."), "{p}");
    }
    // Traversal appended to an absolute in-root prefix must not help either.
    let sneaky = format!("{}/../outside.txt", ws.root().display());
    assert!(rejected(&ws, &sneaky).contains(".."));
}

#[test]
fn rejects_absolute_paths_elsewhere() {
    let (_d, ws) = ws();
    for p in ["/etc/passwd", "\\Windows\\win.ini", "/"] {
        rejected(&ws, p);
    }
    for p in ["C:\\Windows\\win.ini", "C:/Windows/win.ini", "c:\\"] {
        assert!(rejected(&ws, p).contains("drive"), "{p}");
    }
}

#[test]
fn rejects_sibling_directory_sharing_the_root_prefix() {
    let (_d, ws) = ws();
    // `<root>-evil\x` starts with the root string but is a different directory.
    let sibling = format!("{}-evil\\x", ws.root().display());
    rejected(&ws, &sibling);
}

#[test]
fn rejects_drive_changes() {
    let (_d, ws) = ws();
    for p in [
        "D:",
        "D:file.txt",
        "d:\\x",
        "Z:/x",
        "C:relative.txt",
        "src/C:/x",
    ] {
        assert!(rejected(&ws, p).contains("drive"), "{p}");
    }
}

#[test]
fn rejects_unc_and_device_paths() {
    let (_d, ws) = ws();
    for p in [
        "\\\\server\\share\\file",
        "//server/share/file",
        "\\\\localhost\\c$\\Windows",
        "\\\\.\\PhysicalDrive0",
        "\\\\?\\UNC\\server\\share",
    ] {
        rejected(&ws, p);
    }
    for p in [
        "\\\\?\\C:\\Windows\\win.ini",
        "\\\\.\\C:\\Windows",
        "\\??\\C:\\Windows",
    ] {
        rejected(&ws, p);
    }
}

#[test]
fn rejects_reserved_device_names() {
    let (_d, ws) = ws();
    for p in [
        "CON",
        "con",
        "NUL",
        "nul.txt",
        "src/NUL",
        "PRN",
        "AUX",
        "COM1",
        "com9.log",
        "LPT1",
        "lpt0",
        "CONIN$",
        "CONOUT$",
        "COM\u{b9}",
    ] {
        assert!(rejected(&ws, p).contains("device"), "{p}");
    }
    // Names that merely contain a device name are ordinary files.
    for p in [
        "console.log",
        "nullable.rs",
        "COM10",
        "comet.txt",
        "aux_data/file",
    ] {
        assert!(ws.resolve(p).is_ok(), "{p}");
    }
}

#[test]
fn rejects_alternate_data_streams() {
    let (_d, ws) = ws();
    for p in [
        "src/main.rs:hidden",
        "src/main.rs::$DATA",
        "file.txt:Zone.Identifier",
        "src:$I30:$INDEX_ALLOCATION",
    ] {
        assert!(rejected(&ws, p).contains("alternate data streams"), "{p}");
    }
}

#[test]
fn rejects_names_windows_would_normalise() {
    let (_d, ws) = ws();
    for p in [
        ".env.",
        ".env ",
        "src./main.rs",
        "src /main.rs",
        " src/main.rs",
        "id_rsa...",
    ] {
        rejected(&ws, p);
    }
}

#[test]
fn rejects_control_and_wildcard_characters() {
    let (_d, ws) = ws();
    for p in [
        "a\0b",
        "a\nb",
        "src/*.rs",
        "what?.txt",
        "a|b",
        "<x>",
        "\"quoted\"",
    ] {
        rejected(&ws, p);
    }
    rejected(&ws, "");
}

#[test]
fn rejects_directory_link_escaping_the_root() {
    let (_d, ws) = ws();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), "top secret").unwrap();
    let link = ws.root().join("escape");
    assert!(
        make_dir_link(&link, outside.path()),
        "could not create junction/symlink for the test"
    );

    assert!(rejected(&ws, "escape").contains("link"));
    assert!(rejected(&ws, "escape/secret.txt").contains("link"));
    // Creating a new file through the link must be caught too.
    assert!(rejected(&ws, "escape/new/file.txt").contains("link"));
}

#[test]
fn allows_directory_link_that_stays_inside() {
    let (_d, ws) = ws();
    let link = ws.root().join("alias");
    assert!(make_dir_link(&link, &ws.root().join("src")));
    // The resolved location is the real one, so name-based checks see the truth.
    assert_eq!(ws.resolve("alias/main.rs").unwrap().rel(), "src/main.rs");
}

#[test]
fn rejects_file_symlink_escaping_the_root() {
    let (_d, ws) = ws();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("secret.txt");
    fs::write(&target, "top secret").unwrap();
    let link = ws.root().join("innocent.txt");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&target, &link).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&target, &link).is_ok();
    if !made {
        // File symlinks need Developer Mode or elevation on Windows; the
        // junction test above covers link escapes unconditionally.
        eprintln!("skipping: file symlinks cannot be created in this environment");
        return;
    }
    assert!(rejected(&ws, "innocent.txt").contains("link"));
}

#[test]
fn rejects_dangling_links() {
    let (_d, ws) = ws();
    let outside = tempfile::tempdir().unwrap();
    let gone = outside.path().join("gone");
    fs::create_dir(&gone).unwrap();
    let link = ws.root().join("dangling");
    assert!(make_dir_link(&link, &gone));
    fs::remove_dir(&gone).unwrap();
    rejected(&ws, "dangling/file.txt");
}

#[test]
fn link_cannot_disguise_a_sensitive_file() {
    let (_d, ws) = ws();
    fs::create_dir(ws.root().join(".ssh")).unwrap();
    fs::write(ws.root().join(".ssh/config"), "x").unwrap();
    assert!(make_dir_link(
        &ws.root().join("docs"),
        &ws.root().join(".ssh")
    ));
    let none = PermissionSet::new();
    assert!(matches!(
        ws.resolve_checked("docs/config", Access::Read, &none),
        Err(ToolError::SensitivePath { .. })
    ));
}

#[test]
fn sensitive_files_need_the_explicit_permission() {
    let (_d, ws) = ws();
    let none = PermissionSet::new();
    let granted: PermissionSet = [perm::FS_SENSITIVE].into_iter().collect();
    for p in [
        ".env",
        ".ENV",
        ".env.local",
        ".env.production",
        "config/.env",
        "server.pem",
        "certs/TLS.KEY",
        "id_rsa",
        "id_rsa.pub",
        "keys/id_ed25519",
        "credentials",
        "credentials.json",
        ".aws/credentials",
        ".ssh/known_hosts",
        ".npmrc",
        ".git-credentials",
        "secrets.yaml",
        "store.pfx",
    ] {
        assert!(
            matches!(
                ws.resolve_checked(p, Access::Read, &none),
                Err(ToolError::SensitivePath { .. })
            ),
            "{p} must be denied"
        );
        assert!(
            matches!(
                ws.resolve_checked(p, Access::Write, &none),
                Err(ToolError::SensitivePath { .. })
            ),
            "{p} must be denied"
        );
        assert!(
            ws.resolve_checked(p, Access::Read, &granted).is_ok(),
            "{p} must be allowed with permission"
        );
    }
    for p in [
        ".env.example",
        ".env.sample",
        "src/main.rs",
        "environment.md",
        "keyboard.rs",
        "docs/secrets-policy.md",
        "pem.txt",
    ] {
        assert!(
            ws.resolve_checked(p, Access::Read, &none).is_ok(),
            "{p} is not sensitive"
        );
    }
}

#[test]
fn git_internals_are_readable_but_write_protected() {
    let (_d, ws) = ws();
    let none = PermissionSet::new();
    assert!(ws.resolve_checked(".git/HEAD", Access::Read, &none).is_ok());
    assert!(matches!(
        ws.resolve_checked(".git/hooks/pre-commit", Access::Write, &none),
        Err(ToolError::SensitivePath { .. })
    ));
    assert!(matches!(
        ws.resolve_checked(".GIT/config", Access::Write, &none),
        Err(ToolError::SensitivePath { .. })
    ));
    assert!(
        ws.resolve_checked(".gitignore", Access::Write, &none)
            .is_ok()
    );
}

#[test]
fn root_must_be_an_existing_directory() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Workspace::new(dir.path().join("missing")).is_err());
    let file = dir.path().join("f.txt");
    fs::write(&file, "x").unwrap();
    assert!(Workspace::new(&file).is_err());
}
