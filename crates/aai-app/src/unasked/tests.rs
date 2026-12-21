//! The page against what is enforced: the answers of the screen are compared
//! with the decisions the gatekeeper records for the same calls, made the way
//! a run makes them ([`RegistryTools`] prepare and execute).

use super::export::{ExportTexts, render};
use super::*;
use crate::extensions::skill_official::SkillTarget;
use aai_core::id::TaskId;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_runtime::{AgentIdentity, ModelNeeds, Run, StartRun, ToolExecutor};
use aai_tasks::NewTask;
use aai_tools::AuditDecision;
use aai_workforce::RunPreparer;
use std::collections::BTreeSet;

struct World {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world(policy: ApprovalPolicy) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = policy;
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    World {
        owner: session.actor(),
        core,
        company,
        dir,
    }
}

const FULL: [&str; 12] = [
    "fs.read",
    "fs.write",
    "code.search",
    "docs.write",
    "shell.run",
    "build.run",
    "tests.run",
    "web.search",
    "web.fetch",
    "git",
    "message.send",
    "task.manage",
];

impl World {
    async fn hire(&self, name: &str, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn run(&self, who: EmployeeId, description: &str) -> Run {
        let mut new = NewTask::new(self.company, "Work");
        new.description = description.into();
        let task: TaskId = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core
            .engine
            .start(StartRun {
                employee_id: who,
                company_id: Some(self.company),
                task_id: Some(task),
                objective: "x".into(),
                identity: AgentIdentity {
                    name: "E".into(),
                    title: "Developer".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds::default(),
            })
            .await
            .unwrap()
    }

    /// What the gatekeeper decides when a run really makes this call. The run
    /// is stopped before the call, so a call that is let through is recorded
    /// as allowed and then does nothing.
    async fn decided(
        &self,
        who: EmployeeId,
        task: &str,
        tool: &str,
        args: &serde_json::Value,
    ) -> AuditDecision {
        let run = self.run(who, task).await;
        let root = self.dir.path().join(self.company.to_string());
        std::fs::create_dir_all(root.join(lines::EXAMPLE_FOLDER)).unwrap();
        std::fs::write(root.join(lines::EXAMPLE_FILE), "").unwrap();
        self.core.run_rules.prepare(&run).await.unwrap();
        self.core.cancellation.cancel_run(run.id);
        self.core.run_rules.execute(&run, tool, args).await;
        let log = self.core.tools.audit().for_run(run.id).await.unwrap();
        assert_eq!(log.len(), 1, "{tool}: one decision is recorded");
        assert!(
            root.join(lines::EXAMPLE_FILE).exists(),
            "{tool} did nothing"
        );
        self.core.run_rules.finished(&run).await;
        log[0].decision
    }

    /// Compare every line of the page with the recorded decisions.
    async fn compare(&self, who: EmployeeId, setup: &str) -> usize {
        let view = self.core.unasked_view(who).await.unwrap();
        let shown: Vec<&LineAnswer> = view
            .groups
            .iter()
            .flat_map(|g| &g.lines)
            .chain(&view.for_everyone)
            .collect();
        let mut calls = 0;
        // All differences at once: one run of this test is long.
        let mut wrong = Vec::new();
        for line in lines::lines(&self.core.tools.descriptors()) {
            let given = shown
                .iter()
                .any(|l| l.key == line.key && l.answer != Answer::Never);
            if given && lines::OPENS_BY_ITSELF.contains(&&*line.key) {
                // What would leave the PC is read from the repository before
                // anything is decided, and there is none here. Compared with
                // a real one in `tests/open_prs.rs`.
                continue;
            }
            let mut real = BTreeSet::new();
            for (tool, args) in &line.calls {
                calls += 1;
                real.insert(match self.decided(who, "", tool, args).await {
                    AuditDecision::Allowed => "alone",
                    AuditDecision::ApprovalRequired => "asks",
                    AuditDecision::DeniedPermission | AuditDecision::DeniedPolicy => "never",
                    other => {
                        wrong.push(format!("{tool} {args} was not judged: {other:?}"));
                        "not judged"
                    }
                });
            }
            let real = match real.into_iter().collect::<Vec<_>>()[..] {
                [one] => one,
                _ => "depends",
            };
            match shown.iter().find(|l| {
                l.key == line.key && l.tool_name.as_ref() == line.tool.as_ref().map(|(n, _)| n)
            }) {
                Some(l) => {
                    let page = serde_json::to_value(l.answer).unwrap();
                    if page != real {
                        wrong.push(format!(
                            "{}: page {page} {:?}, enforced {real}",
                            line.key, l.reason
                        ));
                    }
                }
                // Left out only when nobody can be given it.
                None if real == "never" => {}
                None => wrong.push(format!("{} is not shown, enforced {real}", line.key)),
            }
        }
        assert!(wrong.is_empty(), "{setup}: {wrong:#?}");
        calls
    }
}

#[tokio::test]
async fn the_page_says_what_is_enforced_for_every_tool_and_setup() {
    let mut compared = 0;
    for policy in [
        ApprovalPolicy::AlwaysAsk,
        ApprovalPolicy::AskForHighRisk,
        ApprovalPolicy::AllowWithinLimits,
    ] {
        let w = world(policy).await;
        for (setup, tools) in [
            ("everything", &FULL[..]),
            ("reads only", &["fs.read"][..]),
            ("writes and internet", &["docs.write", "web.fetch"][..]),
            ("builds and messages", &["tests.run", "message.send"][..]),
            ("nothing", &[][..]),
        ] {
            let who = w.hire(setup, tools).await;
            compared += w.compare(who, &format!("{policy:?}, {setup}")).await;
        }
        // Employees with a rule of their own, some looser than the company's.
        for own in [
            ApprovalPolicy::AlwaysAsk,
            ApprovalPolicy::AskForHighRisk,
            ApprovalPolicy::AllowWithinLimits,
        ] {
            let who = w.hire(&format!("Own {own:?}"), &FULL).await;
            let mut profile = w.core.org.get_employee(who).await.unwrap().profile;
            profile.approval_policy = Some(own);
            w.core.org.update_profile(who, profile).await.unwrap();
            let view = w.core.unasked_view(who).await.unwrap();
            assert_eq!(view.policy, policy.stricter(own));
            compared += w.compare(who, &format!("{policy:?}, own {own:?}")).await;
        }
        let away = w.hire("Away", &FULL).await;
        w.core
            .org
            .change_status(away, EmploymentStatus::Suspended)
            .await
            .unwrap();
        compared += w.compare(away, &format!("{policy:?}, suspended")).await;
    }
    assert!(compared > 27 * 60, "only {compared} calls were compared");
}

#[tokio::test]
async fn every_registered_tool_is_on_the_page_with_calls_that_can_be_judged() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let tools = w.core.tools.descriptors();
    let lines = lines::lines(&tools);
    let covered: BTreeSet<&str> = lines
        .iter()
        .flat_map(|l| l.calls.iter().map(|(t, _)| t.as_str()))
        .collect();
    let all: BTreeSet<&str> = tools.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(
        all.difference(&covered).copied().collect::<Vec<_>>(),
        [crate::ext_agents::PERMISSION_TOOL],
        "tools that are not on the page"
    );
    let unnamed: Vec<_> = lines.iter().filter(|l| l.tool.is_some()).collect();
    assert!(
        unnamed.is_empty(),
        "built-in tools without a text: {unnamed:?}"
    );

    let ada = w.hire("Ada", &FULL).await;
    let view = w.core.unasked_view(ada).await.unwrap();
    for l in view.groups.iter().flat_map(|g| &g.lines) {
        assert_ne!(l.answer, Answer::Depends, "{} {:?}", l.key, l.reason);
    }
    for l in &view.for_everyone {
        assert_eq!(l.answer, Answer::Never, "{}", l.key);
    }
}

fn answer_of(view: &UnaskedView, key: &str) -> (Answer, Reason) {
    let l = view
        .groups
        .iter()
        .flat_map(|g| &g.lines)
        .find(|l| l.key == key)
        .unwrap_or_else(|| panic!("no line {key}"));
    (l.answer, l.reason)
}

#[tokio::test]
async fn looking_asks_nobody_and_changes_nothing() {
    let w = world(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.hire("Ada", &FULL).await;
    let before = w.core.tools.audit().recent(100).await.unwrap().len();
    w.core.unasked_view(ada).await.unwrap();
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
    assert_eq!(
        w.core.tools.audit().recent(100).await.unwrap().len(),
        before
    );
}

/// The sentence about automations beside the list, against the decisions for
/// every line: ordinary files are read alone only where the page says so,
/// what can wipe work waits, and everything else is refused, also what is done
/// alone in ordinary tasks.
#[tokio::test]
async fn in_an_automation_only_reading_goes_on_and_what_can_wipe_work_waits() {
    use ApprovalPolicy::{AllowWithinLimits, AlwaysAsk, AskForHighRisk};
    let origin = format!(
        "Created by automation \"Nightly\" ({}{}?run=r&depth=1).",
        aai_workforce::AUTOMATION_ORIGIN_PREFIX,
        uuid::Uuid::now_v7()
    );
    for (policy, own, tools, reads) in [
        (AskForHighRisk, None, &FULL[..], true),
        (AllowWithinLimits, None, &FULL[..], true),
        (AlwaysAsk, None, &FULL[..], false),
        (AllowWithinLimits, Some(AlwaysAsk), &FULL[..], false),
        (AskForHighRisk, None, &["web.fetch"][..], false),
    ] {
        let setup = format!("{policy:?}, own {own:?}, {} tools", tools.len());
        let w = world(policy).await;
        let ada = w.hire("Ada", tools).await;
        let mut profile = w.core.org.get_employee(ada).await.unwrap().profile;
        profile.approval_policy = own;
        w.core.org.update_profile(ada, profile).await.unwrap();
        let view = w.core.unasked_view(ada).await.unwrap();
        assert_eq!(view.reads_in_automations, reads, "{setup}");
        let mut checked = [0, 0, 0];
        let mut wrong = Vec::new();
        for line in lines::lines(&w.core.tools.descriptors()) {
            // A plan is only handed in for a task that asked for one.
            // Pushing needs a repository (see `World::compare`).
            if line.key == "hand_in_plan" || lines::OPENS_BY_ITSELF.contains(&&*line.key) {
                continue;
            }
            let shown = view.groups.iter().flat_map(|g| &g.lines);
            let shown = shown.chain(&view.for_everyone).find(|l| l.key == line.key);
            let Some(l) = shown else {
                continue;
            };
            for (tool, args) in &line.calls {
                let real = w.decided(ada, &origin, tool, args).await;
                let (nth, as_said) = if l.reason == Reason::Destructive {
                    (0, real == AuditDecision::ApprovalRequired)
                } else if view.reads_in_automations && line.key == lines::READ_FILES {
                    (1, real == AuditDecision::Allowed)
                } else {
                    let refused = matches!(
                        real,
                        AuditDecision::DeniedPolicy | AuditDecision::DeniedPermission
                    );
                    (2, refused)
                };
                checked[nth] += 1;
                if !as_said {
                    wrong.push(format!("{} {:?}: {tool}: {real:?}", line.key, l.reason));
                }
            }
        }
        assert!(wrong.is_empty(), "{setup}: {wrong:#?}");
        assert_eq!(checked[1], if reads { 3 } else { 0 }, "{setup}");
        assert!(checked[2] >= 40, "{setup}: {checked:?}");
        assert!(checked[0] >= 1 || tools.len() == 1, "{setup}: {checked:?}");
    }
}

#[tokio::test]
async fn taking_back_is_at_once_also_for_work_under_way() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.hire("Ada", &FULL).await;
    let args = json!({"path": "notes.txt", "content": "Hello"});
    let run = w.run(ada, "").await;
    w.core.run_rules.prepare(&run).await.unwrap();
    let out = w.core.run_rules.execute(&run, "fs.write", &args).await;
    assert!(!out.is_error, "{}", out.content);

    // `docs.write` carries the same permission: both go.
    w.core
        .unasked_set(&w.owner, ada, Ability::ChangeFiles, false)
        .await
        .unwrap();
    let out = w.core.run_rules.execute(&run, "fs.write", &args).await;
    assert!(out.is_error, "{}", out.content);
    let view = w.core.unasked_view(ada).await.unwrap();
    assert_eq!(
        answer_of(&view, "write_files"),
        (Answer::Never, Reason::NotGiven)
    );
    assert_eq!(
        answer_of(&view, "read_files"),
        (Answer::Alone, Reason::Routine)
    );

    // Given again: it counts from the next piece of work.
    w.core
        .unasked_set(&w.owner, ada, Ability::ChangeFiles, true)
        .await
        .unwrap();
    let out = w.core.run_rules.execute(&run, "fs.write", &args).await;
    assert!(out.is_error, "work under way gains nothing");
    let view = w.core.unasked_view(ada).await.unwrap();
    assert_eq!(answer_of(&view, "write_files").0, Answer::Alone);
}

#[tokio::test]
async fn an_employees_stricter_rule_counts_at_once_and_never_loosens_the_companys() {
    use ApprovalPolicy::{AllowWithinLimits, AlwaysAsk, AskForHighRisk};
    let w = world(AskForHighRisk).await;
    let ada = w.hire("Ada", &FULL).await;
    let ben = w.hire("Ben", &FULL).await;
    let args = json!({"path": "notes.txt", "content": "Hello"});
    let run = w.run(ada, "").await;
    w.core.run_rules.prepare(&run).await.unwrap();
    let out = w.core.run_rules.execute(&run, "fs.write", &args).await;
    assert!(!out.is_error, "{}", out.content);

    let rule = |rule| aai_org::EmployeePatch {
        approval_policy: Some(rule),
        ..Default::default()
    };
    for actor in [Actor::Employee(ada), Actor::Employee(ben)] {
        for r in [AlwaysAsk, AllowWithinLimits] {
            let changed = w.core.admin_update_employee(&actor, ada, rule(r)).await;
            assert!(changed.is_err(), "{actor:?} {r:?}");
        }
    }
    w.core
        .admin_update_employee(&w.owner, ada, rule(AlwaysAsk))
        .await
        .unwrap();
    w.core.run_rules.execute(&run, "fs.write", &args).await;
    let log = w.core.tools.audit().for_run(run.id).await.unwrap();
    let asked = |d| log.iter().filter(|r| r.decision == d).count();
    assert_eq!(
        (
            asked(AuditDecision::Allowed),
            asked(AuditDecision::ApprovalRequired)
        ),
        (1, 1),
        "work under way asks from now on"
    );
    let view = w.core.unasked_view(ada).await.unwrap();
    assert_eq!(
        (view.policy, view.company_policy),
        (AlwaysAsk, AskForHighRisk)
    );
    assert_eq!(
        answer_of(&view, "write_files"),
        (Answer::Asks, Reason::OwnRule)
    );
    let colleague = w.core.unasked_view(ben).await.unwrap();
    assert_eq!(answer_of(&colleague, "write_files").0, Answer::Alone);

    // The ability switches leave the rule alone.
    w.core
        .unasked_set(&w.owner, ada, Ability::UseGit, false)
        .await
        .unwrap();
    assert_eq!(w.core.unasked_view(ada).await.unwrap().policy, AlwaysAsk);
    // The loosest rule only means that the company's counts.
    w.core
        .admin_update_employee(&w.owner, ada, rule(AllowWithinLimits))
        .await
        .unwrap();
    let view = w.core.unasked_view(ada).await.unwrap();
    assert_eq!(view.policy, AskForHighRisk);
}

#[tokio::test]
async fn only_a_person_changes_abilities_and_each_change_is_recorded() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.hire("Ada", &["fs.read"]).await;
    for actor in [Actor::Employee(ada), Actor::System] {
        for on in [true, false] {
            let r = w
                .core
                .unasked_set(&actor, ada, Ability::RunCommands, on)
                .await;
            assert!(r.is_err(), "{actor:?} {on}");
        }
    }
    assert_eq!(
        w.core.org.effective_tools(ada).await.unwrap(),
        ["fs.read".to_string()]
    );
    w.core
        .unasked_set(&w.owner, ada, Ability::RunCommands, true)
        .await
        .unwrap();
    assert_eq!(
        w.core.org.effective_tools(ada).await.unwrap(),
        ["fs.read".to_string(), "shell.run".to_string()]
    );
    let recorded: i64 = aai_storage::sqlx::query_scalar(
        "SELECT COUNT(*) FROM security_audit WHERE details LIKE '%run_commands%'",
    )
    .fetch_one(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(recorded, 1);
}

#[tokio::test]
async fn what_the_company_does_not_allow_cannot_be_given_but_can_be_taken() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.hire("Ada", &["fs.read", "git", "web.fetch"]).await;
    let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
    policy.allowed_tools.retain(|t| t != "git");
    w.core
        .org
        .update_company(
            w.company,
            aai_org::CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let view = w.core.unasked_view(ada).await.unwrap();
    assert_eq!(
        answer_of(&view, "git_look"),
        (Answer::Never, Reason::CompanyOff)
    );
    assert!(
        w.core
            .unasked_set(&w.owner, ada, Ability::UseGit, true)
            .await
            .is_err()
    );
    // A leftover the company no longer allows does not stand in the way.
    w.core
        .unasked_set(&w.owner, ada, Ability::UseInternet, false)
        .await
        .unwrap();
    assert_eq!(
        w.core.org.effective_tools(ada).await.unwrap(),
        ["fs.read".to_string()]
    );
}

/// The keys the file needs, with stand-in words.
fn texts() -> ExportTexts {
    let mut keys: Vec<String> = [
        "title",
        "saved",
        "about",
        "outside_agent",
        "plan_first",
        "money_title",
        "money",
        "allowed",
        "allowed_none",
        "until",
        "until_run_ends",
        "for_everyone",
    ]
    .map(String::from)
    .to_vec();
    let mut add = |prefix: &str, names: &[&str]| {
        keys.extend(names.iter().map(|n| format!("{prefix}.{n}")));
    };
    add("answer", &["alone", "asks", "never", "depends"]);
    add("automation", &["reads", "nothing"]);
    add(
        "policy",
        &["always_ask", "ask_for_high_risk", "allow_within_limits"],
    );
    add("standing", &["suspended", "left"]);
    add(
        "group",
        &[
            "files_read",
            "files_change",
            "programs",
            "internet",
            "messages",
            "git",
            "apps",
            "own_work",
            "other",
        ],
    );
    add(
        "reason",
        &[
            "routine",
            "policy",
            "own_rule",
            "repository_choice",
            "destructive",
            "every_time",
            "tool",
            "other",
            "not_given",
            "company_off",
            "nobody",
            "no_abilities",
            "blocked",
            "mixed",
            "call_details",
        ],
    );
    keys.extend(lines::known_keys().map(|k| format!("line.{k}")));
    ExportTexts(keys.into_iter().map(|k| (k.clone(), k)).collect())
}

#[tokio::test]
async fn the_file_holds_every_answer_and_no_secret() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let secret = format!("sk-ant-api03-{}", "Zq7".repeat(20));
    let ada = w.hire(&format!("Ada {secret}"), &FULL).await;
    let view = w.core.unasked_view(ada).await.unwrap();
    let data = w.core.unasked_export(&w.owner, w.company).await.unwrap();
    let file = render(&data, &texts(), aai_core::now(), 60).unwrap();
    assert!(!file.contents.contains(&secret), "{}", file.contents);
    for l in view.groups.iter().flat_map(|g| &g.lines) {
        let key = format!("line.{}", l.key).replace('_', "\\_");
        assert!(file.contents.contains(&key), "{key} is missing");
    }
    assert!(view.reads_in_automations && file.contents.contains("automation.reads"));
    // A word that is missing is an error, not a hole in the list.
    let mut short = texts();
    short.0.remove("answer.alone");
    assert!(render(&data, &short, aai_core::now(), 60).is_err());
    assert!(
        w.core
            .unasked_export(&Actor::System, w.company)
            .await
            .is_err()
    );
}

/// S228: a company setup file can bring abilities held without effect. Only a
/// switch that named them first may put them into effect.
#[tokio::test]
async fn no_other_way_of_giving_puts_a_held_ability_into_effect() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.hire("Ada", &["shell.run"]).await;
    let mut profile = w.core.org.get_employee(ada).await.unwrap().profile;
    profile.model_policy.requires_tools = false;
    w.core.org.update_profile(ada, profile).await.unwrap();
    let still_off = async |way: &str| {
        let v = w.core.unasked_view(ada).await.unwrap();
        assert!(!v.uses_tools, "{way}");
        assert!(
            v.without_effect.iter().any(|h| h.tool == "shell.run"),
            "{way}"
        );
        let mut all = v.groups.iter().flat_map(|g| &g.lines);
        assert!(all.all(|l| l.answer == Answer::Never), "{way}");
    };
    still_off("held").await;

    w.core.ext_agent_allow_files(&w.owner, ada).await.unwrap();
    still_off("change files").await;

    let packages = w.core.skill_packages().await.unwrap();
    let p = packages.iter().find(|p| !p.skills.is_empty()).unwrap();
    let (package, skill) = (&p.package.id, &p.skills[0].skill.name);
    w.core
        .skill_add_to(&w.owner, package, skill, SkillTarget::Company(w.company))
        .await
        .unwrap();
    still_off("a skill for the whole company").await;

    let tool = crate::extensions::skills::skill_permission(package, skill);
    w.core
        .extension_grant_set(&w.owner, w.company, Some(ada), &tool, true)
        .await
        .unwrap();
    still_off("a skill for one").await;

    // The analysis files switch theirs on this way (jobs/analysis_files.rs).
    let analyze = "re.analyze";
    for who in [None, Some(ada)] {
        w.core
            .apply_grant(w.company, who, analyze, true)
            .await
            .unwrap();
    }
    still_off("analysis files").await;

    // The switches: refused until everything is named.
    let named: Vec<String> = [&tool, "shell.run", "fs.write", analyze]
        .map(|t| t.to_string())
        .into();
    let few = &named[1..];
    let send = Ability::SendMessages;
    let r = w.core.unasked_switch(&w.owner, ada, send, true, few).await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
    let r = w
        .core
        .extension_grant_switch(&w.owner, w.company, Some(ada), &tool, true, &[])
        .await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
    still_off("refused").await;
    w.core
        .unasked_switch(&w.owner, ada, send, true, &named)
        .await
        .unwrap();
    let v = w.core.unasked_view(ada).await.unwrap();
    assert!(v.uses_tools && v.without_effect.is_empty());
}
