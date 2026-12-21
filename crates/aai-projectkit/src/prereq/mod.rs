//! Prerequisite detection: does this computer have what the repository's
//! checks need (Rust and its components, the .NET SDK, Node, PowerShell 7,
//! Git)? Reports what is missing in plain words. Never installs anything;
//! installing is a separate, owner-requested flow (see [`crate::install`]).

mod probe;

pub(crate) use probe::quiet_env;
pub use probe::{PROBE_TIMEOUT, PROBES, ProbeOutcome, Prober, SystemProber};

use crate::plan::{CheckPlan, StepShell};
use crate::profile::ProjectProfile;
use crate::workflow::PrereqKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrereqStatus {
    /// Stable id: `rust`, `rust-clippy`, `rust-rustfmt`, `dotnet-sdk-8`, `node`, `pwsh`, `git`.
    pub id: String,
    pub name: String,
    /// What needs it, in plain words.
    pub needed_by: String,
    /// Version wanted, as the repository states it.
    pub required: Option<String>,
    /// Version found on this computer.
    pub found: Option<String>,
    pub ok: bool,
    /// Plain-words result ("Rust 1.89 or newer is needed; this computer has none").
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrereqReport {
    pub items: Vec<PrereqStatus>,
    /// winget is on this computer (install recipes can run).
    pub winget_available: bool,
}

impl PrereqReport {
    pub fn missing(&self) -> impl Iterator<Item = &PrereqStatus> {
        self.items.iter().filter(|i| !i.ok)
    }
}

/// Leading version number in text (`rustc 1.89.0 (..)` -> `1.89.0`, `v22.1.0` -> `22.1.0`).
pub fn version_in(text: &str) -> Option<String> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let v: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let v = v.trim_end_matches('.').to_string();
    (!v.is_empty()).then_some(v)
}

fn parts(v: &str) -> Vec<u64> {
    v.split('.').map_while(|p| p.parse().ok()).collect()
}

/// `found` >= `min`, comparing numeric parts.
pub fn at_least(found: &str, min: &str) -> bool {
    let (f, m) = (parts(found), parts(min));
    for i in 0..m.len().max(f.len()) {
        let (a, b) = (
            f.get(i).copied().unwrap_or(0),
            m.get(i).copied().unwrap_or(0),
        );
        if a != b {
            return a > b;
        }
    }
    true
}

/// `found` matches a CI-style version spec (`8.0.x`, `22`, `1.89`).
fn matches_spec(found: &str, spec: &str) -> bool {
    let want: Vec<&str> = spec
        .split('.')
        .take_while(|p| *p != "x" && *p != "*")
        .collect();
    let have: Vec<&str> = found.split('.').collect();
    !want.is_empty() && want.iter().enumerate().all(|(i, w)| have.get(i) == Some(w))
}

fn ran(o: &ProbeOutcome) -> Option<&str> {
    match o {
        ProbeOutcome::Ran { ok: true, text } => Some(text.as_str()),
        _ => None,
    }
}

fn why_missing(name: &str, o: &ProbeOutcome) -> String {
    match o {
        ProbeOutcome::NotFound => format!("{name} is not installed (not found on PATH)"),
        ProbeOutcome::Ran { text, .. } => format!(
            "{name} is on PATH but did not report a version: {}",
            crate::source::clip(text, 200)
        ),
        ProbeOutcome::Failed(e) => format!("{name} could not be checked: {e}"),
    }
}

struct Ctx<'a> {
    label: &'a str,
    items: Vec<PrereqStatus>,
}

impl Ctx<'_> {
    // One row of the report; every field is a column the caller fills.
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        id: &str,
        name: &str,
        uses: &str,
        required: Option<String>,
        found: Option<String>,
        ok: bool,
        message: String,
    ) {
        self.items.push(PrereqStatus {
            id: id.into(),
            name: name.into(),
            needed_by: format!("{}'s checks use {uses}", self.label),
            required,
            found,
            ok,
            message,
        });
    }
}

/// Check what the profile and plan need. `label` names the repository in messages.
pub async fn check_prerequisites(
    label: &str,
    profile: &ProjectProfile,
    plan: &CheckPlan,
    prober: &dyn Prober,
) -> PrereqReport {
    let mut cx = Ctx {
        label,
        items: Vec::new(),
    };
    let cmds: Vec<String> = plan
        .steps
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.command.to_ascii_lowercase())
        .collect();
    let uses = |w: &str| cmds.iter().any(|c| c.split_whitespace().any(|x| x == w));
    let ci = |f: &dyn Fn(&PrereqKind) -> Option<Option<String>>| {
        plan.prerequisites.iter().find_map(|p| f(&p.kind))
    };

    // Rust
    if profile.toolchains.cargo.is_some() || uses("cargo") {
        let pinned = profile
            .toolchains
            .rust_toolchain
            .as_ref()
            .map(|t| t.value.clone());
        let min = profile
            .toolchains
            .cargo
            .as_ref()
            .and_then(|c| c.rust_version.clone());
        let rustc = prober.probe("rustc", &["--version"]).await;
        match ran(&rustc).and_then(version_in) {
            None => cx.push(
                "rust",
                "Rust",
                "cargo",
                min.clone().or(pinned.clone()),
                None,
                false,
                why_missing("Rust", &rustc),
            ),
            Some(v) => {
                let mut msg = format!("Rust {v} is installed");
                let mut ok = true;
                if let Some(m) = &min
                    && !at_least(&v, m)
                {
                    ok = false;
                    msg = format!("Rust {m} or newer is needed; this computer has {v}");
                }
                if let Some(p) = pinned
                    .as_ref()
                    .filter(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))
                {
                    let list = prober.probe("rustup", &["toolchain", "list"]).await;
                    let has = ran(&list)
                        .is_some_and(|t| t.lines().any(|l| l.trim().starts_with(p.as_str())));
                    if !has {
                        ok = false;
                        msg = format!(
                            "the repository pins Rust {p}, which is not installed (installed: {v})"
                        );
                    }
                }
                cx.push("rust", "Rust", "cargo", min.or(pinned), Some(v), ok, msg);
            }
        }
        for (word, id, name, args) in [
            (
                "clippy",
                "rust-clippy",
                "Clippy",
                &["clippy", "--version"] as &'static [&'static str],
            ),
            ("fmt", "rust-rustfmt", "rustfmt", &["fmt", "--version"]),
        ] {
            if uses(word) && cx.items.iter().any(|i| i.id == "rust" && i.found.is_some()) {
                let o = prober.probe("cargo", args).await;
                let found = ran(&o).and_then(version_in);
                let ok = found.is_some();
                let msg = if ok {
                    format!("{name} is installed")
                } else {
                    format!("the Rust component {name} is missing (rustup can add it)")
                };
                cx.push(id, name, &format!("cargo {word}"), None, found, ok, msg);
            }
        }
    }

    // .NET SDK
    let ci_dotnet = ci(&|k| match k {
        PrereqKind::Dotnet { version } => Some(version.clone()),
        _ => None,
    });
    if profile.toolchains.dotnet.is_some() || ci_dotnet.is_some() || uses("dotnet") {
        let required = ci_dotnet.flatten().or_else(|| {
            profile
                .toolchains
                .dotnet
                .as_ref()
                .and_then(|d| d.global_json_sdk.clone())
        });
        let major = required
            .as_deref()
            .and_then(|r| r.split('.').next().map(str::to_string))
            .filter(|m| m.chars().all(|c| c.is_ascii_digit()) && !m.is_empty());
        let id = major
            .as_ref()
            .map(|m| format!("dotnet-sdk-{m}"))
            .unwrap_or_else(|| "dotnet-sdk".into());
        let name = major
            .as_ref()
            .map(|m| format!(".NET {m} SDK"))
            .unwrap_or_else(|| ".NET SDK".into());
        let o = prober.probe("dotnet", &["--list-sdks"]).await;
        let sdks: Vec<String> = ran(&o)
            .map(|t| {
                t.lines()
                    .filter_map(|l| l.split_whitespace().next())
                    .filter_map(version_in)
                    .collect()
            })
            .unwrap_or_default();
        let hit = sdks
            .iter()
            .find(|s| required.as_deref().is_none_or(|r| matches_spec(s, r)))
            .cloned();
        let msg = match (&hit, sdks.is_empty()) {
            (Some(v), _) => format!("{name} {v} is installed"),
            (None, true) => why_missing(&name, &o),
            (None, false) => format!("{name} is needed; this computer has {}", sdks.join(", ")),
        };
        cx.push(
            &id,
            &name,
            "dotnet",
            required,
            hit.clone(),
            hit.is_some(),
            msg,
        );
    }

    // Node
    let ci_node: Vec<String> = plan
        .prerequisites
        .iter()
        .filter_map(|p| match &p.kind {
            PrereqKind::Node { version } => version.clone(),
            _ => None,
        })
        .collect();
    if !profile.toolchains.node.is_empty()
        || !ci_node.is_empty()
        || uses("node")
        || uses("npm")
        || uses("pnpm")
    {
        let o = prober.probe("node", &["--version"]).await;
        let found = ran(&o).and_then(version_in);
        let min = ci_node.iter().filter_map(|v| version_in(v)).min_by(|a, b| {
            if at_least(a, b) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Less
            }
        });
        let (ok, msg) = match (&found, &min) {
            (None, _) => (false, why_missing("Node.js", &o)),
            (Some(v), Some(m)) if !at_least(v, m) => (
                false,
                format!("Node.js {m} or newer is needed; this computer has {v}"),
            ),
            (Some(v), _) => (true, format!("Node.js {v} is installed")),
        };
        cx.push(
            "node",
            "Node.js",
            "node",
            (!ci_node.is_empty()).then(|| ci_node.join(" or ")),
            found,
            ok,
            msg,
        );
    }

    // PowerShell 7
    if plan
        .steps
        .iter()
        .any(|s| s.enabled && s.shell == StepShell::Pwsh)
        || uses("pwsh")
    {
        let o = prober.probe("pwsh", &["--version"]).await;
        let found = ran(&o).and_then(version_in);
        let msg = match &found {
            Some(v) => format!("PowerShell {v} is installed"),
            None => why_missing("PowerShell 7 (pwsh)", &o),
        };
        cx.push(
            "pwsh",
            "PowerShell 7",
            "pwsh",
            None,
            found.clone(),
            found.is_some(),
            msg,
        );
    }

    // Git: employees always need it.
    let o = prober.probe("git", &["--version"]).await;
    let found = ran(&o).and_then(version_in);
    let msg = match &found {
        Some(v) => format!("Git {v} is installed"),
        None => why_missing("Git", &o),
    };
    cx.push(
        "git",
        "Git",
        "git",
        None,
        found.clone(),
        found.is_some(),
        msg,
    );

    let winget_available =
        cfg!(windows) && ran(&prober.probe("winget", &["--version"]).await).is_some();
    PrereqReport {
        items: cx.items,
        winget_available,
    }
}
