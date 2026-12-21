//! Where each company's employees work.
//!
//! Normally `<workspaces>/<company id>`, made when it is first needed. The
//! owner can point one company at a folder of their own instead (work done
//! for a linked computer, `aai-app` `bridge::work`); that folder is never
//! created here, so a drive that is gone is an error and not an empty folder.

use crate::tools::company_workspace;
use aai_core::id::CompanyId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

/// Cheap to clone; all clones see the same choices.
#[derive(Debug, Clone)]
pub struct CompanyFolders {
    workspaces: PathBuf,
    chosen: Arc<RwLock<HashMap<CompanyId, PathBuf>>>,
}

impl From<PathBuf> for CompanyFolders {
    fn from(workspaces: PathBuf) -> Self {
        Self {
            workspaces,
            chosen: Arc::default(),
        }
    }
}

impl CompanyFolders {
    /// The folder every other company folder lies in.
    pub fn workspaces(&self) -> &Path {
        &self.workspaces
    }

    /// Let `company` work in `folder`, which the caller has checked.
    pub fn choose(&self, company: CompanyId, folder: PathBuf) {
        self.chosen
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(company, folder);
    }

    fn chosen(&self, company: CompanyId) -> Option<PathBuf> {
        self.chosen
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&company)
            .cloned()
    }

    pub fn of(&self, company: Option<CompanyId>) -> PathBuf {
        company
            .and_then(|c| self.chosen(c))
            .unwrap_or_else(|| company_workspace(&self.workspaces, company))
    }

    /// The folder, ready to work in.
    pub(crate) fn ready(&self, company: Option<CompanyId>) -> std::io::Result<PathBuf> {
        if let Some(folder) = company.and_then(|c| self.chosen(c)) {
            std::fs::metadata(&folder)?;
            return Ok(folder);
        }
        let folder = company_workspace(&self.workspaces, company);
        std::fs::create_dir_all(&folder)?;
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_is_used_but_never_made() {
        let dir = tempfile::tempdir().unwrap();
        let folders = CompanyFolders::from(dir.path().join("ws"));
        let (own, usual) = (CompanyId::new(), CompanyId::new());
        let mine = dir.path().join("mine");
        folders.clone().choose(own, mine.clone());
        assert_eq!(folders.of(Some(own)), mine);
        assert!(folders.ready(Some(own)).is_err());
        assert!(!mine.exists());
        std::fs::create_dir(&mine).unwrap();
        assert_eq!(folders.ready(Some(own)).unwrap(), mine);
        assert!(folders.ready(Some(usual)).unwrap().is_dir());
    }
}
