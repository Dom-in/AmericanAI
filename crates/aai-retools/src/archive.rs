//! `re.archive_list`: list a ZIP archive's entries from its central
//! directory. Nothing is decompressed, extracted or written; the `zip` crate
//! is built without any compression feature.

use crate::common::{
    Lines, OUTPUT_BUDGET, assessment, blocking, describe, output, path_schema, str_arg,
};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::io::Cursor;

/// Most entries listed.
const MAX_ENTRIES: usize = 1000;
/// Uncompressed/compressed ratio above which an entry looks like a bomb.
const BOMB_RATIO: u64 = 100;

pub(crate) struct Entry {
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    pub method: String,
    pub encrypted: bool,
    pub is_dir: bool,
    pub modified: Option<String>,
    pub warnings: Vec<&'static str>,
}

/// Entries of a ZIP archive held in memory, at most [`MAX_ENTRIES`], plus
/// the total entry count.
pub(crate) fn list(data: &[u8]) -> Result<(Vec<Entry>, usize), ToolError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data))
        .map_err(|e| ToolError::Execution(format!("not a readable ZIP archive: {e}")))?;
    let total = zip.len();
    let mut out = Vec::with_capacity(total.min(MAX_ENTRIES));
    for i in 0..total.min(MAX_ENTRIES) {
        let f = zip
            .by_index_raw(i)
            .map_err(|e| ToolError::Execution(format!("ZIP entry {i} is damaged: {e}")))?;
        let name = match f.name() {
            Ok(n) => n.chars().filter(|c| !c.is_control()).take(300).collect(),
            Err(e) => format!("<undecodable name: {e}>"),
        };
        let mut warnings = Vec::new();
        if f.enclosed_name().is_none() {
            warnings.push("path traversal or absolute path (would escape an extraction folder)");
        }
        if f.is_symlink() {
            warnings.push("symbolic link");
        }
        if f.compressed_size() > 0 && f.size() / f.compressed_size() > BOMB_RATIO {
            warnings.push("very high compression ratio (possible zip bomb)");
        }
        out.push(Entry {
            name,
            size: f.size(),
            compressed: f.compressed_size(),
            method: f.compression().to_string(),
            encrypted: f.encrypted(),
            is_dir: f.is_dir(),
            modified: f.last_modified().map(|d| d.to_string()),
            warnings,
        });
    }
    Ok((out, total))
}

pub(crate) struct ReArchiveList {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReArchiveList {
    pub fn new(guard: Guard) -> Self {
        Self {
            d: describe(
                "re.archive_list",
                "List ZIP contents",
                "List the entries of a ZIP-based archive (ZIP, JAR, APK, NuGet, VSIX, DOCX...) without extracting or \
                 decompressing anything: names, sizes, compression, encryption and warnings such as path traversal \
                 or zip-bomb ratios.",
                path_schema(json!({})),
                "one line per entry; entry names come from the archive and are untrusted",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReArchiveList {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let target = self.guard.target(ctx, str_arg(&args, "path")?).await?;
        let guard = self.guard.clone();
        blocking(move || {
            let data = guard.read_all(&target)?;
            let (entries, total) = list(&data)?;
            let unpacked: u64 = entries.iter().map(|e| e.size).fold(0, u64::saturating_add);
            let mut lines = Lines::new(OUTPUT_BUDGET);
            lines.push(&format!(
                "{}: {total} entries, {unpacked} bytes uncompressed (listed entries)",
                target.display
            ));
            let mut rows = Vec::new();
            for e in &entries {
                let flags = format!(
                    "{}{}",
                    if e.is_dir { "dir " } else { "" },
                    if e.encrypted { "encrypted " } else { "" }
                );
                let warn = if e.warnings.is_empty() {
                    String::new()
                } else {
                    format!("  WARNING: {}", e.warnings.join("; "))
                };
                let line = format!(
                    "{:>12} {:>12} {:<9} {} {flags}{}{warn}",
                    e.size,
                    e.compressed,
                    e.method,
                    e.modified.as_deref().unwrap_or("-"),
                    e.name
                );
                if !lines.push(&line) {
                    break;
                }
                rows.push(json!({
                    "name": e.name, "size": e.size, "compressed": e.compressed, "method": e.method,
                    "encrypted": e.encrypted, "dir": e.is_dir, "warnings": e.warnings,
                }));
            }
            let listed = rows.len();
            let (mut text, cut) =
                lines.finish(&format!("[... listing cut at {listed} entries ...]"));
            if total > entries.len() && !cut {
                text.push_str(&format!(
                    "[... {} more entries not listed ...]\n",
                    total - entries.len()
                ));
            }
            let data = json!({"path": target.display, "total_entries": total, "entries": rows});
            Ok(output(text, data, cut || total > listed))
        })
        .await
    }
}
