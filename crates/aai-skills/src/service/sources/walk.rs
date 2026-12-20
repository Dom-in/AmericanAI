//! Walking a source folder for packages and describing what it offers.

use super::*;
use crate::market::{ListingDetails, category_of, skill_never, skill_required_apps};

/// A candidate found while walking a folder: where it is and how to fetch it again.
pub(super) enum Candidate {
    Folder {
        path: PathBuf,
        relative: Option<String>,
    },
    Archive {
        path: PathBuf,
        relative: String,
    },
}

/// How deep below a source folder packages and skills are looked for. The
/// open Agent Skills layout puts skills at `skills/<name>/SKILL.md`; some
/// repositories group them one level further (`skills/<group>/<name>`).
const MAX_WALK_DEPTH: usize = 4;
/// Most directories looked at in one walk, so a huge repository cannot stall a refresh.
const MAX_WALK_DIRS: usize = 5000;

/// Directories never searched: hidden ones (`.git`, `.github`) and build output.
fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "node_modules" | "target" | "dist" | "build")
}

/// Find packages in a folder: the folder itself; or every package or skill
/// folder below it (up to [`MAX_WALK_DEPTH`] levels, not descending into a
/// package once found) plus the `.zip` files at its top level. Links are not
/// followed. `relative` paths use `/`.
pub(super) fn candidates(root: &Path) -> SkillResult<Vec<Candidate>> {
    if looks_like_package(root) {
        return Ok(vec![Candidate::Folder {
            path: root.to_path_buf(),
            relative: None,
        }]);
    }
    let mut out = Vec::new();
    let mut queue: std::collections::VecDeque<(PathBuf, String, usize)> =
        std::collections::VecDeque::from([(root.to_path_buf(), String::new(), 0)]);
    let mut visited = 0usize;
    while let Some((dir, prefix, depth)) = queue.pop_front() {
        visited += 1;
        if visited > MAX_WALK_DIRS {
            break;
        }
        let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(&dir)
            .map_err(|e| SkillError::io(format!("listing {}", dir.display()), e))?
            .collect::<Result<_, _>>()
            .map_err(|e| SkillError::io(format!("listing {}", dir.display()), e))?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            if out.len() >= MAX_LISTINGS {
                return Ok(out);
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let path = entry.path();
            let Ok(md) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if link_kind(&md).is_some() {
                continue;
            }
            let relative = format!("{prefix}{name}");
            if md.is_dir() {
                if skipped_dir(&name) {
                    continue;
                }
                if looks_like_package(&path) {
                    out.push(Candidate::Folder {
                        path,
                        relative: Some(relative),
                    });
                } else if depth + 1 < MAX_WALK_DEPTH {
                    queue.push_back((path, format!("{relative}/"), depth + 1));
                }
            } else if depth == 0 && md.is_file() && name.to_ascii_lowercase().ends_with(".zip") {
                out.push(Candidate::Archive { path, relative });
            }
        }
    }
    Ok(out)
}

/// Read a candidate's manifest (or infer one) by running it through the same
/// hardened ingest path as an install, inside a throwaway directory.
pub(super) fn describe(
    fetched: &Fetched,
    scratch: &Path,
    limits: &Limits,
    verifier: &dyn SignatureVerifier,
) -> SkillResult<(PackageManifest, bool, ListingDetails)> {
    let work = scratch.join(uuid::Uuid::now_v7().to_string());
    let content = work.join("content");
    std::fs::create_dir_all(&content)
        .map_err(|e| SkillError::io("creating a staging directory", e))?;
    let result = (|| {
        let (ingest, hint) = match fetched {
            Fetched::Folder(path) => (
                copy_folder(path, &content, limits)?,
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string),
            ),
            Fetched::Archive(path) => (extract_zip(path, &content, limits)?, None),
        };
        let prepared = prepare(
            &work,
            &content,
            hint.as_deref(),
            ingest.findings,
            limits,
            verifier,
        )?;
        let details = details_of(&prepared);
        Ok((prepared.manifest, prepared.inferred, details))
    })();
    // Free the space now; the caller removes the whole scratch directory afterwards in any case.
    if let Err(e) = std::fs::remove_dir_all(&work) {
        tracing::debug!(error = %e, "could not remove a listing work directory early");
    }
    result
}

/// The card details of a package read from its own files: the first skill's
/// category and "never" line, every skill's apps, and the requested hosts.
fn details_of(prepared: &crate::prepare::Prepared) -> ListingDetails {
    let metas: Vec<&std::collections::BTreeMap<String, String>> = prepared
        .skills
        .iter()
        .map(|(_, parsed)| &parsed.meta.metadata)
        .collect();
    let first = metas.first();
    let mut requires_apps: Vec<String> = Vec::new();
    for m in &metas {
        for a in skill_required_apps(m) {
            if !requires_apps.contains(&a) {
                requires_apps.push(a);
            }
        }
    }
    // What the package requests is what review can grant and runs can reach.
    let network_hosts: Vec<String> = prepared
        .manifest
        .permissions
        .network_hosts
        .iter()
        .cloned()
        .collect();
    ListingDetails {
        category: category_of(first.and_then(|m| m.get("category")).map(String::as_str))
            .to_string(),
        never: first.and_then(|m| skill_never(m)),
        requires_apps,
        network_hosts,
        permissions: Some(prepared.manifest.permissions.clone()),
        skills: prepared
            .skills
            .iter()
            .map(|(_, parsed)| parsed.meta.name.clone())
            .collect(),
        agents: prepared.manifest.contents.role_templates.clone(),
        updated: None,
        signature: Some(prepared.signature.state.clone()),
        publisher_key: prepared.signature.public_key.clone(),
    }
}
