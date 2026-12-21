//! The file library: every file a company's employees created or changed with
//! their file tools, newest first, with search and filters, and a read-only
//! preview of one text file.
//!
//! The list comes from `produced_files` (migration `0096_produced_files.sql`),
//! which holds paths, never content. What is on disk now is looked up when a
//! page is read, so a file that has been deleted or moved since says so.
//!
//! Boundaries: every read names one company, is authorised as `run.view` on
//! that company (role and company scope), and only returns that company's
//! rows. A path is resolved again inside the company's own folder before the
//! disk is touched, so a link that leads out of it is refused, and files on
//! the sensitive list (keys, `.env`, credentials) are never opened.
//!
//! Files an outside agent app left in a folder of the app's own are listed too
//! (recorded when its run ends). Not in the list: files made by commands an
//! employee ran, and what an outside agent changed in a connected repository.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_storage::sqlx::{self, Row, sqlite::SqliteRow};
use aai_storage::{StorageError, parse_ts};
use aai_tools::{Access, PermissionSet, ToolError, Workspace};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Files per page, and the most a caller may ask for.
pub const PAGE_FILES: u32 = 50;
pub const MAX_PAGE_FILES: u32 = 200;
/// The most of a file that a preview reads.
pub const PREVIEW_MAX_BYTES: u64 = 256 * 1024;
/// Longest search text used; the rest is ignored.
const MAX_SEARCH_CHARS: usize = 200;

/// What sort of file it is, from its extension only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileType {
    Document,
    Data,
    Image,
    Code,
    Other,
}

const DOCUMENTS: &[&str] = &[
    "md", "markdown", "txt", "pdf", "doc", "docx", "odt", "rtf", "ppt", "pptx", "odp", "adoc",
    "rst", "tex", "epub",
];
const DATA: &[&str] = &[
    "csv", "tsv", "xls", "xlsx", "ods", "json", "jsonl", "ndjson", "xml", "yaml", "yml", "toml",
    "ini", "parquet", "sqlite", "db", "log",
];
const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif", "tif", "tiff",
];
const CODE: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "kt", "swift", "c", "h",
    "cc", "cpp", "hpp", "cs", "rb", "php", "lua", "sh", "bash", "ps1", "bat", "cmd", "sql", "html",
    "htm", "css", "scss", "vue", "svelte", "dart", "scala", "r", "ipynb",
];

impl FileType {
    fn extensions(self) -> Option<&'static [&'static str]> {
        match self {
            FileType::Document => Some(DOCUMENTS),
            FileType::Data => Some(DATA),
            FileType::Image => Some(IMAGES),
            FileType::Code => Some(CODE),
            FileType::Other => None,
        }
    }

    pub fn of(path: &str) -> Self {
        let ext = file_name(path)
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        [
            FileType::Document,
            FileType::Data,
            FileType::Image,
            FileType::Code,
        ]
        .into_iter()
        .find(|t| {
            t.extensions()
                .is_some_and(|list| list.contains(&ext.as_str()))
        })
        .unwrap_or(FileType::Other)
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileLibraryQuery {
    pub company: CompanyId,
    /// Every word must occur in the path.
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub file_type: Option<FileType>,
    #[serde(default)]
    pub employee: Option<EmployeeId>,
    #[serde(default)]
    pub task: Option<TaskId>,
    /// Continue after this entry (`FileLibraryPage::next`).
    #[serde(default)]
    pub before: Option<i64>,
    /// 1 to [`MAX_PAGE_FILES`]; [`PAGE_FILES`] when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

impl FileLibraryQuery {
    /// Everything the company's employees made.
    pub fn company(company: CompanyId) -> Self {
        Self {
            company,
            search: String::new(),
            file_type: None,
            employee: None,
            task: None,
            before: None,
            limit: None,
        }
    }
}

/// What is at the path now.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OnDisk {
    Present {
        size: u64,
        modified_at: Option<DateTime<Utc>>,
        /// The full path on this PC, to copy.
        full_path: String,
    },
    /// Deleted or moved since the run.
    Missing,
    /// It could not be looked at (for example a link out of the company's folder).
    Unreadable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LibraryFile {
    pub id: i64,
    pub name: String,
    /// Relative to the company's folder.
    pub path: String,
    pub file_type: FileType,
    /// The run made the file; otherwise it changed one that was there.
    pub created: bool,
    pub at: DateTime<Utc>,
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    /// `None` when the employee no longer exists.
    pub employee_name: Option<String>,
    pub task_id: Option<TaskId>,
    /// `None` without a task, or when it no longer exists.
    pub task_title: Option<String>,
    pub on_disk: OnDisk,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileLibraryPage {
    /// Newest first, one entry per path: the latest run that left the file
    /// there, among the runs the filters allow.
    pub files: Vec<LibraryFile>,
    /// Pass as `before` for the next page; `None` at the end.
    pub next: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FilePreview {
    Text {
        text: String,
        /// Only the first [`PREVIEW_MAX_BYTES`] are shown.
        truncated: bool,
        size: u64,
    },
    /// Not a text file.
    NotText {
        size: u64,
    },
    /// Holds keys or passwords, judging by its name. Never opened here.
    Sensitive,
    Missing,
    Unreadable {
        reason: String,
    },
}

/// `%word%` for LIKE with `\` as the escape character.
fn like(word: &str) -> String {
    let mut out = String::with_capacity(word.len() + 2);
    out.push('%');
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// The file's extension ends the path: `path LIKE '%.md'`, any of the list.
fn type_clause(t: FileType, binds: &mut Vec<String>) -> String {
    let (lists, negate): (Vec<&[&str]>, _) = match t.extensions() {
        Some(list) => (vec![list], false),
        None => (vec![DOCUMENTS, DATA, IMAGES, CODE], true),
    };
    let patterns: Vec<String> = lists
        .into_iter()
        .flatten()
        .map(|ext| format!("%.{ext}"))
        .collect();
    let any = vec!["p.path LIKE ?"; patterns.len()].join(" OR ");
    binds.extend(patterns);
    format!(" AND {}({any})", if negate { "NOT " } else { "" })
}

struct IndexRow {
    id: i64,
    path: String,
    created: bool,
    at: DateTime<Utc>,
    run_id: RunId,
    employee_id: EmployeeId,
    employee_name: Option<String>,
    task_id: Option<TaskId>,
    task_title: Option<String>,
}

fn id_of<T: std::str::FromStr>(what: &str, v: &str) -> Result<T, StorageError> {
    v.parse()
        .map_err(|_| StorageError::Corrupt(format!("{what}: {v:?}")))
}

fn index_row(r: &SqliteRow) -> Result<IndexRow, StorageError> {
    let task: Option<String> = r.try_get("task_id")?;
    Ok(IndexRow {
        id: r.try_get("id")?,
        path: r.try_get("path")?,
        created: r.try_get("created")?,
        at: parse_ts(r.try_get("at")?)?,
        run_id: id_of("run id", r.try_get("run_id")?)?,
        employee_id: id_of("employee id", r.try_get("employee_id")?)?,
        employee_name: r.try_get("employee_name")?,
        task_id: task.map(|t| id_of("task id", &t)).transpose()?,
        task_title: r.try_get("task_title")?,
    })
}

/// A path of the index, resolved again inside the company's folder.
enum Located {
    File(std::fs::Metadata, PathBuf),
    Missing,
    Sensitive,
    Unreadable(String),
}

fn locate(workspace: &Workspace, path: &str, checked: bool) -> Located {
    let resolved = if checked {
        workspace.resolve_checked(path, Access::Read, &PermissionSet::default())
    } else {
        workspace.resolve(path)
    };
    let resolved = match resolved {
        Ok(r) => r,
        Err(ToolError::SensitivePath { .. }) => return Located::Sensitive,
        Err(e) => return Located::Unreadable(e.to_string()),
    };
    match std::fs::metadata(resolved.abs()) {
        Ok(m) if m.is_file() => Located::File(m, resolved.abs().to_path_buf()),
        Ok(_) => Located::Missing,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Located::Missing,
        Err(e) => Located::Unreadable(e.to_string()),
    }
}

/// The company's folder. `Ok(None)`: it does not exist, so no file does.
fn open_folder(root: &Path) -> Result<Option<Workspace>, String> {
    match std::fs::metadata(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Workspace::new(root).map(Some).map_err(|e| e.to_string()),
    }
}

fn on_disk(workspace: &Result<Option<Workspace>, String>, path: &str) -> OnDisk {
    let ws = match workspace {
        Ok(Some(ws)) => ws,
        Ok(None) => return OnDisk::Missing,
        Err(reason) => {
            return OnDisk::Unreadable {
                reason: reason.clone(),
            };
        }
    };
    match locate(ws, path, false) {
        Located::File(meta, abs) => OnDisk::Present {
            size: meta.len(),
            modified_at: meta.modified().ok().map(DateTime::<Utc>::from),
            full_path: abs.display().to_string(),
        },
        Located::Missing => OnDisk::Missing,
        // Only a checked lookup (the preview) answers this.
        Located::Sensitive => OnDisk::Unreadable {
            reason: "the file is protected".into(),
        },
        Located::Unreadable(reason) => OnDisk::Unreadable { reason },
    }
}

/// The text of `bytes`, or `None` when it is not UTF-8 text. A character cut
/// in half by the size limit is dropped.
fn as_text(mut bytes: Vec<u8>, truncated: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    if truncated
        && let Err(e) = std::str::from_utf8(&bytes)
        && e.error_len().is_none()
    {
        bytes.truncate(e.valid_up_to());
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    })
}

pub(crate) fn read_preview(root: &Path, path: &str) -> FilePreview {
    let unreadable = |reason: String| FilePreview::Unreadable { reason };
    let workspace = match open_folder(root) {
        Ok(Some(ws)) => ws,
        Ok(None) => return FilePreview::Missing,
        Err(e) => return unreadable(e),
    };
    let abs = match locate(&workspace, path, true) {
        Located::File(_, abs) => abs,
        Located::Missing => return FilePreview::Missing,
        Located::Sensitive => return FilePreview::Sensitive,
        Located::Unreadable(e) => return unreadable(e),
    };
    let read = || -> std::io::Result<(Vec<u8>, u64)> {
        let file = std::fs::File::open(&abs)?;
        let size = file.metadata()?.len();
        let mut bytes = Vec::new();
        file.take(PREVIEW_MAX_BYTES).read_to_end(&mut bytes)?;
        Ok((bytes, size))
    };
    match read() {
        Ok((bytes, size)) => {
            let truncated = size > bytes.len() as u64;
            match as_text(bytes, truncated) {
                Some(text) => FilePreview::Text {
                    text,
                    truncated,
                    size,
                },
                None => FilePreview::NotText { size },
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => FilePreview::Missing,
        Err(e) => unreadable(e.to_string()),
    }
}

/// File system work off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> CoreResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| CoreError::Internal(format!("file library: {e}")))
}

impl AppCore {
    pub(crate) async fn may_see_files(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<PathBuf> {
        self.security
            .require(actor, Action::RunView, &Resource::Company(company))
            .await?;
        self.org.get_company(company).await?;
        Ok(aai_workforce::company_workspace(
            self.workspaces_dir(),
            Some(company),
        ))
    }

    /// One page of the files the company's employees made or changed.
    pub async fn file_library(
        &self,
        actor: &Actor,
        q: FileLibraryQuery,
    ) -> CoreResult<FileLibraryPage> {
        let root = self.may_see_files(actor, q.company).await?;
        let limit = q.limit.unwrap_or(PAGE_FILES).clamp(1, MAX_PAGE_FILES);

        // `n` is a later entry for the same path. It replaces `p` when the
        // filters allow it too, or when it says that the file is gone.
        let mut newer = String::new();
        let mut sql = String::new();
        let mut binds = Vec::new();
        if let Some(e) = q.employee {
            newer.push_str(" AND n.employee_id = ?");
            sql.push_str(" AND p.employee_id = ?");
            binds.push(e.to_string());
        }
        if let Some(t) = q.task {
            newer.push_str(" AND n.task_id = ?");
            sql.push_str(" AND p.task_id = ?");
            binds.push(t.to_string());
        }
        // The same values once more, for `newer`.
        binds.extend(binds.clone());
        let mut sql = format!(
            "SELECT p.id, p.path, p.created, p.at, p.run_id, p.employee_id, p.task_id,
                    e.name AS employee_name, t.title AS task_title
             FROM produced_files p
             LEFT JOIN employees e ON e.id = p.employee_id AND e.company_id = p.company_id
             LEFT JOIN tasks t ON t.id = p.task_id AND t.company_id = p.company_id
             WHERE p.company_id = ? AND p.state = 'present'{sql}
               AND NOT EXISTS (
                   SELECT 1 FROM produced_files n
                   WHERE n.company_id = p.company_id AND n.path = p.path AND n.id > p.id
                     AND (n.state = 'gone' OR (n.state = 'present'{newer})))"
        );
        let search: String = q.search.chars().take(MAX_SEARCH_CHARS).collect();
        for word in search.split_whitespace() {
            sql.push_str(" AND p.path LIKE ? ESCAPE '\\'");
            binds.push(like(word));
        }
        if let Some(t) = q.file_type {
            sql.push_str(&type_clause(t, &mut binds));
        }
        if q.before.is_some() {
            sql.push_str(" AND p.id < ?");
        }
        sql.push_str(" ORDER BY p.id DESC LIMIT ?");

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(q.company.to_string());
        for b in binds {
            query = query.bind(b);
        }
        if let Some(before) = q.before {
            query = query.bind(before);
        }
        let rows = query
            .bind(i64::from(limit) + 1)
            .fetch_all(self.db.pool())
            .await
            .map_err(StorageError::from)?;
        let mut rows = rows
            .iter()
            .map(index_row)
            .collect::<Result<Vec<_>, StorageError>>()?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows.last().filter(|_| more).map(|r| r.id);

        let files = blocking(move || {
            let workspace = open_folder(&root);
            rows.into_iter()
                .map(|r| LibraryFile {
                    on_disk: on_disk(&workspace, &r.path),
                    name: file_name(&r.path).to_string(),
                    file_type: FileType::of(&r.path),
                    id: r.id,
                    path: r.path,
                    created: r.created,
                    at: r.at,
                    run_id: r.run_id,
                    employee_id: r.employee_id,
                    employee_name: r.employee_name,
                    task_id: r.task_id,
                    task_title: r.task_title,
                })
                .collect()
        })
        .await?;
        Ok(FileLibraryPage { files, next })
    }

    /// The start of one listed file, read-only, as it is on disk now. `file`
    /// is an entry of this company's list; another company's entry is not
    /// found.
    pub async fn file_library_preview(
        &self,
        actor: &Actor,
        company: CompanyId,
        file: i64,
    ) -> CoreResult<FilePreview> {
        let root = self.may_see_files(actor, company).await?;
        let path: Option<String> = sqlx::query_scalar(
            "SELECT path FROM produced_files WHERE id = ? AND company_id = ? AND state = 'present'",
        )
        .bind(file)
        .bind(company.to_string())
        .fetch_optional(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        let path = path.ok_or_else(|| CoreError::not_found("library file", file))?;
        blocking(move || read_preview(&root, &path)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_comes_from_the_extension() {
        for (path, t) in [
            ("report.MD", FileType::Document),
            ("out/q3.csv", FileType::Data),
            ("a/b/logo.png", FileType::Image),
            ("src/main.rs", FileType::Code),
            ("Makefile", FileType::Other),
            ("v1.2/notes", FileType::Other),
            (".env", FileType::Other),
        ] {
            assert_eq!(FileType::of(path), t, "{path}");
        }
    }

    #[test]
    fn an_extension_has_one_type() {
        let mut all: Vec<&str> = [DOCUMENTS, DATA, IMAGES, CODE].concat();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }

    #[test]
    fn like_takes_wildcards_literally() {
        assert_eq!(like("50%_a\\b"), "%50\\%\\_a\\\\b%");
    }

    #[test]
    fn text_is_utf8_without_nul_and_a_cut_character_is_dropped() {
        assert_eq!(as_text(b"abc".to_vec(), false).as_deref(), Some("abc"));
        assert_eq!(as_text(vec![b'a', 0, b'b'], false), None);
        let cut = "zażółć".as_bytes()[..3].to_vec();
        assert_eq!(as_text(cut.clone(), true).as_deref(), Some("za"));
        assert_eq!(as_text(cut, false), None, "a whole file must be valid");
        assert_eq!(as_text(vec![0xff, 0xfe, 0x41], true), None);
        assert_eq!(
            as_text("\u{feff}a".as_bytes().to_vec(), false).as_deref(),
            Some("a")
        );
    }
}
