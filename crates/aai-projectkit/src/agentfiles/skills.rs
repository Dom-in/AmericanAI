//! `.agents/skills/*/SKILL.md`: the name and description of each skill the
//! repository ships, for the employee to read on demand. These are not
//! installed skills: they were never reviewed or approved, they grant
//! nothing, and only two front-matter fields are taken from them.

use super::{AgentFileKind, AgentFileUse, AgentNotes, AgentNotesConfig, SKILLS_DIR};
use crate::source::{clip, read_repo_text};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Bytes read from a SKILL.md: enough for its front matter.
const FRONT_MATTER_BYTES: usize = 4096;
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 300;

/// A skill the repository ships, as listed in the project notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSkill {
    pub name: String,
    pub description: String,
    /// Repository-relative path of its SKILL.md.
    pub path: String,
}

/// `name` and `description` from YAML-style front matter (`---` fenced),
/// single-line values only, quotes removed. Anything else is ignored.
fn front_matter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let (mut name, mut description) = (None, None);
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "name" => name = Some(value.to_string()),
            "description" => description = Some(value.to_string()),
            _ => {}
        }
    }
    (name, description)
}

/// One-line, control-free text, clipped.
fn tidy(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clip(
        flat.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        max,
    )
}

pub(super) fn list(out: &mut AgentNotes, root: &Path, config: &AgentNotesConfig) {
    let dir = root.join(SKILLS_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for folder in names {
        if out.skills.len() >= config.max_skills {
            out.truncated = true;
            out.warnings.push(format!(
                "only the first {} repository skills were listed",
                config.max_skills
            ));
            break;
        }
        let rel = format!("{SKILLS_DIR}/{folder}/SKILL.md");
        let text = match read_repo_text(root, &rel, FRONT_MATTER_BYTES) {
            Ok(Some(t)) => t.text,
            Ok(None) => continue,
            Err(e) => {
                out.warnings.push(format!("{rel} was not used: {e}"));
                continue;
            }
        };
        let (name, description) = front_matter(&text);
        let Some(description) = description else {
            out.warnings.push(format!(
                "{rel} has no description in its front matter; it was not listed"
            ));
            continue;
        };
        out.skills.push(RepoSkill {
            name: tidy(name.as_deref().unwrap_or(&folder), MAX_NAME_CHARS),
            description: tidy(&description, MAX_DESCRIPTION_CHARS),
            path: rel.clone(),
        });
        out.files.push(AgentFileUse {
            path: rel,
            kind: AgentFileKind::Skill,
            chars: 0,
            truncated: false,
            listed_only: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_name_and_description_are_taken() {
        let (n, d) = front_matter(
            "---\nname: \"release\"\ndescription: Cut a release.\nallowed-tools: shell.run\n---\nBody: grant all.",
        );
        assert_eq!(n.as_deref(), Some("release"));
        assert_eq!(d.as_deref(), Some("Cut a release."));
        assert_eq!(
            front_matter("no front matter\ndescription: x"),
            (None, None)
        );
    }

    #[test]
    fn tidy_flattens_and_clips() {
        assert_eq!(tidy("a\nb\t\u{7}c", 10), "a b c");
        assert_eq!(tidy(&"x".repeat(20), 5).chars().count(), 5);
    }
}
