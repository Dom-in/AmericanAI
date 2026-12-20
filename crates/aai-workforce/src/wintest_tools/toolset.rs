//! The owner-facing side of [`WintestToolset`]: approved apps, registration, stopping.

use super::act::AppAct;
use super::close::AppClose;
use super::evidence::TestRecordEvidence;
use super::inspect::AppInspect;
use super::launch::AppLaunch;
use super::limits::kill_all;
use super::screenshot::AppScreenshot;
use super::util::{blocking, canonical_exe, lock, plain, same_path, wt_error};
use super::{
    APPROVED_APPS_KEY, ApprovedApp, Inner, OpenApp, Session, WintestLimits, WintestToolset,
};
use aai_core::id::{CompanyId, RunId};
use aai_storage::Db;
use aai_tasks::TaskService;
use aai_tools::{ToolError, ToolRegistry};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

impl WintestToolset {
    /// `evidence_root` is where screenshots are written: a directory of the
    /// application's own, **outside** every company workspace, so employees'
    /// file tools cannot alter evidence. `tasks` is needed for
    /// `test.record_evidence`; without it that tool is not registered.
    pub fn new(
        db: Db,
        evidence_root: impl Into<PathBuf>,
        tasks: Option<TaskService>,
        limits: WintestLimits,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                evidence_root: evidence_root.into(),
                tasks,
                limits,
                approved: RwLock::new(HashMap::new()),
                runs: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                stop_epoch: AtomicU64::new(0),
            }),
        }
    }

    /// Load the approved application lists from the settings store. Call
    /// once at start-up; changes made through this value are kept in step.
    pub async fn load(&self) -> Result<(), ToolError> {
        let stored: BTreeMap<String, Vec<ApprovedApp>> = self
            .inner
            .db
            .settings()
            .get(APPROVED_APPS_KEY)
            .await?
            .unwrap_or_default();
        let mut map = HashMap::new();
        for (company, apps) in stored {
            match company.parse::<CompanyId>() {
                Ok(c) => {
                    map.insert(c, apps);
                }
                Err(_) => {
                    tracing::warn!(key = %company, "ignoring approved applications stored under an invalid company id");
                }
            }
        }
        *self
            .inner
            .approved
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = map;
        Ok(())
    }

    async fn persist(&self) -> Result<(), ToolError> {
        let snapshot: BTreeMap<String, Vec<ApprovedApp>> = self
            .inner
            .approved
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(c, apps)| (c.to_string(), apps.clone()))
            .collect();
        self.inner
            .db
            .settings()
            .set(APPROVED_APPS_KEY, &snapshot)
            .await?;
        Ok(())
    }

    /// The company's approved applications.
    pub fn approved_apps(&self, company: CompanyId) -> Vec<ApprovedApp> {
        self.inner
            .approved
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&company)
            .cloned()
            .unwrap_or_default()
    }

    /// Owner action: approve an `.exe` for the company's employees. Replaces
    /// an earlier approval of the same file. With `pin_hash`, the file's
    /// current SHA-256 is recorded and a changed file is refused.
    pub async fn approve_app(
        &self,
        company: CompanyId,
        path: &Path,
        label: &str,
        allow_args: bool,
        pin_hash: bool,
    ) -> Result<ApprovedApp, ToolError> {
        let canonical = canonical_exe(path)?;
        let sha256 = if pin_hash {
            let p = canonical.clone();
            Some(
                blocking(move || {
                    aai_wintest::evidence::sha256_file(&p)
                        .map(|(h, _)| h)
                        .map_err(wt_error)
                })
                .await?,
            )
        } else {
            None
        };
        let label = label.trim();
        let app = ApprovedApp {
            label: if label.is_empty() {
                canonical
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                label.chars().take(120).collect()
            },
            path: canonical,
            allow_args,
            sha256,
            approved_at: aai_core::now(),
        };
        {
            let mut map = self
                .inner
                .approved
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let list = map.entry(company).or_default();
            list.retain(|a| !same_path(&a.path, &app.path));
            list.push(app.clone());
        }
        self.persist().await?;
        Ok(app)
    }

    /// Owner action: remove an application from the company's list. Returns
    /// whether it was on the list. Applications already running stay open
    /// until closed or stopped.
    pub async fn revoke_app(&self, company: CompanyId, path: &Path) -> Result<bool, ToolError> {
        let target = std::fs::canonicalize(path)
            .map(plain)
            .unwrap_or_else(|_| path.to_path_buf());
        let removed = {
            let mut map = self
                .inner
                .approved
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let list = map.entry(company).or_default();
            let before = list.len();
            list.retain(|a| !same_path(&a.path, &target) && !same_path(&a.path, path));
            before != list.len()
        };
        if removed {
            self.persist().await?;
        }
        Ok(removed)
    }

    /// Register the tools. Returns the ids registered, sorted.
    pub fn register(&self, registry: &mut ToolRegistry) -> Result<Vec<String>, ToolError> {
        let mut ids = vec![
            "app.act".to_string(),
            "app.close".to_string(),
            "app.inspect".to_string(),
            "app.launch".to_string(),
            "app.screenshot".to_string(),
        ];
        registry.register(AppLaunch::new(self.clone()))?;
        registry.register(AppInspect::new(self.clone()))?;
        registry.register(AppAct::new(self.clone()))?;
        registry.register(AppScreenshot::new(self.clone()))?;
        registry.register(AppClose::new(self.clone()))?;
        if self.inner.tasks.is_some() {
            registry.register(TestRecordEvidence::new(self.clone()))?;
            ids.push("test.record_evidence".to_string());
        }
        ids.sort();
        Ok(ids)
    }

    /// Every application currently open under any run.
    pub fn open_apps(&self) -> Vec<OpenApp> {
        let runs = lock(&self.inner.runs);
        let mut out: Vec<OpenApp> = runs
            .iter()
            .flat_map(|(run, state)| {
                state.apps.values().map(|s| OpenApp {
                    run_id: *run,
                    company_id: state.company,
                    app_id: s.id.clone(),
                    pid: s.process.pid(),
                    program: s.program.clone(),
                })
            })
            .collect();
        out.sort_by(|a, b| a.app_id.cmp(&b.app_id));
        out
    }

    fn open_count(&self) -> usize {
        lock(&self.inner.runs).values().map(|s| s.apps.len()).sum()
    }

    /// Emergency stop: kill every application any employee launched (the
    /// whole process tree of each). Returns how many were open. Launches in
    /// progress kill what they started when they finish.
    pub async fn stop_all(&self) -> usize {
        self.inner.stop_epoch.fetch_add(1, Ordering::SeqCst);
        let sessions: Vec<Arc<Session>> = {
            let mut runs = lock(&self.inner.runs);
            runs.values_mut()
                .flat_map(|s| std::mem::take(&mut s.apps).into_values())
                .collect()
        };
        let n = sessions.len();
        if n > 0 {
            tracing::warn!(
                apps = n,
                "emergency stop: killing every application under test"
            );
        }
        kill_all(sessions).await;
        n
    }

    /// Close every application `run` launched (asked to close, then the job
    /// is killed). Returns how many were open.
    pub async fn close_run(&self, run: RunId) -> usize {
        let sessions: Vec<Arc<Session>> = {
            let mut runs = lock(&self.inner.runs);
            let Some(state) = runs.get_mut(&run) else {
                return 0;
            };
            let apps = std::mem::take(&mut state.apps).into_values().collect();
            // Keep the counters and captured evidence while there is evidence
            // to attach later; forget runs that never captured anything.
            if state.evidence.is_empty() {
                runs.remove(&run);
            }
            apps
        };
        let n = sessions.len();
        let grace = Duration::from_secs(2);
        let _ = tokio::task::spawn_blocking(move || {
            for s in sessions {
                if let Err(e) = s.process.close_gracefully(grace) {
                    tracing::warn!(app = %s.id, error = %e, "could not close an application under test");
                }
            }
        })
        .await;
        n
    }

    /// Watch the application-wide emergency-stop flag: while it is raised,
    /// every application under test is killed (within about 200 ms). The task
    /// ends when this toolset is dropped; abort the handle to end it earlier.
    pub fn watch_emergency_stop(&self, flag: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let set = WintestToolset { inner };
                if flag.load(Ordering::SeqCst) && set.open_count() > 0 {
                    set.stop_all().await;
                }
                drop(set);
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
    }
}
