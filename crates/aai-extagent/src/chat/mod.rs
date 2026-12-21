//! One chat answer from the owner's own, unmodified Claude Code.
//!
//! A chat answer is not a task: there is no worktree, no repository and
//! nothing to review, so Claude Code is started with nothing it could use.
//!
//! * [`CHAT_ARGS`] is fixed in code. The arguments of the owner's saved spec
//!   are for tasks and are not used here.
//! * No tools, MCP servers, hooks, plugins, skills, CLAUDE.md files or user
//!   settings: each is switched off by the program's own documented flags.
//!   That is then checked on what the program itself reports: its first
//!   message lists the tools, MCP servers and plugins it loaded, and unless
//!   all three lists are there and empty its process tree is killed before
//!   any text is passed on (`reader`).
//! * It runs in an empty folder this app makes for the one answer and removes
//!   afterwards. The conversation arrives on stdin and the instructions in a
//!   file; neither is ever on the command line.
//! * The launch gate applies: emergency stop, pauses, the employee's
//!   permission, the enabled spec, the vendor's terms and an owner approval
//!   for chat that is separate from the one for tasks.
//!
//! Hooks an organisation's administrator installed cannot be switched off by
//! anyone else. The run is killed as soon as one is reported, which can be
//! after that hook started.

mod folder;
mod reader;

use crate::argcheck::is_claude;
use crate::auth::AuthMode;
use crate::connect::{ConnectionStatus, connection_status};
use crate::env::build_env;
use crate::error::{ExtAgentError, ExtResult};
use crate::launch::{LaunchPlan, LineWatch, StdinSource, launch_watched};
use crate::parse::UsageWindow;
use crate::paths::resolve_executable;
use crate::policy::{LaunchDecision, check_chat};
use crate::runner::ExternalAgentRunner;
use crate::spec::{ExternalAgentSpec, OutputFormat};
use crate::store::{ApprovalRecord, StoredSpec};
use aai_core::id::{CompanyId, EmployeeId};
use folder::ChatFolder;
use reader::{Reader, Trouble};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// How Claude Code is started for a chat answer. From its CLI reference and
/// "Debug your configuration" (code.claude.com/docs, checked 2026-12-20).
/// A version that does not know one of these flags refuses to start, which
/// is reported as "update it"; no flag is dropped to make an old one work.
pub const CHAT_ARGS: &[&str] = &[
    "-p",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    // No built-in tools, and every tool denied whatever provides it.
    "--tools",
    "",
    "--disallowedTools",
    "*",
    "--permission-mode",
    "dontAsk",
    // No MCP servers: only those given with --mcp-config, and none are.
    "--strict-mcp-config",
    // The owner's hooks, plugins, skills, CLAUDE.md files and memory stay off...
    "--safe-mode",
    "--disable-slash-commands",
    // ...and so do the user's and the project's settings files.
    "--restricted",
    // Nothing about the conversation is kept by the program.
    "--no-session-persistence",
];

/// Settings passed as a file, on top of the flags.
const CHAT_SETTINGS: &str = r#"{"disableAllHooks":true,"disableClaudeAiConnectors":true}"#;

/// Variables set for a chat answer, on top of the spec's own environment.
const CHAT_ENV: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("CLAUDE_CODE_SKIP_PROMPT_HISTORY", "1"),
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
];

/// How a chat answer's output is limited, from Claude Code's own docs
/// (code.claude.com/docs, checked 2026-12-21):
///
/// * env-vars: `CLAUDE_CODE_MAX_OUTPUT_TOKENS` "Set the maximum number of
///   output tokens for most requests. [...] Claude Code lowers a value above
///   a model's cap to the cap."
/// * cli-reference: `--max-turns` "Limit the number of agentic turns (print
///   mode only). No limit by default."
///
/// With no tools an answer is one turn; `--max-turns 1` makes sure of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimitOption {
    pub env_var: &'static str,
    pub max_turns_flag: &'static str,
}

/// The documented output limit of a program that can answer in chat, or
/// `None` when it documents none. Every program [`can_chat`] accepts has one.
pub fn output_limit_option(spec: &ExternalAgentSpec) -> Option<OutputLimitOption> {
    is_claude(&spec.executable).then_some(OutputLimitOption {
        env_var: "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
        max_turns_flag: "--max-turns",
    })
}

/// An answer that takes longer than this is stopped.
pub const CHAT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Longest conversation handed over, in bytes.
pub const MAX_CHAT_PROMPT: usize = 1024 * 1024;
const MAX_STDOUT: usize = 8 * 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;

/// Receives the answer's text as it is written.
pub type TextSink = Arc<dyn Fn(&str) + Send + Sync>;

pub struct ChatRequest {
    pub company: CompanyId,
    pub employee: EmployeeId,
    pub spec_id: String,
    /// A folder only this app uses. Each answer gets its own empty folder in it.
    pub folder: PathBuf,
    /// Who the employee is and how to answer.
    pub instructions: String,
    /// The conversation. Untrusted; it goes to stdin only.
    pub prompt: String,
    pub model: Option<String>,
    /// The most output tokens the answer may use, passed with the program's
    /// documented option (and one turn). `None`: the program's own default.
    /// A program without such an option is refused when this is set.
    pub max_output_tokens: Option<u32>,
    /// Cancelled by the owner's Stop button and by the emergency stop.
    pub cancel: CancellationToken,
}

/// What Claude Code itself reported. Never estimated here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatUsage {
    /// Input tokens that were neither read from nor written to the cache.
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    /// The program's own client-side estimate at API prices. With a
    /// subscription this is not what the owner is charged.
    pub reported_cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum ChatEnd {
    Done,
    /// The owner or the emergency stop ended it; the process tree is dead.
    Stopped,
    NotSignedIn,
    /// The plan's limit is used up. Never retried on another login.
    LimitReached {
        /// As the vendor reported it.
        resets_at: Option<String>,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatReport {
    /// The answer; after anything but `Done`, the part that had arrived.
    /// Model output: untrusted.
    pub text: String,
    pub end: ChatEnd,
    pub usage: Option<ChatUsage>,
    pub usage_windows: Vec<UsageWindow>,
    pub duration: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ChatOutcome {
    Ended(Box<ChatReport>),
    /// The owner has not allowed chat with this program yet.
    NeedsApproval {
        request: ApprovalRecord,
    },
    Denied {
        reason: String,
    },
    /// The login is in use by another run; nothing was started.
    Busy {
        reason: String,
    },
}

/// Whether `spec` can answer in chat: Claude Code with the owner's own
/// sign-in. Other vendors' terms allow whole tasks only, and a key belongs
/// to an API account instead.
pub fn can_chat(spec: &ExternalAgentSpec) -> bool {
    is_claude(&spec.executable)
        && spec.auth.mode == AuthMode::VendorLogin
        && spec.output_format == OutputFormat::ClaudeStreamJson
}

/// What an approval for chat is bound to: the owner's spec and the fixed
/// chat arguments. A change to either asks again.
pub fn chat_digest(stored: &StoredSpec) -> ExtResult<String> {
    let mut h = Sha256::new();
    h.update(b"chat\0");
    h.update(stored.spec.digest()?.as_bytes());
    for part in CHAT_ARGS.iter().chain(&[CHAT_SETTINGS]) {
        h.update([0]);
        h.update(part.as_bytes());
    }
    Ok(hex::encode(h.finalize()))
}

/// Claude Code replaces `@path` in a prompt with that file's content. Text
/// from a conversation must not pull files in, so an invisible word joiner
/// goes after every `@` that could start such a reference. `a@b.com` is
/// left alone.
pub fn without_file_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = ' ';
    for c in text.chars() {
        out.push(c);
        if c == '@' && !previous.is_ascii_alphanumeric() {
            out.push('\u{2060}');
        }
        previous = c;
    }
    out
}

fn lock(reader: &Mutex<Reader>) -> MutexGuard<'_, Reader> {
    // Only a panicking text sink can poison it; what was read stays valid.
    reader.lock().unwrap_or_else(|p| p.into_inner())
}

impl ExternalAgentRunner {
    /// Whether the employee may answer in chat now. Records the request for
    /// the owner's approval when that is what is missing. Starts nothing.
    pub async fn check_chat(
        &self,
        spec_id: &str,
        company: CompanyId,
        employee: EmployeeId,
    ) -> ExtResult<LaunchDecision> {
        let Some(stored) = self.store.get_spec(spec_id).await? else {
            return Ok(LaunchDecision::Denied {
                reason: format!("{spec_id} has not been added in Settings yet"),
            });
        };
        if !can_chat(&stored.spec) {
            return Ok(LaunchDecision::Denied {
                reason: format!(
                    "{} can work on tasks but cannot answer in chat",
                    stored.spec.display_name
                ),
            });
        }
        let digest = chat_digest(&stored)?;
        check_chat(
            self.gate.as_ref(),
            &self.store,
            &stored,
            &digest,
            company,
            employee,
        )
        .await
    }

    /// Answer one chat message. `on_text` gets the text as it arrives; the
    /// whole text is in the report.
    pub async fn chat(&self, req: ChatRequest, on_text: TextSink) -> ExtResult<ChatOutcome> {
        if req.prompt.len() > MAX_CHAT_PROMPT {
            return Ok(ChatOutcome::Denied {
                reason: "this conversation is too long to send".into(),
            });
        }
        match self
            .check_chat(&req.spec_id, req.company, req.employee)
            .await?
        {
            LaunchDecision::Allowed { .. } => {}
            LaunchDecision::NeedsApproval { request } => {
                return Ok(ChatOutcome::NeedsApproval { request });
            }
            LaunchDecision::Denied { reason } => return Ok(ChatOutcome::Denied { reason }),
            // An answer in the chat changes no files, so nobody asks here.
            LaunchDecision::FilesNotAllowed => {
                return Ok(ChatOutcome::Denied {
                    reason: "the employee may not change files".into(),
                });
            }
        }
        let stored =
            self.store
                .get_spec(&req.spec_id)
                .await?
                .ok_or_else(|| ExtAgentError::NotFound {
                    entity: "external agent",
                    id: req.spec_id.clone(),
                })?;
        let spec = &stored.spec;
        let Some(_slot) = self.take_slot(spec)? else {
            return Ok(ChatOutcome::Busy {
                reason: format!(
                    "{} is busy with other work on the same account",
                    spec.display_name
                ),
            });
        };
        let folder = ChatFolder::create(
            &req.folder,
            &without_file_references(&req.prompt),
            &req.instructions,
            CHAT_SETTINGS,
        )?;
        let plan = match self.chat_plan(
            spec,
            &folder,
            req.model.as_deref(),
            req.max_output_tokens,
        )? {
            Some(plan) => plan,
            None => {
                return Ok(ChatOutcome::Denied {
                    reason: format!(
                        "{} has no documented way to limit how long an answer is, so it cannot answer under a token limit",
                        spec.display_name
                    ),
                });
            }
        };
        let reader = Arc::new(Mutex::new(Reader::default()));
        let seen = reader.clone();
        let watch: LineWatch = Arc::new(move |line| lock(&seen).line(line, on_text.as_ref()));
        let started = Instant::now();
        let ran = launch_watched(&plan, &req.cancel, Some(watch)).await;
        let duration = started.elapsed();
        let reader = std::mem::take(&mut *lock(&reader));
        let end = match ran {
            Err(ExtAgentError::Cancelled) => ChatEnd::Stopped,
            Err(e) => return Err(e),
            Ok(out) => match reader.end(&out.exit, &out.stderr, &spec.display_name) {
                Ok(end) => end,
                Err(reason) => self.why_it_failed(spec, reason).await,
            },
        };
        let text = match &reader.trouble {
            // It had something it must not have: nothing it wrote is kept.
            Some(Trouble::NotLockedDown(_)) => String::new(),
            _ => reader.text(),
        };
        Ok(ChatOutcome::Ended(Box::new(ChatReport {
            text,
            end,
            usage: reader.usage,
            usage_windows: reader.windows,
            duration,
        })))
    }

    /// It failed without saying why in a form we know: ask the program's own
    /// status command whether it is signed in.
    async fn why_it_failed(&self, spec: &ExternalAgentSpec, reason: String) -> ChatEnd {
        match connection_status(spec, self.secrets.as_ref()).await {
            Ok(ConnectionStatus::NotSignedIn) => ChatEnd::NotSignedIn,
            Ok(_) => ChatEnd::Failed { reason },
            Err(e) => {
                tracing::warn!(error = %e, "sign-in could not be checked after a failed answer");
                ChatEnd::Failed { reason }
            }
        }
    }

    fn chat_plan(
        &self,
        spec: &ExternalAgentSpec,
        folder: &ChatFolder,
        model: Option<&str>,
        max_output_tokens: Option<u32>,
    ) -> ExtResult<Option<LaunchPlan>> {
        let path_var = (self.env)("PATH");
        let program = resolve_executable(&spec.executable, path_var.as_deref())?;
        let mut args: Vec<OsString> = CHAT_ARGS.iter().map(OsString::from).collect();
        args.push("--settings".into());
        args.push(folder.settings().into());
        args.push("--system-prompt-file".into());
        args.push(folder.instructions().into());
        if let Some(m) = model.or(spec.default_model.as_deref()) {
            crate::spec::validate_model(m)?;
            args.push("--model".into());
            args.push(m.into());
        }
        let source = self.env.clone();
        let mut env = build_env(spec, &move |n| source(n), None)?;
        env.retain(|(k, _)| !CHAT_ENV.iter().any(|(n, _)| k.eq_ignore_ascii_case(n)));
        env.extend(CHAT_ENV.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        if let Some(limit) = max_output_tokens {
            let Some(option) = output_limit_option(spec) else {
                return Ok(None);
            };
            args.push(option.max_turns_flag.into());
            args.push("1".into());
            // Ours replaces any value from the spec's own environment.
            env.retain(|(k, _)| !k.eq_ignore_ascii_case(option.env_var));
            env.push((option.env_var.into(), limit.to_string().into()));
        }
        Ok(Some(LaunchPlan {
            program,
            args,
            cwd: folder.empty(),
            env,
            stdin: StdinSource::File(folder.prompt()),
            timeout: CHAT_TIMEOUT,
            max_stdout_bytes: MAX_STDOUT,
            max_stderr_bytes: MAX_STDERR,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_file_references_are_broken_up() {
        assert_eq!(
            without_file_references("write to ola@example.com"),
            "write to ola@example.com"
        );
        assert_eq!(
            without_file_references("@C:/secret.txt, (@a) \"@b\""),
            "@\u{2060}C:/secret.txt, (@\u{2060}a) \"@\u{2060}b\""
        );
        assert_eq!(without_file_references("@@x"), "@\u{2060}@\u{2060}x");
    }

    /// A program that can answer in chat can be held to an output limit.
    #[test]
    fn every_program_that_can_chat_has_an_output_limit() {
        let mut claude = crate::presets::claude_code_subscription();
        assert!(can_chat(&claude));
        assert_eq!(
            output_limit_option(&claude).map(|o| (o.env_var, o.max_turns_flag)),
            Some(("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "--max-turns"))
        );
        for p in crate::presets::all() {
            if can_chat(&p) {
                assert!(output_limit_option(&p).is_some(), "{}", p.id);
            }
        }
        claude.executable = "codex".into();
        assert!(output_limit_option(&claude).is_none());
    }

    #[test]
    fn every_switch_that_takes_things_away_is_passed() {
        let has = |flag: &str, value: &str| CHAT_ARGS.windows(2).any(|w| w == [flag, value]);
        assert!(has("--tools", ""));
        assert!(has("--disallowedTools", "*"));
        assert!(has("--permission-mode", "dontAsk"));
        for flag in [
            "--strict-mcp-config",
            "--safe-mode",
            "--restricted",
            "--disable-slash-commands",
            "--no-session-persistence",
        ] {
            assert!(CHAT_ARGS.contains(&flag), "{flag}");
        }
        for widening in [
            "--mcp-config",
            "--add-dir",
            "--plugin-dir",
            "--allowedTools",
        ] {
            assert!(!CHAT_ARGS.contains(&widening), "{widening}");
        }
    }
}
