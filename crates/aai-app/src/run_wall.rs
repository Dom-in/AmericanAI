//! The live run wall: one tile per unfinished run, built only from recorded
//! rows (the run, its tool execution records and its own notes). No progress
//! percentage or ETA is derived: a run's step count and last action are
//! what is known.

use crate::AppCore;
use crate::views::RunSummary;
use aai_core::CoreResult;
use aai_runtime::{ExecutionStatus, ToolExecution};
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// Longest target text kept on a tile.
const TARGET_MAX: usize = 160;
/// Most files listed on a tile; the rest are counted.
const FILES_MAX: usize = 12;

/// The last tool call a run made, as recorded.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WallCall {
    pub tool: String,
    /// The path, URL or command the call named, when its arguments name one.
    pub target: Option<String>,
    pub status: ExecutionStatus,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WallTile {
    pub run: RunSummary,
    /// `None` when the run has no company or the company no longer exists.
    pub company_name: Option<String>,
    pub last_call: Option<WallCall>,
    /// Files the run's tool calls and notes say it created or changed, newest
    /// first, at most [`FILES_MAX`].
    pub files_touched: Vec<String>,
    /// All such files, when more than are listed.
    pub files_total: usize,
    /// The approval the run's held call waits for, when it holds one.
    pub approval_id: Option<String>,
}

/// The path, URL or command named in a tool call's arguments.
pub fn call_target(args: &serde_json::Value) -> Option<String> {
    const KEYS: &[&str] = &["path", "file_path", "file", "url", "command", "query"];
    let obj = args.as_object()?;
    let s = KEYS
        .iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))?;
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    Some(match s.char_indices().nth(TARGET_MAX) {
        Some((cut, _)) => format!("{}…", &s[..cut]),
        None => s.to_string(),
    })
}

/// Files touched, newest first and without repeats: tool results first (the
/// newest call last in `executions`), then the run's own notes.
pub fn files_touched(executions: &[ToolExecution], notes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let from_calls = executions
        .iter()
        .rev()
        .filter_map(|e| e.result.as_ref())
        .flat_map(|r| r.files_modified.iter());
    for f in from_calls.chain(notes.iter().rev()) {
        if !out.iter().any(|x| x == f) {
            out.push(f.clone());
        }
    }
    out
}

impl AppCore {
    /// A tile for every unfinished run `actor` may view, in the order of the
    /// Runs page.
    pub async fn run_wall(&self, actor: &Actor) -> CoreResult<Vec<WallTile>> {
        let store = self.engine.store();
        let companies: HashMap<_, _> = self
            .org
            .list_companies()
            .await?
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let mut tiles = Vec::new();
        for summary in self.agent_runs_for(actor, None, 0).await? {
            let run = store.get(summary.id).await?;
            let executions = store.executions(run.id).await?;
            let last_call = executions.last().map(|e| WallCall {
                tool: e.tool.clone(),
                target: call_target(&e.arguments),
                status: e.status,
                at: e.finished_at.unwrap_or(e.started_at),
            });
            let mut files = files_touched(&executions, &run.state.notes.files_modified);
            let files_total = files.len();
            files.truncate(FILES_MAX);
            tiles.push(WallTile {
                approval_id: run
                    .state
                    .awaiting_approval
                    .as_ref()
                    .filter(|a| !a.approval_id.starts_with(aai_workforce::QUESTION_PREFIX))
                    .map(|a| a.approval_id.clone()),
                company_name: summary
                    .company_id
                    .and_then(|id| companies.get(&id).cloned()),
                run: summary,
                last_call,
                files_touched: files,
                files_total,
            });
        }
        Ok(tiles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_core::id::RunId;
    use aai_runtime::{ToolEffect, ToolOutput};
    use serde_json::json;

    #[test]
    fn target_is_the_named_path_url_or_command() {
        assert_eq!(
            call_target(&json!({"path": "src/a.rs", "content": "x"})).as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            call_target(&json!({"command": "cargo test"})).as_deref(),
            Some("cargo test")
        );
        assert_eq!(call_target(&json!({"content": "x"})), None);
        assert_eq!(call_target(&json!({"path": "  "})), None);
        assert_eq!(call_target(&json!("not an object")), None);
        let long = "a".repeat(400);
        let cut = call_target(&json!({ "path": long })).unwrap();
        assert_eq!(cut.chars().count(), TARGET_MAX + 1);
    }

    fn exec(files: &[&str]) -> ToolExecution {
        ToolExecution {
            run_id: RunId::new(),
            call_id: "c".into(),
            tool: "write_file".into(),
            arguments: json!({}),
            effect: ToolEffect::Write,
            status: ExecutionStatus::Succeeded,
            result: Some(ToolOutput {
                files_modified: files.iter().map(|f| f.to_string()).collect(),
                ..ToolOutput::ok("done")
            }),
            started_at: Utc::now(),
            finished_at: None,
        }
    }

    #[test]
    fn files_are_newest_first_without_repeats() {
        let execs = [exec(&["a.rs"]), exec(&["b.rs", "a.rs"])];
        let notes = vec!["c.md".to_string(), "b.rs".to_string()];
        assert_eq!(files_touched(&execs, &notes), ["b.rs", "a.rs", "c.md"]);
        assert!(files_touched(&[], &[]).is_empty());
    }
}
