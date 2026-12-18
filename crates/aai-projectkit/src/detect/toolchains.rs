//! Languages and toolchains, from manifest files only (nothing is run).

use crate::error::KitResult;
use crate::profile::{
    CargoWorkspace, DotnetInfo, NodeManager, NodePackage, PythonInfo, Toolchains,
};
use crate::source::{RepoFiles, SourceRef, Sourced, read_repo_text};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const MANIFEST_CAP: usize = 512 * 1024;
const MAX_LISTED_PROJECTS: usize = 40;
const MAX_NODE_PACKAGES: usize = 40;

pub(crate) fn detect_toolchains(
    root: &Path,
    files: &RepoFiles,
    notes: &mut Vec<String>,
) -> Toolchains {
    let mut t = Toolchains {
        walk_capped: files.capped,
        ..Toolchains::default()
    };
    match cargo(root) {
        Ok(c) => t.cargo = c,
        Err(e) => notes.push(format!("Cargo.toml: {e}")),
    }
    match rust_toolchain(root) {
        Ok(r) => t.rust_toolchain = r,
        Err(e) => notes.push(format!("rust-toolchain: {e}")),
    }
    t.dotnet = dotnet(root, files, notes);
    t.node = node(root, files, notes);
    t.lua_files = files.with_extension("lua").count();
    t.powershell_scripts =
        files.with_extension("ps1").count() + files.with_extension("psm1").count();
    let mut markers: Vec<String> = [
        "pyproject.toml",
        "requirements.txt",
        "setup.py",
        "setup.cfg",
        "Pipfile",
    ]
    .iter()
    .flat_map(|m| files.named(m).cloned().collect::<Vec<_>>())
    .collect();
    markers.sort();
    markers.truncate(MAX_LISTED_PROJECTS);
    let py_files = files.with_extension("py").count();
    if !markers.is_empty() || py_files > 0 {
        t.python = Some(PythonInfo { markers, py_files });
    }
    t.docker = files
        .files
        .iter()
        .filter(|f| {
            let name = f.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            name == "dockerfile"
                || name.ends_with(".dockerfile")
                || name.starts_with("dockerfile.")
                || matches!(
                    name.as_str(),
                    "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml"
                )
        })
        .take(MAX_LISTED_PROJECTS)
        .cloned()
        .collect();
    t
}

fn cargo(root: &Path) -> KitResult<Option<CargoWorkspace>> {
    let Some(text) = read_repo_text(root, "Cargo.toml", MANIFEST_CAP)? else {
        return Ok(None);
    };
    let doc: toml::Table =
        text.text
            .parse()
            .map_err(|e: toml::de::Error| crate::error::ProjectKitError::Parse {
                file: "Cargo.toml".into(),
                message: e.message().to_string(),
            })?;
    let ws = doc.get("workspace").and_then(toml::Value::as_table);
    let pkg_field = |key: &str| -> Option<String> {
        let from = |t: Option<&toml::Table>| {
            t.and_then(|t| t.get(key))
                .and_then(toml::Value::as_str)
                .map(str::to_string)
        };
        from(
            ws.and_then(|w| w.get("package"))
                .and_then(toml::Value::as_table),
        )
        .or_else(|| from(doc.get("package").and_then(toml::Value::as_table)))
    };
    let members = match ws {
        Some(ws) => {
            let list = |k: &str| -> Vec<String> {
                ws.get(k)
                    .and_then(toml::Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let excluded = list("exclude");
            let mut count = 0;
            for m in list("members") {
                count += expand_member(root, &m, &excluded);
            }
            count + usize::from(doc.contains_key("package"))
        }
        None => 1,
    };
    Ok(Some(CargoWorkspace {
        manifest: "Cargo.toml".into(),
        is_workspace: ws.is_some(),
        members,
        rust_version: pkg_field("rust-version"),
        edition: pkg_field("edition"),
    }))
}

/// Number of package directories a `members` entry names. A trailing `*`
/// segment is expanded one level; other globs are counted once.
/// Entries that point outside the repository count as nothing.
fn expand_member(root: &Path, member: &str, excluded: &[String]) -> usize {
    let member = member.trim_end_matches('/');
    let p = member.replace('\\', "/");
    if p.starts_with('/') || p.contains(':') || p.split('/').any(|s| s == "..") {
        return 0;
    }
    let Some(prefix) = member.strip_suffix("/*") else {
        return usize::from(!excluded.iter().any(|e| e == member));
    };
    let dir = root.join(prefix);
    // A linked folder is not followed out of the checkout.
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .filter(|e| {
            let rel = format!("{prefix}/{}", e.file_name().to_string_lossy());
            !excluded.iter().any(|x| *x == rel)
        })
        .count()
}

fn rust_toolchain(root: &Path) -> KitResult<Option<Sourced<String>>> {
    if let Some(t) = read_repo_text(root, "rust-toolchain.toml", 64 * 1024)? {
        let doc: toml::Table =
            t.text
                .parse()
                .map_err(|e: toml::de::Error| crate::error::ProjectKitError::Parse {
                    file: t.rel.clone(),
                    message: e.message().to_string(),
                })?;
        let channel = doc
            .get("toolchain")
            .and_then(|v| v.get("channel"))
            .and_then(toml::Value::as_str);
        let line = line_of(&t.text, "channel").unwrap_or(1);
        return Ok(channel.map(|c| Sourced::new(c.to_string(), SourceRef::new(t.rel, line))));
    }
    if let Some(t) = read_repo_text(root, "rust-toolchain", 4096)? {
        let first = t.text.lines().map(str::trim).find(|l| !l.is_empty());
        return Ok(first.map(|c| Sourced::new(c.to_string(), SourceRef::new(t.rel, 1))));
    }
    Ok(None)
}

pub(crate) fn line_of(text: &str, needle: &str) -> Option<u32> {
    text.lines()
        .position(|l| l.contains(needle))
        .map(|i| u32::try_from(i + 1).unwrap_or(u32::MAX))
}

static TFM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<TargetFrameworks?>\s*([A-Za-z0-9.;\-]{1,200})\s*</TargetFrameworks?>")
        .expect("constant regex")
});

fn dotnet(root: &Path, files: &RepoFiles, notes: &mut Vec<String>) -> Option<DotnetInfo> {
    let projects: Vec<&String> = files
        .files
        .iter()
        .filter(|f| {
            let l = f.to_ascii_lowercase();
            l.ends_with(".csproj") || l.ends_with(".fsproj") || l.ends_with(".sln")
        })
        .collect();
    let global = files.named("global.json").next();
    if projects.is_empty() && global.is_none() {
        return None;
    }
    let mut info = DotnetInfo {
        projects: projects
            .iter()
            .take(MAX_LISTED_PROJECTS)
            .map(|s| s.to_string())
            .collect(),
        project_count: projects.len(),
        ..DotnetInfo::default()
    };
    for p in projects
        .iter()
        .filter(|p| !p.to_ascii_lowercase().ends_with(".sln"))
        .take(200)
    {
        match read_repo_text(root, p, MANIFEST_CAP) {
            Ok(Some(t)) => {
                for cap in TFM.captures_iter(&t.text) {
                    for tfm in cap[1].split(';').map(str::trim).filter(|s| !s.is_empty()) {
                        if !info.target_frameworks.iter().any(|x| x == tfm) {
                            info.target_frameworks.push(tfm.to_string());
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(e) => notes.push(e.to_string()),
        }
    }
    info.target_frameworks.sort();
    if let Some(g) = global {
        match read_repo_text(root, g, 64 * 1024) {
            Ok(Some(t)) => match serde_json::from_str::<serde_json::Value>(&t.text) {
                Ok(v) => {
                    info.global_json_sdk = v
                        .pointer("/sdk/version")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                }
                Err(e) => notes.push(format!("{g}: not valid JSON ({e})")),
            },
            Ok(None) => {}
            Err(e) => notes.push(e.to_string()),
        }
    }
    Some(info)
}

fn node(root: &Path, files: &RepoFiles, notes: &mut Vec<String>) -> Vec<NodePackage> {
    let mut out = Vec::new();
    for pj in files.named("package.json").take(MAX_NODE_PACKAGES) {
        let dir = pj
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        let has = |name: &str| {
            let rel = if dir.is_empty() {
                name.to_string()
            } else {
                format!("{dir}/{name}")
            };
            files.files.binary_search(&rel).is_ok()
        };
        let manager = if has("pnpm-lock.yaml") {
            NodeManager::Pnpm
        } else if has("yarn.lock") {
            NodeManager::Yarn
        } else if has("bun.lockb") || has("bun.lock") {
            NodeManager::Bun
        } else {
            NodeManager::Npm
        };
        let engines_node = match read_repo_text(root, pj, MANIFEST_CAP) {
            Ok(Some(t)) => match serde_json::from_str::<serde_json::Value>(&t.text) {
                Ok(v) => v
                    .pointer("/engines/node")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                Err(e) => {
                    notes.push(format!("{pj}: not valid JSON ({e})"));
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                notes.push(e.to_string());
                None
            }
        };
        out.push(NodePackage {
            dir,
            manager,
            engines_node,
        });
    }
    out
}
