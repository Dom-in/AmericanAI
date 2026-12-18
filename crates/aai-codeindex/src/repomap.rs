//! The repo map: a size-capped overview of a worktree for an employee's
//! context. It lists the Cargo workspace members, every package found
//! (Cargo crates, npm packages, .NET projects, FiveM resources, Python
//! projects) with its purpose and top-level public items, and per-folder
//! file counts by language. Everything in it comes from repository files,
//! so it must reach a model fenced as untrusted ([`fence_map`]).

use crate::index::CodeIndex;
use crate::packages::{find_packages, parent, read, workspace_members};
use crate::symbols::SymbolKind;
use std::collections::BTreeMap;
use std::path::Path;

pub use crate::packages::Package;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoMapOptions {
    /// Hard cap on the rendered text.
    pub max_bytes: usize,
    /// Folder depth for the per-folder counts (1 = top-level folders).
    pub folder_depth: usize,
    /// Public items listed per package.
    pub max_items_per_package: usize,
    pub max_packages: usize,
    pub max_folders: usize,
}

impl Default for RepoMapOptions {
    fn default() -> Self {
        Self {
            max_bytes: 12 * 1024,
            folder_depth: 2,
            max_items_per_package: 10,
            max_packages: 120,
            max_folders: 80,
        }
    }
}

/// A rendered repo map and what it was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMap {
    pub text: String,
    pub packages: Vec<Package>,
    pub workspace_members: Vec<String>,
    pub truncated: bool,
}

/// The map fenced as untrusted, ready to place in a prompt.
pub fn fence_map(map: &RepoMap) -> String {
    aai_tools::fence_untrusted("code.map", &map.text)
}

fn kind_priority(k: SymbolKind) -> u8 {
    use SymbolKind as K;
    match k {
        K::Export => 0,
        K::Struct | K::Enum | K::Trait | K::Class | K::Interface | K::Record | K::Type => 1,
        K::Fn | K::Function | K::Method | K::Macro => 2,
        K::Event | K::Command | K::Callback => 3,
        _ => 4,
    }
}

/// Top-level public items of the package in `dir`, entry files first.
fn public_items(index: &CodeIndex, dir: &str, max: usize) -> (Vec<String>, usize) {
    let entry = |p: &str| {
        let b = p.rsplit('/').next().unwrap_or(p);
        matches!(
            b,
            "lib.rs" | "main.rs" | "index.ts" | "index.js" | "Program.cs" | "__init__.py"
        )
    };
    let mut items: Vec<(bool, u8, &str, u32, String)> = index
        .symbols()
        .filter(|(p, s)| crate::query::under(p, dir) && s.is_public() && s.container.is_none())
        .filter(|(_, s)| {
            !matches!(
                s.kind,
                SymbolKind::Impl | SymbolKind::Mod | SymbolKind::Namespace
            )
        })
        .map(|(p, s)| {
            (
                !entry(p),
                kind_priority(s.kind),
                p,
                s.line,
                format!("{} {}", s.kind.as_str(), s.name),
            )
        })
        .collect();
    items.sort();
    let mut seen = std::collections::BTreeSet::new();
    items.retain(|i| seen.insert(i.4.clone()));
    let total = items.len();
    (items.into_iter().take(max).map(|i| i.4).collect(), total)
}

/// Build the map of `root` from its index.
pub fn build_repo_map(root: &Path, index: &CodeIndex, options: RepoMapOptions) -> RepoMap {
    let members = match read(root, "Cargo.toml") {
        Ok(t) if index.file("Cargo.toml").is_some() => workspace_members(&t),
        _ => Vec::new(),
    };
    let packages = find_packages(root, index, &members);

    let mut languages: BTreeMap<&str, usize> = BTreeMap::new();
    let mut folders: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    for (rel, f) in index.files() {
        *languages.entry(f.language.as_str()).or_default() += 1;
        let dir = parent(rel);
        let key = if dir.is_empty() {
            ".".to_string()
        } else {
            dir.split('/')
                .take(options.folder_depth.max(1))
                .collect::<Vec<_>>()
                .join("/")
        };
        *folders
            .entry(key)
            .or_default()
            .entry(f.language.as_str())
            .or_default() += 1;
    }
    let by_count = |m: &BTreeMap<&str, usize>| {
        let mut v: Vec<(&str, usize)> = m.iter().map(|(k, n)| (*k, *n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v.iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut lines = vec![
        format!("Repository map ({} files indexed: {})", index.files().len(), by_count(&languages)),
        "Symbols are approximate (line patterns, not a parser); use code.outline and code.read_range to confirm.".to_string(),
    ];
    if !members.is_empty() {
        lines.push(format!(
            "Cargo workspace members ({}): {}",
            members.len(),
            members.join(", ")
        ));
    }
    lines.push(format!("\n## Packages ({})", packages.len()));
    for p in packages.iter().take(options.max_packages) {
        let dir = if p.dir.is_empty() {
            "."
        } else {
            p.dir.as_str()
        };
        let member = if p.workspace_member {
            ", workspace member"
        } else {
            ""
        };
        let purpose = p.purpose.as_deref().unwrap_or("(no description)");
        lines.push(format!(
            "- {} {} [{dir}{member}]: {purpose}",
            p.kind, p.name
        ));
        let (items, total) = public_items(index, &p.dir, options.max_items_per_package);
        if !items.is_empty() {
            let more = if total > items.len() {
                format!(" (+{} more)", total - items.len())
            } else {
                String::new()
            };
            lines.push(format!("    public: {}{more}", items.join(", ")));
        }
    }
    if packages.len() > options.max_packages {
        lines.push(format!(
            "- ... {} more packages",
            packages.len() - options.max_packages
        ));
    }
    lines.push(format!(
        "\n## Folders ({}; files by language)",
        folders.len()
    ));
    for (dir, langs) in folders.iter().take(options.max_folders) {
        let n: usize = langs.values().sum();
        lines.push(format!("- {dir} ({n}): {}", by_count(langs)));
    }
    if folders.len() > options.max_folders {
        lines.push(format!(
            "- ... {} more folders",
            folders.len() - options.max_folders
        ));
    }

    let mut text = String::new();
    let mut truncated = false;
    let marker = "[... repo map cut to its size cap; use code.symbols, code.outline or code.grep for detail ...]";
    for line in lines {
        if text.len() + line.len() + 1 + marker.len() > options.max_bytes {
            truncated = true;
            text.push_str(marker);
            break;
        }
        text.push_str(&line);
        text.push('\n');
    }
    RepoMap {
        text,
        packages,
        workspace_members: members,
        truncated,
    }
}
