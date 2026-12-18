//! Small adapters between subsystems that deliberately do not depend on each
//! other: the organisation as the messaging directory, and the application's
//! credential store as the git token store and the security key store.

use aai_comms::{CommsError, CommsResult, Directory};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_gateway::SecretStore;
use aai_git::{GitError, GitResult, TokenStore};
use aai_org::{OrgError, OrgService, RoleKind};
use aai_security::{KeyProvider, SecretStoreKeyProvider};
use async_trait::async_trait;
use std::sync::Arc;

/// The organisation, as seen by the messaging platform.
pub(crate) struct OrgDirectory {
    org: OrgService,
}

impl OrgDirectory {
    pub(crate) fn new(org: OrgService) -> Self {
        Self { org }
    }
}

fn lookup_failed(e: OrgError) -> CommsError {
    CommsError::Directory(e.to_string())
}

#[async_trait]
impl Directory for OrgDirectory {
    async fn manager_of(&self, employee: EmployeeId) -> CommsResult<Option<EmployeeId>> {
        Ok(self
            .org
            .get_employee(employee)
            .await
            .map_err(lookup_failed)?
            .manager_id)
    }

    async fn can_announce(&self, employee: EmployeeId, company: CompanyId) -> CommsResult<bool> {
        let e = self
            .org
            .get_employee(employee)
            .await
            .map_err(lookup_failed)?;
        Ok(e.company_id == company && e.role_kind == RoleKind::Ceo && e.is_employed())
    }

    async fn department_members(&self, department: DepartmentId) -> CommsResult<Vec<EmployeeId>> {
        let dept = self
            .org
            .get_department(department)
            .await
            .map_err(lookup_failed)?;
        let staff = self
            .org
            .list_employees(dept.company_id, false)
            .await
            .map_err(lookup_failed)?;
        Ok(staff
            .into_iter()
            .filter(|e| e.department_id == Some(department))
            .map(|e| e.id)
            .collect())
    }

    async fn display_name(&self, employee: EmployeeId) -> CommsResult<Option<String>> {
        match self.org.get_employee(employee).await {
            Ok(e) => Ok(Some(e.name)),
            Err(OrgError::EmployeeNotFound(_)) => Ok(None),
            Err(e) => Err(lookup_failed(e)),
        }
    }

    async fn employee_company(&self, employee: EmployeeId) -> CommsResult<Option<CompanyId>> {
        match self.org.get_employee(employee).await {
            Ok(e) => Ok(Some(e.company_id)),
            Err(OrgError::EmployeeNotFound(_)) => Ok(None),
            Err(e) => Err(lookup_failed(e)),
        }
    }
}

/// Git provider tokens live in the same credential store as provider API keys
/// (references look like `git-account:<id>`); never in the database.
pub(crate) struct SecretTokenStore(pub(crate) Arc<dyn SecretStore>);

impl TokenStore for SecretTokenStore {
    fn get(&self, reference: &str) -> GitResult<Option<String>> {
        self.0
            .get(reference)
            .map_err(|e| GitError::TokenStore(e.to_string()))
    }
    fn set(&self, reference: &str, token: &str) -> GitResult<()> {
        self.0
            .set(reference, token)
            .map_err(|e| GitError::TokenStore(e.to_string()))
    }
    fn delete(&self, reference: &str) -> GitResult<()> {
        self.0
            .delete(reference)
            .map_err(|e| GitError::TokenStore(e.to_string()))
    }
}

/// The security key store over the application's credential store.
///
/// The audit key and chain anchor describe one database, so their entries
/// carry that database's installation id (`security.audit.anchor.v1@<id>`).
/// Without it, a second data folder on the same Windows account (a test
/// folder, a restored copy) would overwrite the anchor of the first and make
/// its audit trail look truncated.
pub(crate) fn security_keys(
    secrets: Arc<dyn SecretStore>,
    installation: &str,
) -> Arc<dyn KeyProvider> {
    let (g, s) = (secrets.clone(), secrets);
    let (scope_get, scope_set) = (installation.to_string(), installation.to_string());
    Arc::new(SecretStoreKeyProvider::new(
        move |name| {
            g.get(&format!("{name}@{scope_get}"))
                .map_err(|e| e.to_string())
        },
        move |name, value| {
            s.set(&format!("{name}@{scope_set}"), value)
                .map_err(|e| e.to_string())
        },
    ))
}
