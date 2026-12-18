//! Walking a source folder for packages and describing what it offers.

use super::*;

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

/// Find packages in a folder: the folder itself, or its immediate
/// subdirectories and `.zip` files. Links are not followed.
pub(super) fn candidates(root: &Path) -> SkillResult<Vec<Candidate>> {
    if looks_like_package(root) {
        return Ok(vec![Candidate::Folder {
            path: root.to_path_buf(),
            relative: None,
        }]);
    }
    let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(root)
        .map_err(|e| SkillError::io(format!("listing {}", root.display()), e))?
        .collect::<Result<_, _>>()
        .map_err(|e| SkillError::io(format!("listing {}", root.display()), e))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut out = Vec::new();
    for entry in entries {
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
        if md.is_dir() && looks_like_package(&path) {
            out.push(Candidate::Folder {
                path,
                relative: Some(name),
            });
        } else if md.is_file() && name.to_ascii_lowercase().ends_with(".zip") {
            out.push(Candidate::Archive {
                path,
                relative: name,
            });
        }
        if out.len() >= MAX_LISTINGS {
            break;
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
) -> SkillResult<(PackageManifest, bool)> {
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
        Ok((prepared.manifest, prepared.inferred))
    })();
    // Free the space now; the caller removes the whole scratch directory afterwards in any case.
    if let Err(e) = std::fs::remove_dir_all(&work) {
        tracing::debug!(error = %e, "could not remove a listing work directory early");
    }
    result
}
