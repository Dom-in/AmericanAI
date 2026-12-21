/**
 * Presentation logic for companies, employees, tasks and agent runs: labels,
 * tones, the org-chart layout and table sorting. Pure functions, unit tested.
 */
import type { AgentStatus, ColumnKey, EmploymentStatus, HandoverReason, OrgNode, Priority, RiskLevel, RunSummary, Task, TaskStatus } from "./api";
import { t, localizeFields, localizeTable } from "@/lib/i18n";

/** The status vocabulary of the design brief. "info" is work in motion; green is reserved for done. */
export type WorkTone = "neutral" | "accent" | "warn" | "ok" | "danger";

export interface StatusLook {
  label: string;
  tone: WorkTone;
  /** Key of the icon in `components/work.tsx`; every status has its own. */
  icon: string;
  /** One sentence for tooltips and the status key. */
  meaning: string;
}

export const AGENT_STATUS: Record<AgentStatus, StatusLook> = {
  idle: { label: "Idle", tone: "neutral", icon: "idle", meaning: "Has no run in hand." },
  available: { label: "Available", tone: "neutral", icon: "available", meaning: "Ready to be given work." },
  planning: { label: "Planning", tone: "accent", icon: "planning", meaning: "Working out how to approach the task." },
  researching: { label: "Researching", tone: "accent", icon: "researching", meaning: "Reading and gathering information." },
  working: { label: "Working", tone: "accent", icon: "working", meaning: "Carrying out the task." },
  coding: { label: "Coding", tone: "accent", icon: "coding", meaning: "Writing or changing code." },
  testing: { label: "Testing", tone: "accent", icon: "testing", meaning: "Running checks on the work." },
  reviewing: { label: "Reviewing", tone: "accent", icon: "reviewing", meaning: "Checking work before handing it in." },
  waiting_for_agent: { label: "Waiting for a colleague", tone: "warn", icon: "waiting_agent", meaning: "Needs something from another employee." },
  waiting_for_resources: { label: "Waiting for a model", tone: "warn", icon: "waiting_resources", meaning: "No usable account or model right now; continues when one is." },
  waiting_for_approval: { label: "Waiting for your approval", tone: "warn", icon: "waiting_approval", meaning: "Asked to take an action that needs your decision; continues once you approve or reject it." },
  paused: { label: "Paused", tone: "warn", icon: "paused", meaning: "Stopped between steps; can be continued." },
  switching_model: { label: "Switching model", tone: "accent", icon: "switching", meaning: "Handing its work over to a different model." },
  recovering: { label: "Recovering", tone: "warn", icon: "recovering", meaning: "Picking up a run that was interrupted." },
  blocked: { label: "Blocked", tone: "danger", icon: "blocked", meaning: "Cannot continue without a decision or a fix." },
  completed: { label: "Completed", tone: "ok", icon: "completed", meaning: "The run finished." },
  failed: { label: "Failed", tone: "danger", icon: "failed", meaning: "The run ended with an error." },
};

/** A run that has ended, as opposed to one that can still move. */
export function runFinished(status: AgentStatus): boolean {
  return status === "completed" || status === "failed";
}

/** A run that is held up and will not move by itself right now. */
export function runHeld(run: Pick<RunSummary, "status" | "executing">): boolean {
  return !run.executing && !runFinished(run.status);
}

/**
 * Statuses in which a run that has not ended stands still until something
 * happens: a model, a colleague, the owner's decision or answer, a fix.
 */
const WAITS: ReadonlySet<AgentStatus> = new Set<AgentStatus>(["waiting_for_agent", "waiting_for_resources", "waiting_for_approval", "paused", "blocked"]);

/** Whether a run that has not ended is waiting rather than working. */
export function runWaits(status: AgentStatus): boolean {
  return WAITS.has(status);
}

/**
 * The one meaning of "working now" and "waiting" for every page that shows
 * them (Start, Firmy). Working: an employee is busy with it right now.
 * Waiting: it has not ended but stands still (for a model, an approval, an
 * answer, a colleague). Neither is "done": done is only a completed task,
 * never a run that stopped to wait. A run in both lists counts once.
 */
export function splitWork<R extends Pick<RunSummary, "id" | "status">>(lists: { working: readonly R[]; waiting_runs: readonly R[] }): { working: R[]; waiting: R[] } {
  const working: R[] = [];
  const waiting: R[] = [];
  const seen = new Set<string>();
  for (const r of [...lists.working, ...lists.waiting_runs]) {
    if (seen.has(r.id) || runFinished(r.status)) continue;
    seen.add(r.id);
    (runWaits(r.status) || !lists.working.includes(r) ? waiting : working).push(r);
  }
  return { working, waiting };
}

export const TASK_STATUS: Record<TaskStatus, { label: string; tone: WorkTone }> = {
  backlog: { label: "Backlog", tone: "neutral" },
  planned: { label: "Planned", tone: "neutral" },
  ready: { label: "Ready", tone: "neutral" },
  assigned: { label: "Assigned", tone: "neutral" },
  in_progress: { label: "In progress", tone: "accent" },
  waiting: { label: "Waiting", tone: "warn" },
  blocked: { label: "Blocked", tone: "danger" },
  reviewing: { label: "Reviewing", tone: "warn" },
  testing: { label: "Testing", tone: "accent" },
  completed: { label: "Completed", tone: "ok" },
  failed: { label: "Failed", tone: "danger" },
  cancelled: { label: "Cancelled", tone: "neutral" },
  paused: { label: "Paused", tone: "warn" },
};

export const TERMINAL_TASK_STATUSES: readonly TaskStatus[] = ["completed", "failed", "cancelled"];
export const isOpenTask = (status: TaskStatus): boolean => !TERMINAL_TASK_STATUSES.includes(status);

export const PRIORITY: Record<Priority, { label: string; tone: WorkTone; rank: number }> = {
  critical: { label: "Critical", tone: "danger", rank: 0 },
  high: { label: "High", tone: "warn", rank: 1 },
  normal: { label: "Normal", tone: "neutral", rank: 2 },
  low: { label: "Low", tone: "neutral", rank: 3 },
};

export const RISK: Record<RiskLevel, { label: string; tone: WorkTone }> = {
  low: { label: "Low risk", tone: "neutral" },
  medium: { label: "Medium risk", tone: "warn" },
  high: { label: "High risk", tone: "danger" },
  critical: { label: "Critical risk", tone: "danger" },
};

export const EMPLOYMENT: Record<EmploymentStatus, { label: string; tone: WorkTone }> = {
  available: { label: "Available", tone: "neutral" },
  working: { label: "Working", tone: "accent" },
  planning: { label: "Planning", tone: "accent" },
  waiting: { label: "Waiting", tone: "warn" },
  blocked: { label: "Blocked", tone: "danger" },
  reviewing: { label: "Reviewing", tone: "accent" },
  on_break: { label: "On break", tone: "neutral" },
  suspended: { label: "Suspended", tone: "warn" },
  offline: { label: "Offline", tone: "neutral" },
  retired: { label: "Retired", tone: "neutral" },
};

export const ROLE_LABEL = { ceo: "Chief executive", director: "Director", manager: "Manager", specialist: "Specialist" } as const;

// Labels follow the app language; the English above is the fallback.
localizeTable(AGENT_STATUS, "lib.agentStatus", ["label", "meaning"]);
localizeTable(TASK_STATUS, "lib.taskStatus", ["label"]);
localizeTable(PRIORITY, "lib.priority", ["label"]);
localizeTable(RISK, "lib.risk", ["label"]);
localizeTable(EMPLOYMENT, "lib.employment", ["label"]);
localizeFields(ROLE_LABEL, "lib.role", ["ceo", "director", "manager", "specialist"]);

/** Up to two initials for a monogram tile. */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return "?";
  const first = words[0]!;
  const last = words.length > 1 ? words[words.length - 1]! : "";
  return (first.charAt(0) + last.charAt(0)).toUpperCase();
}

export function handoverReasonText(reason: HandoverReason): string {
  switch (reason.type) {
    case "usage_limit":
      return t("lib.handover.usageLimit", { detail: reason.detail });
    case "provider_unavailable":
      return t("lib.handover.providerUnavailable", { detail: reason.detail });
    case "model_incompatible":
      return t("lib.handover.modelIncompatible", { detail: reason.detail });
    case "interrupted":
      return t("lib.handover.interrupted");
    case "paused":
      return t("lib.handover.paused");
    case "reassigned":
      return t("lib.handover.reassigned", { detail: reason.detail });
  }
}

export function columnKeyId(key: ColumnKey): string {
  return `${key.kind}:${key.value}`;
}

/** Pretty JSON for showing a tool call's exact arguments. */
export function prettyArguments(value: unknown): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

/** Seconds as "45s", "12m", "3h 05m". */
export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "—";
  if (seconds < 60) return `${Math.round(seconds)}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

// ---- task table sorting -------------------------------------------------------

export type TaskSortKey = "title" | "status" | "priority" | "assignee" | "updated" | "deadline";
export interface TaskSort {
  key: TaskSortKey;
  dir: "asc" | "desc";
}

const STATUS_ORDER: readonly TaskStatus[] = ["in_progress", "testing", "reviewing", "waiting", "blocked", "paused", "assigned", "ready", "planned", "backlog", "completed", "failed", "cancelled"];

export function sortTasks(tasks: readonly Task[], sort: TaskSort, nameOf: (employeeId: string | null) => string): Task[] {
  const sign = sort.dir === "asc" ? 1 : -1;
  const text = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });
  // Tasks without a value sort last in either direction.
  const optional = (a: string | null, b: string | null) => (a === b ? 0 : a === null ? 1 : b === null ? -1 : sign * text(a, b));
  const compare = (a: Task, b: Task): number => {
    switch (sort.key) {
      case "title":
        return sign * text(a.title, b.title);
      case "status":
        return sign * (STATUS_ORDER.indexOf(a.status) - STATUS_ORDER.indexOf(b.status));
      case "priority":
        return sign * (PRIORITY[a.priority].rank - PRIORITY[b.priority].rank);
      case "assignee":
        return optional(a.assignee ? nameOf(a.assignee) : null, b.assignee ? nameOf(b.assignee) : null);
      case "updated":
        return sign * text(a.updated_at, b.updated_at);
      case "deadline":
        return optional(a.deadline, b.deadline);
    }
  };
  return [...tasks].sort((a, b) => compare(a, b) || text(a.title, b.title));
}

// ---- org chart layout ---------------------------------------------------------

export const ORG_NODE_W = 200;
export const ORG_NODE_H = 56;
/** How far a stacked report is indented under its manager. */
export const ORG_STACK_INDENT = 24;
const ORG_GAP_X = 16;
const ORG_GAP_Y = 40;
const ORG_STACK_GAP = 12;

export interface PlacedNode {
  node: OrgNode;
  x: number;
  y: number;
  depth: number;
}

export interface OrgEdge {
  /** "tree": down, across, down between two levels. "stack": down the manager's side, then across to the report. */
  shape: "tree" | "stack";
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface OrgLayout {
  nodes: PlacedNode[];
  edges: OrgEdge[];
  width: number;
  height: number;
}

/** The SVG path of one connector. */
export function orgEdgePath(e: OrgEdge): string {
  if (e.shape === "stack") return `M ${e.x1} ${e.y1} V ${e.y2} H ${e.x2}`;
  const mid = (e.y1 + e.y2) / 2;
  return `M ${e.x1} ${e.y1} V ${mid} H ${e.x2} V ${e.y2}`;
}

/**
 * A top-down tree. Managers of managers spread their reports left to right and
 * sit centred above them; a manager whose reports manage nobody lists them in
 * a column underneath, which keeps a wide company on one screen. Each subtree
 * only occupies its own column slots, so boxes cannot overlap.
 */
export function layoutOrgChart(roots: readonly OrgNode[], collapsed: ReadonlySet<string> = new Set()): OrgLayout {
  const nodes: PlacedNode[] = [];
  const edges: OrgEdge[] = [];
  let nextSlot = 0;
  const step = ORG_NODE_W + ORG_STACK_INDENT + ORG_GAP_X;
  const row = ORG_NODE_H + ORG_GAP_Y;

  const place = (node: OrgNode, depth: number, y: number): number => {
    const children = collapsed.has(node.employee.id) ? [] : node.reports;
    let x: number;
    if (children.length === 0) {
      x = nextSlot * step;
      nextSlot += 1;
    } else if (depth > 0 && children.every((c) => c.reports.length === 0)) {
      x = nextSlot * step;
      nextSlot += 1;
      children.forEach((child, i) => {
        const cy = y + ORG_NODE_H + ORG_STACK_GAP + i * (ORG_NODE_H + ORG_STACK_GAP);
        nodes.push({ node: child, x: x + ORG_STACK_INDENT, y: cy, depth: depth + 1 });
        edges.push({ shape: "stack", x1: x + ORG_STACK_INDENT / 2, y1: y + ORG_NODE_H, x2: x + ORG_STACK_INDENT, y2: cy + ORG_NODE_H / 2 });
      });
    } else {
      const xs = children.map((c) => place(c, depth + 1, y + row));
      x = (xs[0]! + xs[xs.length - 1]!) / 2;
      for (const cx of xs) edges.push({ shape: "tree", x1: x + ORG_NODE_W / 2, y1: y + ORG_NODE_H, x2: cx + ORG_NODE_W / 2, y2: y + row });
    }
    nodes.push({ node, x, y, depth });
    return x;
  };
  for (const root of roots) place(root, 0, 0);

  return {
    nodes,
    edges,
    width: nodes.length === 0 ? 0 : Math.max(...nodes.map((n) => n.x)) + ORG_NODE_W,
    height: nodes.length === 0 ? 0 : Math.max(...nodes.map((n) => n.y)) + ORG_NODE_H,
  };
}
