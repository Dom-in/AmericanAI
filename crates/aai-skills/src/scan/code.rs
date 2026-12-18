//! Recognising scripts and native executables by extension and header.

use std::path::Path;

pub(super) const NATIVE_EXT: &[&str] = &[
    "exe", "dll", "msi", "msix", "scr", "com", "sys", "cpl", "lnk", "pif", "so", "dylib", "app",
    "apk", "deb", "rpm", "jar", "hta", "reg", "chm",
];
pub(super) const SCRIPT_EXT: &[&str] = &[
    "sh", "bash", "zsh", "fish", "ps1", "psm1", "psd1", "bat", "cmd", "py", "pyw", "rb", "pl",
    "js", "mjs", "cjs", "ts", "vbs", "vbe", "wsf", "wsh", "php", "lua", "awk",
];

pub(super) enum Code {
    None,
    Script(String),
    Native(String),
}

pub(super) fn read_head(root: &Path, rel: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let path = crate::paths::resolve_within(root, rel).ok()?;
    let mut buf = vec![0u8; 8];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}

pub(super) fn classify_code(path: &str, head: Option<&[u8]>) -> Code {
    let ext = path
        .rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if let Some(head) = head {
        if head.starts_with(b"MZ") {
            return Code::Native("Windows executable (MZ header)".into());
        }
        if head.starts_with(b"\x7fELF") {
            return Code::Native("Linux executable (ELF header)".into());
        }
        if [
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xcf, 0xfa, 0xed, 0xfe],
            [0xce, 0xfa, 0xed, 0xfe],
        ]
        .iter()
        .any(|m| head.starts_with(m))
        {
            return Code::Native("macOS executable (Mach-O header)".into());
        }
        if NATIVE_EXT.contains(&ext.as_str()) {
            return Code::Native(format!("executable, installer or shortcut (`.{ext}`)"));
        }
        if head.starts_with(b"#!") {
            return Code::Script("script (starts with `#!`)".into());
        }
    } else if NATIVE_EXT.contains(&ext.as_str()) {
        return Code::Native(format!("executable, installer or shortcut (`.{ext}`)"));
    }
    if SCRIPT_EXT.contains(&ext.as_str()) {
        return Code::Script(format!("script (`.{ext}`)"));
    }
    if path.split('/').any(|c| c == "scripts")
        && path
            .rsplit('/')
            .next()
            .is_some_and(|n| !n.to_ascii_lowercase().ends_with(".md"))
    {
        return Code::Script("file under a `scripts/` directory".into());
    }
    Code::None
}
