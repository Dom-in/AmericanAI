//! Sources of packages and the boundary to the network.
//!
//! This crate never opens a socket. Anything that needs git or HTTP goes
//! through [`Fetcher`], which the application implements (with its own proxy,
//! timeout, credential and allow-list policy). [`LocalFetcher`] covers folders
//! and archive files on the local disk and refuses everything else.
//!
//! Whatever a fetcher returns is untrusted: it is copied or extracted under
//! the usual limits, scanned, and held for review like any other package.

use crate::error::{SkillError, SkillResult};
use crate::model::SourceId;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Kind of a configured source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A directory holding one package/skill, or several as subdirectories or `.zip` files.
    LocalFolder,
    /// One `.zip` package file.
    Archive,
    /// A git repository URL. Needs a network-capable [`Fetcher`].
    Git,
    /// A URL serving a [`PackageIndex`] JSON document. Needs a network-capable [`Fetcher`].
    HttpIndex,
}

impl SourceKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::LocalFolder => "local_folder",
            Self::Archive => "archive",
            Self::Git => "git",
            Self::HttpIndex => "http_index",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "local_folder" => Self::LocalFolder,
            "archive" => Self::Archive,
            "git" => Self::Git,
            "http_index" => Self::HttpIndex,
            _ => return None,
        })
    }
}

/// A persisted place to look for packages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub name: String,
    pub kind: SourceKind,
    /// Path or URL, depending on `kind`.
    pub location: String,
    pub enabled: bool,
    pub last_refreshed_at: Option<DateTime<Utc>>,
    /// Why the last refresh failed, if it did.
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Where exactly one package can be fetched from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Locator {
    Folder {
        path: PathBuf,
    },
    Archive {
        path: PathBuf,
    },
    /// A git repository, optionally pinned to a reference and narrowed to a subdirectory.
    Git {
        url: String,
        reference: Option<String>,
        subdir: Option<String>,
    },
    /// A `.zip` served over HTTPS, optionally with the SHA-256 the index promised.
    Http {
        url: String,
        sha256: Option<String>,
    },
}

impl Locator {
    /// Short description for audit entries and the review screen.
    pub fn describe(&self) -> String {
        match self {
            Self::Folder { path } => format!("folder {}", path.display()),
            Self::Archive { path } => format!("archive {}", path.display()),
            Self::Git {
                url,
                reference,
                subdir,
            } => format!(
                "git {url}{}{}",
                reference
                    .as_ref()
                    .map(|r| format!(" @ {r}"))
                    .unwrap_or_default(),
                subdir
                    .as_ref()
                    .map(|s| format!(" / {s}"))
                    .unwrap_or_default()
            ),
            Self::Http { url, .. } => format!("download {url}"),
        }
    }
}

/// What a fetcher produced on local disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// A directory tree (for git: the checkout root).
    Folder(PathBuf),
    /// A `.zip` file.
    Archive(PathBuf),
}

/// The application's hook for getting bytes onto the local disk.
///
/// Implementations decide *whether* a location may be contacted at all; this
/// crate decides what happens to the result.
#[async_trait]
pub trait Fetcher: Send + Sync {
    /// Make the content at `locator` available locally. `scratch` is an empty
    /// directory owned by the caller and deleted afterwards; downloads and
    /// checkouts belong there. Local locators may be returned in place.
    async fn fetch(&self, locator: &Locator, scratch: &Path) -> SkillResult<Fetched>;

    /// Download one small document (a package index). Must not return more than `max_bytes`.
    async fn fetch_document(&self, url: &str, max_bytes: u64) -> SkillResult<Vec<u8>>;
}

/// Fetcher for local folders and archives. Performs no network access.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFetcher;

#[async_trait]
impl Fetcher for LocalFetcher {
    async fn fetch(&self, locator: &Locator, _scratch: &Path) -> SkillResult<Fetched> {
        match locator {
            Locator::Folder { path } => {
                if !path.is_dir() {
                    return Err(SkillError::Fetch(format!("{} is not a directory", path.display())));
                }
                Ok(Fetched::Folder(path.clone()))
            }
            Locator::Archive { path } => {
                if !path.is_file() {
                    return Err(SkillError::Fetch(format!("{} is not a file", path.display())));
                }
                Ok(Fetched::Archive(path.clone()))
            }
            Locator::Git { .. } | Locator::Http { .. } => Err(SkillError::Unsupported(
                "the local fetcher does not access the network; git and HTTP sources need the application's fetcher".into(),
            )),
        }
    }

    async fn fetch_document(&self, _url: &str, _max_bytes: u64) -> SkillResult<Vec<u8>> {
        Err(SkillError::Unsupported(
            "the local fetcher does not access the network; HTTP index sources need the application's fetcher".into(),
        ))
    }
}

/// Format version of [`PackageIndex`] this build understands.
pub const INDEX_FORMAT: u32 = 1;

/// The JSON document an HTTP index source serves.
///
/// ```json
/// {
///   "format": 1,
///   "packages": [
///     {
///       "id": "acme.code-tools",
///       "name": "Acme code tools",
///       "version": "1.2.0",
///       "publisher": "Acme Ltd",
///       "description": "Review helpers.",
///       "url": "packages/acme.code-tools-1.2.0.zip",
///       "sha256": "<64 hex characters: SHA-256 of the zip file>",
///       "category": "coding",
///       "publisher_key": "<64 hex characters: Ed25519 public key>",
///       "permissions": { "tools": ["fs.read"], "network_hosts": ["api.github.com"] },
///       "network_hosts": ["api.github.com"],
///       "requires_apps": ["github"],
///       "updated": "2026-12-01"
///     }
///   ]
/// }
/// ```
///
/// `url` is absolute (`https://…`) or relative to the index document. Plain
/// `http://` archive URLs are refused. `sha256` is required: it ties the
/// listing to one exact archive, and the download is rejected if it differs.
/// Everything in an index is a claim by whoever runs it; the downloaded
/// package's own manifest must repeat the same id and version, and the
/// review screen shows what the package itself requests, not what the index
/// declared. The optional marketplace fields (`category` onwards) are display
/// text for the skill card, cleaned and capped on refresh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageIndex {
    pub format: u32,
    #[serde(default)]
    pub packages: Vec<IndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub description: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub category: Option<String>,
    /// Hex public key the publisher signs with. Checked against the package's signature on download.
    #[serde(default)]
    pub publisher_key: Option<String>,
    /// Permissions the index says the package requests, in the manifest's
    /// `[permissions]` shape. Read per entry, so one malformed entry does not
    /// spoil the whole index.
    #[serde(default)]
    pub permissions: Option<serde_json::Value>,
    /// Hosts the index says the package's skills reach.
    #[serde(default)]
    pub network_hosts: Vec<String>,
    /// App ids the index says the package needs connected.
    #[serde(default)]
    pub requires_apps: Vec<String>,
    /// When the publisher last changed it, as the index says (free text, shown as is).
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub never: Option<String>,
    /// Names of the agent profiles the index says the package ships.
    #[serde(default)]
    pub agents: Vec<String>,
}

/// A package a source offers. Listing data is untrusted until the package
/// itself has been fetched, scanned and reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailablePackage {
    pub source_id: SourceId,
    pub package_id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub description: String,
    pub locator: Locator,
    /// True for a bare skill folder without a manifest.
    pub inferred: bool,
    /// What the skill card shows. Untrusted, like the rest of the listing.
    #[serde(default)]
    pub details: crate::market::ListingDetails,
}

/// A source offers a newer version of something installed. Informational:
/// installing it still goes through fetch, scan and review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateNotice {
    pub package_id: String,
    pub installed_version: String,
    pub available_version: String,
    pub source_id: SourceId,
}

/// Outcome of refreshing one source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshReport {
    pub source_id: SourceId,
    pub available: Vec<AvailablePackage>,
    pub updates: Vec<UpdateNotice>,
    /// Entries that were skipped, with the reason. A refresh with problems still succeeds.
    pub problems: Vec<String>,
}

/// Resolve an index entry's archive URL against the index URL. Only HTTPS results are accepted.
pub(crate) fn resolve_index_url(index_url: &str, entry_url: &str) -> Result<String, String> {
    let has_scheme = entry_url
        .split_once("://")
        .is_some_and(|(s, _)| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+'));
    let resolved = if has_scheme {
        entry_url.to_string()
    } else {
        if entry_url.is_empty()
            || entry_url.starts_with('/')
            || entry_url.split('/').any(|c| c == "..")
            || entry_url.contains('\\')
        {
            return Err(format!(
                "relative url {entry_url:?} must be a plain path below the index, without '..'"
            ));
        }
        let base = index_url.split(['?', '#']).next().unwrap_or(index_url);
        let Some((dir, _)) = base.rsplit_once('/') else {
            return Err(format!(
                "index url {index_url:?} has no path to resolve against"
            ));
        };
        format!("{dir}/{entry_url}")
    };
    if !resolved.starts_with("https://") {
        return Err(format!("archive url {resolved:?} is not https"));
    }
    if resolved
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("archive url contains whitespace or control characters".to_string());
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_urls_resolve_relative_to_the_index() {
        let index = "https://skills.example.com/catalogue/index.json?v=2";
        assert_eq!(
            resolve_index_url(index, "pkgs/a-1.0.0.zip").unwrap(),
            "https://skills.example.com/catalogue/pkgs/a-1.0.0.zip"
        );
        assert_eq!(
            resolve_index_url(index, "https://cdn.example.com/a.zip").unwrap(),
            "https://cdn.example.com/a.zip"
        );
        assert!(
            resolve_index_url(index, "http://cdn.example.com/a.zip")
                .unwrap_err()
                .contains("not https")
        );
        assert!(
            resolve_index_url(index, "file:///c:/a.zip")
                .unwrap_err()
                .contains("not https")
        );
        assert!(resolve_index_url(index, "../../a.zip").is_err());
        assert!(resolve_index_url(index, "/a.zip").is_err());
        assert!(
            resolve_index_url("http://insecure.example.com/index.json", "a.zip")
                .unwrap_err()
                .contains("not https")
        );
    }

    #[tokio::test]
    async fn local_fetcher_refuses_network_locators() {
        let tmp = tempfile::tempdir().unwrap();
        let f = LocalFetcher;
        let git = Locator::Git {
            url: "https://example.com/repo.git".into(),
            reference: None,
            subdir: None,
        };
        assert!(matches!(
            f.fetch(&git, tmp.path()).await,
            Err(SkillError::Unsupported(_))
        ));
        assert!(matches!(
            f.fetch_document("https://example.com/index.json", 10).await,
            Err(SkillError::Unsupported(_))
        ));
        let folder = Locator::Folder {
            path: tmp.path().to_path_buf(),
        };
        assert_eq!(
            f.fetch(&folder, tmp.path()).await.unwrap(),
            Fetched::Folder(tmp.path().to_path_buf())
        );
        let missing = Locator::Archive {
            path: tmp.path().join("nope.zip"),
        };
        assert!(matches!(
            f.fetch(&missing, tmp.path()).await,
            Err(SkillError::Fetch(_))
        ));
    }
}
