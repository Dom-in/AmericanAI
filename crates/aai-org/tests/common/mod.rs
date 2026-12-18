//! Shared fixtures for the integration tests.
#![allow(dead_code)]

use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{Event, EventBus, EventKind};
use aai_org::{
    Company, CompanyPolicy, Department, Employee, EmployeeProfile, NewCompany, NewDepartment,
    NewEmployee, OrgService, RoleKind, Skill,
};
use aai_storage::Db;
use tokio::sync::broadcast::Receiver;

pub struct Harness {
    pub org: OrgService,
    pub db: Db,
    events: Receiver<Event>,
}

impl Harness {
    pub async fn new() -> Self {
        let db = Db::open_in_memory().await.expect("in-memory database");
        let bus = EventBus::new(4096);
        let events = bus.subscribe();
        Self {
            org: OrgService::new(db.clone(), bus),
            db,
            events,
        }
    }

    /// Events published since the last call.
    pub fn drain_events(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(e) = self.events.try_recv() {
            out.push(e);
        }
        out
    }

    pub fn drain_kinds(&mut self) -> Vec<EventKind> {
        self.drain_events().into_iter().map(|e| e.kind).collect()
    }

    pub async fn company(&self, name: &str, policy: CompanyPolicy) -> Company {
        self.org
            .create_company(NewCompany {
                policy,
                ..NewCompany::named(name)
            })
            .await
            .expect("company")
    }

    pub async fn department(&self, company: CompanyId, name: &str) -> Department {
        self.org
            .create_department(NewDepartment::new(company, name))
            .await
            .expect("department")
    }

    pub async fn sub_department(
        &self,
        company: CompanyId,
        parent: DepartmentId,
        name: &str,
    ) -> Department {
        self.org
            .create_department(NewDepartment {
                parent_id: Some(parent),
                ..NewDepartment::new(company, name)
            })
            .await
            .expect("sub-department")
    }

    pub async fn hire(
        &self,
        company: CompanyId,
        name: &str,
        role: RoleKind,
        department: Option<DepartmentId>,
        manager: Option<EmployeeId>,
    ) -> Employee {
        self.org
            .hire_employee(new_employee(company, name, role, department, manager))
            .await
            .expect("hire")
    }
}

pub fn new_employee(
    company: CompanyId,
    name: &str,
    role: RoleKind,
    department: Option<DepartmentId>,
    manager: Option<EmployeeId>,
) -> NewEmployee {
    NewEmployee {
        department_id: department,
        manager_id: manager,
        ..NewEmployee::new(company, name, name, role)
    }
}

pub fn profile(skills: &[(&str, u8)], tools: &[&str]) -> EmployeeProfile {
    EmployeeProfile {
        skills: skills.iter().map(|(n, l)| Skill::new(*n, *l)).collect(),
        tool_permissions: tools.iter().map(|t| (*t).to_string()).collect(),
        ..Default::default()
    }
}

pub fn ids(list: &[Employee]) -> Vec<EmployeeId> {
    list.iter().map(|e| e.id).collect()
}

/// A real human actor: the owner of a fresh, unlocked installation. Built on a
/// separate database so it never competes for the org harness's connection.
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
