//! What the helper-app service needs from the computer. Tests use fakes.

use crate::prereq::quiet_env;
use aai_tools::CancellationToken;
use aai_tools::process::{ProcessSpec, find_program, run_process, tool_env};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_OUTPUT: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostRun {
    Exited {
        code: Option<i32>,
        text: String,
    },
    TimedOut,
    Cancelled,
    /// It could not be started or watched.
    Failed(String),
}

#[async_trait]
pub trait HelperHost: Send + Sync {
    /// A program by its bare name, on PATH.
    fn find(&self, program: &str) -> Option<PathBuf> {
        // A test profile neither finds nor starts programs of this computer.
        if cfg!(feature = "test-profile") {
            return None;
        }
        find_program(program)
    }

    async fn run(
        &self,
        program: &Path,
        args: Vec<String>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> HostRun {
        run_confined(program, args, timeout, cancel).await
    }

    /// Make programs installed since this app started findable.
    async fn refresh_path(&self);
}

/// Runs a program confined to a job that dies with it, without a shell, in
/// the temp folder, as the user (never elevated) and without secrets in its
/// environment. An installer that needs administrator rights asks Windows for
/// them itself; the owner answers Windows, and nothing here sees or changes
/// that question.
async fn run_confined(
    program: &Path,
    args: Vec<String>,
    timeout: Duration,
    cancel: &CancellationToken,
) -> HostRun {
    let mut env = tool_env();
    env.extend(quiet_env());
    let spec = ProcessSpec {
        program: program.to_path_buf(),
        args,
        cwd: std::env::temp_dir(),
        env,
        timeout,
        max_output_bytes: MAX_OUTPUT,
    };
    match run_process(spec, cancel).await {
        Ok(out) if out.timed_out => HostRun::TimedOut,
        Ok(out) => HostRun::Exited {
            code: out.exit_code,
            text: format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
                .trim()
                .to_string(),
        },
        Err(aai_tools::ToolError::Cancelled) => HostRun::Cancelled,
        Err(e) => HostRun::Failed(e.to_string()),
    }
}
