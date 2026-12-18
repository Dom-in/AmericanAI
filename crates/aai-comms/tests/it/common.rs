//! Shared fixtures: a fake organisation directory, a controllable clock and a ready service.

use aai_comms::{
    Channel, ChannelKind, Clock, CommsConfig, CommsResult, CommsService, Directory, GuardConfig,
    NewChannel, Participant,
};
use aai_core::EventBus;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, TaskId};
use aai_storage::Db;
use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Every employee and task belongs to `home` unless placed elsewhere with
/// [`FakeDirectory::place_employee`] / [`FakeDirectory::place_task`].
pub struct FakeDirectory {
    pub managers: Mutex<HashMap<EmployeeId, EmployeeId>>,
    pub announcers: Mutex<HashSet<EmployeeId>>,
    pub departments: Mutex<HashMap<DepartmentId, Vec<EmployeeId>>>,
    pub names: Mutex<HashMap<EmployeeId, String>>,
    pub home: CompanyId,
    pub employee_companies: Mutex<HashMap<EmployeeId, Option<CompanyId>>>,
    pub task_companies: Mutex<HashMap<TaskId, Option<CompanyId>>>,
}

impl Default for FakeDirectory {
    fn default() -> Self {
        Self {
            managers: Mutex::default(),
            announcers: Mutex::default(),
            departments: Mutex::default(),
            names: Mutex::default(),
            home: CompanyId::new(),
            employee_companies: Mutex::default(),
            task_companies: Mutex::default(),
        }
    }
}

impl FakeDirectory {
    /// `None` makes the employee's company unknown to the directory.
    pub fn place_employee(&self, employee: EmployeeId, company: Option<CompanyId>) {
        self.employee_companies
            .lock()
            .unwrap()
            .insert(employee, company);
    }

    /// `None` makes the task's company unknown to the directory.
    pub fn place_task(&self, task: TaskId, company: Option<CompanyId>) {
        self.task_companies.lock().unwrap().insert(task, company);
    }

    pub fn set_manager(&self, employee: EmployeeId, manager: EmployeeId) {
        self.managers.lock().unwrap().insert(employee, manager);
    }

    pub fn allow_announce(&self, employee: EmployeeId) {
        self.announcers.lock().unwrap().insert(employee);
    }

    pub fn set_department(&self, department: DepartmentId, members: Vec<EmployeeId>) {
        self.departments.lock().unwrap().insert(department, members);
    }

    pub fn name(&self, employee: EmployeeId, name: &str) {
        self.names
            .lock()
            .unwrap()
            .insert(employee, name.to_string());
    }
}

#[async_trait]
impl Directory for FakeDirectory {
    async fn manager_of(&self, employee: EmployeeId) -> CommsResult<Option<EmployeeId>> {
        Ok(self.managers.lock().unwrap().get(&employee).copied())
    }

    async fn can_announce(&self, employee: EmployeeId, _company: CompanyId) -> CommsResult<bool> {
        Ok(self.announcers.lock().unwrap().contains(&employee))
    }

    async fn department_members(&self, department: DepartmentId) -> CommsResult<Vec<EmployeeId>> {
        Ok(self
            .departments
            .lock()
            .unwrap()
            .get(&department)
            .cloned()
            .unwrap_or_default())
    }

    async fn display_name(&self, employee: EmployeeId) -> CommsResult<Option<String>> {
        Ok(self.names.lock().unwrap().get(&employee).cloned())
    }

    async fn employee_company(&self, employee: EmployeeId) -> CommsResult<Option<CompanyId>> {
        Ok(self
            .employee_companies
            .lock()
            .unwrap()
            .get(&employee)
            .copied()
            .unwrap_or(Some(self.home)))
    }

    async fn task_company(&self, task: TaskId) -> CommsResult<Option<CompanyId>> {
        Ok(self
            .task_companies
            .lock()
            .unwrap()
            .get(&task)
            .copied()
            .unwrap_or(Some(self.home)))
    }
}

/// A clock tests move by hand.
#[derive(Clone)]
pub struct TestClock(Arc<Mutex<DateTime<Utc>>>);

impl TestClock {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(
            Utc.with_ymd_and_hms(2026, 3, 10, 12, 0, 0).unwrap(),
        )))
    }

    pub fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }

    pub fn advance_secs(&self, secs: i64) {
        *self.0.lock().unwrap() += Duration::seconds(secs);
    }

    pub fn set(&self, to: DateTime<Utc>) {
        *self.0.lock().unwrap() = to;
    }

    pub fn as_clock(&self) -> Clock {
        let inner = self.0.clone();
        Arc::new(move || *inner.lock().unwrap())
    }
}

pub struct Harness {
    pub db: Db,
    pub bus: EventBus,
    pub dir: Arc<FakeDirectory>,
    pub clock: TestClock,
    pub comms: CommsService,
}

impl Harness {
    /// Chatter guard off, so tests about other behaviour can post freely.
    pub async fn new() -> Self {
        Self::with_config(CommsConfig {
            guard: GuardConfig::DISABLED,
            ..CommsConfig::default()
        })
        .await
    }

    pub async fn with_config(config: CommsConfig) -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let bus = EventBus::new(64);
        let dir = Arc::new(FakeDirectory::default());
        let clock = TestClock::new();
        let comms = CommsService::builder(db.clone(), bus.clone(), dir.clone())
            .config(config)
            .clock(clock.as_clock())
            .build();
        Self {
            db,
            bus,
            dir,
            clock,
            comms,
        }
    }

    /// A team channel created by the owner with the given employees as members.
    pub async fn team(&self, name: &str, members: &[EmployeeId]) -> Channel {
        self.comms
            .create_channel(NewChannel {
                company_id: Some(CompanyId::new()),
                kind: ChannelKind::Team,
                name: name.to_string(),
                topic: String::new(),
                created_by: Participant::Owner,
                members: members.iter().map(|e| Participant::Employee(*e)).collect(),
            })
            .await
            .unwrap()
    }
}

pub fn emp() -> (EmployeeId, Participant) {
    let id = EmployeeId::new();
    (id, Participant::Employee(id))
}
