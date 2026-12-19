//! `sys.detect_toolchains`: find installed compilers, SDKs and build tools.
//!
//! id `sys.detect_toolchains`, permission `sys.inspect`, risk Low, effect
//! Read. Each tool is detected by actually running it (through the confined
//! process runner), so a PATH entry that does not work - such as the Windows
//! Store `python.exe` placeholder - is reported as not installed.

use super::describe;
use super::shell_policy::{ProjectFacts, normalise_program};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::process::{ProcessSpec, find_program, run_process, tool_env};
use crate::tool::Tool;
use aai_core::RiskLevel;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// One detected (or missing) toolchain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Toolchain {
    pub name: String,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    /// Why it counts as missing, when a candidate was found but unusable.
    pub note: Option<String>,
}

impl Toolchain {
    fn missing(name: &str, note: Option<String>) -> Self {
        Self {
            name: name.to_string(),
            installed: false,
            version: None,
            path: None,
            note,
        }
    }
}

/// How to ask one tool for its version. Later candidates are fallbacks.
struct Probe {
    name: &'static str,
    candidates: &'static [(&'static str, &'static [&'static str])],
}

const PROBES: &[Probe] = &[
    Probe {
        name: "rustc",
        candidates: &[("rustc", &["--version"])],
    },
    Probe {
        name: "cargo",
        candidates: &[("cargo", &["--version"])],
    },
    Probe {
        name: "node",
        candidates: &[("node", &["--version"])],
    },
    Probe {
        name: "npm",
        candidates: &[("npm", &["--version"])],
    },
    Probe {
        name: "pnpm",
        candidates: &[("pnpm", &["--version"])],
    },
    Probe {
        name: "python",
        candidates: &[
            ("python", &["--version"]),
            ("python3", &["--version"]),
            ("py", &["--version"]),
        ],
    },
    Probe {
        name: "dotnet",
        candidates: &[("dotnet", &["--version"])],
    },
    Probe {
        name: "go",
        candidates: &[("go", &["version"])],
    },
    Probe {
        name: "java",
        candidates: &[("java", &["-version"])],
    },
    Probe {
        name: "git",
        candidates: &[("git", &["--version"])],
    },
    Probe {
        name: "cmake",
        candidates: &[("cmake", &["--version"])],
    },
];

pub struct DetectToolchains {
    descriptor: ToolDescriptor,
}

impl DetectToolchains {
    pub fn new() -> Self {
        let descriptor = describe(
            "sys.detect_toolchains",
            "Detect toolchains",
            "Detect which compilers, SDKs and build tools are installed on this machine and their versions: \
             rustc, cargo, node, npm, pnpm, python, dotnet, go, java, git, cmake and MSVC.",
            json!({"type": "object", "additionalProperties": false, "properties": {}}),
            "One line per tool with its version, or 'not installed'.",
            perm::SYS_INSPECT,
            ExecEnvironment::Process,
            Duration::from_secs(90),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor }
    }
}

impl Default for DetectToolchains {
    fn default() -> Self {
        Self::new()
    }
}

/// First non-empty line of the tool's output (java prints its version to stderr).
fn version_line(stdout: &str, stderr: &str) -> Option<String> {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(200).collect())
}

async fn run_probe(
    program: PathBuf,
    args: &[&str],
    cwd: PathBuf,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let spec = ProcessSpec {
        program,
        args: args.iter().map(|a| (*a).to_string()).collect(),
        cwd,
        env: tool_env(),
        timeout: PROBE_TIMEOUT,
        max_output_bytes: 8 * 1024,
    };
    let out = run_process(spec, cancel).await.map_err(|e| e.to_string())?;
    if out.timed_out {
        return Err("did not answer within the time limit".to_string());
    }
    if out.exit_code != Some(0) {
        return Err(format!("exited with {:?}", out.exit_code));
    }
    version_line(&out.stdout, &out.stderr).ok_or_else(|| "printed no version".to_string())
}

/// Where to probe `program` (found at `path`) from: the workspace, so that
/// ordinary per-project pins are reflected - unless a project file there
/// would make even a version query run project-chosen code (a toolchain or
/// SDK selected by path, a package manager downloaded from a URL). Then the
/// program's own directory is used and the pin is ignored. This tool is Low
/// risk and never approved, so it must never execute workspace content.
fn probe_dir(program: &str, path: &Path, cwd: &Path, project: &ProjectFacts) -> PathBuf {
    let name = normalise_program(program).unwrap_or_default();
    match (project.hazard_for(&name, true), path.parent()) {
        (Some(_), Some(own_dir)) => own_dir.to_path_buf(),
        _ => cwd.to_path_buf(),
    }
}

async fn detect(
    probe_name: &str,
    candidates: &[(&str, &[&str])],
    cwd: PathBuf,
    project: ProjectFacts,
    cancel: CancellationToken,
) -> Toolchain {
    let mut note = None;
    for (program, args) in candidates {
        let Some(path) = find_program(program) else {
            continue;
        };
        let dir = probe_dir(program, &path, &cwd, &project);
        match run_probe(path.clone(), args, dir, &cancel).await {
            Ok(version) => {
                return Toolchain {
                    name: probe_name.to_string(),
                    installed: true,
                    version: Some(version),
                    path: Some(path.to_string_lossy().into_owned()),
                    note: None,
                };
            }
            Err(reason) => {
                note = Some(format!(
                    "{} was found but is not usable: {reason}",
                    path.display()
                ))
            }
        }
    }
    Toolchain::missing(probe_name, note)
}

/// MSVC is not on PATH outside a developer prompt; ask the Visual Studio
/// installer's `vswhere`, falling back to `cl` if it happens to be on PATH.
async fn detect_msvc(cwd: PathBuf, cancel: CancellationToken) -> Toolchain {
    const NAME: &str = "msvc";
    if !cfg!(windows) {
        return Toolchain::missing(NAME, None);
    }
    let vswhere = ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| {
            PathBuf::from(root)
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe")
        })
        .find(|p| p.is_file());
    let mut note = None;
    if let Some(vswhere) = vswhere {
        let spec = ProcessSpec {
            program: vswhere,
            args: [
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-format",
                "json",
                "-utf8",
            ]
            .iter()
            .map(|a| (*a).to_string())
            .collect(),
            cwd,
            env: tool_env(),
            timeout: PROBE_TIMEOUT,
            max_output_bytes: 64 * 1024,
        };
        match run_process(spec, &cancel).await {
            Ok(out) if out.exit_code == Some(0) => match serde_json::from_str::<Value>(&out.stdout)
            {
                Ok(parsed) => {
                    if let Some(install) = parsed.as_array().and_then(|a| a.first()) {
                        let text = |key: &str| {
                            install.get(key).and_then(Value::as_str).map(str::to_string)
                        };
                        let version = match (text("displayName"), text("installationVersion")) {
                            (Some(name), Some(version)) => Some(format!("{name} ({version})")),
                            (name, version) => version.or(name),
                        };
                        return Toolchain {
                            name: NAME.to_string(),
                            installed: true,
                            version,
                            path: text("installationPath"),
                            note: None,
                        };
                    }
                }
                Err(e) => note = Some(format!("vswhere output could not be parsed: {e}")),
            },
            Ok(out) => note = Some(format!("vswhere exited with {:?}", out.exit_code)),
            Err(e) => note = Some(format!("vswhere could not be run: {e}")),
        }
    }
    if let Some(cl) = find_program("cl") {
        return Toolchain {
            name: NAME.to_string(),
            installed: true,
            version: None,
            path: Some(cl.to_string_lossy().into_owned()),
            note: Some("cl.exe is on PATH; version unknown".to_string()),
        };
    }
    Toolchain::missing(NAME, note)
}

#[async_trait]
impl Tool for DetectToolchains {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, _args: Value) -> Result<ToolOutput, ToolError> {
        // Probed from the workspace root so that per-project pins
        // (rust-toolchain.toml, .nvmrc shims, global.json) are reflected.
        let cwd = ctx.workspace.root().to_path_buf();
        let project = ProjectFacts::scan(&cwd, &cwd);
        let mut tasks = Vec::new();
        for probe in PROBES {
            tasks.push(tokio::spawn(detect(
                probe.name,
                probe.candidates,
                cwd.clone(),
                project.clone(),
                ctx.cancel.clone(),
            )));
        }
        tasks.push(tokio::spawn(detect_msvc(cwd, ctx.cancel.clone())));

        let mut toolchains = Vec::with_capacity(tasks.len());
        for task in tasks {
            toolchains.push(
                task.await
                    .map_err(|e| ToolError::Execution(format!("toolchain probe failed: {e}")))?,
            );
        }
        if ctx.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }

        let lines: Vec<String> = toolchains
            .iter()
            .map(|t| match (&t.version, t.installed, &t.note) {
                (Some(version), true, _) => format!("{}: {version}", t.name),
                (None, true, note) => format!(
                    "{}: installed ({})",
                    t.name,
                    note.as_deref().unwrap_or("version unknown")
                ),
                (_, false, Some(note)) => format!("{}: not installed ({note})", t.name),
                (_, false, None) => format!("{}: not installed", t.name),
            })
            .collect();
        Ok(ToolOutput::text(lines.join("\n")).with_data(json!({ "toolchains": toolchains })))
    }
}

#[cfg(test)]
mod tests;
