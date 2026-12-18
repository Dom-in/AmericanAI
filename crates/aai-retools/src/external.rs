//! `re.tools_detect`: whether external reverse-engineering programs (Ghidra
//! headless, radare2, ILSpy CLI, jadx) are installed. Detection only looks
//! for files on PATH and in well-known install folders; nothing is run,
//! loaded or installed.

use crate::common::{describe, output};
use aai_tools::{Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Most directory entries looked at per install folder.
const MAX_DIR_ENTRIES: usize = 500;
/// Most PATH entries looked at.
const MAX_PATH_DIRS: usize = 256;

/// One external program and where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTool {
    pub id: &'static str,
    pub purpose: &'static str,
    /// Executables or launch scripts found (empty: not installed or not found).
    pub found: Vec<PathBuf>,
}

struct Spec {
    id: &'static str,
    purpose: &'static str,
    /// File names looked for in PATH directories.
    commands: &'static [&'static str],
    /// Install folders start with this (case-insensitive), e.g. `ghidra_11.2_PUBLIC`.
    folder_prefix: &'static str,
    /// Launchers relative to an install folder.
    launchers: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec {
        id: "ghidra",
        purpose: "Ghidra headless analyzer: disassembly and decompilation of native code",
        commands: &["analyzeHeadless.bat", "analyzeHeadless"],
        folder_prefix: "ghidra",
        launchers: &[
            "support/analyzeHeadless.bat",
            "support/analyzeHeadless",
            "current/support/analyzeHeadless.bat",
        ],
    },
    Spec {
        id: "radare2",
        purpose: "radare2: disassembly, binary patching analysis, scripting",
        commands: &["radare2.exe", "r2.exe", "radare2", "r2"],
        folder_prefix: "radare2",
        launchers: &["bin/radare2.exe", "bin/radare2", "current/bin/radare2.exe"],
    },
    Spec {
        id: "ilspycmd",
        purpose: "ILSpy command line: decompiles .NET assemblies to C#",
        commands: &["ilspycmd.exe", "ilspycmd"],
        folder_prefix: "ilspy",
        launchers: &["ilspycmd.exe", "current/ilspycmd.exe"],
    },
    Spec {
        id: "jadx",
        purpose: "jadx: decompiles Android DEX/APK and Java bytecode",
        commands: &["jadx.bat", "jadx"],
        folder_prefix: "jadx",
        launchers: &["bin/jadx.bat", "bin/jadx", "current/bin/jadx.bat"],
    },
];

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

/// Detect against explicit PATH directories and install parents. `notes`
/// receives every folder that could not be read for a reason other than not
/// existing.
pub(crate) fn detect_in(
    path_dirs: &[PathBuf],
    install_parents: &[PathBuf],
    notes: &mut Vec<String>,
) -> Vec<ExternalTool> {
    let mut children: Vec<PathBuf> = Vec::new();
    for parent in install_parents {
        match std::fs::read_dir(parent) {
            Ok(entries) => {
                for entry in entries.take(MAX_DIR_ENTRIES) {
                    match entry {
                        Ok(e) => children.push(e.path()),
                        Err(err) => notes.push(format!("{}: {err}", parent.display())),
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => notes.push(format!("{}: {e}", parent.display())),
        }
    }
    SPECS
        .iter()
        .map(|spec| {
            let mut found: Vec<PathBuf> = Vec::new();
            for dir in path_dirs.iter().take(MAX_PATH_DIRS) {
                for cmd in spec.commands {
                    let p = dir.join(cmd);
                    if is_file(&p) && !found.contains(&p) {
                        found.push(p);
                    }
                }
            }
            for child in &children {
                let name = child
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase());
                if !name.is_some_and(|n| n.starts_with(spec.folder_prefix)) {
                    continue;
                }
                for l in spec.launchers {
                    let p = child.join(l);
                    if is_file(&p) && !found.contains(&p) {
                        found.push(p);
                    }
                }
            }
            ExternalTool {
                id: spec.id,
                purpose: spec.purpose,
                found,
            }
        })
        .collect()
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Detect on this machine: PATH, the user's .NET global tools folder, and
/// the usual install folders (Program Files, user programs, scoop, /opt).
pub fn detect_external_tools() -> (Vec<ExternalTool>, Vec<String>) {
    let mut path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let home = env_dir("USERPROFILE").or_else(|| env_dir("HOME"));
    if let Some(h) = &home {
        path_dirs.push(h.join(".dotnet").join("tools"));
    }
    let mut parents: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .iter()
        .filter_map(|v| env_dir(v))
        .collect();
    if let Some(local) = env_dir("LOCALAPPDATA") {
        parents.push(local.join("Programs"));
    }
    if let Some(h) = &home {
        parents.push(h.clone());
        parents.push(h.join("tools"));
        parents.push(h.join("scoop").join("apps"));
    }
    if cfg!(windows) {
        parents.push(PathBuf::from("C:\\tools"));
    } else {
        for p in [
            "/opt",
            "/usr/local",
            "/usr/share",
            "/usr/local/opt",
            "/opt/homebrew/opt",
        ] {
            parents.push(PathBuf::from(p));
        }
    }
    parents.dedup();
    let mut notes = Vec::new();
    let tools = detect_in(&path_dirs, &parents, &mut notes);
    (tools, notes)
}

pub(crate) struct ReToolsDetect {
    d: ToolDescriptor,
}

impl ReToolsDetect {
    pub fn new() -> Self {
        Self {
            d: describe(
                "re.tools_detect",
                "Detect RE programs",
                "Report whether Ghidra (headless), radare2, ILSpy CLI (ilspycmd) and jadx are installed on this computer. \
                 Only looks for their files; it never runs or installs them.",
                json!({"type": "object", "properties": {}, "additionalProperties": false}),
                "for each program: found or not, and where",
            ),
        }
    }
}

#[async_trait]
impl Tool for ReToolsDetect {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    async fn execute(&self, _ctx: &ToolContext, _args: Value) -> Result<ToolOutput, ToolError> {
        let (tools, notes) = crate::common::blocking(|| Ok(detect_external_tools())).await?;
        let mut text = String::from(
            "External reverse-engineering programs (detected only; nothing was run):\n",
        );
        for t in &tools {
            if t.found.is_empty() {
                text.push_str(&format!("- {}: not found ({})\n", t.id, t.purpose));
            } else {
                let paths: Vec<String> = t.found.iter().map(|p| p.display().to_string()).collect();
                text.push_str(&format!(
                    "- {}: found at {} ({})\n",
                    t.id,
                    paths.join(", "),
                    t.purpose
                ));
            }
        }
        text.push_str(
            "Running any of them is not available through re.* tools; it would go through shell.run and the \
             company's approval policy.\n",
        );
        for n in &notes {
            text.push_str(&format!("note: could not read {n}\n"));
        }
        let data = json!({
            "tools": tools.iter().map(|t| json!({
                "id": t.id, "installed": !t.found.is_empty(),
                "paths": t.found.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "notes": notes,
        });
        Ok(output(text, data, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tools_on_path_and_in_install_folders() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("r2.exe"), b"not a real program").unwrap();
        let ghidra = dir
            .path()
            .join("apps")
            .join("ghidra_11.2_PUBLIC")
            .join("support");
        std::fs::create_dir_all(&ghidra).unwrap();
        std::fs::write(ghidra.join("analyzeHeadless.bat"), b"rem").unwrap();
        let mut notes = Vec::new();
        let missing = dir.path().join("does-not-exist");
        let tools = detect_in(
            &[bin.clone(), missing.clone()],
            &[dir.path().join("apps"), missing],
            &mut notes,
        );
        let get = |id: &str| tools.iter().find(|t| t.id == id).unwrap();
        assert_eq!(get("radare2").found, vec![bin.join("r2.exe")]);
        assert_eq!(
            get("ghidra").found,
            vec![ghidra.join("analyzeHeadless.bat")]
        );
        assert!(get("jadx").found.is_empty());
        assert!(get("ilspycmd").found.is_empty());
        assert!(notes.is_empty(), "{notes:?}");
    }
}
