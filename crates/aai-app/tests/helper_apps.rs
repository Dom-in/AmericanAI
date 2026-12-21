//! Helper apps through AppCore: the owner's click is authorised and audited,
//! nobody else can click, and the emergency stop ends and refuses installs.
//! The computer is a fake: nothing is installed and nothing asks the network.

use aai_app::AppCore;
use aai_app::helper_apps::{HelperAction, HelperJob, HelperService};
use aai_core::CoreError;
use aai_projectkit::helper::{HelperHost, HelperJobState, HostRun};
use aai_security::{Actor, AuditQuery};
use aai_tools::CancellationToken;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// winget is there; Git appears once winget ran. `hang` keeps winget running.
#[derive(Default)]
struct Fake {
    installed: AtomicBool,
    hang: AtomicBool,
}

#[async_trait]
impl HelperHost for Fake {
    fn find(&self, program: &str) -> Option<PathBuf> {
        (program == "winget" || (program == "git" && self.installed.load(Ordering::SeqCst)))
            .then(|| PathBuf::from(program))
    }

    async fn run(
        &self,
        program: &Path,
        _args: Vec<String>,
        _timeout: Duration,
        cancel: &CancellationToken,
    ) -> HostRun {
        if program == Path::new("winget") {
            if self.hang.load(Ordering::SeqCst) {
                cancel.cancelled().await;
                return HostRun::Cancelled;
            }
            self.installed.store(true, Ordering::SeqCst);
        }
        HostRun::Exited {
            code: Some(0),
            text: "git version 2.56.1.windows.2".into(),
        }
    }

    async fn refresh_path(&self) {}

    fn elevated(&self) -> bool {
        false
    }
}

async fn ended(core: &AppCore) -> HelperJob {
    loop {
        let job = core.helper_apps.job("git").unwrap().unwrap();
        if job.state.is_final() {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_owners_click_is_audited_and_the_emergency_stop_wins() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let pc = Arc::new(Fake::default());
    core.helper_apps = HelperService::new(pc.clone());
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let offer = core.helper_apps.view("git").await.unwrap().offer.unwrap();

    let refused = core
        .helper_app_start(&Actor::System, "git", HelperAction::Install, &offer.consent)
        .await;
    assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));

    // The stop ends a running install and refuses new ones.
    pc.hang.store(true, Ordering::SeqCst);
    core.helper_app_start(&owner, "git", offer.action, &offer.consent)
        .await
        .unwrap();
    core.set_emergency_stop(true).await.unwrap();
    assert_eq!(ended(&core).await.state, HelperJobState::Cancelled);
    let refused = core
        .helper_app_start(&owner, "git", offer.action, &offer.consent)
        .await;
    assert!(matches!(&refused, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)));
    assert!(!pc.installed.load(Ordering::SeqCst));

    core.set_emergency_stop(false).await.unwrap();
    pc.hang.store(false, Ordering::SeqCst);
    core.helper_app_start(&owner, "git", offer.action, &offer.consent)
        .await
        .unwrap();
    let job = ended(&core).await;
    assert_eq!(job.state, HelperJobState::Done);
    assert_eq!(job.version.as_deref(), Some("2.56.1.2"));

    // Both starts and both ends are on record. The end is written just after
    // the job is marked ended.
    let mut seen = Vec::new();
    for _ in 0..200 {
        seen = core
            .security
            .query_audit(&owner, &AuditQuery::default())
            .await
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.action)
            .filter(|a| a.starts_with("package.install"))
            .collect::<Vec<_>>();
        if seen.len() == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    for action in ["package.install", "package.install.result"] {
        assert_eq!(seen.iter().filter(|a| *a == action).count(), 2, "{seen:?}");
    }
}
