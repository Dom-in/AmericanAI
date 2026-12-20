//! Unpacking a downloaded repository snapshot for a git source.
//!
//! Code hosts serve a repository as one `.zip` with a single top-level folder
//! (`<repo>-<ref>/`). The application's network fetcher downloads that file
//! into the scratch directory and calls [`unpack_repository_archive`]; the
//! result is a folder the source walk and staging treat like any other. The
//! same hardened extraction as package archives applies: limits on size,
//! count and compression ratio, and unsafe entries are not written.

use crate::error::{SkillError, SkillResult};
use crate::ingest::extract_zip;
use crate::limits::Limits;
use std::path::{Path, PathBuf};

/// Extract `archive` into the empty directory `dest` and return the
/// repository root: the single top-level folder if there is one, else `dest`.
pub fn unpack_repository_archive(
    archive: &Path,
    dest: &Path,
    limits: &Limits,
) -> SkillResult<PathBuf> {
    std::fs::create_dir_all(dest)
        .map_err(|e| SkillError::io("creating the repository directory", e))?;
    let ingest = extract_zip(archive, dest, limits)?;
    if !ingest.findings.is_empty() {
        // The entries were not written. Staging copies the folder again and
        // the package's own scan reports what it finds; say here that the
        // snapshot itself had refused entries.
        tracing::warn!(
            refused = ingest.findings.len(),
            "a repository snapshot had entries that were not extracted"
        );
    }
    let mut entries = std::fs::read_dir(dest)
        .map_err(|e| SkillError::io("listing the repository snapshot", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SkillError::io("listing the repository snapshot", e))?;
    if entries.len() == 1 && entries[0].file_type().is_ok_and(|t| t.is_dir()) {
        return Ok(entries.remove(0).path());
    }
    Ok(dest.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(path: &Path, entries: &[(&str, &str)]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for (name, body) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn the_wrapper_folder_becomes_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = tmp.path().join("repo.zip");
        zip_with(
            &zip,
            &[
                ("skills-main/README.md", "hi"),
                ("skills-main/skills/a/SKILL.md", "---\nname: a\n---\n"),
            ],
        );
        let root =
            unpack_repository_archive(&zip, &tmp.path().join("out"), &Limits::default()).unwrap();
        assert!(root.ends_with("skills-main"));
        assert!(root.join("skills/a/SKILL.md").is_file());
    }

    #[test]
    fn escaping_entries_are_not_written() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = tmp.path().join("repo.zip");
        zip_with(&zip, &[("r/ok.md", "ok"), ("../evil.md", "no")]);
        let root =
            unpack_repository_archive(&zip, &tmp.path().join("out"), &Limits::default()).unwrap();
        assert!(root.join("ok.md").is_file());
        assert!(!tmp.path().join("evil.md").exists());
    }
}
