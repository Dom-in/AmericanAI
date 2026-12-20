//! Describing listed packages and reading package indexes.

use super::*;
use crate::manifest::Permissions;
use crate::market::{ListingDetails, category_of, clean_key, clean_list, clean_text};

impl SkillService {
    pub(super) async fn describe_all(
        &self,
        source_id: SourceId,
        work: Vec<(Fetched, Locator, String)>,
        scratch: &Path,
    ) -> SkillResult<(Vec<AvailablePackage>, Vec<String>)> {
        let limits: Arc<Limits> = self.limits.clone();
        let verifier = self.verifier.clone();
        let scratch = scratch.to_path_buf();
        blocking(move || {
            let mut listings: Vec<AvailablePackage> = Vec::new();
            let mut problems = Vec::new();
            for (fetched, locator, label) in work {
                match describe(&fetched, &scratch, &limits, verifier.as_ref()) {
                    Ok((manifest, inferred, details)) => {
                        if listings
                            .iter()
                            .any(|l| l.package_id == manifest.id && l.version == manifest.version)
                        {
                            problems.push(format!(
                                "{label}: {} {} is offered more than once; kept the first",
                                manifest.id, manifest.version
                            ));
                            continue;
                        }
                        listings.push(AvailablePackage {
                            source_id,
                            package_id: manifest.id,
                            name: manifest.name,
                            version: manifest.version,
                            publisher: manifest.publisher,
                            description: manifest.description,
                            locator,
                            inferred,
                            details,
                        });
                    }
                    Err(e) => problems.push(format!("{label}: {e}")),
                }
            }
            Ok((listings, problems))
        })
        .await
    }

    pub(super) async fn refresh_index(
        &self,
        source: &Source,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<(Vec<AvailablePackage>, Vec<String>)> {
        let max = self.limits.max_index_bytes;
        let bytes = fetcher.fetch_document(&source.location, max).await?;
        if bytes.len() as u64 > max {
            return Err(SkillError::LimitExceeded(format!(
                "the package index is larger than {max} bytes"
            )));
        }
        let index: PackageIndex = serde_json::from_slice(&bytes)
            .map_err(|e| SkillError::Fetch(format!("the package index is not valid: {e}")))?;
        if index.format != INDEX_FORMAT {
            return Err(SkillError::Fetch(format!(
                "package index format {} is not supported; this build understands format {INDEX_FORMAT}",
                index.format
            )));
        }
        let mut listings: Vec<AvailablePackage> = Vec::new();
        let mut problems = Vec::new();
        for (i, entry) in index.packages.into_iter().enumerate() {
            if listings.len() >= MAX_LISTINGS {
                problems.push(format!(
                    "the index lists more than {MAX_LISTINGS} packages; the rest were ignored"
                ));
                break;
            }
            let label = format!("entry {} ({})", i + 1, clip(&entry.id, 60));
            if let Err(problem) = validate_package_id(&entry.id) {
                problems.push(format!("{label}: id {problem}"));
                continue;
            }
            if Version::parse(&entry.version).is_err() {
                problems.push(format!(
                    "{label}: version {:?} is not a semantic version",
                    clip(&entry.version, 40)
                ));
                continue;
            }
            if entry.sha256.len() != 64 || !entry.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                problems.push(format!("{label}: sha256 must be 64 hex characters"));
                continue;
            }
            let url = match resolve_index_url(&source.location, &entry.url) {
                Ok(url) => url,
                Err(problem) => {
                    problems.push(format!("{label}: {problem}"));
                    continue;
                }
            };
            if listings
                .iter()
                .any(|l| l.package_id == entry.id && l.version == entry.version)
            {
                problems.push(format!("{label}: listed more than once; kept the first"));
                continue;
            }
            let permissions = match entry
                .permissions
                .clone()
                .map(serde_json::from_value::<Permissions>)
            {
                None => None,
                Some(Ok(p)) => Some(p),
                Some(Err(e)) => {
                    problems.push(format!(
                        "{label}: permissions are not valid ({e}); shown as unknown"
                    ));
                    None
                }
            };
            let details = ListingDetails {
                category: category_of(entry.category.as_deref()).to_string(),
                never: clean_text(entry.never.as_deref(), 300),
                requires_apps: clean_list(&entry.requires_apps),
                network_hosts: clean_list(&entry.network_hosts),
                permissions,
                skills: Vec::new(),
                agents: entry
                    .agents
                    .iter()
                    .take(50)
                    .filter_map(|a| clean_text(Some(a), 100))
                    .collect(),
                updated: clean_text(entry.updated.as_deref(), 40),
                signature: None,
                publisher_key: clean_key(entry.publisher_key.as_deref()),
            };
            listings.push(AvailablePackage {
                source_id: source.id,
                package_id: entry.id,
                name: clip(&entry.name, 100),
                version: entry.version,
                publisher: clip(&entry.publisher, 100),
                description: clip(&entry.description, 2000),
                locator: Locator::Http {
                    url,
                    sha256: Some(entry.sha256.to_lowercase()),
                },
                inferred: false,
                details,
            });
        }
        Ok((listings, problems))
    }
}
