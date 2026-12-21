//! Fixed, owner-visible probes: a program from a constant list, looked up on
//! PATH, run with constant arguments (`--version`), no shell, a scrubbed
//! environment, a neutral working directory (so a repository's
//! `rust-toolchain` or `global.json` cannot make rustup or dotnet download
//! anything) and a timeout. Nothing from repository content reaches a probe.

use aai_tools::CancellationToken;
use aai_tools::process::{ProcessSpec, find_program, run_process, tool_env};
use async_trait::async_trait;
use std::ffi::OsString;
use std::time::Duration;

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// The program is not on PATH.
    NotFound,
    /// It ran; `ok` is a zero exit. `text` is stdout then stderr.
    Ran { ok: bool, text: String },
    /// It could not be run or did not finish in time.
    Failed(String),
}

/// Runs one probe. Implemented by [`SystemProber`]; tests script it.
#[async_trait]
pub trait Prober: Send + Sync {
    async fn probe(&self, program: &'static str, args: &'static [&'static str]) -> ProbeOutcome;
}

/// The probes this crate may run, and nothing else.
pub const PROBES: &[(&str, &[&str])] = &[
    ("rustc", &["--version"]),
    ("cargo", &["--version"]),
    ("cargo", &["clippy", "--version"]),
    ("cargo", &["fmt", "--version"]),
    ("rustup", &["toolchain", "list"]),
    ("dotnet", &["--list-sdks"]),
    ("node", &["--version"]),
    ("pwsh", &["--version"]),
    ("git", &["--version"]),
    ("winget", &["--version"]),
];

/// Set while a tool is asked for its version, so that asking changes nothing.
pub(crate) fn quiet_env() -> impl Iterator<Item = (OsString, OsString)> {
    [
        // Never let a rustup proxy install a toolchain while being asked its version.
        ("RUSTUP_AUTO_INSTALL", "0"),
        ("DOTNET_NOLOGO", "1"),
        ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
        ("DOTNET_SKIP_FIRST_TIME_EXPERIENCE", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
}

pub struct SystemProber {
    timeout: Duration,
}

impl Default for SystemProber {
    fn default() -> Self {
        Self {
            timeout: PROBE_TIMEOUT,
        }
    }
}

impl SystemProber {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

#[async_trait]
impl Prober for SystemProber {
    async fn probe(&self, program: &'static str, args: &'static [&'static str]) -> ProbeOutcome {
        if !PROBES.iter().any(|(p, a)| *p == program && *a == args) {
            return ProbeOutcome::Failed(format!(
                "{program} {} is not one of the fixed probes",
                args.join(" ")
            ));
        }
        let found = if cfg!(feature = "test-profile") {
            None
        } else {
            find_program(program)
        };
        let Some(path) = found else {
            return ProbeOutcome::NotFound;
        };
        let mut env = tool_env();
        env.extend(quiet_env());
        let spec = ProcessSpec {
            program: path,
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: std::env::temp_dir(),
            env,
            timeout: self.timeout,
            max_output_bytes: 16 * 1024,
        };
        match run_process(spec, &CancellationToken::new()).await {
            Ok(out) if out.timed_out => ProbeOutcome::Failed(format!(
                "{program} did not answer within {} s",
                self.timeout.as_secs()
            )),
            Ok(out) => ProbeOutcome::Ran {
                ok: out.exit_code == Some(0),
                text: format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
                    .trim()
                    .to_string(),
            },
            Err(e) => ProbeOutcome::Failed(format!("{program} could not be run: {e}")),
        }
    }
}
