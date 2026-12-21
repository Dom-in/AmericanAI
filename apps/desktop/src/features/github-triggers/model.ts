/**
 * Automations started by GitHub (aai-app automations/github). Mirrors the
 * backend types, builds the spec it takes and says what the form still needs.
 * The backend checks everything again.
 */
import { call, type CompanyId, type IsoDateTime, type Uuid } from "@/lib/api";
import type { Workflow, WorkflowId } from "@/lib/api-automations";

/** `GitHubEvent`. */
export const GITHUB_EVENTS = ["issue_opened", "label_added", "review_comment"] as const;
export type GitHubEvent = (typeof GITHUB_EVENTS)[number];

export const GITHUB_ACTIONS = ["create_task", "notify", "start_automation"] as const;
export type GitHubActionType = (typeof GITHUB_ACTIONS)[number];

/** `GitHubAction` (serde tag `type`). */
export type GitHubAction = { type: "notify" } | { type: "create_task"; instructions: string; assignee_id: Uuid | null } | { type: "start_automation"; workflow_id: WorkflowId };

/** `GitHubWatchSpec`. */
export interface GitHubWatchSpec {
  name: string;
  company: CompanyId | null;
  repository_id: Uuid;
  event: GitHubEvent;
  label: string | null;
  people: string[];
  action: GitHubAction;
  max_runs_per_hour: number | null;
}

export const GITHUB_OUTCOMES = ["started", "waiting", "ignored", "skipped"] as const;
export type GitHubOutcome = (typeof GITHUB_OUTCOMES)[number];

/** `GitHubItemView`. `actor` is text from GitHub: show it as plain text. */
export interface GitHubItem {
  number: number;
  actor: string | null;
  at: IsoDateTime;
  outcome: GitHubOutcome;
  reason: string | null;
  run_id: string | null;
}

/** `GitHubWatchView`. */
export interface GitHubWatch {
  workflow_id: WorkflowId;
  repository_id: Uuid;
  repository: string;
  event: GitHubEvent;
  label: string | null;
  people: string[];
  watching: boolean;
  last_checked_at: IsoDateTime | null;
  next_check_at: IsoDateTime | null;
  rate_limited_until: IsoDateTime | null;
  last_error: string | null;
  recent: GitHubItem[];
}

export const githubTriggersApi = {
  list: () => call<GitHubWatch[]>("github_watches_list"),
  /** Created switched off. Looks the people up on GitHub. */
  create: (spec: GitHubWatchSpec) => call<Workflow>("github_watch_create", { spec }),
} as const;

export interface GitHubForm {
  name: string;
  company: string;
  repository: string;
  event: GitHubEvent;
  label: string;
  /** Separated by commas, spaces or new lines. */
  people: string;
  action: GitHubActionType;
  instructions: string;
  assignee: string;
  target: string;
  perHour: number;
}

export const MAX_PEOPLE = 20;
export const MAX_PER_HOUR = 60;

export const emptyGitHubForm = (): GitHubForm => ({ name: "", company: "", repository: "", event: "issue_opened", label: "", people: "", action: "create_task", instructions: "", assignee: "", target: "", perHour: 6 });

export function peopleOf(raw: string): string[] {
  const seen = new Map<string, string>();
  for (const part of raw.split(/[\s,;]+/)) {
    const login = part.replace(/^@/, "");
    if (login && !seen.has(login.toLowerCase())) seen.set(login.toLowerCase(), login);
  }
  return [...seen.values()];
}

const LOGIN = /^[A-Za-z0-9_-]{1,60}(\[bot\])?$/;

/** i18n keys (namespace `githubTriggers`) of what is still missing, in form order. */
export function githubProblems(f: GitHubForm): string[] {
  const out: string[] = [];
  const people = peopleOf(f.people);
  if (!f.repository) out.push("needRepository");
  if (f.event === "label_added" && !f.label.trim()) out.push("needLabel");
  if (people.length === 0 || people.length > MAX_PEOPLE || !people.every((p) => LOGIN.test(p))) out.push("needPeople");
  if (f.action === "create_task" && !f.company) out.push("needCompany");
  if (f.action === "create_task" && !f.instructions.trim()) out.push("needInstructions");
  if (f.action === "start_automation" && !f.target) out.push("needTarget");
  if (!f.name.trim()) out.push("needName");
  if (!Number.isInteger(f.perHour) || f.perHour < 1 || f.perHour > MAX_PER_HOUR) out.push("needPerHour");
  return out;
}

export function toGitHubSpec(f: GitHubForm): GitHubWatchSpec {
  const action: GitHubAction =
    f.action === "create_task"
      ? { type: "create_task", instructions: f.instructions.trim(), assignee_id: f.assignee || null }
      : f.action === "start_automation"
        ? { type: "start_automation", workflow_id: f.target }
        : { type: "notify" };
  return {
    name: f.name.trim(),
    company: f.company || null,
    repository_id: f.repository,
    event: f.event,
    label: f.event === "label_added" ? f.label.trim() : null,
    people: peopleOf(f.people),
    action,
    max_runs_per_hour: f.perHour,
  };
}
