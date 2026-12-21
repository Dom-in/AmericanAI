/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered through logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { BranchesBody } from "./BranchesTab";
import { CloneFolder } from "./CloneFolder";
import { ConnectForm } from "./ConnectRepoDialog";
import { ForgetFacts, ForgetHeld } from "./ForgetRepository";
import { EMP_ADA, REPO_ID, RUN, SETUP, branch, ci, pendingApi, settings, stale, view } from "./fixtures.test-data";
import { CompanyHeld, RepoCompanyForm } from "./RepoCompany";
import { ProjectSetupBody } from "./ProjectSetupTab";
import { RepositoriesBody, RepositoriesScreen } from "./RepositoriesScreen";
import { SettingsTab } from "./SettingsTab";
import { SyncBody } from "./SyncTab";
import type { CompanyRef, GitAccount, RepoSyncView, SyncPlan } from "./types";
import { WorkBranchChangeDialog } from "./WorkBranchPicker";

const noop = () => {};
const EMPLOYEES = new Map([[EMP_ADA, "Ada"]]);

/** The opening tag of the button whose visible text is `label`. */
function buttonTag(html: string, label: string): string {
  const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*<\/button>/gs) ?? [];
  const found = buttons.find((b) => b.replace(/<[^>]+>/g, "") === label);
  if (!found) throw new Error(`No button "${label}"`);
  return found.slice(0, found.indexOf(">") + 1);
}

/** The checkbox input labelled (visually hidden) `label`. */
function checkboxTag(html: string, label: string): string {
  const labels = html.match(/<label class="rp-check[^"]*"[^>]*>(?:(?!<\/label>).)*<\/label>/gs) ?? [];
  const found = labels.find((l) => l.includes(`>${label}</span>`));
  if (!found) throw new Error(`No checkbox "${label}"`);
  return found.match(/<input[^>]*>/)![0];
}

const SECOND: RepoSyncView = view({
  repository_id: "repo-2",
  full_name: "example/tools",
  work_branch: "main",
  has_local_clone: false,
  settings: settings({ repository_id: "repo-2", selected_for_agents: false, keep_up_to_date: false, work_branch: null }),
  pending_conflicts: 0,
});

function body(repos: RepoSyncView[]) {
  return renderToStaticMarkup(createElement(RepositoriesBody, { api: pendingApi, repos, employees: [{ id: EMP_ADA, name: "Ada" }], onRepos: noop, onReload: noop, onInstallPrereq: noop }));
}

describe("RepositoriesScreen", () => {
  it("shows only a loading state until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(RepositoriesScreen, { api: pendingApi, onInstallPrereq: noop }));
    expect(html).toContain('aria-label="Loading"');
    expect(html).not.toContain("<table");
    expect(html).not.toContain("Connect a repository");
  });
});

describe("RepositoriesBody", () => {
  it("lists repositories with selection, work branch, keep up to date, times and conflicts", () => {
    const html = body([view(), SECOND]);
    expect(html).toContain("Employees may work here");
    expect(checkboxTag(html, "Employees may work on example/game-server")).toContain("checked");
    expect(checkboxTag(html, "Employees may work on example/tools")).not.toContain("checked");
    expect(checkboxTag(html, "Keep example/game-server up to date")).toContain("checked");
    // No clone and not selected: the tick is disabled and says why.
    const keepTools = checkboxTag(html, "Keep example/tools up to date");
    expect(keepTools).toContain('disabled=""');
    const reasonId = keepTools.match(/aria-describedby="([^"]+)"/)![1]!;
    expect(html).toContain(`<span class="rp-reason" id="${reasonId}">Allow employees to work here first.</span>`);
    expect(html).not.toContain('title="Allow employees to work here first."');
    expect(html).toMatch(/<select[^>]*aria-label="Work branch of example\/game-server"/);
    expect(html).toContain('<option value="dev" selected="">dev</option>');
    expect(html).toContain('<option value="main" selected="">main (default)</option>');
    expect(html).toMatch(/badge-warn[^>]*>2 conflicts to sort out</);
    expect(html).toContain("Kept up to date");
    expect(html).toContain("Employees may work on 1 of 2");
  });

  it("opens the first selected repository on its work, loading through the adapter", () => {
    const html = body([SECOND, view()]);
    expect(html).toMatch(/role="tab" aria-selected="true"[^>]*>Work</);
    // The open repository is marked on its name button, not with aria-selected on the table row.
    expect(html).toMatch(/aria-current="true"[^>]*>example\/game-server<\/button>/);
    expect(html).not.toMatch(/<tr[^>]*aria-selected/);
    for (const t of ["Settings", "Checks", "Updates"]) expect(html).toContain(`>${t}</button>`);
    expect(html).toContain("<h2>example/game-server</h2>");
    expect(html).toContain('aria-label="Loading"');
  });

  it("invites connecting when there is nothing yet", () => {
    const html = body([]);
    expect(html).toContain("No repositories yet");
    expect(buttonTag(html, "Connect a repository")).not.toContain("disabled");
  });
});

describe("Branches & PRs", () => {
  const render = (onOpenTask?: (id: string) => void) =>
    renderToStaticMarkup(
      createElement(BranchesBody, {
        api: pendingApi,
        view: view(),
        employees: EMPLOYEES,
        onOpenTask,
        branches: [branch("ai/ada/ok", 11), branch("ai/ada/bad", 12), branch("ai/ada/old", 13, "main"), branch("ai/ada/wip", null)],
        statuses: [ci(11), ci(12, { state: "failed", failing: ["build › cargo test"], fix_task: "task-9", attempts: 2 }), ci(13, { state: "cancelled" })],
        stale: [stale("ai/bob/done"), stale("ai/bob/busy", { has_active_worktree: true })],
        onCleanupRequested: noop,
      }),
    );

  it("shows CI badges, failing checks, fix task and attempts", () => {
    const html = render(noop);
    expect(html).toMatch(/rp-ci-failing[^>]*><span class="badge badge-danger"[^>]*>Failing</);
    expect(html).toContain(">Passing<");
    expect(html).toContain(">Cancelled<");
    expect(html).toContain("build › cargo test");
    expect(buttonTag(html, "Fix task")).not.toContain("disabled");
    expect(html).toContain("Fix attempt 2 of 3");
    expect(html).toContain("targets main");
    expect(html).toContain("no PR yet");
    expect(html.indexOf("ai/ada/bad")).toBeLessThan(html.indexOf("ai/ada/ok"));
  });

  it("shows the fix task as text without a task opener", () => {
    expect(render()).toContain("<span>Fix task</span>");
  });

  it("hides cleanup while the adapter has no requestCleanup", () => {
    const { requestCleanup: _omit, ...withoutCleanup } = pendingApi;
    const html = renderToStaticMarkup(createElement(BranchesBody, { api: withoutCleanup, view: view(), employees: EMPLOYEES, branches: [], statuses: [], stale: [stale("ai/bob/done")], onCleanupRequested: noop }));
    expect(html).toContain("ai/bob/done");
    expect(html).not.toContain("Clean up");
  });

  it("offers cleanup only for branches no worktree uses", () => {
    const html = render(noop);
    const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*Clean up<\/span><\/button>/gs) ?? [];
    expect(buttons).toHaveLength(2);
    expect(buttons[0]).not.toMatch(/<button[^>]*disabled/);
    expect(buttons[1]).toMatch(/<button[^>]*disabled/);
    // The reason is visible text tied to the button, not a tooltip.
    expect(buttons[1]).not.toContain("title=");
    const reasonId = buttons[1]!.match(/aria-describedby="([^"]+)"/)![1]!;
    expect(html).toMatch(new RegExp(`<span class="rp-reason" id="${reasonId}">[^<]*working copy still uses this branch`));
  });
});

describe("Settings", () => {
  it("shows branch creation with a live sample name, push mode, strategy and interval", () => {
    const html = renderToStaticMarkup(createElement(SettingsTab, { api: pendingApi, view: view(), employees: EMPLOYEES, onChanged: noop, onCompany: noop }));
    expect(html).toMatch(/role="switch" aria-checked="true"[^>]*>.*Employees may create new branches/s);
    expect(html).toContain("ai/ada-lovelace/fix-the-login-form");
    expect(html).toMatch(/aria-checked="true"[^>]*>Directly to this repository</);
    expect(html).toMatch(/aria-checked="true"[^>]*>Rebased</);
    expect(html).toContain('<option value="300" selected="">Every 5 minutes</option>');
    expect(buttonTag(html, "Save settings")).toContain("disabled");
  });

  it("shows the problem instead of a sample for an invalid pattern", () => {
    const html = renderToStaticMarkup(createElement(SettingsTab, { api: pendingApi, view: view({ settings: settings({ branch_pattern: "ai/{employee}" }) }), employees: EMPLOYEES, onChanged: noop, onCompany: noop }));
    expect(html).toContain("so each task gets its own branch");
    expect(html).not.toContain("ai/ada-lovelace");
  });

  it("explains fork mode", () => {
    const html = renderToStaticMarkup(
      createElement(SettingsTab, { api: pendingApi, view: view({ settings: settings({ mode: { mode: "fork", upstream_remote: "upstream", upstream_url: null }, allow_new_branches: false }) }), employees: EMPLOYEES, onChanged: noop, onCompany: noop }),
    );
    expect(html).toContain("The connected repository is your fork");
    expect(html).toContain('value="upstream"');
    expect(html).toContain("Employees only work on existing branches you assign to a task");
  });
});

describe("Work-branch change", () => {
  const dialog = (over: object) =>
    renderToStaticMarkup(
      createElement(WorkBranchChangeDialog, {
        api: pendingApi,
        view: view(),
        to: "dev-next",
        employees: EMPLOYEES,
        onClose: noop,
        onDone: noop,
        initialPreview: { repository_id: REPO_ID, from: "dev", to: "dev-next", exists_on_remote: true, open_on_previous: [branch("ai/ada/one", 21)], ...over },
      }),
    );

  it("lists the affected PRs and asks to confirm", () => {
    const html = dialog({});
    expect(html).toContain("Switch the work branch to dev-next?");
    expect(html).toContain("1 open pull request and 0 branches without a PR stay on dev");
    expect(html).toContain("PR #21");
    expect(html).toContain("Move ai/ada/one");
    expect(buttonTag(html, "Switch to dev-next")).not.toContain("disabled");
  });

  it("refuses a branch missing on the remote", () => {
    const html = dialog({ exists_on_remote: false });
    expect(html).toContain("dev-next does not exist on the remote");
    expect(buttonTag(html, "Switch to dev-next")).toContain("disabled");
  });
});

describe("Project setup", () => {
  const html = renderToStaticMarkup(createElement(ProjectSetupBody, { api: pendingApi, view: view(), setup: SETUP, onInstallPrereq: noop, onSetup: noop, onReload: noop }));

  it("shows languages, contribution rules and where they came from", () => {
    for (const l of ["Rust", "C# / .NET", "Lua", "PowerShell"]) expect(html).toContain(`>${l}<`);
    expect(html).toContain("derived from CONTRIBUTING.md:12");
    expect(html).toContain("Conventional commits: type(scope): what changed (scope expected)");
    expect(html).toContain("One change per pull request.");
    expect(html).toContain(".NET SDK 8.0.x");
  });

  it("lists missing prerequisites, with Install only where a recipe exists", () => {
    expect(html).toContain(".NET 8 SDK 8.0.x is not installed");
    expect(html).toContain("Clippy is not installed");
    expect(html).toContain("Run: rustup component add clippy");
    expect(html.match(/>Install…</g)?.length).toBe(1);
    expect(buttonTag(html, "Install…")).not.toContain("disabled");
  });

  it("offers going back to the detected plan when CI changed since the owner's edit", () => {
    const edited = { ...SETUP, plan: { ...SETUP.plan!, owner_edited: true, detected_differs: true } };
    const out = renderToStaticMarkup(createElement(ProjectSetupBody, { api: pendingApi, view: view(), setup: edited, onInstallPrereq: noop, onSetup: noop, onReload: noop }));
    expect(out).toContain("The repository&#x27;s CI changed since you edited this plan.");
    expect(buttonTag(out, "Use detected plan")).not.toContain("disabled");
  });

  it("asks to detect a repository that was never detected", () => {
    const fresh = { ...SETUP, profile: null, plan: null, prereqs: null, detected_at: null };
    const out = renderToStaticMarkup(createElement(ProjectSetupBody, { api: pendingApi, view: view(), setup: fresh, onInstallPrereq: noop, onSetup: noop, onReload: noop }));
    expect(out).toContain("Not detected yet");
    expect(buttonTag(out, "Detect now")).not.toContain("disabled");
    expect(out).toContain("Save build settings");
  });

  it("shows the check plan in order with sources, review notes and controls", () => {
    expect(html.indexOf('value="Format"')).toBeLessThan(html.indexOf('value="Tests"'));
    expect(html).toContain("derived from .github/workflows/ci.yml:42");
    expect(html).toContain("Look before turning on: Runs a script from the repository.");
    expect(html).toMatch(/aria-label="Move step 1 up"[^>]*disabled|disabled[^>]*aria-label="Move step 1 up"/);
    expect(buttonTag(html, "Save plan")).toContain("disabled");
  });

  it("shows build limits and the disk guard", () => {
    expect(html).toContain('value="D:\\Builds\\game-server"');
    expect(html).toContain('value="2"');
    expect(html).toContain("Builds are refused right now: only 25 GB free.");
  });
});

describe("Sync history", () => {
  const plan: SyncPlan = {
    repository_id: REPO_ID,
    settings: settings(),
    base_branch: "dev",
    base_ref: "refs/remotes/origin/dev",
    base_sha: "fedcba9876543210",
    strategy: "rebase",
    branches: [
      { branch: "ai/ada/two", worktree_id: null, worktree_path: null, employee_id: EMP_ADA, task_id: null, pr_number: 12, head: null, remote_head: null, class: { class: "conflicts", files: ["src/net.rs"] }, push: { kind: "force_with_lease", expected: "abc" } },
    ],
    work_branch_sync: { class: "fast_forward", from: "1111111aaaa", to: "2222222bbbb", push_to_fork: false },
    stale_branches: [],
    generated_at: "2026-12-18T10:00:00Z",
  };

  it("shows the dry run and the history with outcomes", () => {
    const html = renderToStaticMarkup(createElement(SyncBody, { api: pendingApi, view: view(), employees: EMPLOYEES, runs: [RUN], onRun: noop, initialPreview: plan }));
    expect(buttonTag(html, "Preview sync now")).not.toContain("disabled");
    expect(buttonTag(html, "Sync now")).not.toContain("disabled");
    expect(html).toContain("Likely conflicts");
    expect(html).toContain("protected force-push");
    expect(html).toContain("Nothing has changed. This is a preview.");
    expect(html).toContain("1 updated");
    expect(html).toContain("1 handed over");
    expect(html).toContain("1 problems");
    expect(html).toContain("Rebased and pushed");
    expect(html).toContain("Conflicts in src/net.rs");
  });

  it("cannot sync a repository without a clone", () => {
    const html = renderToStaticMarkup(createElement(SyncBody, { api: pendingApi, view: SECOND, employees: EMPLOYEES, runs: [], onRun: noop }));
    expect(buttonTag(html, "Sync now")).toContain("disabled");
    expect(html).toContain("No syncs yet");
  });
});

describe("Connect a repository", () => {
  const account: GitAccount = {
    id: "acc-1",
    provider: "github",
    display_name: "GitHub",
    auth_kind: "personal_access_token",
    base_url: null,
    login: "someone",
    has_token: true,
    enabled: true,
    created_at: "2026-12-01T00:00:00Z",
    updated_at: "2026-12-01T00:00:00Z",
  };

  it("asks for an account first when none can be used", () => {
    const html = renderToStaticMarkup(createElement(ConnectForm, { api: pendingApi, accounts: [{ ...account, has_token: false }], onClose: noop, onConnected: noop }));
    expect(html).toContain("No git account yet");
  });

  it("asks for account, repository and clone folder", () => {
    const html = renderToStaticMarkup(createElement(ConnectForm, { api: pendingApi, accounts: [account], onClose: noop, onConnected: noop }));
    expect(html).toContain("GitHub (someone)");
    expect(html).toContain('placeholder="owner/name"');
    expect(html).toContain("Folder on this computer");
    expect(buttonTag(html, "Connect and download")).not.toContain("disabled");
    // No place is filled in for the owner.
    expect(html).toContain("Choose a place…");
    expect(html).not.toContain('value="C:');
  });
});

describe("Removing a repository from the app", () => {
  it("is in its settings, and says that nothing is deleted before it happens", () => {
    const html = renderToStaticMarkup(createElement(SettingsTab, { api: pendingApi, view: view(), employees: EMPLOYEES, onChanged: noop, onCompany: noop, onForgotten: noop }));
    expect(buttonTag(html, "Remove from the app")).not.toContain("disabled");
    expect(html).toContain("Your folder and everything on GitHub stay");
    const facts = renderToStaticMarkup(createElement(ForgetFacts));
    expect(facts).toContain("Nothing is deleted on this computer or on GitHub");
    expect(facts).toContain("choose an empty folder");
  });

  it("names the work that has to end first", () => {
    const html = renderToStaticMarkup(createElement(MemoryRouter, null, createElement(ForgetHeld, { held: [{ task_id: "t9", title: "Fix the menu" }] })));
    expect(html).toContain('href="/tasks/t9"');
    expect(html).toContain("Finish or cancel these tasks first");
  });
});

describe("the folder a repository is downloaded to", () => {
  it("is shown in full, and that it is made", () => {
    const html = renderToStaticMarkup(createElement(CloneFolder, { value: "D:\\Work\\shop", name: "shop", onChange: noop }));
    expect(html).toContain("The code goes into D:\\Work\\shop. This folder is made if it is not there yet.");
  });
});

describe("Which company works in a repository", () => {
  const COMPANIES: CompanyRef[] = [
    { id: "company-1", name: "Acme", projects: [{ id: "project-1", name: "Website" }] },
    { id: "company-2", name: "Globex", projects: [] },
  ];
  const form = (over: Partial<RepoSyncView>) => renderToStaticMarkup(createElement(RepoCompanyForm, { api: pendingApi, view: view(over), companies: COMPANIES, onSaved: noop }));

  it("opens the repository nobody was chosen for and asks", () => {
    const html = body([view(), { ...SECOND, company_id: null }]);
    expect(html).toContain("<h2>example/tools</h2>");
    expect(html.match(/Which company works on this\?/g)).toHaveLength(2);
    expect(body([view()])).not.toContain("Which company works on this?");
  });

  it("guesses no company and cannot be saved without one", () => {
    const html = form({ company_id: null });
    expect(html).toContain('<option value="" selected="">Choose a company</option>');
    expect(html).not.toContain(">Project<");
    expect(buttonTag(html, "Save")).toContain('disabled=""');
  });

  it("shows the company and its projects once chosen", () => {
    const html = form({ company_id: "company-1", project_id: "project-1" });
    expect(html).toContain('<option value="company-1" selected="">Acme</option>');
    expect(html).toContain('<option value="project-1" selected="">Website</option>');
  });

  it("names the work that keeps it where it is", () => {
    const html = renderToStaticMarkup(createElement(MemoryRouter, null, createElement(CompanyHeld, { held: [{ task_id: "task-1", title: "Fix the login" }] })));
    expect(html).toContain("This repository cannot move yet");
    expect(html).toContain('<a href="/tasks/task-1"');
  });

  it("is asked when connecting only if there is something to choose", () => {
    const account: GitAccount = { id: "a", provider: "github", display_name: "GitHub", auth_kind: "personal_access_token", base_url: null, login: "someone", has_token: true, enabled: true, created_at: "2026-12-01T00:00:00Z", updated_at: "2026-12-01T00:00:00Z" };
    const connect = (companies: CompanyRef[]) => renderToStaticMarkup(createElement(ConnectForm, { api: pendingApi, accounts: [account], companies, onClose: noop, onConnected: noop }));
    expect(connect(COMPANIES)).toContain("Choose a company");
    expect(connect([COMPANIES[1]!])).not.toContain("Choose a company");
    // The only company is chosen already, but its projects can be.
    expect(connect([COMPANIES[0]!])).toContain('<option value="company-1" selected="">Acme</option>');
  });
});
