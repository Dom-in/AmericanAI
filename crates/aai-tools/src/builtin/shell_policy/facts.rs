//! Project files that turn inert commands into code execution.

use std::path::Path;

/// Project files that make an otherwise inert command execute code chosen by
/// whoever wrote the workspace. Collected for the directories a command reads
/// configuration from: its working directory and every ancestor up to the
/// workspace root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFacts {
    /// `.cargo/config` or `.cargo/config.toml`: aliases (which can shadow
    /// `fmt`), `rustc-wrapper`, linkers, runners and `[env]`.
    pub cargo_config: bool,
    /// `rust-toolchain(.toml)` that names a toolchain by path: rustup then
    /// runs `cargo`/`rustc`/`rustfmt` binaries from that directory.
    pub rust_toolchain_path: bool,
    /// `global.json` with SDK `paths`: the `dotnet` host then loads an SDK
    /// from the workspace.
    pub dotnet_sdk_paths: bool,
    /// `package.json` whose `packageManager` is a URL: corepack shims
    /// download and run it.
    pub package_manager_url: bool,
}

/// Largest project file inspected; anything bigger counts as a hazard.
pub(super) const MAX_FACT_FILE: u64 = 256 * 1024;

impl ProjectFacts {
    /// Inspect `cwd` and its ancestors up to and including `root`. A `cwd`
    /// outside `root` is inspected on its own.
    pub fn scan(root: &Path, cwd: &Path) -> Self {
        let mut facts = Self::default();
        let mut dir = Some(cwd);
        while let Some(d) = dir {
            facts.inspect(d);
            if d == root || !d.starts_with(root) {
                break;
            }
            dir = d.parent();
        }
        facts
    }

    fn inspect(&mut self, dir: &Path) {
        let cargo = dir.join(".cargo");
        if cargo.join("config").exists() || cargo.join("config.toml").exists() {
            self.cargo_config = true;
        }
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            match read_fact_file(&dir.join(name)) {
                Ok(None) => {}
                Ok(Some(text)) => {
                    let lower = text.to_lowercase();
                    if lower.trim().is_empty()
                        || lower.contains("path")
                        || lower.contains('/')
                        || lower.contains('\\')
                    {
                        self.rust_toolchain_path = true;
                    }
                }
                Err(e) => {
                    note_unreadable(&dir.join(name), &e);
                    self.rust_toolchain_path = true;
                }
            }
        }
        match read_fact_file(&dir.join("global.json")) {
            Ok(None) => {}
            Ok(Some(text)) => {
                if text.to_lowercase().contains("\"paths\"") {
                    self.dotnet_sdk_paths = true;
                }
            }
            Err(e) => {
                note_unreadable(&dir.join("global.json"), &e);
                self.dotnet_sdk_paths = true;
            }
        }
        match read_fact_file(&dir.join("package.json")) {
            Ok(None) => {}
            Ok(Some(text)) => {
                let url = match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(v) => v
                        .get("packageManager")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|pm| {
                            pm.contains(':') || pm.contains('/') || pm.contains('\\')
                        }),
                    // Unparseable: no tool would honour it, but stay on the safe side.
                    Err(_) => text.contains("packageManager"),
                };
                if url {
                    self.package_manager_url = true;
                }
            }
            Err(e) => {
                note_unreadable(&dir.join("package.json"), &e);
                self.package_manager_url = true;
            }
        }
    }

    /// Why `program` (normalised name) may run project-chosen code here.
    /// `info_only` is a lone `--version`-style query, which cargo aliases
    /// cannot redefine.
    pub fn hazard_for(&self, program: &str, info_only: bool) -> Option<&'static str> {
        let rustup_proxied = matches!(
            program,
            "cargo" | "rustc" | "rustfmt" | "rustdoc" | "cargo-fmt" | "cargo-clippy"
        );
        if rustup_proxied && self.rust_toolchain_path {
            return Some("the project's rust-toolchain file selects a toolchain by path");
        }
        if program == "cargo" && self.cargo_config && !info_only {
            return Some(
                "the project has a .cargo/config file, which can redefine cargo commands and wrappers",
            );
        }
        if program == "dotnet" && self.dotnet_sdk_paths {
            return Some("the project's global.json loads the .NET SDK from a path");
        }
        if matches!(program, "npm" | "pnpm" | "yarn") && self.package_manager_url {
            return Some("the project's package.json downloads its package manager from a URL");
        }
        None
    }
}

/// Why a project file could not be inspected. Callers treat it as a hazard:
/// a file the policy cannot read is never assumed to be harmless.
#[derive(Debug)]
pub(super) enum FactFileError {
    /// The path exists but is not a regular file (directory, odd reparse point).
    NotAFile,
    /// Bigger than [`MAX_FACT_FILE`].
    TooBig(u64),
    /// Metadata or contents could not be read (permissions, invalid UTF-8, ...).
    Io(std::io::Error),
}

impl std::fmt::Display for FactFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAFile => f.write_str("not a regular file"),
            Self::TooBig(len) => write!(f, "{len} bytes, over the {MAX_FACT_FILE}-byte limit"),
            Self::Io(e) => write!(f, "unreadable: {e}"),
        }
    }
}

/// Record why a project file was treated as a hazard without inspecting it.
pub(super) fn note_unreadable(path: &Path, err: &FactFileError) {
    tracing::warn!(path = %path.display(), reason = %err, "project file could not be inspected; treating it as a hazard");
}

/// Contents of a small project file: `Ok(None)` when absent, `Err` when it
/// exists but cannot be inspected.
pub(super) fn read_fact_file(path: &Path) -> Result<Option<String>, FactFileError> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(FactFileError::Io(e)),
    };
    if !meta.is_file() {
        return Err(FactFileError::NotAFile);
    }
    if meta.len() > MAX_FACT_FILE {
        return Err(FactFileError::TooBig(meta.len()));
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(FactFileError::Io)
}
