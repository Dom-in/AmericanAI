use super::parse_id;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_storage::StorageError;
use sqlx::{Row, SqlitePool};

/// Read-only lookups into tables owned by the organisation layer, used to
/// validate references (and give precise errors) before a foreign key would
/// reject them. Only ids are read; this crate knows nothing else about them.
#[derive(Clone)]
pub struct RefRepo {
    pool: SqlitePool,
}

impl RefRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn company_exists(&self, id: CompanyId) -> Result<bool, StorageError> {
        let row = sqlx::query("SELECT 1 FROM companies WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// The company an employee belongs to, or `None` if there is no such employee.
    pub async fn employee_company(
        &self,
        id: EmployeeId,
    ) -> Result<Option<CompanyId>, StorageError> {
        let row = sqlx::query("SELECT company_id FROM employees WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| parse_id(r.get("company_id"), "company"))
            .transpose()
    }

    /// An employee's display name, or `None` if there is no such employee
    /// (or the name is blank). Used to render people in summaries.
    pub async fn employee_name(&self, id: EmployeeId) -> Result<Option<String>, StorageError> {
        let row: Option<(String,)> = sqlx::query_as("SELECT name FROM employees WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .map(|(n,)| n.trim().to_string())
            .filter(|n| !n.is_empty()))
    }

    /// The company a department belongs to, or `None` if there is no such department.
    pub async fn department_company(
        &self,
        id: DepartmentId,
    ) -> Result<Option<CompanyId>, StorageError> {
        let row = sqlx::query("SELECT company_id FROM departments WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| parse_id(r.get("company_id"), "company"))
            .transpose()
    }

    /// Ids of a company's departments, by id.
    pub async fn department_ids(
        &self,
        company: CompanyId,
    ) -> Result<Vec<DepartmentId>, StorageError> {
        let rows = sqlx::query("SELECT id FROM departments WHERE company_id=? ORDER BY id")
            .bind(company.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| parse_id(r.get("id"), "department"))
            .collect()
    }
}
