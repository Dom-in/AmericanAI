use aai_core::EventBus;
use aai_storage::Db;

/// A real human actor: the owner of a fresh, unlocked installation, on its
/// own in-memory database (the in-memory test DB has one connection).
pub async fn human_owner() -> aai_security::Actor {
    let db = Db::open_in_memory().await.expect("security database");
    let svc = aai_security::SecurityService::new(
        db,
        EventBus::new(16),
        std::sync::Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = svc.take_session_authority().expect("session authority");
    authority
        .bootstrap_owner("Owner", None)
        .await
        .expect("bootstrap owner");
    let (session, _token) = authority
        .start_unlocked_session()
        .await
        .expect("unlocked session");
    session.actor()
}

/// A company with aai-org's default policy (every built-in tool allowed).
pub fn company() -> aai_jobs::CompanyFacts {
    let policy = aai_org::CompanyPolicy::default();
    aai_jobs::CompanyFacts {
        id: aai_core::id::CompanyId::new(),
        name: "Acme".into(),
        allowed_tools: policy.allowed_tools,
        approval_policy: policy.approval_policy,
    }
}

/// An in-memory [`aai_jobs::OrgDirectory`]: the stand-in for aai-app's implementation.
#[derive(Default)]
pub struct FakeOrg {
    pub companies: Vec<aai_jobs::CompanyFacts>,
    pub departments: Vec<(aai_core::id::DepartmentId, aai_core::id::CompanyId)>,
}

impl aai_jobs::OrgDirectory for FakeOrg {
    async fn company(
        &self,
        id: aai_core::id::CompanyId,
    ) -> aai_jobs::JobsResult<Option<aai_jobs::CompanyFacts>> {
        Ok(self.companies.iter().find(|c| c.id == id).cloned())
    }

    async fn department_company(
        &self,
        id: aai_core::id::DepartmentId,
    ) -> aai_jobs::JobsResult<Option<aai_core::id::CompanyId>> {
        Ok(self.departments.iter().find(|d| d.0 == id).map(|d| d.1))
    }
}
