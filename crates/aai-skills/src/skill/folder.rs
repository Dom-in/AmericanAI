//! Reading a skill directory and parsing skills inside an inventoried tree.

use super::*;

/// Read a skill directory: locate and parse `SKILL.md`, and inventory the bundled files.
pub fn read_skill_dir(dir: &Path, mode: ParseMode, limits: &Limits) -> SkillResult<SkillFolder> {
    let files = inventory(dir, limits)?;
    let dir_name = dir.file_name().and_then(|n| n.to_str());
    let skill = parse_skill_in(dir, "", &files, mode, dir_name, limits)?;
    Ok(SkillFolder {
        skill,
        files: files_of(&files, ""),
    })
}

pub(super) fn invalid(path: &str, message: String) -> SkillError {
    SkillError::InvalidSkill {
        path: path.to_string(),
        diagnostics: vec![Diagnostic {
            level: DiagnosticLevel::Error,
            line: None,
            field: None,
            message,
        }],
    }
}

/// Parse the `SKILL.md` of the skill at `rel_dir` (forward slashes, `""` for
/// the root) inside an already inventoried tree rooted at `root`.
pub(crate) fn parse_skill_in(
    root: &Path,
    rel_dir: &str,
    files: &[FileEntry],
    mode: ParseMode,
    dir_name: Option<&str>,
    limits: &Limits,
) -> SkillResult<ParsedSkill> {
    let prefix = if rel_dir.is_empty() {
        String::new()
    } else {
        format!("{rel_dir}/")
    };
    let shown = format!("{prefix}{SKILL_FILE}");
    // Names of files directly inside the skill directory.
    let direct = |f: &FileEntry| {
        f.path
            .strip_prefix(&prefix)
            .filter(|rest| !rest.contains('/'))
            .map(str::to_string)
    };
    let exact = files
        .iter()
        .find(|f| direct(f).as_deref() == Some(SKILL_FILE));
    // Some tools write `skill.md`; accept it outside Strict mode.
    let loose = files
        .iter()
        .find(|f| direct(f).is_some_and(|n| n.eq_ignore_ascii_case(SKILL_FILE)));
    let (found, misnamed) = match (exact, loose, mode) {
        (Some(f), _, _) => (f, None),
        (None, Some(f), ParseMode::Compatible) => (f, direct(f)),
        _ => return Err(invalid(&shown, "missing required file SKILL.md".into())),
    };
    let bytes = crate::paths::read_within(root, &found.path, limits.max_skill_md_bytes)?;
    let text = String::from_utf8(bytes).map_err(|e| {
        invalid(
            &shown,
            format!(
                "SKILL.md is not valid UTF-8 (first invalid byte at offset {})",
                e.utf8_error().valid_up_to()
            ),
        )
    })?;
    let mut parsed =
        parse_skill_md(&text, mode, dir_name).map_err(|diagnostics| SkillError::InvalidSkill {
            path: shown,
            diagnostics,
        })?;
    if let Some(actual) = misnamed {
        parsed.warnings.push(Diagnostic {
            level: DiagnosticLevel::Warning,
            line: None,
            field: None,
            message: format!(
                "the definition file is named `{actual}`; the specification requires `SKILL.md`"
            ),
        });
    }
    Ok(parsed)
}

/// The files of the skill at `rel_dir` within a package inventory.
pub(crate) fn files_of(files: &[FileEntry], rel_dir: &str) -> Vec<SkillFile> {
    if rel_dir.is_empty() {
        files
            .iter()
            .map(|f| SkillFile {
                path: f.path.clone(),
                size: f.size,
                sha256: f.sha256.clone(),
                kind: FileKind::of(&f.path),
            })
            .collect()
    } else {
        skill_files(files, rel_dir)
    }
}
