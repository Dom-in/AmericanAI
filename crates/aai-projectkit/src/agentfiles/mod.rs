//! The repository's own agent instruction files, read as untrusted project
//! notes for an employee working in the checkout.
//!
//! Files looked for (all optional):
//!
//! - `AGENTS.md` at the root and in every folder from the root down to the
//!   folder the employee works in (`focus`); the nearest one applies where
//!   notes disagree. Other nested `AGENTS.md` files are listed by path only,
//!   to be read on demand before changing files in their folder;
//! - `CLAUDE.md` and `GEMINI.md` at the root;
//! - `.github/copilot-instructions.md`;
//! - the rule files in `.cursor/rules` (`*.md`, `*.mdc`);
//! - `.agents/skills/*/SKILL.md`: only each skill's `name` and
//!   `description` are taken; the body is read on demand.
//!
//! Everything read here is data written by whoever can change the
//! repository. The renderer fences it so that it cannot close its fence or
//! imitate AmericanAI's own blocks, and labels it as notes that never
//! override system or security policy. Nothing here grants a permission or
//! a tool, and nothing in the files is executed or interpreted beyond the
//! two skill fields. Reads go through [`crate::source::read_repo_text`]:
//! size-capped, links not followed, confined to the checkout.

mod render;
mod skills;

use render::render_agent_notes;
pub use render::{AGENT_NOTES_BEGIN, AGENT_NOTES_END};
pub use skills::RepoSkill;

use crate::error::KitResult;
use crate::source::{RepoFiles, read_repo_text};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What kind of instruction file a used file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFileKind {
    AgentsMd,
    ClaudeMd,
    GeminiMd,
    CopilotInstructions,
    CursorRule,
    Skill,
}

/// One file that went into (or was listed in) the project notes of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentFileUse {
    /// Repository-relative path, forward slashes.
    pub path: String,
    pub kind: AgentFileKind,
    /// Characters of the file's text in the notes (0 when listed only).
    pub chars: usize,
    /// Only part of the file is in the notes.
    pub truncated: bool,
    /// Named in the notes by path only, to be read on demand.
    pub listed_only: bool,
}

/// Size limits of the project notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNotesConfig {
    /// Most characters of file text in the notes, all files together.
    pub budget_chars: usize,
    /// Most bytes read from any one file.
    pub max_file_bytes: usize,
    /// Most repository skills listed.
    pub max_skills: usize,
    /// Most files looked at when searching for nested `AGENTS.md`.
    pub max_walk_entries: usize,
    /// Deepest folder searched for nested `AGENTS.md`.
    pub max_walk_depth: usize,
}

impl Default for AgentNotesConfig {
    fn default() -> Self {
        Self {
            budget_chars: 12_000,
            max_file_bytes: 16_000,
            max_skills: 40,
            max_walk_entries: 20_000,
            max_walk_depth: 8,
        }
    }
}

/// The project notes for one checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNotes {
    pub files: Vec<AgentFileUse>,
    pub skills: Vec<RepoSkill>,
    /// Plain-language notes for the owner: files refused, cut or left out.
    pub warnings: Vec<String>,
    /// Some text was cut or left out to fit the limits.
    pub truncated: bool,
    /// The block for the run's instructions; empty when no file was found.
    pub block: String,
}

impl AgentNotes {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.skills.is_empty()
    }
}

/// A file's text as it goes into the notes.
#[derive(Debug, Clone)]
pub(crate) struct NoteText {
    pub use_: AgentFileUse,
    /// Folder the file applies to (`""` for the whole repository).
    pub scope: String,
    pub text: String,
}

const CURSOR_RULES_DIR: &str = ".cursor/rules";
const SKILLS_DIR: &str = ".agents/skills";

/// The folders from the root down to `focus` (repository-relative), root
/// first. A focus that leaves the repository counts as the root.
fn focus_chain(focus: Option<&str>) -> Vec<String> {
    let mut chain = vec![String::new()];
    let Some(focus) = focus else {
        return chain;
    };
    let norm = focus.replace('\\', "/");
    if Path::new(&norm).is_absolute() || norm.split('/').any(|s| s == "..") {
        return chain;
    }
    let mut acc = String::new();
    for part in norm.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(part);
        chain.push(acc.clone());
    }
    chain
}

fn in_dir(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

struct Reader<'a> {
    root: &'a Path,
    config: &'a AgentNotesConfig,
    left: usize,
    out: AgentNotes,
    texts: Vec<NoteText>,
}

impl Reader<'_> {
    /// Read `rel` into the notes if it exists; refusals become warnings.
    fn take(&mut self, rel: &str, kind: AgentFileKind, scope: &str) {
        let read = match read_repo_text(self.root, rel, self.config.max_file_bytes) {
            Ok(Some(t)) => t,
            Ok(None) => return,
            Err(e) => {
                self.out.warnings.push(format!("{rel} was not used: {e}"));
                return;
            }
        };
        let body = read.text.trim();
        if body.is_empty() {
            return;
        }
        let mut truncated = read.truncated;
        let total = body.chars().count();
        let text: String = if total > self.left {
            truncated = true;
            body.chars().take(self.left).collect()
        } else {
            body.to_string()
        };
        if truncated {
            self.out.truncated = true;
            self.out.warnings.push(if text.is_empty() {
                format!("{rel} was left out: the project notes size limit was reached")
            } else {
                format!("{rel} was cut to fit the project notes size limit")
            });
        }
        let chars = text.chars().count();
        self.left -= chars;
        let use_ = AgentFileUse {
            path: read.rel,
            kind,
            chars,
            truncated,
            listed_only: chars == 0,
        };
        self.out.files.push(use_.clone());
        self.texts.push(NoteText {
            use_,
            scope: scope.to_string(),
            text,
        });
    }
}

/// Read the agent instruction files of the checkout at `root` for an
/// employee working in `focus` (a repository-relative folder; `None` for the
/// root), and render them as the project notes block.
///
/// Blocking file I/O: call it from `spawn_blocking` in async code.
pub fn collect_agent_notes(
    root: &Path,
    focus: Option<&str>,
    config: &AgentNotesConfig,
) -> KitResult<AgentNotes> {
    let mut r = Reader {
        root,
        config,
        left: config.budget_chars,
        out: AgentNotes::default(),
        texts: Vec::new(),
    };
    let chain = focus_chain(focus);
    // Nearest last, so the most specific notes read as the final word.
    for dir in &chain {
        r.take(&in_dir(dir, "AGENTS.md"), AgentFileKind::AgentsMd, dir);
    }
    r.take("CLAUDE.md", AgentFileKind::ClaudeMd, "");
    r.take("GEMINI.md", AgentFileKind::GeminiMd, "");
    r.take(
        ".github/copilot-instructions.md",
        AgentFileKind::CopilotInstructions,
        "",
    );
    let mut cursor: Vec<String> = RepoFiles::walk(&root.join(CURSOR_RULES_DIR), 2, 200)
        .files
        .into_iter()
        .filter(|f| {
            let l = f.to_ascii_lowercase();
            l.ends_with(".md") || l.ends_with(".mdc")
        })
        .collect();
    cursor.sort();
    for f in cursor {
        r.take(&in_dir(CURSOR_RULES_DIR, &f), AgentFileKind::CursorRule, "");
    }

    // Nested AGENTS.md outside the focus chain: listed by path, read on demand.
    let walk = RepoFiles::walk(root, config.max_walk_depth, config.max_walk_entries);
    if walk.capped {
        r.out.warnings.push(format!(
            "the repository has more than {} files; nested AGENTS.md files beyond them were not looked for",
            config.max_walk_entries
        ));
    }
    for f in walk.named("AGENTS.md") {
        let dir = f.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        if dir.is_empty() || chain.iter().any(|c| c == dir) || !f.ends_with("AGENTS.md") {
            continue;
        }
        let use_ = AgentFileUse {
            path: f.clone(),
            kind: AgentFileKind::AgentsMd,
            chars: 0,
            truncated: false,
            listed_only: true,
        };
        r.out.files.push(use_.clone());
        r.texts.push(NoteText {
            use_,
            scope: dir.to_string(),
            text: String::new(),
        });
    }

    skills::list(&mut r.out, root, config);
    let Reader { mut out, texts, .. } = r;
    out.block = render_agent_notes(&texts, &out.skills, out.truncated);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_chain_goes_from_root_to_focus_and_ignores_escapes() {
        assert_eq!(focus_chain(None), vec![""]);
        assert_eq!(
            focus_chain(Some("crates\\a/src")),
            vec!["", "crates", "crates/a", "crates/a/src"]
        );
        assert_eq!(focus_chain(Some("../x")), vec![""]);
        assert_eq!(focus_chain(Some("./a/")), vec!["", "a"]);
    }
}
