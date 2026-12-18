//! Facts read from a CONTRIBUTING file, as data: the pull-request target
//! branch, the commit message convention, the commands it asks contributors
//! to run (and when), contribution and style rules, and licence-per-folder
//! notes. Nothing here is executed or obeyed.

use super::markdown::{Block, Placed, code_spans, parse, plain};
use crate::profile::FolderLicence;
use crate::source::{SourceRef, Sourced, clip};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// A command CONTRIBUTING asks contributors to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocCommand {
    pub command: String,
    pub source: SourceRef,
    /// Globs of changed paths that make the command apply ("if you change resources/").
    pub trigger_paths: Vec<String>,
    /// The sentence that made the command conditional, as written.
    pub condition: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ContributingFacts {
    pub target_branch: Option<Sourced<String>>,
    pub commit_template: Option<Sourced<String>>,
    pub commit_example: Option<String>,
    pub conventional_documented: bool,
    pub commands: Vec<DocCommand>,
    pub setup: Vec<Sourced<String>>,
    pub rules: Vec<Sourced<String>>,
    pub style: Vec<Sourced<String>>,
    pub licences: Vec<FolderLicence>,
}

const MAX_RULES: usize = 20;
const MAX_RULE_CHARS: usize = 400;
const MAX_COMMANDS: usize = 40;

fn re(p: &str) -> Regex {
    Regex::new(p).expect("constant regex")
}

static TARGET: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        re(
            r"(?i)\b(?:open|submit|send|make|create|file|base|raise)\s+(?:your\s+|all\s+|new\s+|any\s+)?(?:pull\s+requests?|PRs?)\s+(?:against|to|on|onto|into|at|towards?)\s+(?:the\s+)?`?([A-Za-z0-9][A-Za-z0-9._/-]{0,99})`?",
        ),
        re(
            r"(?i)\b(?:pull\s+requests?|PRs?)\s+(?:should\s+|must\s+|need\s+to\s+)?(?:target|go\s+(?:to|against|into)|be\s+(?:opened|made)\s+against|are\s+(?:opened|made)\s+against)\s+(?:the\s+)?`?([A-Za-z0-9][A-Za-z0-9._/-]{0,99})`?",
        ),
        re(r"(?i)\btarget\s+(?:the\s+)?`([A-Za-z0-9][A-Za-z0-9._/-]{0,99})`\s+branch"),
    ]
});
static CONDITION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^\s*(?:also\s+)?(?:if|when|whenever)\s+you\s+(?:change|touch|modify|edit|update|add|work\s+on|create)\b",
    )
});
static CHECK_SECTION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)test|check|lint|build|\bci\b|verify|validat|before|pull request|\bprs?\b|format|style|contribut|quality",
    )
});
static CHECK_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:fmt|format|clippy|test|tests|check|lint|validate|verify|conflicts|audit|deny|typecheck)\b",
    )
});
static RULE_SECTION: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)branch|pull request|\bprs?\b|commit|review|workflow|guideline|before you|submitting")
});
static STYLE_SECTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)style|convention|formatting|\blint|design"));
static LICENCE_SECTION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)licen[cs]e"));
static LICENCE_ID: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(?:AGPL|LGPL|GPL|MIT|Apache|BSD|MPL|ISC|Unlicense|CC0|CC-BY|EPL|Zlib|BSL)(?:-[0-9A-Za-z.+]+)*",
    )
});
static BRANCH_OK: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$"));

const BUILD_TOOLS: &[&str] = &[
    "cargo",
    "dotnet",
    "npm",
    "pnpm",
    "yarn",
    "npx",
    "node",
    "python",
    "python3",
    "py",
    "pytest",
    "tox",
    "make",
    "go",
    "lua",
    "luajit",
    "busted",
    "luacheck",
    "stylua",
    "pwsh",
    "powershell",
    "sh",
    "bash",
    "just",
    "cmake",
    "ctest",
    "msbuild",
    "deno",
    "bun",
    "ruff",
    "black",
    "mypy",
    "eslint",
    "prettier",
    "tsc",
];
const SETUP_TOOLS: &[&str] = &[
    "git",
    "rustup",
    "winget",
    "choco",
    "scoop",
    "apt",
    "apt-get",
    "brew",
    "curl",
    "wget",
    "cd",
    "mkdir",
    "export",
    "set",
    "iwr",
    "invoke-webrequest",
];
const NOT_BRANCH_WORDS: &[&str] = &[
    "the", "a", "an", "this", "that", "our", "your", "branch", "it",
];

pub(crate) fn read_contributing(text: &str, rel: &str, top_dirs: &[String]) -> ContributingFacts {
    let blocks = parse(text);
    let mut f = ContributingFacts::default();
    let src = |line: u32| SourceRef::new(rel, line);

    for (i, placed) in blocks.iter().enumerate() {
        match &placed.block {
            Block::Paragraph { text, line } | Block::Item { text, line } => {
                let clean = plain(text);
                if f.target_branch.is_none() {
                    f.target_branch = target_branch(&clean).map(|b| Sourced::new(b, src(*line)));
                }
                if clean.to_ascii_lowercase().contains("commit message") {
                    commit_line(&clean, src(*line), &mut f);
                }
                let sourced = || Sourced::new(clip(&clean, MAX_RULE_CHARS), src(*line));
                if LICENCE_SECTION.is_match(&placed.section) {
                    f.licences.extend(licences(&clean, top_dirs, src(*line)));
                } else if STYLE_SECTION.is_match(&placed.section) {
                    if f.style.len() < MAX_RULES {
                        f.style.push(sourced());
                    }
                } else if RULE_SECTION.is_match(&placed.section) && f.rules.len() < MAX_RULES {
                    f.rules.push(sourced());
                }
            }
            Block::Code { lang, lines } => {
                if !shell_lang(lang) {
                    continue;
                }
                let lead = blocks[..i]
                    .iter()
                    .rev()
                    .map(|p| match &p.block {
                        Block::Paragraph { text, .. } | Block::Item { text, .. } => plain(text),
                        Block::Heading { .. } | Block::Code { .. } => String::new(),
                    })
                    .next();
                code_block(placed, lines, lead.as_deref(), rel, top_dirs, &mut f);
            }
            Block::Heading { .. } => {}
        }
    }
    f
}

fn shell_lang(lang: &str) -> bool {
    matches!(
        lang,
        "" | "sh"
            | "bash"
            | "shell"
            | "console"
            | "shell-session"
            | "zsh"
            | "powershell"
            | "pwsh"
            | "ps1"
            | "ps"
            | "cmd"
            | "bat"
            | "batch"
            | "text"
    )
}

fn target_branch(text: &str) -> Option<String> {
    TARGET.iter().find_map(|r| {
        let b = r.captures(text)?.get(1)?.as_str();
        let b = b.trim_end_matches(['.', ',', ';', ':', ')']);
        (BRANCH_OK.is_match(b) && !NOT_BRANCH_WORDS.contains(&b.to_ascii_lowercase().as_str()))
            .then(|| b.to_string())
    })
}

fn commit_line(text: &str, source: SourceRef, f: &mut ContributingFacts) {
    if text.to_ascii_lowercase().contains("conventional commit") {
        f.conventional_documented = true;
    }
    let spans: Vec<String> = code_spans(text)
        .into_iter()
        .filter(|s| s.contains(':'))
        .collect();
    if let Some(t) = spans.first().filter(|_| f.commit_template.is_none()) {
        let shape = re(r"^[A-Za-z<\[]+[A-Za-z>\]]*(?:\([^)]*\))?!?:\s");
        if shape.is_match(t) {
            f.conventional_documented = true;
        }
        f.commit_template = Some(Sourced::new(clip(t, 200), source));
        f.commit_example = spans.get(1).map(|e| clip(e, 200));
    }
}

fn program_of(cmd: &str) -> String {
    let first = cmd
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let base = first.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    base.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(base)
}

fn strip_prompt(line: &str) -> &str {
    let t = line.trim();
    if let Some(rest) = t.strip_prefix("$ ").or_else(|| t.strip_prefix("> ")) {
        return rest.trim();
    }
    if t.starts_with("PS")
        && let Some((head, rest)) = t.split_once("> ")
        && (!head.contains(' ') || head.starts_with("PS "))
    {
        return rest.trim();
    }
    t
}

fn code_block(
    placed: &Placed,
    lines: &[(String, u32)],
    lead: Option<&str>,
    rel: &str,
    top_dirs: &[String],
    f: &mut ContributingFacts,
) {
    let condition = lead.filter(|l| CONDITION.is_match(l)).map(|l| clip(l, 300));
    let triggers = condition
        .as_deref()
        .map(|c| trigger_paths(c, top_dirs))
        .unwrap_or_default();
    let mut pending: Option<(String, u32)> = None;
    for (raw, line) in lines {
        let l = strip_prompt(raw);
        if l.is_empty() || l.starts_with('#') || l.starts_with("//") || l.starts_with("::") {
            continue;
        }
        let (mut cmd, start) = match pending.take() {
            Some((p, s)) => (format!("{p} {l}"), s),
            None => (l.to_string(), *line),
        };
        if let Some(c) = cmd.strip_suffix(['\\', '`', '^']) {
            pending = Some((c.trim_end().to_string(), start));
            continue;
        }
        cmd = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
        let program = program_of(&cmd);
        let install = cmd
            .split_whitespace()
            .any(|w| w == "install" || w == "i" && program.ends_with("npm"))
            || (program.ends_with("npm") || program == "pnpm" || program == "yarn")
                && cmd.split_whitespace().nth(1) == Some("ci");
        let source = SourceRef::new(rel, start);
        if SETUP_TOOLS.contains(&program.as_str()) || install {
            f.setup.push(Sourced::new(clip(&cmd, 300), source));
            continue;
        }
        let checkish = CHECK_SECTION.is_match(&placed.section) || CHECK_WORDS.is_match(&cmd);
        if BUILD_TOOLS.contains(&program.as_str()) && checkish && f.commands.len() < MAX_COMMANDS {
            f.commands.push(DocCommand {
                command: cmd,
                source,
                trigger_paths: triggers.clone(),
                condition: condition.clone(),
            });
        }
    }
}

/// Globs for the paths a condition sentence names: backticked paths first,
/// otherwise words that are top-level folders of the repository.
pub(crate) fn trigger_paths(sentence: &str, top_dirs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = code_spans(sentence)
        .into_iter()
        .filter(|s| {
            !s.contains(' ') && (s.contains('/') || s.contains('.') || top_dirs.contains(s))
        })
        .map(|s| to_glob(&s, top_dirs))
        .collect();
    if out.is_empty() {
        for word in sentence.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')) {
            if !word.is_empty() && top_dirs.iter().any(|d| d == word) {
                out.push(format!("{word}/**"));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn to_glob(path: &str, top_dirs: &[String]) -> String {
    let p = path.trim_start_matches("./");
    if let Some(dir) = p.strip_suffix('/') {
        format!("{dir}/**")
    } else if top_dirs.iter().any(|d| d == p) {
        format!("{p}/**")
    } else {
        p.to_string()
    }
}

fn licences(text: &str, top_dirs: &[String], source: SourceRef) -> Vec<FolderLicence> {
    let ids: Vec<_> = LICENCE_ID.find_iter(text).collect();
    let mut out = Vec::new();
    for (i, m) in ids.iter().enumerate() {
        let end = ids.get(i + 1).map_or(text.len(), |n| n.start());
        for span in code_spans(&text[m.end()..end]) {
            let dir = span.trim_start_matches("./").trim_end_matches('/');
            let looks_like_dir = span.ends_with('/') || top_dirs.iter().any(|d| d == dir);
            if looks_like_dir && !dir.is_empty() && !dir.contains(' ') {
                out.push(FolderLicence {
                    folder: format!("{dir}/"),
                    licence: m.as_str().trim_end_matches(['.', ',']).to_string(),
                    source: source.clone(),
                });
            }
        }
    }
    out
}
