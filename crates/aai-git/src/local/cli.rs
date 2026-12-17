//! Process runner for the `git` executable.
//!
//! Every invocation is non-interactive, has an explicit working directory, a
//! timeout and an optional cap on captured output. Credentials are passed only
//! through the child's environment (`GIT_CONFIG_*` → a host-scoped
//! `http.extraheader`), so they never appear on a command line, in a remote
//! URL or in any config file, and they are redacted from captured stderr.

use crate::error::{GitError, GitResult};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

const STDERR_CAP: usize = 64 * 1024;

/// HTTP credential for one fetch/push/clone, scoped to a URL prefix so it is
/// never sent to another host (submodules, redirects).
#[derive(Clone)]
pub struct GitAuth {
    /// e.g. `https://github.com/`. The header is only attached to URLs under it.
    url_prefix: String,
    username: String,
    token: String,
}

impl GitAuth {
    /// Token authentication over HTTPS. For GitHub the username is
    /// `x-access-token`; the token is a PAT / fine-grained token / app token.
    pub fn token(url_prefix: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            url_prefix: url_prefix.into(),
            username: "x-access-token".into(),
            token: token.into(),
        }
    }

    pub fn with_username(mut self, username: impl Into<String>) -> Self {
        self.username = username.into();
        self
    }

    fn basic(&self) -> String {
        base64(format!("{}:{}", self.username, self.token).as_bytes())
    }

    fn secrets(&self) -> Vec<String> {
        vec![self.token.clone(), self.basic()]
    }
}

impl std::fmt::Debug for GitAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitAuth")
            .field("url_prefix", &self.url_prefix)
            .field("token", &"***")
            .finish()
    }
}

/// Handle on the git executable plus the environment every command runs with.
#[derive(Debug, Clone)]
pub struct GitCli {
    program: OsString,
    timeout: Duration,
    env: Vec<(OsString, OsString)>,
}

impl Default for GitCli {
    fn default() -> Self {
        Self::new()
    }
}

/// One command to run.
pub(crate) struct Cmd<'a> {
    pub args: Vec<OsString>,
    pub dir: Option<&'a Path>,
    pub env: Vec<(OsString, OsString)>,
    pub auth: Option<&'a GitAuth>,
    /// Stop reading stdout after this many bytes and mark the output truncated.
    pub max_stdout: Option<usize>,
    /// Return the output instead of an error on a non-zero exit.
    pub allow_failure: bool,
}

impl<'a> Cmd<'a> {
    pub fn new<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Self {
            args: args
                .into_iter()
                .map(|a| a.as_ref().to_os_string())
                .collect(),
            dir: None,
            env: Vec::new(),
            auth: None,
            max_stdout: None,
            allow_failure: false,
        }
    }
    pub fn dir(mut self, dir: &'a Path) -> Self {
        self.dir = Some(dir);
        self
    }
    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.args.push(a.as_ref().to_os_string());
        self
    }
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_os_string()));
        self
    }
    pub fn env(mut self, k: impl AsRef<OsStr>, v: impl AsRef<OsStr>) -> Self {
        self.env
            .push((k.as_ref().to_os_string(), v.as_ref().to_os_string()));
        self
    }
    pub fn auth(mut self, auth: Option<&'a GitAuth>) -> Self {
        self.auth = auth;
        self
    }
    pub fn max_stdout(mut self, cap: usize) -> Self {
        self.max_stdout = Some(cap);
        self
    }
    pub fn allow_failure(mut self) -> Self {
        self.allow_failure = true;
        self
    }
}

#[derive(Debug)]
pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub code: Option<i32>,
    pub truncated: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn trimmed(&self) -> String {
        self.text().trim().to_string()
    }
}

impl GitCli {
    /// Use `git` from `PATH`: the same executable, version and configuration the user has.
    pub fn new() -> Self {
        Self {
            program: "git".into(),
            timeout: Duration::from_secs(120),
            env: Vec::new(),
        }
    }

    pub fn with_program(mut self, program: impl Into<OsString>) -> Self {
        self.program = program.into();
        self
    }

    /// Timeout applied to each command (default 120s).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Extra environment for every command.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Ignore system and user-level git configuration, reading `global_config`
    /// instead (it may not exist). Used by tests and by sandboxed agents so that
    /// a user's aliases, hooks path or signing setup cannot change behaviour.
    pub fn hermetic(self, global_config: impl Into<PathBuf>) -> Self {
        self.with_env("GIT_CONFIG_NOSYSTEM", "1")
            .with_env("GIT_CONFIG_GLOBAL", global_config.into())
    }

    /// `git --version`, e.g. `git version 2.56.0`.
    pub async fn version(&self) -> GitResult<String> {
        Ok(self.run(Cmd::new(["--version"])).await?.trimmed())
    }

    pub(crate) async fn run(&self, cmd: Cmd<'_>) -> GitResult<Output> {
        let secrets = cmd.auth.map(GitAuth::secrets).unwrap_or_default();
        let description = redact(&describe(&cmd.args), &secrets);

        let mut c = tokio::process::Command::new(&self.program);
        if let Some(dir) = cmd.dir {
            c.arg("-C").arg(dir);
        }
        // Stable, unquoted paths in output; never open an editor or a pager.
        c.args([
            "-c",
            "core.quotepath=off",
            "-c",
            "core.askPass=",
            "--no-pager",
        ]);
        c.args(&cmd.args);
        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        c.env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_ASKPASS", "")
            .env_remove("SSH_ASKPASS")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("LC_ALL", "C");
        for (k, v) in self.env.iter().chain(cmd.env.iter()) {
            c.env(k, v);
        }
        if let Some(auth) = cmd.auth {
            // Environment-scoped configuration: nothing is written to disk and
            // nothing appears in the argument list. An empty credential.helper
            // resets the helper chain so the token is not offered to or stored
            // by a system credential manager.
            c.env("GIT_CONFIG_COUNT", "2")
                .env(
                    "GIT_CONFIG_KEY_0",
                    format!("http.{}.extraheader", auth.url_prefix),
                )
                .env(
                    "GIT_CONFIG_VALUE_0",
                    format!("Authorization: Basic {}", auth.basic()),
                )
                .env("GIT_CONFIG_KEY_1", "credential.helper")
                .env("GIT_CONFIG_VALUE_1", "");
        }

        let mut child = c.spawn().map_err(|e| {
            GitError::GitUnavailable(format!("{}: {e}", self.program.to_string_lossy()))
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GitError::Io("git stdout was not captured".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| GitError::Io("git stderr was not captured".into()))?;
        let cap = cmd.max_stdout;

        let work = async {
            let (out, err) = tokio::join!(
                Box::pin(read_capped(stdout, cap, false)),
                Box::pin(read_capped(stderr, Some(STDERR_CAP), true))
            );
            let (out, truncated) = out?;
            let (err, _) = err?;
            let status = child.wait().await?;
            Ok::<_, std::io::Error>((out, truncated, err, status))
        };
        let (stdout, truncated, stderr, status) =
            match tokio::time::timeout(self.timeout, work).await {
                Ok(r) => r?,
                Err(_) => {
                    // The child is killed when dropped (kill_on_drop).
                    return Err(GitError::Timeout {
                        command: description,
                        seconds: self.timeout.as_secs(),
                    });
                }
            };
        let stderr = redact(String::from_utf8_lossy(&stderr).trim(), &secrets);
        let out = Output {
            stdout,
            stderr,
            code: status.code(),
            truncated,
        };
        // A command cut off at the output cap was stopped by us; its exit code is meaningless.
        if !out.success() && !cmd.allow_failure && !out.truncated {
            return Err(GitError::Command {
                command: description,
                code: out.code,
                stderr: crate::error::truncate(&out.stderr, 4000),
            });
        }
        Ok(out)
    }
}

/// Read a pipe to the end. With a cap: either stop at the cap (closing the pipe,
/// which ends the writer) or keep draining and discard, so the child never blocks.
async fn read_capped<R: AsyncRead + Unpin>(
    mut r: R,
    cap: Option<usize>,
    drain: bool,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::new();
    // Heap-allocated: this future is embedded in every caller's state machine.
    let mut chunk = vec![0u8; 16 * 1024];
    let mut truncated = false;
    loop {
        let n = r.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        match cap {
            Some(cap) if buf.len() + n > cap => {
                let room = cap.saturating_sub(buf.len());
                buf.extend_from_slice(&chunk[..room]);
                truncated = true;
                if !drain {
                    break;
                }
            }
            _ => buf.extend_from_slice(&chunk[..n]),
        }
    }
    Ok((buf, truncated))
}

fn describe(args: &[OsString]) -> String {
    let mut s = String::new();
    for a in args {
        if !s.is_empty() {
            s.push(' ');
        }
        let a = a.to_string_lossy();
        // Commit messages and similar long arguments are not useful in an error.
        s.push_str(&crate::error::truncate(
            a.lines().next().unwrap_or_default(),
            120,
        ));
    }
    strip_url_credentials(&s)
}

/// Replace known secrets and any `user:password@` URL userinfo.
pub(crate) fn redact(s: &str, secrets: &[String]) -> String {
    let mut out = s.to_string();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        out = out.replace(secret.as_str(), "***");
    }
    strip_url_credentials(&out)
}

fn strip_url_credentials(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '/' || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***@");
                rest = &tail[at + 1..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// Reject remote URLs that embed credentials: they would be written to `.git/config`.
pub(crate) fn validate_remote_url(url: &str) -> GitResult<()> {
    if url.trim().is_empty() || url.starts_with('-') {
        return Err(GitError::invalid(
            "remote URL is empty or looks like an option",
        ));
    }
    if let Some(i) = url.find("://") {
        let authority = url[i + 3..].split('/').next().unwrap_or_default();
        if let Some((userinfo, _)) = authority.rsplit_once('@')
            && (userinfo.contains(':') || !url.starts_with("ssh://"))
        {
            return Err(GitError::invalid(
                "remote URL must not contain credentials; pass them as GitAuth instead",
            ));
        }
    }
    Ok(())
}

/// Reject values that git would parse as an option when used as a positional argument.
pub(crate) fn check_ref(name: &str, what: &str) -> GitResult<()> {
    if name.is_empty()
        || name.starts_with('-')
        || name.contains(char::is_whitespace)
        || (what == "branch" && name.contains(".."))
    {
        return Err(GitError::invalid(format!("invalid {what} name: {name:?}")));
    }
    Ok(())
}

pub(crate) fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn redaction_removes_tokens_and_url_userinfo() {
        let r = redact(
            "fatal: unable to access 'https://bob:hunter2@example.com/x.git': tok_123",
            &["tok_123".into()],
        );
        assert!(!r.contains("hunter2") && !r.contains("tok_123"), "{r}");
        assert!(r.contains("https://***@example.com/x.git"));
    }

    #[test]
    fn remote_urls_with_credentials_are_rejected() {
        assert!(validate_remote_url("https://user:pw@github.com/a/b.git").is_err());
        assert!(validate_remote_url("https://token@github.com/a/b.git").is_err());
        assert!(validate_remote_url("--upload-pack=evil").is_err());
        assert!(validate_remote_url("https://github.com/a/b.git").is_ok());
        assert!(validate_remote_url("ssh://git@github.com/a/b.git").is_ok());
        assert!(validate_remote_url("git@github.com:a/b.git").is_ok());
        assert!(validate_remote_url("C:/repos/x").is_ok());
    }

    #[test]
    fn auth_debug_never_prints_the_token() {
        let a = GitAuth::token("https://github.com/", "ghp_secret");
        assert!(!format!("{a:?}").contains("ghp_secret"));
    }
}
