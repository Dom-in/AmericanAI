//! The index of official skills that are downloaded, not built in.
//!
//! The app contains `marketplace/skills-index.json` and nothing else of them.
//! An entry names one exact package: a commit of this project's repository,
//! every file with its size and SHA-256, and the content hash of the whole.
//! The index travels inside the application, so whatever matches it is what
//! RivoBot published; anything else is refused before it is staged.
//!
//! Package ids starting with [`OFFICIAL_SKILL_PREFIX`] belong to these skills.
//! The prefix is reserved ([`crate::FIRST_PARTY_PREFIX`]), so no folder,
//! archive or source can produce one.

use crate::error::{SkillError, SkillResult};
use crate::inventory::{FileEntry, content_hash};
use crate::market::{CATEGORIES, clean_list};
use crate::paths::normalize_relative;
use crate::skill::SKILL_FILE;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Start of every official downloadable package's id.
pub const OFFICIAL_SKILL_PREFIX: &str = "americanai.market.";
/// The only host official skills are downloaded from.
pub const OFFICIAL_DOWNLOAD_HOST: &str = "raw.githubusercontent.com";
/// Format version of the index this build understands.
pub const OFFICIAL_INDEX_FORMAT: u32 = 1;
/// Most files one official skill may have.
pub const MAX_OFFICIAL_FILES: usize = 10;
/// Largest file of an official skill.
pub const MAX_OFFICIAL_FILE_BYTES: u64 = 32 * 1024;

const EMBEDDED: &str = include_str!("../../../marketplace/skills-index.json");

/// The package id of an official downloadable skill.
pub fn official_package_id(skill: &str) -> String {
    format!("{OFFICIAL_SKILL_PREFIX}{skill}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficialIndex {
    pub format: u32,
    /// `owner/name` on GitHub.
    pub repository: String,
    pub skills: Vec<OfficialSkill>,
}

/// One skill, described well enough to show its card without downloading it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficialSkill {
    /// The skill's name and its folder under `marketplace/skills/`.
    pub id: String,
    /// Display name.
    pub name: String,
    pub version: String,
    pub category: String,
    pub description: String,
    #[serde(default)]
    pub never: Option<String>,
    pub license: String,
    #[serde(default)]
    pub requires_apps: Vec<String>,
    /// Tools it asks for (`allowed-tools`). A request, never a grant.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Hosts it expects to use. Shown to the owner; the employee's own rules decide.
    #[serde(default)]
    pub network_hosts: Vec<String>,
    /// Date of `commit`.
    pub updated: String,
    /// The commit its files are downloaded from.
    pub commit: String,
    /// Content hash of the package: the hash an approval is bound to.
    pub sha256: String,
    /// Its files, with paths relative to its folder.
    pub files: Vec<FileEntry>,
}

impl OfficialIndex {
    /// Read and check an index. Every rule a download relies on is checked here.
    pub fn parse(text: &str) -> SkillResult<Self> {
        let index: Self = serde_json::from_str(text)
            .map_err(|e| invalid(format!("the official skills index is not valid: {e}")))?;
        if index.format != OFFICIAL_INDEX_FORMAT {
            return Err(invalid(format!(
                "official skills index format {} is not supported",
                index.format
            )));
        }
        let plain = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        if !matches!(index.repository.split_once('/'), Some((o, r)) if plain(o) && plain(r)) {
            return Err(invalid("the index names no repository".into()));
        }
        for (i, skill) in index.skills.iter().enumerate() {
            skill
                .check()
                .map_err(|why| invalid(format!("official skill {:?}: {why}", skill.id)))?;
            if i > 0 && index.skills[i - 1].id >= skill.id {
                return Err(invalid(format!(
                    "official skill {:?} is listed twice or out of order",
                    skill.id
                )));
            }
        }
        Ok(index)
    }

    /// The index this build ships. A test proves that it parses; should it
    /// ever not, no official skill is offered and the log says why.
    pub fn embedded() -> &'static Self {
        static INDEX: LazyLock<OfficialIndex> = LazyLock::new(|| {
            OfficialIndex::parse(EMBEDDED).unwrap_or_else(|e| {
                tracing::error!(error = %e, "the built-in list of official skills cannot be read");
                OfficialIndex {
                    format: OFFICIAL_INDEX_FORMAT,
                    repository: String::new(),
                    skills: Vec::new(),
                }
            })
        });
        &INDEX
    }

    pub fn get(&self, id: &str) -> Option<&OfficialSkill> {
        self.skills.iter().find(|s| s.id == id)
    }

    /// Where one file of a skill is downloaded from.
    pub fn file_url(&self, skill: &OfficialSkill, path: &str) -> String {
        format!(
            "https://{OFFICIAL_DOWNLOAD_HOST}/{}/{}/marketplace/skills/{}/{path}",
            self.repository, skill.commit, skill.id
        )
    }

    /// Where a person can read the skill.
    pub fn page_url(&self, skill: &OfficialSkill) -> String {
        format!(
            "https://github.com/{}/tree/{}/marketplace/skills/{}",
            self.repository, skill.commit, skill.id
        )
    }
}

impl OfficialSkill {
    pub fn package_id(&self) -> String {
        official_package_id(&self.id)
    }

    fn check(&self) -> Result<(), String> {
        let hex = |s: &str, len: usize| {
            s.len() == len
                && s.chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        };
        let slug = !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !slug {
            return Err("the id is not a skill name".into());
        }
        if Version::parse(&self.version).is_err() {
            return Err(format!(
                "version {:?} is not a semantic version",
                self.version
            ));
        }
        if !CATEGORIES.contains(&self.category.as_str()) {
            return Err(format!("category {:?} is not known", self.category));
        }
        if !hex(&self.commit, 40) {
            return Err("commit must be a full commit id".into());
        }
        if clean_list(&self.network_hosts) != self.network_hosts
            || clean_list(&self.requires_apps) != self.requires_apps
        {
            return Err("hosts and apps must be clean lists".into());
        }
        if self.files.is_empty() || self.files.len() > MAX_OFFICIAL_FILES {
            return Err(format!("it must have 1 to {MAX_OFFICIAL_FILES} files"));
        }
        for f in &self.files {
            let safe = normalize_relative(&f.path).is_ok_and(|n| n == f.path)
                && f.path
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
            if !safe {
                return Err(format!("file path {:?} is not allowed", f.path));
            }
            if f.size > MAX_OFFICIAL_FILE_BYTES || !hex(&f.sha256, 64) {
                return Err(format!("{} is too large or has no valid hash", f.path));
            }
        }
        if !self.files.iter().any(|f| f.path == SKILL_FILE) {
            return Err(format!("{SKILL_FILE} is missing"));
        }
        if self.package_hash() != self.sha256 {
            return Err("its package hash does not follow from its files".into());
        }
        Ok(())
    }

    /// The content hash a package made of the listed files has.
    fn package_hash(&self) -> String {
        let mut files: Vec<FileEntry> = self
            .files
            .iter()
            .map(|f| FileEntry {
                path: format!("{}/{}", self.id, f.path),
                ..f.clone()
            })
            .collect();
        files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        content_hash(&files)
    }
}

fn invalid(message: String) -> SkillError {
    SkillError::Invalid(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::sha256_hex;

    fn sample() -> OfficialIndex {
        let mut skill = OfficialSkill {
            id: "tidy-notes".into(),
            name: "Tidy notes".into(),
            version: "1.0.0".into(),
            category: "productivity".into(),
            description: "Tidies notes. Use when notes are messy.".into(),
            never: None,
            license: "AGPL-3.0-only".into(),
            requires_apps: vec![],
            tools: vec![],
            network_hosts: vec![],
            updated: "2026-12-20".into(),
            commit: "a".repeat(40),
            sha256: String::new(),
            files: vec![FileEntry {
                path: SKILL_FILE.into(),
                size: 3,
                sha256: sha256_hex(b"abc"),
            }],
        };
        skill.sha256 = skill.package_hash();
        OfficialIndex {
            format: 1,
            repository: "Domin-Studio/RivoBot".into(),
            skills: vec![skill],
        }
    }

    fn parse(index: &OfficialIndex) -> SkillResult<OfficialIndex> {
        OfficialIndex::parse(&serde_json::to_string(index).unwrap())
    }

    #[test]
    fn the_embedded_index_is_valid_and_not_empty() {
        let index = OfficialIndex::parse(EMBEDDED).unwrap();
        assert_eq!(index.repository, "Domin-Studio/RivoBot");
        assert!(index.get("americasm-expert").is_some());
        assert_eq!(&index, OfficialIndex::embedded());
    }

    #[test]
    fn downloads_come_from_one_host_at_the_listed_commit() {
        let index = sample();
        assert_eq!(
            index.file_url(&index.skills[0], SKILL_FILE),
            format!(
                "https://raw.githubusercontent.com/Domin-Studio/RivoBot/{}/marketplace/skills/tidy-notes/SKILL.md",
                "a".repeat(40)
            )
        );
    }

    #[test]
    fn an_index_that_cannot_be_relied_on_is_refused() {
        assert!(parse(&sample()).is_ok());
        let broken: &[fn(&mut OfficialIndex)] = &[
            |i| i.format = 2,
            |i| i.repository = "../x".into(),
            |i| i.skills[0].id = "../up".into(),
            |i| i.skills[0].version = "one".into(),
            |i| i.skills[0].category = "astrology".into(),
            |i| i.skills[0].commit = "main".into(),
            |i| i.skills[0].sha256 = "0".repeat(64),
            |i| i.skills[0].files[0].path = "../SKILL.md".into(),
            |i| i.skills[0].files[0].path = "SKILL.md?x=1".into(),
            |i| i.skills[0].files[0].size = MAX_OFFICIAL_FILE_BYTES + 1,
            |i| i.skills[0].files.clear(),
            |i| {
                let again = i.skills[0].clone();
                i.skills.push(again);
            },
        ];
        for (n, change) in broken.iter().enumerate() {
            let mut index = sample();
            change(&mut index);
            assert!(parse(&index).is_err(), "change {n} was accepted");
        }
    }
}
