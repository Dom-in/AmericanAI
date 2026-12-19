//! "Strings of interest": cheap, linear-time classification of extracted
//! strings. No regular expressions, so hostile input cannot cause
//! backtracking; every check is a bounded scan.

/// Why a string is interesting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StringClass {
    Url,
    Ipv4,
    Email,
    RegistryKey,
    FilePath,
    Base64,
}

impl StringClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Url => "url",
            Self::Ipv4 => "ip",
            Self::Email => "email",
            Self::RegistryKey => "registry",
            Self::FilePath => "path",
            Self::Base64 => "base64",
        }
    }
}

/// The first matching class of `s`, most specific first.
pub fn classify(s: &str) -> Option<StringClass> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if is_url(t) {
        Some(StringClass::Url)
    } else if is_registry(t) {
        Some(StringClass::RegistryKey)
    } else if t
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '"')
        .any(is_email)
    {
        Some(StringClass::Email)
    } else if t
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ':'))
        .any(is_ipv4)
    {
        Some(StringClass::Ipv4)
    } else if is_path(t) {
        Some(StringClass::FilePath)
    } else if is_base64(t) {
        Some(StringClass::Base64)
    } else {
        None
    }
}

fn is_url(t: &str) -> bool {
    let lower = t.to_ascii_lowercase();
    [
        "http://", "https://", "ftp://", "ws://", "wss://", "file://", "smb://", "ldap://",
    ]
    .iter()
    .any(|scheme| {
        lower
            .find(scheme)
            .is_some_and(|i| lower.len() > i + scheme.len() + 2)
    })
}

fn is_registry(t: &str) -> bool {
    let upper = t.to_ascii_uppercase();
    [
        "HKEY_LOCAL_MACHINE",
        "HKEY_CURRENT_USER",
        "HKEY_CLASSES_ROOT",
        "HKEY_USERS",
        "HKEY_CURRENT_CONFIG",
        "HKLM\\",
        "HKCU\\",
        "HKCR\\",
        "HKU\\",
    ]
    .iter()
    .any(|root| upper.contains(root))
        || upper.starts_with("SOFTWARE\\MICROSOFT\\")
        || upper.starts_with("SYSTEM\\CURRENTCONTROLSET\\")
        || upper.contains("\\CURRENTVERSION\\RUN")
}

fn is_email(word: &str) -> bool {
    let word = word.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '\'' | '.'));
    let Some((local, domain)) = word.split_once('@') else {
        return false;
    };
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c));
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
    local_ok && domain_ok
}

fn is_ipv4(word: &str) -> bool {
    let word = word.trim_matches('.');
    let mut split = word.splitn(2, ':');
    let host = split.next().unwrap_or("");
    let has_port = split
        .next()
        .is_some_and(|port| port.parse::<u16>().is_ok_and(|p| p > 0));
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty() && p.len() <= 3 && (p.len() == 1 || !p.starts_with('0')) && p.parse::<u8>().is_ok()
        })
        // Version numbers such as 1.0.0.0 are far more common than real
        // addresses, unless a port follows (8.8.8.8:53).
        && (has_port || !parts.iter().all(|p| p.len() == 1))
}

const PATH_EXTENSIONS: &[&str] = &[
    ".exe", ".dll", ".sys", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".so", ".dylib", ".pdb", ".lnk",
    ".ini", ".cfg", ".log", ".tmp", ".dat", ".txt", ".xml", ".json", ".sh", ".py",
];

fn is_path(t: &str) -> bool {
    let b = t.as_bytes();
    let drive = b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    let unc = t.starts_with("\\\\") && t.len() > 4;
    let env = [
        "%appdata%",
        "%temp%",
        "%programdata%",
        "%userprofile%",
        "%systemroot%",
        "%windir%",
        "%localappdata%",
    ]
    .iter()
    .any(|v| t.to_ascii_lowercase().contains(v));
    let unix = [
        "/usr/",
        "/etc/",
        "/tmp/",
        "/var/",
        "/home/",
        "/bin/",
        "/proc/",
        "/dev/",
        "/Library/",
        "/Users/",
        "/opt/",
    ]
    .iter()
    .any(|p| t.starts_with(p));
    let lower = t.to_ascii_lowercase();
    let file_like =
        (t.contains('\\') || t.contains('/')) && PATH_EXTENSIONS.iter().any(|e| lower.ends_with(e));
    drive || unc || env || unix || file_like
}

fn is_base64(t: &str) -> bool {
    if t.len() < 24 || t.contains(char::is_whitespace) {
        return false;
    }
    let body = t.trim_end_matches('=');
    if t.len() - body.len() > 2 {
        return false;
    }
    let alphabet = body
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '-' || c == '_');
    let upper = body.chars().filter(char::is_ascii_uppercase).count();
    let lower = body.chars().filter(char::is_ascii_lowercase).count();
    let digit = body.chars().filter(char::is_ascii_digit).count();
    // Real base64 mixes cases and digits; identifiers and words rarely do all three.
    alphabet
        && upper > 0
        && lower > 0
        && digit > 0
        && (t.len().is_multiple_of(4) || t.ends_with('='))
}

#[cfg(test)]
mod tests {
    use super::StringClass::*;
    use super::*;

    #[test]
    fn classifies_common_indicators() {
        let cases = [
            ("https://example.com/payload", Some(Url)),
            ("connect to http://10.0.0.5:8080/x now", Some(Url)),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor", Some(RegistryKey)),
            (
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                Some(RegistryKey),
            ),
            ("contact admin@example.org please", Some(Email)),
            ("192.168.10.254", Some(Ipv4)),
            ("server=8.8.8.8:53", Some(Ipv4)),
            ("C:\\Windows\\System32\\cmd.exe", Some(FilePath)),
            ("\\\\fileserver\\share", Some(FilePath)),
            ("%APPDATA%\\Vendor\\cfg", Some(FilePath)),
            ("/etc/passwd", Some(FilePath)),
            ("bin/tool.exe", Some(FilePath)),
            ("SGVsbG8gV29ybGQhIFRoaXMgaXMgYmFzZTY0Lg==", Some(Base64)),
        ];
        for (s, want) in cases {
            assert_eq!(classify(s), want, "{s}");
        }
    }

    #[test]
    fn ordinary_strings_are_not_flagged() {
        for s in [
            "",
            "GetProcAddress",
            "version 1.0.0.0",
            "999.1.1.1",
            "01.02.03.04",
            "abc@def",
            "ThisIsAnIdentifierWithoutDigits",
            "Hello, world",
            "http://",
        ] {
            assert_eq!(classify(s), None, "{s}");
        }
    }
}
