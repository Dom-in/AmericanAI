import sshAddresses from "../../../../../crates/aai-git/src/local/ssh_addresses.json?raw";
import { describe, expect, it } from "vitest";
import { EMP_ADA, RUN, SETUP, branch, ci, settings, stale, step, view } from "./fixtures.test-data";
import {
  DEFAULT_BRANCH_PATTERN,
  agentBranchRows,
  applySettings,
  attemptsLabel,
  canInstall,
  branchClassLabel,
  ciBadge,
  cleanupCandidates,
  cleanupEligibility,
  commitStyleLabel,
  diffSettings,
  diskGuardTripped,
  employeeName,
  formatInterval,
  isConflict,
  isEmptyPatch,
  isGitSafe,
  keepUpToDateBlocked,
  languagesOf,
  missingLabel,
  missingPrereqs,
  moveStep,
  newStep,
  nextStepId,
  outcomeLabel,
  parseRepoInput,
  patternPreview,
  prereqLabel,
  removeStep,
  sameBuild,
  renderPattern,
  runSummary,
  sanitizeBranch,
  selectionPatch,
  slugify,
  suggestClonePath,
  syncHealth,
  targetBranch,
  updateStep,
  validateBuild,
  validateClonePath,
  validateFixAttempts,
  validateInterval,
  validateMode,
  isSshRemote,
  validatePattern,
  validatePlan,
  validateUpstreamRemote,
  workBranchPatch,
  validateWorkBranch,
  workBranchConfirmation,
  type BranchVars,
} from "./logic";

// The same vars as aai-reposync's branches.rs tests, so these expectations are the backend's.
const vars = (title: string): BranchVars => ({ employee: "Ada Lovelace", task_id: "0195d2c8-7a3b-7c4d-8e9f-0123456789ab", task_title: title });
const rendered = (pattern: string, title: string) => {
  const r = renderPattern(pattern, vars(title));
  return r.ok ? r.name : `ERR: ${r.error}`;
};

describe("branch names (mirror of aai-reposync)", () => {
  it("slugifies like aai-git", () => {
    expect(slugify("  Hello,   World!  ", 40)).toBe("hello-world");
    expect(slugify("abcdefghij", 4)).toBe("abcd");
    expect(slugify("!!!", 10)).toBe("");
  });

  it("renders the default pattern and prefixes", () => {
    expect(rendered(DEFAULT_BRANCH_PATTERN, "Fix: login fails on Safari!")).toBe("ai/ada-lovelace/fix-login-fails-on-safari");
    expect(rendered("dom/{task-id}-{task-slug}", "Fix: login fails on Safari!")).toBe("dom/456789ab-fix-login-fails-on-safari");
    expect(rendered("ai/{task-slug}/{task-id}", "!!!")).toBe("ai/456789ab");
  });

  it("validates patterns", () => {
    expect(validatePattern("ai/{employee}/{task-slug}")).toBeNull();
    expect(validatePattern("dom/{task-slug}")).toBeNull();
    expect(validatePattern("ai/{employee}")).toMatch(/task-slug/);
    expect(validatePattern("ai/{nope}/{task-slug}")).toMatch(/\{nope\} is not a variable/);
    expect(validatePattern("ai/{task-id}/{employee")).toMatch(/not closed/);
    expect(validatePattern("ai/{task-id}}")).toMatch(/without a matching/);
    expect(validatePattern("-x/../{task-slug}")).toMatch(/not git-safe/);
    expect(validatePattern("")).toMatch(/1 to 120/);
    expect(validatePattern(`${"a".repeat(120)}{task-id}`)).toMatch(/1 to 120/);
  });

  it("previews a sample name or the problem", () => {
    expect(patternPreview("ai/{employee}/{task-slug}")).toEqual({ name: "ai/ada-lovelace/fix-the-login-form", error: null });
    expect(patternPreview("  dom/{task-id}  ")).toEqual({ name: "dom/456789ab", error: null });
    const bad = patternPreview("ai/{employee}");
    expect(bad.name).toBeNull();
    expect(bad.error).toBeTruthy();
  });

  it("cannot produce unsafe names from hostile titles", () => {
    const n = rendered("ai/{task-slug}", "--upload-pack=evil ../../x");
    expect(isGitSafe(n) && !n.includes("..") && !n.startsWith("-")).toBe(true);
    expect(rendered("ai/{employee}/{task-slug}/{task-id}", "word ".repeat(80)).length).toBeLessThanOrEqual(100);
  });

  it("sanitizes like aai-git", () => {
    expect(sanitizeBranch("feature/a b")).toBe("feature/a-b");
    expect(sanitizeBranch("x.lock")).toBe("x");
    expect(sanitizeBranch("///")).toBeNull();
    expect(sanitizeBranch("HEAD")).toBeNull();
    expect(isGitSafe("dev")).toBe(true);
    expect(isGitSafe("dev/next")).toBe(true);
    expect(isGitSafe("-dev")).toBe(false);
  });

  it("validates work branches", () => {
    expect(validateWorkBranch("dev")).toBeNull();
    expect(validateWorkBranch("dev/**")).toMatch(/pattern/);
    expect(validateWorkBranch(" ")).toMatch(/Choose/);
    expect(validateWorkBranch("a b")).toMatch(/not a branch name/);
  });
});

describe("settings", () => {
  it("bounds the interval", () => {
    expect(validateInterval(60)).toBeNull();
    expect(validateInterval(86_400)).toBeNull();
    expect(validateInterval(59)).not.toBeNull();
    expect(validateInterval(86_401)).not.toBeNull();
    expect(validateInterval(90.5)).not.toBeNull();
    expect(formatInterval(300)).toBe("Every 5 minutes");
    expect(formatInterval(7200)).toBe("Every 2 hours");
    expect(formatInterval(120)).toBe("Every 2 minutes");
  });

  it("checks the fork remote", () => {
    expect(validateUpstreamRemote("upstream")).toBeNull();
    expect(validateUpstreamRemote("origin")).toMatch(/origin/);
    expect(validateUpstreamRemote("-x")).not.toBeNull();
    expect(validateMode({ mode: "direct" })).toBeNull();
    expect(validateMode({ mode: "fork", upstream_remote: "upstream", upstream_url: "https://github.com/a/b.git" })).toBeNull();
    expect(validateMode({ mode: "fork", upstream_remote: "upstream", upstream_url: "ftp://x" })).toMatch(/https/);
    expect(validateMode({ mode: "fork", upstream_remote: "upstream", upstream_url: " https://github.com/a/b.git" })).toMatch(/https/);
    expect(validateMode({ mode: "fork", upstream_remote: "upstream", upstream_url: "https://github.com/a/b.git\n" })).toMatch(/https/);
    for (const url of ["git@github.com:a/b.git", "ssh://git@github.com/a/b.git", "git+ssh://host/a/b"]) {
      expect(validateMode({ mode: "fork", upstream_remote: "upstream", upstream_url: url })).toBe(
        "AmericanAI cannot use ssh addresses. Use the https address (like https://github.com/owner/name.git) and connect a git account with a token.",
      );
    }
  });

  it("explains why Keep up to date is unavailable", () => {
    expect(keepUpToDateBlocked(view())).toBeNull();
    expect(keepUpToDateBlocked(view({ has_local_clone: false }))).toMatch(/copy on this computer/);
    expect(keepUpToDateBlocked(view({ settings: settings({ selected_for_agents: false }) }))).toMatch(/Allow employees/);
  });

  it("deselecting also stops keeping up to date", () => {
    expect(selectionPatch(false, view())).toEqual({ selected_for_agents: false, keep_up_to_date: false });
    expect(selectionPatch(false, view({ settings: settings({ keep_up_to_date: false }) }))).toEqual({ selected_for_agents: false });
    expect(selectionPatch(true, view())).toEqual({ selected_for_agents: true });
  });

  it("sends only changed fields", () => {
    const before = settings();
    expect(isEmptyPatch(diffSettings(before, { strategy: "rebase", branch_pattern: " ai/{employee}/{task-slug} ", mode: { mode: "direct" } }))).toBe(true);
    expect(diffSettings(before, { strategy: "merge", interval_seconds: 300, allow_new_branches: false })).toEqual({ strategy: "merge", allow_new_branches: false });
    expect(diffSettings(before, { mode: { mode: "fork", upstream_remote: "upstream", upstream_url: null } })).toEqual({ mode: { mode: "fork", upstream_remote: "upstream", upstream_url: null } });
  });

  it("never sends null for the work branch: the default branch is sent as an empty string", () => {
    expect(workBranchPatch("main", "main")).toEqual({ work_branch: "" });
    expect(workBranchPatch("dev", "main")).toEqual({ work_branch: "dev" });
    expect(JSON.stringify(workBranchPatch("main", "main"))).not.toContain("null");
  });

  it("applies saved settings to the row", () => {
    const after = settings({ work_branch: null });
    expect(applySettings(view(), after).work_branch).toBe("main");
  });
});

describe("work-branch confirmation", () => {
  const preview = (over = {}) => ({ repository_id: "r", from: "dev", to: "dev-next", exists_on_remote: true, open_on_previous: [branch("ai/a/1", 5), branch("ai/a/2", null)], ...over });

  it("always asks, and lists the open work that stays behind", () => {
    const c = workBranchConfirmation(preview());
    expect(c.allowed).toBe(true);
    expect(c.needsConfirmation).toBe(true);
    expect(c.affectedPrs).toBe(1);
    expect(c.affected).toHaveLength(2);
    expect(c.summary).toContain("1 open pull request and 1 branch without a PR stay on dev");
  });

  it("asks even with nothing open", () => {
    const c = workBranchConfirmation(preview({ open_on_previous: [] }));
    expect(c.needsConfirmation).toBe(true);
    expect(c.summary).toContain("No agent work is open on dev");
  });

  it("blocks a branch missing on the remote, a pattern, or no change", () => {
    expect(workBranchConfirmation(preview({ exists_on_remote: false })).blocker).toMatch(/does not exist/);
    expect(workBranchConfirmation(preview({ to: "dev/*" })).allowed).toBe(false);
    expect(workBranchConfirmation(preview({ to: "dev" })).allowed).toBe(false);
  });
});

describe("CI badges", () => {
  it("maps every state", () => {
    expect(ciBadge("passed").kind).toBe("passing");
    expect(ciBadge("failed").kind).toBe("failing");
    expect(ciBadge("pending").kind).toBe("running");
    expect(ciBadge("cancelled").kind).toBe("cancelled");
    expect(ciBadge("infrastructure").kind).toBe("infrastructure");
    expect(ciBadge("action_required").kind).toBe("action_required");
    expect(ciBadge("none").kind).toBe("no_ci");
    // Green as far as it could be read is not "passing".
    expect(ciBadge("partly_read")).toMatchObject({ kind: "partly_read", tone: "warn", label: "Some checks not read" });
    expect(ciBadge("unknown").kind).toBe("not_checked");
    expect(ciBadge(null).kind).toBe("not_checked");
    expect(ciBadge("failed").tone).toBe("danger");
  });

  it("labels attempts", () => {
    expect(attemptsLabel(ci(1))).toBeNull();
    expect(attemptsLabel(ci(1, { attempts: 1 }))).toEqual({ text: "Fix attempt 1 of 3", tone: "neutral" });
    expect(attemptsLabel(ci(1, { attempts: 3 }))?.tone).toBe("danger");
  });

  it("joins branches with CI, failing first, and marks other bases", () => {
    const rows = agentBranchRows(
      [branch("ai/a/ok", 1), branch("ai/a/bad", 2), branch("ai/a/nopr", null), branch("ai/a/old", 3, "main")],
      [ci(1), ci(2, { state: "failed" }), ci(3, { state: "pending", closed: true })],
      "dev",
    );
    expect(rows.map((r) => r.branch.branch)).toEqual(["ai/a/bad", "ai/a/old", "ai/a/ok", "ai/a/nopr"]);
    expect(rows[1]!.ci).toBeNull(); // closed statuses are ignored
    expect(rows[1]!.offBase).toBe(true);
    expect(rows[3]!.badge).toBeNull();
  });
});

describe("stale branches", () => {
  it("refuses branches still in use", () => {
    expect(cleanupEligibility(stale("a")).allowed).toBe(true);
    expect(cleanupEligibility(stale("b", { has_active_worktree: true })).reason).toMatch(/working copy/);
    expect(cleanupEligibility(stale("c", { on_remote: false, local: false })).allowed).toBe(false);
    expect(cleanupCandidates([stale("a"), stale("b", { has_active_worktree: true })])).toEqual(["a"]);
  });
});

describe("sync plans and runs", () => {
  it("labels classes and outcomes", () => {
    expect(branchClassLabel({ class: "conflicts", files: ["a.rs", "b.rs"] })).toEqual({ label: "Likely conflicts", tone: "warn", detail: "a.rs, b.rs" });
    expect(branchClassLabel({ class: "lease_mismatch", expected: "1234567890", found: "abcdefabcd" }).detail).toBe("Expected 1234567, found abcdefa.");
    expect(outcomeLabel({ outcome: "updated", how: "merged", head: "abc", pushed: false }).label).toBe("Merged");
    expect(outcomeLabel(RUN.outcomes[1]!.outcome)).toMatchObject({ label: "Employee asked to rebase", detail: "Conflicts in src/net.rs" });
  });

  it("summarises a run", () => {
    expect(runSummary(RUN)).toEqual({ updated: 1, asked: 1, problems: 1, other: 0 });
  });

  it("reports polling health", () => {
    expect(syncHealth(view()).tone).toBe("ok");
    expect(syncHealth(view({ state: { ...view().state, stopped_at: "2026-12-18T00:00:00Z", stopped_reason: "sign-in failed 3 times" } })).label).toBe("Checks stopped: sign-in failed 3 times");
    expect(syncHealth(view({ settings: settings({ selected_for_agents: false }) })).label).toBe("Employees do not work here");
  });

  it("explains failures of an ssh remote in plain words", () => {
    const plain = "Last check failed: this copy uses an ssh address, which AmericanAI cannot use. Use the https address and a git account with a token.";
    for (const error of ["git@github.com: Permission denied (publickey).\r\nfatal: Could not read from remote repository.", "Host key verification failed.", "ssh: connect to host github.com port 22: Connection refused"]) {
      const failing = syncHealth(view({ state: { ...view().state, consecutive_failures: 2, last_error: error } }));
      expect(failing).toEqual({ label: plain, tone: "warn" });
    }
    const stopped = syncHealth(view({ state: { ...view().state, stopped_at: "2026-12-18T00:00:00Z", stopped_reason: "Permission denied (publickey)" } }));
    expect(stopped).toEqual({ label: plain, tone: "danger" });
    // Other failures keep their own words.
    expect(syncHealth(view({ state: { ...view().state, consecutive_failures: 1, last_error: "HTTP 503" } })).label).toBe("Last check failed: HTTP 503");
  });

  it("recognises ssh addresses as aai-git does", () => {
    // The same file aai-git's test reads.
    const cases = JSON.parse(sshAddresses) as { ssh: string[]; not_ssh: string[] };
    expect(cases.ssh.length).toBeGreaterThan(10);
    for (const url of cases.ssh) expect([url, isSshRemote(url)]).toEqual([url, true]);
    for (const url of cases.not_ssh) expect([url, isSshRemote(url)]).toEqual([url, false]);
  });
});

describe("connect a repository", () => {
  it("parses owner/name and URLs", () => {
    expect(parseRepoInput("Vonsek/AmericasM")).toEqual({ owner: "Vonsek", name: "AmericasM" });
    expect(parseRepoInput("https://github.com/Vonsek/AmericasM.git")).toEqual({ owner: "Vonsek", name: "AmericasM" });
    expect(parseRepoInput("https://github.com/Vonsek/AmericasM/")).toEqual({ owner: "Vonsek", name: "AmericasM" });
    expect(parseRepoInput("git@github.com:Vonsek/AmericasM.git")).toEqual({ owner: "Vonsek", name: "AmericasM" });
    expect(parseRepoInput("Vonsek")).toBeNull();
    expect(parseRepoInput("a/b/c")).toBeNull();
    expect(parseRepoInput("../x")).toBeNull();
  });

  it("suggests and checks clone paths", () => {
    expect(suggestClonePath("C:\\Code\\", "AmericasM")).toBe("C:\\Code\\AmericasM");
    expect(suggestClonePath("/home/me/src", "x")).toBe("/home/me/src/x");
    expect(validateClonePath("C:\\Code\\AmericasM")).toBeNull();
    expect(validateClonePath("Code\\x")).toMatch(/full path/);
    expect(validateClonePath("C:\\Code\\..\\x")).toMatch(/\.\./);
  });
});

describe("check plan editing", () => {
  const steps = [step("check-1"), step("check-2"), step("check-3")];

  it("moves, updates and removes steps", () => {
    expect(moveStep(steps, 0, 2).map((s) => s.id)).toEqual(["check-2", "check-3", "check-1"]);
    expect(moveStep(steps, 0, 5).map((s) => s.id)).toEqual(["check-1", "check-2", "check-3"]);
    expect(updateStep(steps, "check-2", { enabled: false })[1]!.enabled).toBe(false);
    expect(removeStep(steps, "check-2").map((s) => s.id)).toEqual(["check-1", "check-3"]);
  });

  it("adds disabled steps with free ids", () => {
    expect(nextStepId(removeStep(steps, "check-2"))).toBe("check-4");
    expect(nextStepId([step("x")])).toBe("check-2");
    expect(nextStepId(steps)).toBe("check-4");
    const s = newStep(steps);
    expect(s).toMatchObject({ id: "check-4", enabled: false, sources: [] });
  });

  it("validates like CheckPlan::validate", () => {
    expect(validatePlan({ version: 1, steps })).toEqual({});
    const errs = validatePlan({
      version: 1,
      steps: [
        step("a", { command: " " }),
        step("b", { env: { "1BAD": "x" } }),
        step("c", { working_directory: "../out" }),
        step("c"),
        step("d", { trigger: { when: "paths_changed", globs: [] } }),
      ],
    });
    expect(errs.a).toMatch(/empty/);
    expect(errs.b).toMatch(/1BAD/);
    expect(errs.c).toMatch(/inside the repository|used twice/);
    expect(errs.d).toMatch(/path pattern/);
    expect(validatePlan({ version: 2, steps: [] })[""]).toMatch(/version 2/);
  });
});

describe("project setup", () => {
  const profile = SETUP.profile!;

  it("lists languages and the target branch with its source", () => {
    expect(languagesOf(profile.toolchains)).toEqual(["Rust", "C# / .NET", "Lua", "PowerShell"]);
    expect(targetBranch(profile)).toEqual({ branch: "dev", source: { file: "CONTRIBUTING.md", line: 12 } });
    expect(commitStyleLabel(profile.commit_convention)).toBe("Conventional commits: type(scope): what changed (scope expected)");
  });

  it("validates build settings like BuildSettings::validate and trips the disk guard", () => {
    expect(validateBuild(SETUP.build)).toEqual({});
    expect(validateBuild({ ...SETUP.build, target_dir: "builds", max_parallel_builds: 0, min_free_disk_gb: -1 })).toMatchObject({
      target_dir: expect.stringMatching(/full path/),
      max_parallel_builds: expect.any(String),
      min_free_disk_gb: expect.any(String),
    });
    // Both numbers are u32 in the backend.
    expect(validateBuild({ ...SETUP.build, min_free_disk_gb: 1.5 }).min_free_disk_gb).toBeDefined();
    expect(validateBuild({ ...SETUP.build, min_free_disk_gb: 4096 })).toEqual({});
    expect(validateBuild({ ...SETUP.build, min_free_disk_gb: 4097 }).min_free_disk_gb).toBeDefined();
    expect(validateBuild({ ...SETUP.build, target_dir: null })).toEqual({});
    expect(diskGuardTripped(SETUP.build, SETUP.free_disk_gb)).toBe(true);
    expect(diskGuardTripped(SETUP.build, null)).toBe(false);
    expect(sameBuild(SETUP.build, { ...SETUP.build, target_dir: ` ${SETUP.build.target_dir} ` })).toBe(true);
    expect(sameBuild(SETUP.build, { ...SETUP.build, max_parallel_builds: 3 })).toBe(false);
  });

  it("labels prerequisites and offers install only where a recipe exists", () => {
    expect(prereqLabel({ kind: "rust", toolchain: "stable", components: ["clippy"], targets: [] })).toBe("Rust stable (clippy)");
    expect(prereqLabel({ kind: "dotnet", version: null })).toBe(".NET SDK");
    const missing = missingPrereqs(SETUP.prereqs);
    expect(missing.map((m) => m.id)).toEqual(["dotnet-sdk-8", "rust-clippy"]);
    expect(missingPrereqs(null)).toEqual([]);
    expect(missingLabel(missing[0]!)).toBe(".NET 8 SDK 8.0.x is not installed");
    expect(missingLabel({ ...missing[0]!, found: "6.0.1" })).toBe(".NET 8 SDK: found 6.0.1, needs 8.0.x");
    expect(canInstall(missing[0]!)).toBe(true);
    expect(canInstall(missing[1]!)).toBe(false);
  });

  it("checks the CI fix-attempt cap and recognises a conflict", () => {
    expect(validateFixAttempts(3)).toBeNull();
    expect(validateFixAttempts(0)).not.toBeNull();
    expect(validateFixAttempts(11)).not.toBeNull();
    expect(validateFixAttempts(2.5)).not.toBeNull();
    expect(isConflict({ code: "conflict", message: "reload it" })).toBe(true);
    expect(isConflict(new Error("x"))).toBe(false);
  });

  it("names employees", () => {
    const names = new Map([[EMP_ADA, "Ada"]]);
    expect(employeeName(names, EMP_ADA)).toBe("Ada");
    expect(employeeName(names, "0123456789abcdef")).toBe("Employee 01234567");
    expect(employeeName(names, null)).toBe("No employee");
  });
});
