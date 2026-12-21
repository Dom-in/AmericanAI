//! Looking at a watched thing: with the employee's own tools and permissions
//! (web pages, files and folders), or through the connected GitHub account
//! (repositories). No model is asked and nothing is changed.

use super::feed::{self, cut};
use super::look::{Commit, Look};
use super::source::{CheckProblem, CheckSource};
use crate::AppCore;
use aai_ciwatch::CiError;
use aai_ciwatch::api::{Fetched, repo_path};
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_git::RepositoryId;
use aai_tools::ToolResult;
use aai_workforce::RegistryTools;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Text files up to this size are compared line by line (`fs.read`'s own limit).
const MAX_TEXT_BYTES: u64 = 256 * 1024;
const WEB_CHARS: u32 = 60_000;
/// `fs.list`'s own limit.
const MAX_FILES: u32 = 5000;
const COMMITS: usize = 30;

/// Who looks, for which company, and the id the look is audited under.
#[derive(Clone, Copy)]
pub(super) struct Looker {
    pub id: RunId,
    pub employee: EmployeeId,
    pub company: CompanyId,
}

fn problem(result: &ToolResult) -> (CheckProblem, String) {
    let Some(error) = &result.error else {
        return (CheckProblem::Other, String::new());
    };
    let kind = match error.code.as_str() {
        "permission_denied" | "sensitive_path" => CheckProblem::NotAllowed,
        "needs_approval" => CheckProblem::AskFirst,
        "policy_denied" | "blocked_address" | "path_rejected" | "network_not_declared" => {
            CheckProblem::Refused
        }
        "network" | "timeout" => CheckProblem::Unreachable,
        "not_found" => CheckProblem::Missing,
        _ => CheckProblem::Other,
    };
    (kind, error.message.clone())
}

impl AppCore {
    pub(super) async fn look_at(&self, who: Looker, source: &CheckSource) -> Result<Look, String> {
        if self.is_stopped() {
            return Err(CheckProblem::Stopped.because(""));
        }
        match source {
            CheckSource::Web { url } => self.look_at_web(who, url).await,
            CheckSource::Path { path } => self.look_at_path(who, path).await,
            CheckSource::Repository { repository_id } => {
                self.look_at_repository(who, *repository_id).await
            }
        }
    }

    /// One read-only tool call as the employee, through the gatekeeper.
    async fn check_tool(&self, who: Looker, tool: &str, args: Value) -> Result<ToolResult, String> {
        let tools = RegistryTools::new(
            self.tools.clone(),
            self.org.clone(),
            self.workspaces.clone(),
            self.emergency_stop.clone(),
        )
        .with_grant_check(self.grant_check.clone());
        let result = tools
            .check_call(who.id, who.employee, who.company, tool, args)
            .await
            .map_err(|e| CheckProblem::Other.because(&e.to_string()))?;
        if result.is_success() {
            Ok(result)
        } else {
            let (kind, detail) = problem(&result);
            Err(kind.because(&detail))
        }
    }

    async fn look_at_web(&self, who: Looker, url: &str) -> Result<Look, String> {
        let args = json!({ "url": url, "format": "text", "max_chars": WEB_CHARS, "fresh": true });
        let result = self.check_tool(who, "web.fetch", args).await?;
        let content = aai_browser::untrusted_block_content(&result.content).ok_or_else(|| {
            CheckProblem::Other.because("the page came back in a form that cannot be compared")
        })?;
        // Before anything is kept: a page can show a key.
        let content = aai_security::redact(content);
        Ok(match feed::entries(&content) {
            Some(entries) => Look::Feed(entries),
            None => Look::Text {
                text: content,
                cut: result.truncated || result.data["download_cut"] == json!(true),
            },
        })
    }

    async fn list(&self, who: Looker, path: &str, recursive: bool) -> Result<Vec<Value>, String> {
        let args = json!({ "path": path, "recursive": recursive, "max_entries": MAX_FILES });
        let result = self.check_tool(who, "fs.list", args).await?;
        let unreadable = result.data["unreadable"].as_array().map_or(0, Vec::len);
        // A partial listing would show files as gone.
        if result.truncated || result.data["truncated"] == json!(true) {
            return Err(CheckProblem::TooLarge.because(""));
        }
        if unreadable > 0 {
            return Err(CheckProblem::Other
                .because(&format!("{unreadable} folder(s) inside could not be read")));
        }
        result.data["entries"]
            .as_array()
            .cloned()
            .ok_or_else(|| CheckProblem::Other.because("the folder could not be listed"))
    }

    async fn look_at_path(&self, who: Looker, path: &str) -> Result<Look, String> {
        if path == "." {
            return self.look_at_folder(who, path).await;
        }
        // Whether it is a file or a folder is in the folder above it.
        let (parent, name) = path.rsplit_once('/').unwrap_or((".", path));
        let same = |entry: &&Value| {
            let found = entry["path"].as_str().unwrap_or_default();
            let found = found.rsplit('/').next().unwrap_or(found);
            if cfg!(windows) {
                found.to_lowercase() == name.to_lowercase()
            } else {
                found == name
            }
        };
        let entries = match self.list(who, parent, false).await {
            Ok(e) => e,
            // The folder above it is gone too; the tool says it in its own words.
            Err(e)
                if CheckProblem::of(&e) == CheckProblem::Other && !self.is_folder(who, parent) =>
            {
                return Err(CheckProblem::Missing.because(path));
            }
            Err(e) => return Err(e),
        };
        let Some(entry) = entries.iter().find(same) else {
            return Err(CheckProblem::Missing.because(path));
        };
        match entry["type"].as_str() {
            Some("dir") => self.look_at_folder(who, path).await,
            Some("file") => self.look_at_file(who, path, entry).await,
            _ => Err(CheckProblem::Refused.because("links are not followed")),
        }
    }

    /// Only asked after the gatekeeper let the employee look there.
    fn is_folder(&self, who: Looker, path: &str) -> bool {
        aai_workforce::company_workspace(&self.workspaces, Some(who.company))
            .join(path)
            .is_dir()
    }

    async fn look_at_folder(&self, who: Looker, path: &str) -> Result<Look, String> {
        let mut files = BTreeMap::new();
        for e in self.list(who, path, true).await? {
            let Some(name) = e["path"].as_str() else {
                continue;
            };
            let state = match e["type"].as_str() {
                Some("file") => format!(
                    "{} {}",
                    e["size"],
                    e["modified"].as_str().unwrap_or("unknown")
                ),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            files.insert(name.to_string(), state);
        }
        Ok(Look::Folder(files))
    }

    async fn look_at_file(&self, who: Looker, path: &str, entry: &Value) -> Result<Look, String> {
        let size = entry["size"].as_u64().unwrap_or(0);
        let whole = Look::File {
            size,
            modified: entry["modified"].as_str().unwrap_or("unknown").to_string(),
        };
        let args = json!({ "path": path, "max_bytes": MAX_TEXT_BYTES });
        if size > MAX_TEXT_BYTES {
            // Still through the gatekeeper: whether they may read it at all.
            let args = json!({ "path": path, "max_bytes": 1 });
            return match self.check_tool(who, "fs.read", args).await {
                Err(e) if CheckProblem::of(&e) != CheckProblem::Other => Err(e),
                _ => Ok(whole),
            };
        }
        match self.check_tool(who, "fs.read", args).await {
            Ok(read) if !read.truncated => Ok(Look::Text {
                text: aai_security::redact(&read.content),
                cut: false,
            }),
            Ok(_) => Ok(whole),
            // Not text (or unreadable as text): its size and time still tell.
            Err(e) if CheckProblem::of(&e) == CheckProblem::Other && e.contains("binary file") => {
                Ok(whole)
            }
            Err(e) => Err(e),
        }
    }

    async fn look_at_repository(&self, who: Looker, id: RepositoryId) -> Result<Look, String> {
        let other = |e: aai_core::CoreError| CheckProblem::Other.because(&e.to_string());
        let gone = || CheckProblem::RepositoryGone.because("");
        let granted = self
            .org
            .effective_tools(who.employee)
            .await
            .map_err(|e| other(e.into()))?;
        let may = aai_workforce::permissions_for(&granted);
        if !may.has(aai_toolkit::perm::GIT_READ) {
            return Err(CheckProblem::NotAllowed.because("they have no access to repositories"));
        }
        let repo = self
            .git
            .list_company_repositories(who.company)
            .await
            .map_err(|e| other(e.into()))?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(gone)?;
        let failed = |e: CiError| match e {
            CiError::Network(m) => CheckProblem::Unreachable.because(&m),
            e => CheckProblem::RepositoryFailed.because(&e.to_string()),
        };
        let (reference, api) = self
            .repos
            .github
            .clients
            .client_for(id)
            .await
            .map_err(failed)?;
        let path = format!(
            "{}/commits?sha={}&per_page={COMMITS}",
            repo_path(&reference),
            aai_ciwatch::api::enc(&repo.default_branch)
        );
        let page = match api.get_json(&path, None).await {
            Ok(Fetched::Fresh { json, .. }) => json,
            Ok(Fetched::NotModified) => {
                return Err(CheckProblem::RepositoryFailed.because("GitHub sent nothing"));
            }
            // An empty repository has no commits yet; GitHub answers 409.
            Err(CiError::Http { status: 409, .. }) => json!([]),
            Err(e) => return Err(failed(e)),
        };
        commits(&page).map(Look::Commits)
    }
}

fn commits(page: &Value) -> Result<Vec<Commit>, String> {
    let bad = || CheckProblem::RepositoryFailed.because("the answer was not a list of commits");
    page.as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|c| {
            let title = c["commit"]["message"].as_str().unwrap_or_default();
            let title = title.lines().next().unwrap_or_default().trim();
            let author = c["author"]["login"]
                .as_str()
                .or_else(|| c["commit"]["author"]["name"].as_str())
                .unwrap_or("unknown");
            Ok(Commit {
                sha: c["sha"].as_str().ok_or_else(bad)?.to_string(),
                title: cut(&aai_security::redact(title), 200),
                author: cut(author, 60),
            })
        })
        .collect()
}
