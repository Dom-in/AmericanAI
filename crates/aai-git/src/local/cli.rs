//! Process runner for the `git` executable.
//!
//! Every invocation is non-interactive, has an explicit working directory, a
//! timeout and an optional cap on captured output.
//!
//! **Repository-controlled code never runs.** The working trees git operates on
//! are written by employees, so every command is hardened against execution
//! points the repository can plant ([`hardening_args`]): hooks are disabled
//! (`core.hooksPath` points at a path that cannot exist, and every hook event,
//! including config-defined `hook.<name>.command` hooks, is switched off),
//! `core.fsmonitor` is off, only the `file`, `git`, `http`, `https` and `ssh`
//! transports are allowed (never `ext::` / `fd::`), submodules are not
//! recursed, and commit/push/merge/rebase pass `--no-verify`.
//!
//! **Credentials never enter an environment.** A token is handed to git by a
//! one-shot credential helper scoped to the credential's URL prefix: the helper
//! prints the credential from a private temp file and deletes it on first read,
//! so the token lives only in the memory of the git HTTP transport. It never
//! appears on a command line, in an environment variable inherited by child
//! processes, in a remote URL or in any config file, and it is redacted from
//! captured stderr. Before an authenticated command runs, the repository's own
//! config is checked against an allow-list ([`GitCli::check_repo_config`]): a
//! local config that could run code or redirect the connection (filters,
//! drivers, `url.*.insteadOf`, `http.*`, `core.sshCommand`, ...) gets no
//! credential. An unauthenticated command is refused when the repository
//! config names a program that command would run
//! ([`GitCli::check_unauthenticated`]).
//!
//! **Nothing is signed.** Commits, merges, rebases and tags the app makes are
//! never GPG/SSH-signed (`gpg.program` is repository-configurable), and
//! signatures are never verified while reading history.

use super::gate::GitGate;
use crate::error::{GitError, GitResult};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

const STDERR_CAP: usize = 64 * 1024;

/// Transports any unauthenticated command may use. `ext::` (runs a command)
/// and `fd::` are never allowed, whatever the repository config says:
/// `GIT_ALLOW_PROTOCOL` overrides every `protocol.*.allow` setting.
const ALLOWED_PROTOCOLS: &str = "file:git:http:https:ssh";

/// The ssh that git runs. The app sets up no ssh key of its own, so ssh may
/// only connect anonymously: no keys from the owner's `.ssh` folder, no
/// ssh-agent, no `.ssh/config` and never a prompt. (A token is only ever
/// offered over https; authenticated commands do not allow ssh at all.)
const SSH_COMMAND: &str = "ssh -F none -o BatchMode=yes -o IdentitiesOnly=yes \
     -o IdentityAgent=none -o PubkeyAuthentication=no -o PasswordAuthentication=no \
     -o KbdInteractiveAuthentication=no";

/// Every hook event git knows (githooks(5)). `hook.<event>.enabled=false`
/// switches off both the hooks directory script and config-defined hooks
/// (`hook.<name>.command`) for that event; `core.hooksPath` alone does not
/// cover the latter.
const HOOK_EVENTS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// A hooks directory that cannot exist: a child of a regular file (this
/// executable), so nothing can ever be created there.
fn no_hooks_dir() -> &'static OsStr {
    static DIR: OnceLock<OsString> = OnceLock::new();
    DIR.get_or_init(|| {
        match std::env::current_exe() {
            Ok(exe) if exe.is_file() => exe.join("no-hooks"),
            _ => std::env::temp_dir()
                .join(format!(
                    "aai-git-no-hooks-{}",
                    uuid::Uuid::new_v4().simple()
                ))
                .join("none"),
        }
        .into_os_string()
    })
}

/// The `-c` overrides every command runs with. Command-line configuration
/// takes precedence over the system, global, repository and worktree config.
pub(crate) fn hardening_args() -> Vec<OsString> {
    let mut hooks_path = OsString::from("core.hooksPath=");
    hooks_path.push(no_hooks_dir());
    let mut args: Vec<OsString> = vec!["-c".into(), hooks_path];
    for event in HOOK_EVENTS {
        args.push("-c".into());
        args.push(format!("hook.{event}.enabled=false").into());
    }
    for kv in [
        "core.fsmonitor=false",
        // Stable, unquoted paths in output; never open a password prompt.
        "core.quotepath=off",
        "core.askPass=",
        // No credential helper from the machine or the user (Git Credential
        // Manager and its stored logins), on every command: an unauthenticated
        // fetch or clone must not borrow the owner's own login. An
        // authenticated command adds its one-shot helper after this.
        "credential.helper=",
        // Nor a header from the owner's config (`http.extraHeader` can carry a
        // token for every https URL): the empty value clears the list.
        "http.extraHeader=",
        // `.gitmodules` is repository content: never follow it.
        "submodule.recurse=false",
        "fetch.recurseSubmodules=false",
        "push.recurseSubmodules=no",
        // Belt and braces for git versions that ignore GIT_ALLOW_PROTOCOL.
        "protocol.ext.allow=never",
        "protocol.fd.allow=never",
        // `gpg.program` / `gpg.<format>.program` run when signing or verifying.
        "commit.gpgSign=false",
        "tag.gpgSign=false",
        "tag.forceSignAnnotated=false",
        "push.gpgSign=false",
        "log.showSignature=false",
        "merge.verifySignatures=false",
    ] {
        args.push("-c".into());
        args.push(kv.into());
    }
    args
}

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

    /// The URL scheme the credential is for (`https` in production). An
    /// authenticated command may only use that transport.
    fn scheme(&self) -> GitResult<&str> {
        let (scheme, _) = self
            .url_prefix
            .split_once("://")
            .ok_or_else(|| GitError::invalid("credential URL prefix must be an absolute URL"))?;
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(GitError::invalid("credential URL prefix has a bad scheme"));
        }
        Ok(scheme)
    }

    fn validate(&self) -> GitResult<()> {
        self.scheme()?;
        let bad = |s: &str| s.is_empty() || s.contains(['\n', '\r', '\0']);
        if bad(&self.username) || bad(&self.token) || self.url_prefix.contains(['\n', '\r', '\0']) {
            return Err(GitError::invalid(
                "credential is empty or contains a line break",
            ));
        }
        Ok(())
    }
}

/// The credential for one git invocation, in a private temp file that the
/// credential helper deletes on first read. Removed on drop in any case.
struct CredentialFile {
    path: PathBuf,
}

impl CredentialFile {
    fn create(auth: &GitAuth) -> GitResult<Self> {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("aai-git-cred-{}", uuid::Uuid::new_v4().simple()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&path)?;
        let file = Self { path };
        f.write_all(format!("username={}\npassword={}\n", auth.username, auth.token).as_bytes())?;
        f.sync_all()?;
        Ok(file)
    }

    /// `credential.<prefix>.helper` value: a shell one-liner that answers
    /// `get` from the file and deletes it. Other actions (store/erase) are ignored.
    fn helper(&self) -> GitResult<String> {
        let p = self.path.to_string_lossy().replace('\\', "/");
        if p.contains(['\'', '\n', '\r', '\0']) {
            return Err(GitError::invalid(
                "temp directory path cannot be quoted for the credential helper",
            ));
        }
        Ok(format!(
            "!f() {{ test \"$1\" = get || exit 0; cat '{p}'; rm -f '{p}'; }}; f"
        ))
    }
}

impl Drop for CredentialFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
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
    gate: GitGate,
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
    ///
    /// Every command is hardened against repository-controlled code (see the
    /// module docs) whatever the constructor; the
    /// owner's system and user config is still honoured (line endings, TLS
    /// backend, signing identity), except that hooks never run.
    pub fn new() -> Self {
        Self {
            program: "git".into(),
            timeout: Duration::from_secs(120),
            env: Vec::new(),
            gate: GitGate::default(),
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

    /// The process for `cmd`, hardened. `credential` is the helper value that
    /// hands `cmd.auth` to git (see [`CredentialFile`]).
    fn command(
        &self,
        cmd: &Cmd<'_>,
        credential: Option<&str>,
    ) -> GitResult<tokio::process::Command> {
        let mut c = tokio::process::Command::new(&self.program);
        if let Some(dir) = cmd.dir {
            c.arg("-C").arg(dir);
        }
        c.args(hardening_args());
        let mut allowed = ALLOWED_PROTOCOLS.to_string();
        if let Some(auth) = cmd.auth {
            // The helper chain was reset in `hardening_args`; offer the token
            // only to URLs under the prefix. Nothing secret is in the argument list.
            let helper = credential
                .ok_or_else(|| GitError::invalid("authenticated command without a credential"))?;
            c.arg("-c")
                .arg(format!("credential.{}.helper={helper}", auth.url_prefix));
            // Only the credential's own transport, plus local repositories
            // (which never see a credential): no ssh (`core.sshCommand`), no
            // `ext::`, whatever URL the remote resolves to.
            allowed = format!("{}:file", auth.scheme()?);
        }
        // Never open a pager.
        c.arg("--no-pager");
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
        // Set last so neither the inherited nor a caller-supplied environment widens it.
        c.env("GIT_ALLOW_PROTOCOL", &allowed);
        // Outranks `core.sshCommand` and any inherited GIT_SSH_COMMAND.
        c.env("GIT_SSH_COMMAND", SSH_COMMAND)
            .env("GIT_SSH_VARIANT", "ssh")
            .env_remove("GIT_SSH")
            .env_remove("SSH_AUTH_SOCK");
        Ok(c)
    }

    /// What an update of Git holds; the clones of this handle share it.
    pub fn gate(&self) -> &GitGate {
        &self.gate
    }

    pub(crate) async fn run(&self, cmd: Cmd<'_>) -> GitResult<Output> {
        let _running = self.gate.enter()?;
        let secrets = cmd.auth.map(GitAuth::secrets).unwrap_or_default();
        let description = redact(&describe(&cmd.args), &secrets);

        let credential = match cmd.auth {
            Some(auth) => {
                auth.validate()?;
                if let Some(dir) = cmd.dir {
                    self.check_repo_config(dir).await?;
                }
                Some(CredentialFile::create(auth)?)
            }
            None => {
                if let Some(dir) = cmd.dir {
                    self.check_unauthenticated(dir, &cmd.args).await?;
                }
                None
            }
        };
        let helper = credential
            .as_ref()
            .map(CredentialFile::helper)
            .transpose()?;
        let mut c = self.command(&cmd, helper.as_deref())?;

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
        drop(credential);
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
    if url.trim() != url {
        return Err(GitError::invalid(
            "remote URL starts or ends with a space or line break",
        ));
    }
    if url.trim().is_empty() || url.starts_with('-') {
        return Err(GitError::invalid(
            "remote URL is empty or looks like an option",
        ));
    }
    // `<transport>::<address>` selects a remote helper; `ext::` runs a command.
    if let Some((transport, _)) = url.split_once("::")
        && !transport.is_empty()
        && transport
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return Err(GitError::invalid(format!(
            "remote URL uses the '{transport}::' transport syntax, which is not allowed"
        )));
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

/// An ssh address, by git's own rule (`connect.c`), for the exact string git
/// is given: a URL whose scheme is `ssh`, `git+ssh` or `ssh+git`; otherwise
/// anything with a colon before the first `/` (a `\\` does not count) that
/// does not start with a drive letter (`C:...`) is the short
/// `[user@]host:path` form, whatever follows (`github.com:a://b`, `a\\b:c`,
/// ` C:x`). The desktop app has the same check; both read `ssh_addresses.json`.
pub fn is_ssh_remote(url: &str) -> bool {
    // git's `is_url`: a scheme of letters, digits, '+', '-' and '.' (not first).
    if let Some((scheme, _)) = url.split_once("://")
        && let Some(first) = scheme.chars().next()
        && first.is_ascii_alphanumeric()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        let scheme = scheme.to_ascii_lowercase();
        return matches!(scheme.as_str(), "ssh" | "git+ssh" | "ssh+git");
    }
    // git's `url_is_local_not_ssh`: `strchr(url, '/')`, only '/'.
    let Some(colon) = url.find(':') else {
        return false;
    };
    let slash = url.find('/');
    let bytes = url.as_bytes();
    let drive = colon == 1 && bytes[0].is_ascii_alphabetic();
    !(slash.is_some_and(|s| s < colon) || drive)
}

/// The app reaches repositories over https with a token, or in a local
/// folder; it holds no ssh key, and ssh never uses the owner's (see
/// `SSH_COMMAND`). An ssh address would only fail later with ssh's own errors.
pub(crate) fn refuse_ssh_remote(url: &str) -> GitResult<()> {
    if is_ssh_remote(url) {
        return Err(GitError::invalid(SSH_REMOTE_REFUSED));
    }
    Ok(())
}

/// The message for an ssh address; the desktop app shows its own words for it.
pub const SSH_REMOTE_REFUSED: &str =
    "ssh addresses are not supported: use the repository's https address and a token";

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
        // git is given the exact string: no spaces or line breaks around it.
        for spaced in [
            " https://github.com/a/b.git",
            "https://github.com/a/b.git ",
            "https://github.com/a/b.git\n",
            "\tC:/repos/a",
        ] {
            assert!(validate_remote_url(spaced).is_err(), "{spaced:?}");
        }
        assert!(validate_remote_url("https://user:pw@github.com/a/b.git").is_err());
        assert!(validate_remote_url("https://token@github.com/a/b.git").is_err());
        assert!(validate_remote_url("--upload-pack=evil").is_err());
        assert!(validate_remote_url("https://github.com/a/b.git").is_ok());
        assert!(validate_remote_url("ssh://git@github.com/a/b.git").is_ok());
        assert!(validate_remote_url("git@github.com:a/b.git").is_ok());
        assert!(validate_remote_url("C:/repos/x").is_ok());
    }

    #[test]
    fn transport_helper_urls_are_rejected() {
        for url in [
            "ext::sh -c touch% x",
            "fd::3",
            "EXT::x",
            "persistent-https::x",
        ] {
            assert!(validate_remote_url(url).is_err(), "{url}");
        }
        assert!(validate_remote_url("ssh://git@[::1]/a/b.git").is_ok());
        assert!(validate_remote_url("C:\\repos\\x").is_ok());
    }

    #[test]
    fn hardening_disables_hooks_fsmonitor_and_submodules() {
        let args: Vec<String> = hardening_args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let hooks = args
            .iter()
            .find_map(|a| a.strip_prefix("core.hooksPath="))
            .expect("hooks path overridden");
        let hooks = Path::new(hooks);
        assert!(
            !hooks.exists(),
            "hooks dir must not exist: {}",
            hooks.display()
        );
        assert!(
            hooks.parent().is_some_and(Path::is_file),
            "hooks dir must be uncreatable: {}",
            hooks.display()
        );
        for event in [
            "pre-commit",
            "pre-push",
            "post-checkout",
            "reference-transaction",
        ] {
            assert!(
                args.contains(&format!("hook.{event}.enabled=false")),
                "{event}"
            );
        }
        for kv in [
            "core.fsmonitor=false",
            "submodule.recurse=false",
            "protocol.ext.allow=never",
        ] {
            assert!(args.iter().any(|a| a == kv), "{kv}");
        }
    }

    /// Every command, with or without a token, starts with no credential
    /// helper, so the one stored for the owner is never asked.
    /// The cases the desktop app's check is tested against too.
    #[test]
    fn ssh_addresses_are_recognised() {
        #[derive(serde::Deserialize)]
        struct Cases {
            ssh: Vec<String>,
            not_ssh: Vec<String>,
        }
        let cases: Cases = serde_json::from_str(include_str!("ssh_addresses.json")).unwrap();
        assert!(cases.ssh.len() > 10 && cases.not_ssh.len() > 10);
        for url in &cases.ssh {
            assert!(is_ssh_remote(url), "{url}");
            assert!(refuse_ssh_remote(url).is_err(), "{url}");
        }
        for url in &cases.not_ssh {
            assert!(!is_ssh_remote(url), "{url}");
        }
    }

    #[test]
    fn every_command_resets_the_credential_helpers() {
        let auth = GitAuth::token("https://github.com/", "ghp_HelperResetCheck0123456789");
        let cli = GitCli::new();
        for (cmd, helper) in [
            (Cmd::new(["fetch", "origin"]), None),
            (Cmd::new(["status"]), None),
            (
                Cmd::new(["push", "origin"]).auth(Some(&auth)),
                Some("!true"),
            ),
        ] {
            let c = cli.command(&cmd, helper).unwrap();
            let args: Vec<String> = c
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let reset = args.iter().position(|a| a == "credential.helper=");
            let reset = reset.expect("the helper chain is reset");
            assert_eq!(args[reset - 1], "-c");
            // A one-shot helper, if any, comes after the reset, or git would drop it.
            if let Some(own) = args
                .iter()
                .position(|a| a.starts_with("credential.https://"))
            {
                assert!(own > reset, "{args:?}");
            }
        }
    }

    /// ssh never uses the owner's keys or agent, whatever the caller's
    /// environment says.
    #[test]
    fn ssh_runs_without_the_owners_keys_or_agent() {
        let cli = GitCli::new()
            .with_env("GIT_SSH_COMMAND", "ssh -i owner_key")
            .with_env("SSH_AUTH_SOCK", "agent.sock");
        let c = cli.command(&Cmd::new(["fetch", "origin"]), None).unwrap();
        let envs: Vec<(String, Option<String>)> = c
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        let get = |name: &str| {
            envs.iter()
                .rev()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        let ssh = get("GIT_SSH_COMMAND").flatten().unwrap();
        for option in [
            "-F none",
            "BatchMode=yes",
            "IdentitiesOnly=yes",
            "IdentityAgent=none",
            "PubkeyAuthentication=no",
        ] {
            assert!(ssh.contains(option), "{option}: {ssh}");
        }
        assert!(!ssh.contains("owner_key"));
        // Removed, not set.
        assert_eq!(get("SSH_AUTH_SOCK"), Some(None));
        assert_eq!(get("GIT_SSH"), Some(None));
        let args: Vec<String> = c
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|a| a == "http.extraHeader="));
    }

    /// The ssh command line is one that ssh accepts: it gets as far as
    /// connecting (to a closed port here).
    #[tokio::test]
    async fn the_ssh_command_is_accepted_by_ssh() {
        let Ok(_) = GitCli::new().version().await else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let out = GitCli::new()
            .hermetic(tmp.path().join("gitconfig"))
            .run(Cmd::new(["ls-remote", "ssh://git@127.0.0.1:1/repo.git"]).allow_failure())
            .await
            .unwrap();
        assert!(!out.success());
        let err = out.stderr.to_lowercase();
        if err.contains("cannot run ssh") || err.contains("not found") {
            return; // no ssh on this machine
        }
        assert!(
            err.contains("connect to host") || err.contains("connection refused"),
            "{err}"
        );
    }

    /// A header from the owner's global config never reaches a server.
    #[tokio::test]
    async fn a_global_extra_header_is_never_sent() {
        use std::io::{Read, Write};
        let Ok(_) = GitCli::new().version().await else {
            return; // no git on this machine
        };
        let tmp = tempfile::tempdir().unwrap();
        let global = tmp.path().join("gitconfig");
        std::fs::write(
            &global,
            "[http]\n\textraHeader = X-Owner-Token: leak-check-1234\n",
        )
        .unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for stream in server.incoming().take(4) {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let url = format!("http://127.0.0.1:{port}/repo.git");
        // Proof that the header is live: plain git sends it.
        let plain = std::process::Command::new("git")
            .args(["ls-remote", &url])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &global)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!plain.status.success());
        let seen: String = rx.try_iter().collect();
        assert!(seen.contains("leak-check-1234"), "plain git sent no header");
        let out = GitCli::new()
            .hermetic(&global)
            .run(Cmd::new(["ls-remote", url.as_str()]).allow_failure())
            .await
            .unwrap();
        assert!(!out.success());
        let seen: String = rx.try_iter().collect();
        assert!(seen.contains("GET "), "the app's git reached the server");
        assert!(!seen.contains("leak-check-1234"), "{seen}");
    }

    /// A real git with a stored-login helper in its global config: an
    /// unauthenticated command against a server that asks for a login must
    /// not call it.
    #[tokio::test]
    async fn a_machine_credential_helper_is_never_asked() {
        use std::io::{Read, Write};
        let Ok(_) = GitCli::new().version().await else {
            return; // no git on this machine
        };
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("helper-was-asked");
        let global = tmp.path().join("gitconfig");
        let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
        std::fs::write(
            &global,
            format!(
                "[credential]\n\thelper = \"!f() {{ echo asked >> '{}'; }}; f\"\n",
                slash(&marker)
            ),
        )
        .unwrap();
        // A server that answers every request with "log in, please".
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in server.incoming().take(8) {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let url = format!("http://127.0.0.1:{port}/repo.git");
        let ls_remote = |cli: GitCli| {
            let url = url.clone();
            async move {
                cli.run(Cmd::new(["ls-remote", url.as_str()]).allow_failure())
                    .await
                    .unwrap()
            }
        };
        // Proof that the helper is live: plain git asks it.
        let plain = std::process::Command::new("git")
            .args(["ls-remote", &url])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &global)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!plain.status.success());
        assert!(
            marker.exists(),
            "the planted helper did not run in plain git"
        );
        std::fs::remove_file(&marker).unwrap();
        let out = ls_remote(GitCli::new().hermetic(&global)).await;
        assert!(!out.success());
        assert!(!marker.exists(), "the app's git asked the owner's helper");
    }

    /// Neither the arguments nor the environment of the git process (which
    /// every child, hook or filter inherits) contains the token.
    #[tokio::test]
    async fn the_token_is_in_no_argument_or_environment_variable() {
        let auth = GitAuth::token("https://github.com/", "ghp_EnvironmentLeakCheck0123456789");
        let cred = CredentialFile::create(&auth).unwrap();
        let helper = cred.helper().unwrap();
        let cli = GitCli::new().with_env("EXTRA", "1");
        let cmd = Cmd::new(["push", "origin"]).auth(Some(&auth));
        let c = cli.command(&cmd, Some(&helper)).unwrap();
        let std = c.as_std();
        let mut everything: Vec<String> = std
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for (k, v) in std.get_envs() {
            everything.push(k.to_string_lossy().into_owned());
            everything.push(
                v.map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        }
        for secret in auth.secrets() {
            assert!(
                !everything.iter().any(|s| s.contains(&secret)),
                "secret reaches the process: {everything:?}"
            );
        }
        assert!(
            std.get_envs()
                .any(|(k, v)| k == "GIT_ALLOW_PROTOCOL" && v == Some(OsStr::new("https:file"))),
            "authenticated commands are limited to the credential's scheme"
        );
        // The file exists only until git reads it (or the command ends).
        assert!(
            std::fs::read_to_string(&cred.path)
                .unwrap()
                .contains("ghp_EnvironmentLeakCheck")
        );
        let path = cred.path.clone();
        drop(cred);
        assert!(!path.exists());
    }

    #[test]
    fn auth_debug_never_prints_the_token() {
        let a = GitAuth::token("https://github.com/", "ghp_secret");
        assert!(!format!("{a:?}").contains("ghp_secret"));
    }
}
