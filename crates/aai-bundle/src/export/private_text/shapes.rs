//! What addresses, machines and file names look like, without any list of the
//! real ones. No network access: a name is judged by its shape and ending.

use std::net::Ipv6Addr;

/// Endings that only exist inside a network or in examples.
const INNER_ENDINGS: &[&str] = &[
    "local",
    "internal",
    "intern",
    "intranet",
    "lan",
    "home",
    "corp",
    "private",
    "localdomain",
    "localhost",
    "domain",
    "test",
    "example",
    "invalid",
    "onion",
    "arpa",
];

/// Longer public endings. Every two-letter ending counts as a country's. A
/// dotted word with any other ending is pointed out instead of removed.
const PUBLIC_ENDINGS: &[&str] = &[
    "com",
    "net",
    "org",
    "info",
    "biz",
    "edu",
    "gov",
    "mil",
    "int",
    "name",
    "pro",
    "mobi",
    "app",
    "dev",
    "shop",
    "store",
    "online",
    "site",
    "website",
    "web",
    "tech",
    "cloud",
    "page",
    "blog",
    "agency",
    "company",
    "systems",
    "solutions",
    "services",
    "software",
    "digital",
    "media",
    "group",
    "global",
    "world",
    "works",
    "work",
    "team",
    "email",
    "support",
    "center",
    "expert",
    "consulting",
    "finance",
    "bank",
    "money",
    "legal",
    "law",
    "health",
    "care",
    "clinic",
    "academy",
    "school",
    "studio",
    "design",
    "art",
    "photo",
    "food",
    "cafe",
    "restaurant",
    "bar",
    "hotel",
    "travel",
    "tours",
    "house",
    "estate",
    "construction",
    "energy",
    "eco",
    "farm",
    "garden",
    "auto",
    "cars",
    "fashion",
    "beauty",
    "fitness",
    "sport",
    "games",
    "live",
    "life",
    "today",
    "news",
    "press",
    "social",
    "chat",
    "link",
    "click",
    "space",
    "zone",
    "city",
    "berlin",
    "hamburg",
    "wien",
    "paris",
    "london",
    "nyc",
    "amsterdam",
    "eus",
    "cat",
    "asia",
    "africa",
    "xyz",
    "top",
    "icu",
    "vip",
    "ltd",
    "gmbh",
    "inc",
    "llc",
    "run",
    "tools",
    "network",
    "host",
    "hosting",
    "market",
    "marketing",
    "trade",
    "trading",
    "ventures",
    "capital",
    "holdings",
    "industries",
    "engineering",
    "delivery",
    "express",
    "supply",
    "parts",
    "repair",
    "events",
    "party",
    "kitchen",
    "pizza",
    "coffee",
    "beer",
    "wine",
    "pub",
    "fun",
    "one",
    "ninja",
    "guru",
    "wiki",
    "jobs",
    "careers",
    "education",
    "university",
    "foundation",
    "ngo",
    "coop",
    "museum",
    "aero",
    "tel",
];

/// Endings that are far more often a file than an address.
const FILE_ENDINGS: &[&str] = &[
    "js", "ts", "jsx", "tsx", "mjs", "cjs", "rs", "md", "sh", "py", "cs", "rb", "kt", "db", "gz",
    "xz", "bz", "mk", "ps", "hs", "vb", "el", "ini", "cfg", "conf", "toml", "yaml", "yml", "json",
    "xml", "html", "htm", "css", "scss", "sql", "csv", "tsv", "txt", "log", "pdf", "doc", "docx",
    "docm", "xls", "xlsx", "xlsm", "ppt", "pptx", "odt", "ods", "odp", "rtf", "png", "jpg", "jpeg",
    "gif", "svg", "webp", "bmp", "ico", "psd", "dwg", "dxf", "mp3", "mp4", "wav", "avi", "mkv",
    "zip", "rar", "tar", "7z", "iso", "exe", "msi", "dll", "bat", "cmd", "ps1", "jar", "java",
    "go", "php", "lock", "env", "key", "pem", "crt", "cer", "pfx", "eml", "msg", "vcf", "ics",
    "epub", "bak", "tmp", "dat", "bin",
];

/// File endings that are also a country's: three or more parts make an address.
const ALSO_COUNTRIES: &[&str] = &["rs", "md", "sh", "py", "mk", "ps"];

/// Technologies and abbreviations that look like an address.
const NOT_HOSTS: &[&str] = &[
    "asp.net",
    "ado.net",
    "vb.net",
    "socket.io",
    "node.js",
    "next.js",
    "nuxt.js",
    "vue.js",
    "react.js",
    "express.js",
    "three.js",
    "d3.js",
    "m.in",
];

/// Machines named by what they do, when a path follows: `intranet/admin`.
const INNER_HOSTS: &[&str] = &[
    "localhost",
    "intranet",
    "extranet",
    "crm",
    "erp",
    "nas",
    "vpn",
    "wiki",
    "jira",
    "confluence",
    "sharepoint",
    "gitlab",
    "jenkins",
    "webmail",
    "fileserver",
];

/// `ada@acme.example`, and `ada@mail` inside a network. `pkg@1.2.3` is a version.
pub(super) fn is_mail(s: &str) -> bool {
    let Some((user, host)) = s.rsplit_once('@') else {
        return false;
    };
    user.ends_with(char::is_alphanumeric)
        && host.starts_with(char::is_alphanumeric)
        && (host.chars().any(char::is_alphabetic) || has_ipv4(host))
}

/// An IPv4 address anywhere in the word, with a port, a mask, a range or a
/// path, and the block notations `192.168.1` and `10.0.0.x`.
pub(super) fn has_ipv4(s: &str) -> bool {
    let octet = |p: &&str| (1..=3).contains(&p.len()) && p.parse::<u16>().is_ok_and(|n| n <= 255);
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | 'x' | 'X')))
        .any(|run| {
            let parts: Vec<&str> = run.trim_matches('.').split('.').collect();
            match parts.as_slice() {
                [a, b, c, d] => {
                    [a, b, c].into_iter().all(octet)
                        && (octet(d) || d.chars().all(|c| matches!(c, 'x' | 'X')))
                }
                [a, b, c] => *a == "192" && *b == "168" && octet(c),
                _ => false,
            }
        })
}

/// An IPv6 address, also as `[::1]:8080`, with a zone or a prefix length.
pub(super) fn is_ipv6(s: &str) -> bool {
    let s = s.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ':' | '[' | ']'));
    let s = match s.split_once('[') {
        Some((_, inner)) => inner,
        None => s,
    };
    let s = s.split(['%', '/', ']']).next().unwrap_or(s);
    [s, s.trim_end_matches(':')]
        .iter()
        .any(|s| s.len() > 2 && s.parse::<Ipv6Addr>().is_ok())
}

pub(super) fn is_mac(s: &str) -> bool {
    [':', '-'].iter().any(|sep| {
        let groups: Vec<&str> = s.split(*sep).collect();
        groups.len() == 6
            && groups
                .iter()
                .all(|g| g.len() == 2 && g.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

/// The ending of a file name: 2 to 5 letters or digits, at least one letter.
pub(super) fn file_ending(word: &str) -> Option<&str> {
    let (stem, ending) = word.rsplit_once('.')?;
    let fits = (2..=5).contains(&ending.len())
        && ending.bytes().all(|b| b.is_ascii_alphanumeric())
        && ending.bytes().any(|b| b.is_ascii_alphabetic());
    (fits && stem.chars().any(char::is_alphanumeric)).then_some(ending)
}

/// A name with a usual file ending.
pub(super) fn is_file_name(s: &str) -> bool {
    !NOT_HOSTS.contains(&s.to_lowercase().as_str())
        && file_ending(s).is_some_and(|e| FILE_ENDINGS.contains(&e.to_lowercase().as_str()))
}

/// A dotted word that has the shape of an address but no known ending, or a
/// word with a port number.
pub(super) fn may_be_host(s: &str) -> bool {
    let Some(h) = Host::read(s) else {
        return false;
    };
    if NOT_HOSTS.contains(&h.name().as_str()) {
        return false;
    }
    if h.labels.len() > 1 {
        h.ending().is_some() && h.labels.iter().any(|l| l.chars().count() > 1)
    } else {
        h.port.is_some_and(|p| p >= 1000) && s.chars().any(char::is_alphabetic)
    }
}

struct Host<'a> {
    labels: Vec<&'a str>,
    port: Option<u32>,
    path: bool,
}

impl<'a> Host<'a> {
    /// `name.ending`, with or without a port or a path.
    fn read(s: &'a str) -> Option<Self> {
        let end = s.find(['/', '?', '#']).unwrap_or(s.len());
        let (host, port) = match s[..end].split_once(':') {
            Some((host, port)) => {
                let digits = port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
                (host, Some(port.parse().ok().filter(|_| digits)?))
            }
            None => (&s[..end], None),
        };
        let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
        let fits = labels.iter().all(|l| {
            !l.is_empty()
                && l.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        });
        fits.then_some(Self {
            labels,
            port,
            path: end < s.len(),
        })
    }

    fn name(&self) -> String {
        self.labels.join(".").to_lowercase()
    }

    /// The last part, if it can be an ending at all: two or more letters. A
    /// grammatical ending may hang on it ("acme.pl-u").
    fn ending(&self) -> Option<String> {
        let last = self.labels.last()?.to_lowercase();
        if last.starts_with("xn--") {
            return Some(last);
        }
        let ending = last.split('-').next().unwrap_or_default();
        (ending.chars().count() >= 2 && ending.chars().all(char::is_alphabetic))
            .then(|| ending.to_string())
    }

    /// "done.Then": two sentences without a space between them.
    fn missing_space(&self) -> bool {
        let [.., before, last] = self.labels.as_slice() else {
            return false;
        };
        let mut c = last.chars();
        c.next().is_some_and(char::is_uppercase)
            && c.all(char::is_lowercase)
            && before.ends_with(char::is_lowercase)
    }
}

/// A host name, with or without a port or a path.
pub(super) fn is_host(s: &str) -> bool {
    let Some(h) = Host::read(s) else {
        return false;
    };
    let name = h.name();
    if NOT_HOSTS.contains(&name.as_str()) {
        return false;
    }
    if h.labels.len() == 1 {
        // A year after a colon ("Budget:2026") is no port.
        let port = h
            .port
            .is_some_and(|p| matches!(p, 80 | 443 | 1000..1900 | 2100..=65535));
        return name.chars().any(char::is_alphabetic)
            && (port || name == "localhost" || h.path && INNER_HOSTS.contains(&name.as_str()));
    }
    let Some(ending) = h.ending() else {
        return false;
    };
    let ending = ending.as_str();
    if INNER_ENDINGS.contains(&ending) || h.port.is_some() {
        return true;
    }
    if h.path {
        return true;
    }
    if h.missing_space() {
        return false;
    }
    if FILE_ENDINGS.contains(&ending) {
        return h.labels.len() > 2 && ALSO_COUNTRIES.contains(&ending);
    }
    ending.chars().count() == 2
        || PUBLIC_ENDINGS.contains(&ending)
        || ending.starts_with("xn--")
        // An ending in another script, such as Cyrillic.
        || ending.chars().all(|c| u32::from(c) >= 0x370)
}
