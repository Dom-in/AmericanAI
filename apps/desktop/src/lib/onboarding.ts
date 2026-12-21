/**
 * First-run guide: which of the four getting-started steps are done.
 *
 * Every step is decided from backend data (accounts, models, companies, tasks,
 * runs), never from which buttons were pressed, so the guide stays truthful when
 * the owner does a step somewhere else in the app or undoes it later. The only
 * client-side state is whether the owner hid the guide, kept in local storage.
 */
import { useSyncExternalStore } from "react";
import type { AgentStatus, EmploymentStatus, ProviderKind, RoleKind, TaskStatus } from "./api";
import { localizeFields, t } from "./i18n";

export const ONBOARDING_STEPS = [
  { id: "ai", label: "Connect an AI account or a local model" },
  { id: "company", label: "Create your first company" },
  { id: "task", label: "Give an employee a small, checkable task" },
  { id: "review", label: "Watch it run and review the evidence" },
] as const;
for (const step of ONBOARDING_STEPS) localizeFields(step, `onboarding.step.${step.id}`, ["label"]);

export type StepId = (typeof ONBOARDING_STEPS)[number]["id"];
export type StepState = "done" | "current" | "todo";

/** The fields of each backend record the guide reads. Full records satisfy these. */
export interface AccountFacts {
  id: string;
  enabled: boolean;
  provider: ProviderKind;
}
export interface ModelFacts {
  account_id: string;
  provider: ProviderKind;
  local: boolean;
  available: boolean;
  account_enabled: boolean;
  overrides: { disabled?: boolean };
}
export interface CompanyFacts {
  id: string;
  name: string;
}
export interface TaskFacts {
  id: string;
  company: string;
  title: string;
  assignee: string | null;
  status: TaskStatus;
  spec: { acceptance_criteria: readonly string[] };
  created_at: string;
}
export interface RunFacts {
  id: string;
  task_id: string | null;
  status: AgentStatus;
  executing: boolean;
  created_at: string;
}

export interface OnboardingInput {
  accounts: readonly AccountFacts[];
  models: readonly ModelFacts[];
  companies: readonly CompanyFacts[];
  tasks: readonly TaskFacts[];
  runs: readonly RunFacts[];
  /** Agent apps the owner signed in to: employees work through them without an account. */
  apps?: readonly string[];
}

/** Where the first checkable task stands. */
export type ReviewPhase =
  | "no_task"
  /** Created but no employee has started on it. */
  | "not_started"
  | "running"
  /** Waiting for an approval, blocked or paused: something needs the owner. */
  | "needs_you"
  /** The employee finished; the owner has to review the evidence. */
  | "waiting_review"
  | "reviewed"
  | "failed";

export interface OnboardingProgress {
  ai: {
    done: boolean;
    usableModels: number;
    localModels: number;
    cloudModels: number;
    /** Every usable model comes from the in-app mock provider, whose replies are scripted, not AI. */
    mockOnly: boolean;
    /** Accounts exist, but none lists a usable model. */
    accountsWithoutModels: boolean;
    /** Signed-in agent apps, when they are what the employees think with. */
    apps: readonly string[];
  };
  company: { done: boolean; id: string | null; name: string | null };
  task: { done: boolean; id: string | null; title: string | null; companyId: string | null; assignee: string | null; criteria: number };
  review: { done: boolean; phase: ReviewPhase; runId: string | null; status: TaskStatus | null };
  steps: { id: StepId; label: string; state: StepState }[];
  /** The first step not yet done, or `null` when all are. */
  current: StepId | null;
  doneCount: number;
  complete: boolean;
}

const usable = (m: ModelFacts) => m.available && m.account_enabled && !m.overrides.disabled;

/** A task the guide counts: assigned to someone and with at least one written acceptance criterion. */
export function isCheckableTask(t: TaskFacts): boolean {
  return t.assignee !== null && t.status !== "cancelled" && t.spec.acceptance_criteria.some((c) => c.trim() !== "");
}

const PHASE_RANK: Record<ReviewPhase, number> = { reviewed: 6, waiting_review: 5, needs_you: 4, running: 3, failed: 2, not_started: 1, no_task: 0 };

export function reviewPhase(task: TaskFacts | null, runs: readonly RunFacts[]): ReviewPhase {
  if (!task) return "no_task";
  const own = runs.filter((r) => r.task_id === task.id);
  switch (task.status) {
    case "completed":
      return "reviewed";
    case "reviewing":
    case "testing":
      return "waiting_review";
    case "failed":
      return "failed";
    case "waiting":
    case "blocked":
    case "paused":
      return "needs_you";
    case "in_progress":
      return "running";
    case "cancelled":
      return "no_task";
    default:
      if (own.some((r) => r.executing)) return "running";
      if (own.some((r) => r.status === "waiting_for_approval")) return "needs_you";
      return "not_started";
  }
}

/** The most recent run of a task, if the list holds one. */
export function latestRun(taskId: string, runs: readonly RunFacts[]): RunFacts | null {
  return runs.filter((r) => r.task_id === taskId).reduce<RunFacts | null>((best, r) => (best === null || r.created_at > best.created_at ? r : best), null);
}

/**
 * The task the guide follows: of the checkable tasks, the one furthest along
 * (reviewed beats waiting for review beats running...), oldest first on a tie.
 */
export function pickFirstTask(tasks: readonly TaskFacts[], runs: readonly RunFacts[]): TaskFacts | null {
  let best: { task: TaskFacts; rank: number } | null = null;
  for (const task of tasks) {
    if (!isCheckableTask(task)) continue;
    const rank = PHASE_RANK[reviewPhase(task, runs)];
    if (best === null || rank > best.rank || (rank === best.rank && task.created_at < best.task.created_at)) best = { task, rank };
  }
  return best?.task ?? null;
}

export function onboardingProgress(input: OnboardingInput): OnboardingProgress {
  const models = input.models.filter(usable);
  const mock = models.filter((m) => m.provider === "mock").length;
  const local = models.filter((m) => m.local && m.provider !== "mock").length;
  const cloud = models.length - mock - local;
  const apps = input.apps ?? [];
  const aiDone = models.length > 0 || apps.length > 0;

  const company = input.companies[0] ?? null;
  const task = pickFirstTask(input.tasks, input.runs);
  const phase = reviewPhase(task, input.runs);
  const run = task ? latestRun(task.id, input.runs) : null;

  const done: Record<StepId, boolean> = { ai: aiDone, company: company !== null, task: task !== null, review: phase === "reviewed" };
  const current = ONBOARDING_STEPS.find((s) => !done[s.id])?.id ?? null;
  const steps = ONBOARDING_STEPS.map((s) => ({ id: s.id, label: s.label, state: (done[s.id] ? "done" : s.id === current ? "current" : "todo") as StepState }));
  const doneCount = steps.filter((s) => s.state === "done").length;

  return {
    ai: {
      done: aiDone,
      usableModels: models.length,
      localModels: local,
      cloudModels: cloud,
      mockOnly: mock > 0 && mock === models.length && apps.length === 0,
      accountsWithoutModels: input.accounts.length > 0 && !aiDone,
      apps,
    },
    company: { done: company !== null, id: company?.id ?? null, name: company?.name ?? null },
    task: {
      done: task !== null,
      id: task?.id ?? null,
      title: task?.title ?? null,
      companyId: task?.company ?? null,
      assignee: task?.assignee ?? null,
      criteria: task ? task.spec.acceptance_criteria.filter((c) => c.trim() !== "").length : 0,
    },
    review: { done: phase === "reviewed", phase, runId: run?.id ?? null, status: task?.status ?? null },
    steps,
    current,
    doneCount,
    complete: current === null,
  };
}

// ---- the suggested first task ---------------------------------------------------

export interface EmployeeFacts {
  id: string;
  name: string;
  title: string;
  role_kind: RoleKind;
  status: EmploymentStatus;
}

const UNAVAILABLE: readonly EmploymentStatus[] = ["retired", "suspended", "offline", "on_break"];
const ROLE_PREFERENCE: Record<RoleKind, number> = { specialist: 0, manager: 1, director: 2, ceo: 3 };

/** Who should get the first task: an available specialist if there is one, otherwise the most junior person who can work. */
export function pickFirstEmployee<T extends EmployeeFacts>(employees: readonly T[]): T | null {
  const candidates = employees.filter((e) => !UNAVAILABLE.includes(e.status));
  const score = (e: T) => ROLE_PREFERENCE[e.role_kind] * 2 + (e.status === "available" ? 0 : 1);
  return candidates.reduce<T | null>((best, e) => (best === null || score(e) < score(best) ? e : best), null);
}

export interface SuggestedTask {
  title: string;
  description: string;
  criteria: string[];
}

/**
 * A first task that needs no tools, finishes in one short run and can be checked
 * by reading the result: every criterion is something the owner can verify by eye.
 */
export function suggestFirstTask(company: { name: string; mission?: string | null }): SuggestedTask {
  const name = company.name.trim() || t("onboarding.suggest.theCompany");
  const mission = company.mission?.trim();
  return {
    title: t("onboarding.suggest.title", { name }),
    description: [
      t("onboarding.suggest.intro", { name }),
      mission ? t("onboarding.suggest.mission", { mission }) : t("onboarding.suggest.noMission"),
      t("onboarding.suggest.report"),
    ].join(" "),
    criteria: [t("onboarding.suggest.c1"), t("onboarding.suggest.c2"), t("onboarding.suggest.c3")],
  };
}

/** Split an edited criteria box (one per line) into clean criteria. */
export function parseCriteria(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.replace(/^\s*(?:[-*•]|\d+[.)])\s*/, "").trim())
    .filter(Boolean);
}

// ---- hiding the guide -------------------------------------------------------------

const DISMISSED_KEY = "aai.onboarding.dismissed";
const listeners = new Set<() => void>();
/** Used only when local storage is unavailable: the choice then lasts for this session. */
let dismissedInMemory = false;

function readDismissed(): boolean {
  try {
    return window.localStorage.getItem(DISMISSED_KEY) === "1";
  } catch {
    return dismissedInMemory;
  }
}

/** Hide the guide (skip) or bring it back (resume from Settings). */
export function setOnboardingDismissed(dismissed: boolean): void {
  dismissedInMemory = dismissed;
  try {
    if (dismissed) window.localStorage.setItem(DISMISSED_KEY, "1");
    else window.localStorage.removeItem(DISMISSED_KEY);
  } catch {
    // Storage unavailable: `dismissedInMemory` carries the choice for this session.
  }
  listeners.forEach((l) => l());
}

export function useOnboardingDismissed(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    readDismissed,
    () => false,
  );
}
