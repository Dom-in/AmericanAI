//! What the helper-app service needs from the computer. Tests use fakes.

use crate::prereq::quiet_env;
use aai_tools::CancellationToken;
use aai_tools::process::{ProcessSpec, find_program, run_process, system, tool_env};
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
    /// A program by its bare name, on PATH; winget where Windows installed it.
    fn find(&self, program: &str) -> Option<PathBuf> {
        // A test profile neither finds nor starts programs of this computer.
        if cfg!(feature = "test-profile") {
            return None;
        }
        if program == "winget" {
            return system::winget_path();
        }
        find_program(program)
    }

    /// Whether AmericanAI itself was started as administrator. Everything it
    /// starts then has those rights, and Windows asks nothing.
    fn elevated(&self) -> bool {
        system::is_elevated()
    }

    /// Whether an installer of this winget package can be seen running. One
    /// that Windows started with administrator rights outlives winget.
    fn installer_running(&self, package: &str) -> bool {
        if cfg!(feature = "test-profile") {
            return false;
        }
        system::msi_is_installing()
            || names_match(
                &downloaded_installers(&std::env::temp_dir().join("WinGet"), package),
                &system::running_programs(),
            )
    }

    /// How long to wait for an installer that cannot be seen: the owner may
    /// just be answering Windows.
    fn unseen_installer_wait(&self) -> Duration {
        Duration::from_secs(60)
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

/// The names, without extension, of the installers winget downloaded for a
/// package. It keeps them in `<temp>/WinGet/<package>.<version>` while they run.
fn downloaded_installers(winget_temp: &Path, package: &str) -> Vec<String> {
    let prefix = format!("{package}.").to_lowercase();
    let folders = std::fs::read_dir(winget_temp)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| {
            let name = d.file_name().to_string_lossy().to_lowercase();
            name.starts_with(&prefix)
        });
    folders
        .filter_map(|d| std::fs::read_dir(d.path()).ok())
        .flatten()
        .flatten()
        .filter_map(|f| stem(&f.file_name().to_string_lossy()))
        .collect()
}

/// Setup programs start a copy of themselves with another extension.
fn stem(name: &str) -> Option<String> {
    let stem = Path::new(name).file_stem()?.to_string_lossy();
    Some(stem.to_lowercase())
}

fn names_match(installers: &[String], running: &[String]) -> bool {
    running
        .iter()
        .filter_map(|p| stem(p))
        .any(|p| installers.contains(&p))
}

/// Runs a program confined to a job that dies with it, without a shell, in
/// the temp folder, with the rights AmericanAI has and without secrets in its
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installer_is_known_by_the_file_winget_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        for (folder, file) in [
            ("Git.Git.2.56.1.2", "Git-2.56.1.2-64-bit.exe"),
            ("Git.GitLFS.3.7", "git-lfs-windows.exe"),
            ("cache", "other.exe"),
        ] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join(file), "").unwrap();
        }
        let git = downloaded_installers(dir.path(), "Git.Git");
        assert_eq!(git, ["git-2.56.1.2-64-bit"]);
        let running = |name: &str| names_match(&git, &["explorer.exe".into(), name.into()]);
        assert!(running("Git-2.56.1.2-64-bit.exe"));
        assert!(running("Git-2.56.1.2-64-bit.tmp"), "its unpacked copy");
        assert!(!running("git.exe") && !running("git-lfs-windows.exe"));
        assert!(downloaded_installers(&dir.path().join("none"), "Git.Git").is_empty());
    }
}
