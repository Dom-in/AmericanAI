import { describe, expect, it } from "vitest";
import type { ProviderKind } from "./api";
import {
  isCheckableTask,
  onboardingProgress,
  parseCriteria,
  pickFirstEmployee,
  pickFirstTask,
  reviewPhase,
  suggestFirstTask,
  type AccountFacts,
  type EmployeeFacts,
  type ModelFacts,
  type OnboardingInput,
  type RunFacts,
  type TaskFacts,
} from "./onboarding";

const empty: OnboardingInput = { accounts: [], models: [], companies: [], tasks: [], runs: [] };

const account = (provider: ProviderKind, enabled = true): AccountFacts => ({ id: `acc-${provider}`, enabled, provider });
const model = (provider: ProviderKind, over: Partial<ModelFacts> = {}): ModelFacts => ({
  account_id: `acc-${provider}`,
  provider,
  local: provider === "ollama" || provider === "mock",
  available: true,
  account_enabled: true,
  overrides: {},
  ...over,
});
const task = (over: Partial<TaskFacts> = {}): TaskFacts => ({
  id: "t1",
  company: "c1",
  title: "Intro",
  assignee: "e1",
  status: "backlog",
  spec: { acceptance_criteria: ["Under 300 words"] },
  created_at: "2026-12-01T10:00:00Z",
  ...over,
});
const run = (over: Partial<RunFacts> = {}): RunFacts => ({ id: "r1", task_id: "t1", status: "working", executing: true, created_at: "2026-12-01T10:05:00Z", ...over });
const company = { id: "c1", name: "Acme" };

describe("onboardingProgress", () => {
  it("counts an agent app the owner signed in to, with no account at all", () => {
    const p = onboardingProgress({ ...empty, apps: ["Claude Code"], companies: [company] });
    expect(p.ai).toMatchObject({ done: true, mockOnly: false, usableModels: 0, apps: ["Claude Code"] });
    expect(p.current).toBe("task");
  });

  it("starts an empty store at step one", () => {
    const p = onboardingProgress(empty);
    expect(p.current).toBe("ai");
    expect(p.doneCount).toBe(0);
    expect(p.steps.map((s) => s.state)).toEqual(["current", "todo", "todo", "todo"]);
    expect(p.complete).toBe(false);
  });

  it("does not count an account as done until it lists a usable model", () => {
    const p = onboardingProgress({ ...empty, accounts: [account("open_ai")] });
    expect(p.ai.done).toBe(false);
    expect(p.ai.accountsWithoutModels).toBe(true);
    for (const m of [model("open_ai", { available: false }), model("open_ai", { account_enabled: false }), model("open_ai", { overrides: { disabled: true } })]) {
      expect(onboardingProgress({ ...empty, accounts: [account("open_ai")], models: [m] }).ai.done).toBe(false);
    }
    expect(onboardingProgress({ ...empty, accounts: [account("open_ai")], models: [model("open_ai")] }).ai.done).toBe(true);
  });

  it("splits models into local, cloud and mock, and flags a mock-only setup", () => {
    const mixed = onboardingProgress({ ...empty, accounts: [account("ollama"), account("open_ai"), account("mock")], models: [model("ollama"), model("open_ai"), model("open_ai"), model("mock")] });
    expect(mixed.ai).toMatchObject({ usableModels: 4, localModels: 1, cloudModels: 2, mockOnly: false });
    const mockOnly = onboardingProgress({ ...empty, accounts: [account("mock")], models: [model("mock")] });
    expect(mockOnly.ai).toMatchObject({ done: true, mockOnly: true, localModels: 0, cloudModels: 0 });
  });

  it("marks steps done from data even out of order, and points at the first missing one", () => {
    const p = onboardingProgress({ ...empty, companies: [company] });
    expect(p.steps.map((s) => s.state)).toEqual(["current", "done", "todo", "todo"]);
    expect(p.doneCount).toBe(1);
  });

  it("counts only assigned tasks with written criteria as the first task", () => {
    const base = { ...empty, accounts: [account("open_ai")], models: [model("open_ai")], companies: [company] };
    expect(onboardingProgress({ ...base, tasks: [task({ assignee: null })] }).task.done).toBe(false);
    expect(onboardingProgress({ ...base, tasks: [task({ spec: { acceptance_criteria: ["  "] } })] }).task.done).toBe(false);
    expect(onboardingProgress({ ...base, tasks: [task({ status: "cancelled" })] }).task.done).toBe(false);
    const p = onboardingProgress({ ...base, tasks: [task({ spec: { acceptance_criteria: ["a", "", "b"] } })] });
    expect(p.task).toMatchObject({ done: true, id: "t1", criteria: 2 });
    expect(p.current).toBe("review");
    expect(p.review.phase).toBe("not_started");
  });

  it("is complete only once the task has been reviewed and completed", () => {
    const base = { ...empty, accounts: [account("open_ai")], models: [model("open_ai")], companies: [company] };
    expect(onboardingProgress({ ...base, tasks: [task({ status: "reviewing" })] }).complete).toBe(false);
    const p = onboardingProgress({ ...base, tasks: [task({ status: "completed" })], runs: [run({ status: "completed", executing: false })] });
    expect(p.complete).toBe(true);
    expect(p.current).toBeNull();
    expect(p.doneCount).toBe(4);
    expect(p.review).toMatchObject({ done: true, phase: "reviewed", runId: "r1" });
  });
});

describe("reviewPhase", () => {
  it("follows the task status first", () => {
    expect(reviewPhase(null, [])).toBe("no_task");
    expect(reviewPhase(task({ status: "in_progress" }), [])).toBe("running");
    expect(reviewPhase(task({ status: "reviewing" }), [])).toBe("waiting_review");
    expect(reviewPhase(task({ status: "testing" }), [])).toBe("waiting_review");
    expect(reviewPhase(task({ status: "waiting" }), [])).toBe("needs_you");
    expect(reviewPhase(task({ status: "blocked" }), [])).toBe("needs_you");
    expect(reviewPhase(task({ status: "failed" }), [])).toBe("failed");
    expect(reviewPhase(task({ status: "completed" }), [])).toBe("reviewed");
  });

  it("uses the task's own runs when the status has not moved yet", () => {
    expect(reviewPhase(task({ status: "assigned" }), [])).toBe("not_started");
    expect(reviewPhase(task({ status: "assigned" }), [run()])).toBe("running");
    expect(reviewPhase(task({ status: "assigned" }), [run({ executing: false, status: "waiting_for_approval" })])).toBe("needs_you");
    expect(reviewPhase(task({ status: "assigned" }), [run({ task_id: "other" })])).toBe("not_started");
  });
});

describe("pickFirstTask", () => {
  it("follows the task furthest along, oldest first on a tie", () => {
    const older = task({ id: "a", created_at: "2026-12-01T00:00:00Z" });
    const newer = task({ id: "b", created_at: "2026-12-02T00:00:00Z" });
    expect(pickFirstTask([newer, older], [])?.id).toBe("a");
    expect(pickFirstTask([older, { ...newer, status: "reviewing" }], [])?.id).toBe("b");
    expect(pickFirstTask([older, newer], [run({ task_id: "b" })])?.id).toBe("b");
    expect(pickFirstTask([task({ assignee: null })], [])).toBeNull();
  });

  it("agrees with isCheckableTask", () => {
    expect(isCheckableTask(task())).toBe(true);
    expect(isCheckableTask(task({ spec: { acceptance_criteria: [] } }))).toBe(false);
  });
});

describe("pickFirstEmployee", () => {
  const e = (id: string, role_kind: EmployeeFacts["role_kind"], status: EmployeeFacts["status"] = "available"): EmployeeFacts => ({ id, name: id, title: id, role_kind, status });

  it("prefers an available specialist and skips people who cannot work", () => {
    expect(pickFirstEmployee([e("ceo", "ceo"), e("spec", "specialist"), e("mgr", "manager")])?.id).toBe("spec");
    expect(pickFirstEmployee([e("ceo", "ceo"), e("spec", "specialist", "retired")])?.id).toBe("ceo");
    expect(pickFirstEmployee([e("busy", "specialist", "working"), e("free", "specialist")])?.id).toBe("free");
    expect(pickFirstEmployee([e("x", "specialist", "suspended")])).toBeNull();
    expect(pickFirstEmployee([])).toBeNull();
  });
});

describe("suggestFirstTask and parseCriteria", () => {
  it("suggests a task named after the company, with criteria that can be checked by reading", () => {
    const s = suggestFirstTask({ name: "Acme", mission: "Sell rockets" });
    expect(s.title).toContain("Acme");
    expect(s.description).toContain("Sell rockets");
    expect(s.criteria.length).toBeGreaterThanOrEqual(2);
    expect(suggestFirstTask({ name: "  ", mission: null }).title).toContain("the company");
  });

  it("splits one criterion per line and drops list markers and blanks", () => {
    expect(parseCriteria("- one\n\n2) two\r\n  * three  \n4. four\n")).toEqual(["one", "two", "three", "four"]);
    expect(parseCriteria("   ")).toEqual([]);
  });
});
