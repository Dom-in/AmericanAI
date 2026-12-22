/** The checklist rendered from data: every step missing, held and done, with its one button. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import type { GuideBlocker, GuideProblem, GuideStepId, PullRequestGuide } from "@/lib/api-pull-request-guide";
import en from "@/lib/i18n/locales/en/prGuide";
import { GuideLink } from "./GuideLink";
import { GuideView } from "./GuideView";
import { ANOTHER, WORDS, guideFor, httpsUrl } from "./logic";

// The picked company is read in the browser only.
vi.mock("@/lib/company", () => ({ useCurrentCompany: () => ({ select: () => {} }) }));

const ORDER: GuideStepId[] = ["git", "github", "repository", "company", "employee", "finish", "task", "pull_request"];
const AT = "2026-12-21T10:00:00Z";
const ACCOUNT: NonNullable<PullRequestGuide["account"]> = { id: "a1", provider: "github", display_name: "example", auth_kind: "personal_access_token", base_url: null, login: "example", has_token: true, enabled: true, created_at: AT, updated_at: AT };

const PREPARED: NonNullable<PullRequestGuide["prepared"]> = {
  id: "p1",
  repository_id: "r1",
  repository: "example/shop",
  branch: "ai/ada/hello",
  task_id: "t1",
  employee_id: "e1",
  employee: "Ada",
  base_branch: "dev",
  head_commit: "a".repeat(40),
  title: "Fix the typos",
  body: "What changed",
  files: [{ path: "README.md", added: 1, deleted: 1 }],
  state: "ready",
  problem: null,
  pr_number: null,
  pr_url: null,
  created_at: AT,
  updated_at: AT,
  tracked: false,
  merged: false,
  closed: false,
};

/** Done up to `current`, where `problem` stands. */
function guide(current: GuideStepId | null, problem: GuideProblem | null, over: Partial<PullRequestGuide> = {}): PullRequestGuide {
  const at = current ? ORDER.indexOf(current) : ORDER.length;
  return {
    steps: ORDER.map((id, i) => ({ id, done: i < at, problem: i === at ? problem : null })),
    current,
    stopped: false,
    account: at > 1 ? ACCOUNT : null,
    missing_rights: [],
    rights_unsure: false,
    repositories: [{ id: "r1", name: "example/shop", company_id: "c1", project_id: null, work_branch: "dev", local_path: "D:\\Code\\shop", opened: false }],
    repository: "r1",
    employees: [{ id: "e1", name: "Ada", title: "Developer", app: "Claude Code", blocker: null }],
    finish: { repository_id: "r1", repository: "example/shop", opens_itself: false, chosen: true, chosen_at: AT, selected: true, has_account: true, work_branch: "dev" },
    task: null,
    prepared: null,
    pull_request: null,
    ...over,
  };
}

const render = (el: ReturnType<typeof createElement>) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, el)));
const view = (g: PullRequestGuide) => render(createElement(GuideView, { guide: g, onRefresh: async () => {}, onFollow: () => {} }));
const blocked = (blocker: GuideBlocker) => view(guide("employee", "nobody_ready", { employees: [{ id: "e1", name: "Ada", title: "Developer", app: "Claude Code", blocker }] }));
const none = { repositories: [], repository: null };
const task = (over: Partial<NonNullable<PullRequestGuide["task"]>> = {}) => ({ task: { id: "t1", title: "Fix the typos", company_id: "c1", assignee: "e1", run_id: null, working: false, error: null, ...over } });
const primaries = (html: string) => (html.match(/btn-primary/g) ?? []).length;

describe("the checklist", () => {
  it("is an ordered list with one open step, said in words and not only by its mark", () => {
    const html = view(guide("company", "no_company"));
    expect(html).toContain("<ol");
    expect(html.match(/aria-current="step"/g)).toHaveLength(1);
    expect(html).toMatch(/aria-current="step"[^]*Choose the company<span class="sr-only"> \(next\)/);
    expect(html.match(/\(done\)/g)).toHaveLength(3);
    expect(html.match(/\(later\)/g)).toHaveLength(4);
    // The heading takes the focus when its step opens.
    expect(html).toMatch(/<h2 id="guide-company" tabindex="-1">/i);
  });

  it("explains each word a newcomer may not know in one sentence", () => {
    for (const w of WORDS) expect(en[`means.${w}`].match(/\.(\s|$)/g), w).toHaveLength(1);
  });

  it("says what finished steps are now, and that a right could not be checked", () => {
    const html = view(guide("task", "no_task", { rights_unsure: true }));
    expect(html).toContain("Connected as example. Not every right could be checked.");
    expect(html).toContain("example/shop · D:\\Code\\shop");
    expect(html).toContain("Ready: Ada");
    expect(html).toContain("Prepares pull requests, you open them");
  });

  const cases: [string, PullRequestGuide, string][] = [
    ["GitHub is not connected", guide("github", "not_connected", none), "Connect GitHub</span></button>"],
    ["the token was never checked", guide("github", "not_checked", { ...none, account: ACCOUNT }), "Check access"],
    ["the token reaches nothing", guide("github", "nothing_reachable", { ...none, account: ACCOUNT }), "Check access"],
    ["no repository is chosen", guide("repository", "no_repository", none), "Connect a repository"],
    ["the repository is not downloaded", guide("repository", "not_downloaded"), "Download example/shop"],
    ["the folder is gone", guide("repository", "folder_gone"), "Download example/shop"],
    ["there is no company", guide("company", "no_company"), 'href="/companies/new"'],
    ["nobody is hired", guide("employee", "nobody_hired"), 'href="/employees"'],
    ["employees may not work there", guide("employee", "closed_to_employees"), "Let employees work here"],
    ["employees may not make branches", guide("employee", "no_new_branches"), "Allow branches for tasks"],
    ["nobody chose how work comes back", guide("finish", "not_chosen"), "Save"],
    ["there is no task", guide("task", "no_task"), "Give the task and start"],
    ["the pull request is ready", guide("pull_request", "ready_to_open", { prepared: PREPARED }), "Open pull request"],
  ];
  it.each(cases)("has one main button when %s", (_, g, button) => {
    const html = view(g);
    expect(html).toContain(button);
    expect(primaries(html)).toBe(1);
  });

  it("names the missing rights, and offers a new token when GitHub refuses the old one", () => {
    expect(view(guide("github", "rights_missing", { account: ACCOUNT, missing_rights: ["pull_requests"] }))).toContain("Missing: Open pull requests.");
    const refused = view(guide("github", "token_refused", { account: ACCOUNT }));
    expect(refused).toMatch(/btn-primary[^>]*><span>Replace token/);
  });

  it("picks preparing until the owner chooses, and never merging", () => {
    const html = view(guide("finish", "not_chosen"));
    expect(html).toMatch(/is-picked"><input[^>]*checked=""[^>]*><span class="cell-stack"><span>Prepare it and let me open it/);
    expect(html).toContain("It never merges.");
  });

  it("says for each employee what stands in the way and leads to what helps", () => {
    expect(blocked("no_code_tools")).toContain('href="/permissions?employee=e1"');
    expect(blocked("no_ai")).toContain('href="/connect-ai/e1"');
    expect(blocked("paused")).toContain('href="/employees/e1"');
    for (const b of ["app_missing", "app_signed_out", "app_off"] as const) expect(blocked(b)).toContain('href="/external-agents"');
  });

  it("says what a permission gives before its button", () => {
    const allow = blocked("app_not_allowed");
    expect(allow.indexOf("agent apps set up on this computer")).toBeGreaterThan(-1);
    expect(allow.indexOf("agent apps set up on this computer")).toBeLessThan(allow.indexOf("Allow agent apps for Ada"));
    expect(allow).toContain("it is allowed there too");
    const files = blocked("files_not_allowed");
    expect(files.indexOf("read and change files in the folders")).toBeGreaterThan(-1);
    expect(files.indexOf("read and change files in the folders")).toBeLessThan(files.indexOf("Allow Ada to change files"));
    expect(files).toContain("changes your company&#x27;s rules");
    const trust = blocked("repository_not_trusted");
    expect(trust.indexOf("Only trust code")).toBeGreaterThan(-1);
    expect(trust.indexOf("Only trust code")).toBeLessThan(trust.indexOf("I trust example/shop"));
  });

  it("shows who works, offers the start again with the reason, and another task when nothing changed", () => {
    expect(view(guide("task", null, task({ working: true })))).toContain("Ada is working on “Fix the typos”");
    const waiting = view(guide("task", "task_not_started", task({ error: "The limit is reached" })));
    expect(waiting).toContain("Start the task");
    expect(waiting).toContain("The limit is reached");
    const empty = view(guide("task", "task_without_changes", task()));
    expect(empty).toContain("there is nothing to propose");
    expect(empty).toContain("Give the task and start");
    expect(empty).toContain('href="/tasks/t1"');
  });

  it("shows the reason when the rules refuse the work", () => {
    const html = view(guide("pull_request", "refused", { prepared: { ...PREPARED, state: "blocked", problem: "contains a password" } }));
    expect(html).toContain("contains a password");
    expect(html).toContain("Send the task back");
  });

  it("ends with the real pull request and its link, and the way to another repository", () => {
    const pr = { number: 7, url: "https://github.com/example/shop/pull/7", title: "Fix the typos", state: "open" as const };
    const html = view(guide(null, null, { pull_request: pr, ...task() }));
    expect(html).toContain('href="https://github.com/example/shop/pull/7"');
    expect(html).toContain("Pull request #7 is open on GitHub");
    expect(html).toContain("Set up another repository");
    expect(html).not.toContain('aria-current="step"');
    // An address that is no web address is not a link.
    expect(view(guide(null, null, { pull_request: { ...pr, url: "javascript:alert(1)" } }))).not.toContain("javascript:");
  });

  it("keeps the pull request in view when an earlier step is undone", () => {
    const pr = { number: 7, url: null, title: null, state: "merged" as const };
    const html = view(guide("repository", "folder_gone", { pull_request: pr }));
    expect(html).toContain("Pull request #7 was taken over into the code");
    expect(html).toContain("Download example/shop");
  });

  it("is offered as a plain link and follows the repository in the address", () => {
    expect(render(createElement(GuideLink, { intro: "New to this?" }))).toContain('href="/repositories/guide"');
    expect([guideFor(null), guideFor(ANOTHER), guideFor("r1")]).toEqual(["latest", "another", { repository: "r1" }]);
    expect(httpsUrl("http://example.test")).toBeNull();
  });
});
