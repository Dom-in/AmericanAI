//! Who may read staff proposals and suggested hires: people see those of the
//! companies they may view, and nothing of the others.

use aai_app::AppCore;
use aai_assistant::{
    ReasonSource, StaffAction, StaffDraft, StaffDrafter, StaffFilter, StaffProposalId,
};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_jobs::RESEARCHER;
use aai_org::{NewCompany, RoleKind};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret};

const PASSWORD: &str = "Some-long-Passw0rd";

struct World {
    core: AppCore,
    owner: Actor,
    /// A viewer of `bank` only.
    vera: Actor,
    bank: CompanyId,
    farm: CompanyId,
    /// The hire suggested in each. The farm's is the newer one.
    bank_hire: StaffProposalId,
    farm_hire: StaffProposalId,
    _dir: tempfile::TempDir,
}

async fn company_with_hire(core: &AppCore, name: &str) -> (CompanyId, StaffProposalId) {
    let company = core
        .org
        .create_company(NewCompany::named(name))
        .await
        .unwrap()
        .id;
    let title = core.jobs.get(RESEARCHER).await.unwrap().title().to_string();
    let draft = StaffDraft {
        action: StaffAction::HireEmployee {
            company_id: company,
            name: format!("{name} Hire"),
            title,
            role_kind: RoleKind::Specialist,
            description: "Finds sources and summarises them.".into(),
            manager_id: None,
        },
        reason: format!("Secret plans of {name}"),
        reason_source: ReasonSource::Owner,
        drafted_by: StaffDrafter::Owner,
    };
    let p = core.assistant.draft_staff_proposal(draft).await.unwrap();
    (company, p.id)
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(PASSWORD)))
        .await
        .unwrap();
    let secret = Secret::new(PASSWORD.to_string());
    let (session, _) = authority.login(boot.owner.id, &secret).await.unwrap();
    let owner = session.actor();
    let (bank, bank_hire) = company_with_hire(&core, "Bank").await;
    let (farm, farm_hire) = company_with_hire(&core, "Farm").await;
    let user = NewUser {
        display_name: "Vera".into(),
        role: Role::Viewer,
        scope: CompanyScope::only([bank]),
        credential: NewCredential::password(PASSWORD),
    };
    let user = core.security.create_user(&owner, user).await.unwrap();
    let (session, _) = authority.login(user.id, &secret).await.unwrap();
    World {
        core,
        owner,
        vera: session.actor(),
        bank,
        farm,
        bank_hire,
        farm_hire,
        _dir: dir,
    }
}

impl World {
    async fn seen(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        limit: u32,
    ) -> Result<Vec<StaffProposalId>, CoreError> {
        let filter = StaffFilter {
            company,
            limit,
            ..Default::default()
        };
        let list = self.core.assistant_staff_proposals(actor, filter).await?;
        Ok(list.iter().map(|p| p.id).collect())
    }
}

#[tokio::test]
async fn staff_proposals_show_only_the_companies_a_person_may_view() {
    let w = world().await;
    let both = vec![w.farm_hire, w.bank_hire];
    assert_eq!(w.seen(&w.owner, None, 0).await.unwrap(), both);
    assert_eq!(
        w.seen(&w.owner, Some(w.farm), 0).await.unwrap(),
        [w.farm_hire]
    );

    assert_eq!(w.seen(&w.vera, None, 0).await.unwrap(), [w.bank_hire]);
    assert_eq!(
        w.seen(&w.vera, Some(w.bank), 0).await.unwrap(),
        [w.bank_hire]
    );
    let r = w.seen(&w.vera, Some(w.farm), 0).await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
}

#[tokio::test]
async fn hidden_proposals_do_not_use_up_the_limit() {
    let w = world().await;
    assert_eq!(w.seen(&w.owner, None, 1).await.unwrap(), [w.farm_hire]);
    assert_eq!(w.seen(&w.vera, None, 1).await.unwrap(), [w.bank_hire]);
}

#[tokio::test]
async fn suggested_hires_need_the_company_in_view() {
    let w = world().await;
    let hires = |actor: Actor, company| {
        let core = w.core.clone();
        async move {
            core.job_hire_proposals(&actor, company)
                .await
                .map(|l| l.iter().map(|h| h.id).collect::<Vec<_>>())
        }
    };
    let (owner, vera) = (w.owner.clone(), w.vera.clone());
    assert_eq!(hires(owner, w.farm).await.unwrap(), [w.farm_hire]);
    assert_eq!(hires(vera.clone(), w.bank).await.unwrap(), [w.bank_hire]);
    let r = hires(vera, w.farm).await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
}
