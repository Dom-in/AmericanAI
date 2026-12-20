//! Predicting which files and modules a task will touch, from its text.
//!
//! Pure. The prediction is a guess and is used only for coordination: a
//! wrong one costs parallelism (or a missed warning), never correctness,
//! because leases on files actually written ([`super::leases`]) still guard
//! the run while it works. The application layer refines a text prediction
//! with the code index (file names and symbols resolved to real files, and
//! each file's package as its module).

use crate::model::Task;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Extensions a bare file name (no folder) must have to count as a path.
/// With a folder (`src/x`), any name counts.
const CODE_EXTENSIONS: &[&str] = &[
    "rs", "toml", "lua", "cs", "csproj", "sln", "js", "jsx", "ts", "tsx", "mjs", "cjs", "json",
    "py", "ps1", "psm1", "sh", "md", "yml", "yaml", "sql", "html", "css", "scss", "c", "h", "cpp",
    "hpp", "go", "java", "kt", "swift", "xml", "cfg", "ini", "txt", "lock", "vue", "svelte",
];

/// Longest path accepted from text.
const MAX_PATH_CHARS: usize = 260;

/// The files and modules a task is expected to touch. Paths are
/// repository-relative and `/`-separated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    pub files: BTreeSet<String>,
    /// The packages (or, without one, folders) those files belong to.
    pub modules: BTreeSet<String>,
}

impl Footprint {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.modules.is_empty()
    }

    /// Add a file and its module; `None` uses the file's folder.
    pub fn add_file(&mut self, file: &str, module: Option<&str>) {
        let module = module.map_or_else(|| folder_of(file), str::to_string);
        self.files.insert(file.to_string());
        self.modules.insert(module);
    }

    /// Add a whole module (a folder named in the task, no file).
    pub fn add_module(&mut self, module: &str) {
        self.modules
            .insert(module.trim_end_matches('/').to_string());
    }
}

/// The folder holding a repository-relative file; `.` at the top level.
pub fn folder_of(file: &str) -> String {
    match file.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.to_string(),
        _ => ".".to_string(),
    }
}

/// Everything written about the task that can name files: title,
/// description, acceptance criteria and attachment locations.
pub fn task_text(task: &Task) -> String {
    let mut s = String::new();
    s.push_str(&task.title);
    s.push('\n');
    s.push_str(&task.description);
    for c in &task.spec.acceptance_criteria {
        s.push('\n');
        s.push_str(c);
    }
    for a in &task.spec.attachments {
        s.push('\n');
        s.push_str(&a.location);
    }
    s
}

/// Turn one word of text into a repository-relative path, if it is one.
///
/// Accepted: `src/a.rs`, `./src/a.rs`, `src\a.rs`, `` `a.rs` ``,
/// `src/a.rs:42` (line suffix dropped), `crates/foo/` (a folder: the
/// trailing `/` is required). Refused: URLs, absolute paths, `..`, version
/// numbers, prose like `e.g.` or `and/or`.
pub fn normalize_path(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim_matches(|c: char| "`'\"()[]{}<>,;!?*".contains(c) || c.is_whitespace())
        .trim_end_matches(['.', ':']);
    if trimmed.is_empty() || trimmed.len() > MAX_PATH_CHARS || trimmed.contains("://") {
        return None;
    }
    let mut p = trimmed.replace('\\', "/");
    // `file.rs:12` or `file.rs:12:5`.
    while let Some((head, tail)) = p.rsplit_once(':') {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            p = head.to_string();
        } else {
            break;
        }
    }
    let p = p.trim_start_matches("./");
    if p.starts_with('/') || p.contains(':') || p.starts_with('~') {
        return None;
    }
    if p.split('/')
        .any(|seg| seg == ".." || seg == "." || seg.starts_with('$'))
    {
        return None;
    }
    if !p
        .chars()
        .all(|c| c.is_alphanumeric() || "/._-@+".contains(c))
    {
        return None;
    }
    let is_folder = p.ends_with('/');
    let p = p.trim_end_matches('/');
    if p.is_empty() || p.split('/').any(str::is_empty) {
        return None;
    }
    let name = p.rsplit('/').next().unwrap_or(p);
    let has_folder = p.contains('/');
    if is_folder {
        return has_folder_like(p).then(|| format!("{p}/"));
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            let ext = ext.to_ascii_lowercase();
            if !ext.chars().any(|c| c.is_ascii_alphabetic()) {
                return None; // v0.1.1, 1.5
            }
            if has_folder || CODE_EXTENSIONS.contains(&ext.as_str()) {
                Some(p.to_string())
            } else {
                None
            }
        }
        // No extension and no trailing `/`: prose such as `and/or`.
        _ => None,
    }
}

/// A folder path worth treating as a module: letters in every segment.
fn has_folder_like(p: &str) -> bool {
    p.split('/')
        .all(|s| s.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Every path mentioned in `text`, normalised, in order, without repeats.
/// Folders end with `/`.
pub fn path_mentions(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    text.split(|c: char| c.is_whitespace() || ",()[]{}<>\"'`|".contains(c))
        .filter_map(normalize_path)
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

/// Identifiers worth looking up in the code index: `CamelCase` names and
/// `snake_case` names with an underscore, at least four characters long.
/// Plain words would match too much.
pub fn symbol_mentions(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .flat_map(|w| w.split("::"))
        .map(|w| w.trim_matches(['_', ':']))
        .filter(|w| w.len() >= 4 && w.chars().next().is_some_and(char::is_alphabetic))
        .filter(|w| {
            let camel = w.chars().next().is_some_and(char::is_uppercase)
                && w.chars().skip(1).any(char::is_uppercase)
                && w.chars().any(char::is_lowercase);
            let snake = w.contains('_') && w.chars().all(|c| !c.is_uppercase());
            camel || snake
        })
        .filter(|w| seen.insert(w.to_string()))
        .map(str::to_string)
        .collect()
}

/// A prediction from the text alone: every mentioned file (module = its
/// folder) and every mentioned folder.
pub fn predict_from_text(text: &str) -> Footprint {
    let mut f = Footprint::default();
    for p in path_mentions(text) {
        match p.strip_suffix('/') {
            Some(folder) => f.add_module(folder),
            None => f.add_file(&p, None),
        }
    }
    f
}
