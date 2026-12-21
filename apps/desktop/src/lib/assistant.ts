/**
 * Presentation logic for the main assistant: what state a delegation is in
 * (from the status word of the task or plan it follows), message and
 * delegation ordering, where cards and links lead, the sidebar's statuses,
 * and recognising a build without the assistant commands. Pure functions,
 * unit tested.
 */
import type { Briefing, CompanyId } from "./api";
import type { AssistantLink, AssistantMessage, DelegationOutcome, DelegationView, Proposal } from "./api-assistant";
import { getLocale, t } from "./i18n";
import type { WorkTone } from "./work";

// ---- availability ---------------------------------------------------------------

export const assistantUnavailableText = () => t("assistant.unavailable");

function messageOf(error: unknown): string | null {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  if (typeof error === "object" && error !== null && typeof (error as { message?: unknown }).message === "string") return (error as { message: string }).message;
  return null;
}

/**
 * True when a call failed because this build has no such command, as opposed
 * to the command running and failing. Tauri rejects an unregistered command
 * with "Command <name> not found", and one missing from the app manifest with
 * "Command <name> not allowed by ACL"; `toAppError` keeps that message.
 */
export function isUnknownCommandError(error: unknown, prefix = "assistant_"): boolean {
  const message = messageOf(error);
  if (message === null) return false;
  const match = /^Command (\S+) (?:not found|not allowed by ACL)$/.exec(message.trim());
  return match !== null && match[1]!.startsWith(prefix);
}

export const isAssistantUnavailable = (error: unknown): boolean => isUnknownCommandError(error, "assistant_");

// ---- delegation state -------------------------------------------------------------

/** What the screen shows for a delegation; derived, never stored. */
export type DelegationState = "starting" | "queued" | "in_progress" | "waiting" | "needs_owner" | "plan_ready" | "done" | "failed" | "cancelled" | "closed";

export interface DelegationLook {
  state: DelegationState;
  label: string;
  tone: WorkTone;
  /** Still moving or waiting, as opposed to finished. */
  open: boolean;
  /** Needs the owner to do something. */
  needsOwner: boolean;
}

const LOOK: Record<DelegationState, Omit<DelegationLook, "state" | "label">> = {
  starting: { tone: "neutral", open: true, needsOwner: false },
  queued: { tone: "neutral", open: true, needsOwner: false },
  in_progress: { tone: "accent", open: true, needsOwner: false },
  waiting: { tone: "warn", open: true, needsOwner: false },
  needs_owner: { tone: "warn", open: true, needsOwner: true },
  plan_ready: { tone: "warn", open: true, needsOwner: true },
  done: { tone: "ok", open: false, needsOwner: false },
  failed: { tone: "danger", open: false, needsOwner: false },
  cancelled: { tone: "neutral", open: false, needsOwner: false },
  closed: { tone: "neutral", open: false, needsOwner: false },
};

const lookOf = (state: DelegationState, label: string = state): DelegationLook => ({ state, ...LOOK[state], label: t(`assistant.state.${label}`) });

/** Task statuses (`TaskStatus`) and planning session statuses (`SessionStatus`) to a delegation state. */
const BY_STATUS_WORD: Record<string, DelegationState> = {
  // tasks
  backlog: "queued",
  planned: "queued",
  ready: "queued",
  assigned: "queued",
  in_progress: "in_progress",
  testing: "in_progress",
  waiting: "waiting",
  blocked: "needs_owner",
  paused: "needs_owner",
  reviewing: "needs_owner",
  completed: "done",
  failed: "failed",
  cancelled: "cancelled",
  // planning sessions
  drafting: "in_progress",
  needs_answers: "needs_owner",
  awaiting_approval: "plan_ready",
  approved: "done",
  applied: "done",
  rejected: "cancelled",
};

/** `DelegationOutcome` to a state. */
const BY_OUTCOME: Record<DelegationOutcome, { state: DelegationState; label?: string }> = {
  completed: { state: "done" },
  applied: { state: "done", label: "plan_applied" },
  failed: { state: "failed" },
  cancelled: { state: "cancelled" },
  rejected: { state: "cancelled", label: "plan_rejected" },
  removed: { state: "closed", label: "removed" },
};

/** A closed delegation's outcome; `null` (or one from a newer backend) is just "Closed". */
export function outcomeLook(outcome: string | null): DelegationLook {
  const hit = outcome ? BY_OUTCOME[outcome as DelegationOutcome] : undefined;
  return lookOf(hit?.state ?? "closed", hit?.label);
}

/**
 * The state of one delegation. A closed delegation is finished and its
 * outcome says how. An open one follows its task or plan; with neither yet
 * it is being set up. A status word from a newer backend shows as itself.
 */
export function delegationLook(d: Pick<DelegationView, "status" | "outcome" | "closed_at">): DelegationLook {
  if (d.closed_at) return outcomeLook(d.outcome);
  const word = d.status ?? null;
  const mapped = word ? BY_STATUS_WORD[word] : undefined;
  let state: DelegationState;
  if (mapped) state = mapped;
  else if (!word) state = "starting";
  else return { state: "in_progress", ...LOOK.in_progress, label: word.replaceAll("_", " ").replace(/^./, (c) => c.toUpperCase()), tone: "neutral" };
  return lookOf(state);
}

const ATTENTION: Record<DelegationState, number> = { needs_owner: 0, plan_ready: 1, waiting: 2, in_progress: 3, queued: 4, starting: 5, failed: 6, done: 7, cancelled: 7, closed: 7 };

/** Needs-you first, then work in motion, then finished; most recently changed first within each group. */
export function sortDelegations<T extends DelegationView>(delegations: readonly T[]): T[] {
  return [...delegations].sort((a, b) => ATTENTION[delegationLook(a).state] - ATTENTION[delegationLook(b).state] || b.updated_at.localeCompare(a.updated_at) || a.id.localeCompare(b.id));
}

export interface Target {
  to: string;
  label: string;
}

/** Where a delegation card leads: its plan, its task, else the company. */
export function delegationTarget(d: Pick<DelegationView, "kind" | "task_id" | "plan_session_id" | "company_name"> & { state?: DelegationState }): Target {
  if (d.plan_session_id && (d.kind === "planning" || !d.task_id)) return { to: `/planning/${d.plan_session_id}`, label: t(d.state === "plan_ready" ? "assistant.open.reviewPlan" : "assistant.open.plan") };
  if (d.task_id) return { to: `/tasks/${d.task_id}`, label: t(d.kind === "question" ? "assistant.open.answer" : "assistant.open.task") };
  return { to: "/companies", label: t("assistant.openCompany", { name: d.company_name }) };
}

/** In-app route for a message link; `null` for references with no screen (files, commits, URLs). */
export function linkTarget(link: Pick<AssistantLink, "kind" | "id">): string | null {
  switch (link.kind) {
    case "task":
      return `/tasks/${link.id}`;
    case "project":
      return `/projects/${link.id}`;
    case "plan_session":
      return `/planning/${link.id}`;
    case "run":
      return `/agents/${link.id}`;
    case "company":
      return "/companies";
    default:
      return null;
  }
}

export interface DelegationCounts {
  open: number;
  needsOwner: number;
}

export function countDelegations(delegations: readonly Pick<DelegationView, "status" | "outcome" | "closed_at">[], openProposals = 0): DelegationCounts {
  let open = 0;
  let needsOwner = openProposals;
  for (const d of delegations) {
    const look = delegationLook(d);
    if (look.open) open += 1;
    if (look.needsOwner) needsOwner += 1;
  }
  return { open, needsOwner };
}

/** What was sent, in a word; a kind from a newer backend shows as itself. */
export const delegationKindLabel = (kind: string): string => (["task", "question", "planning"].includes(kind) ? t(`assistant.kind.${kind}`) : kind);

// ---- messages ---------------------------------------------------------------------

/** Thread order: oldest first by time; ids (time-ordered v7) break ties. */
export function sortMessages(messages: readonly AssistantMessage[]): AssistantMessage[] {
  return [...messages].sort((a, b) => a.created_at.localeCompare(b.created_at) || a.id.localeCompare(b.id));
}

/** Merge newly received messages (from a send or a live event) into a thread without duplicates. */
export function mergeMessages(current: readonly AssistantMessage[], incoming: readonly AssistantMessage[]): AssistantMessage[] {
  const byId = new Map(current.map((m) => [m.id, m]));
  for (const m of incoming) byId.set(m.id, m);
  return sortMessages([...byId.values()]);
}

export interface KindLook {
  label: string | null;
  tone: WorkTone;
}

/** The badge a message carries. Reports take the tone of the delegation they report on. */
export function messageKindLook(kind: string, delegation?: DelegationLook): KindLook {
  switch (kind) {
    case "confirmation":
      return { label: t("assistant.badge.sent"), tone: "accent" };
    case "report":
      return { label: delegation ? t("assistant.badge.reportOf", { state: getLocale() === "de" ? delegation.label : delegation.label.toLocaleLowerCase(getLocale()) }) : t("assistant.badge.report"), tone: delegation?.tone ?? "neutral" };
    case "proposal":
      return { label: t("assistant.badge.proposal"), tone: "warn" };
    case "clarify":
      return { label: t("assistant.badge.clarify"), tone: "warn" };
    case "refusal":
      return { label: t("assistant.badge.refusal"), tone: "danger" };
    case "notice":
      return { label: t("assistant.badge.notice"), tone: "warn" };
    default:
      return { label: null, tone: "neutral" };
  }
}

/** Why the assistant asks before it sends; null for a reason this version does not know. */
export const proposalReason = (reason: string): string | null => (["paused", "split", "rate_limit"].includes(reason) ? t(`assistant.why.${reason}`) : null);

/** A proposal message's proposal, open or decided. */
export function proposalFor(message: Pick<AssistantMessage, "proposal_id">, proposals: readonly Proposal[]): Proposal | null {
  return message.proposal_id ? (proposals.find((p) => p.id === message.proposal_id) ?? null) : null;
}

export const openProposalCount = (proposals: readonly Pick<Proposal, "status">[]): number => proposals.filter((p) => p.status === "open").length;

/** What became of a decided proposal; `null` while it is open. */
export function proposalDecision(p: Pick<Proposal, "status">): string | null {
  if (p.status === "confirmed") return t("assistant.youConfirmed");
  if (p.status === "dismissed") return t("assistant.youDismissed");
  return null;
}

// ---- sidebar ----------------------------------------------------------------------

export type ConversationStatusKey = "off" | "ready" | "queued" | "working" | "needs_you";

export interface ConversationStatus {
  key: ConversationStatusKey;
  label: string;
  tone: WorkTone;
}

export interface CompanyConversation {
  id: CompanyId;
  name: string;
  status: ConversationStatus;
  /** Open delegations from the assistant to this company. */
  delegated: number;
}

/**
 * Each company as a conversation with a status, from the owner's briefing and
 * the assistant's delegations. Needs-you outranks everything; a company with
 * nobody employed is off; then working, then work waiting to start, then ready.
 */
export function companyConversations(
  briefing: Pick<Briefing, "companies" | "working" | "waiting_runs" | "pending_approvals" | "blocked_tasks" | "reviewing_tasks" | "failed_tasks">,
  delegations: readonly DelegationView[] = [],
): CompanyConversation[] {
  const tally = (ids: (string | null)[]) => {
    const m = new Map<string, number>();
    for (const id of ids) if (id) m.set(id, (m.get(id) ?? 0) + 1);
    return m;
  };
  const working = tally(briefing.working.map((r) => r.company_id));
  const needs = tally([
    ...briefing.waiting_runs.filter((r) => r.status === "waiting_for_approval" || r.status === "blocked").map((r) => r.company_id),
    ...briefing.pending_approvals.map((a) => a.request.company_id),
    ...briefing.blocked_tasks.map((t) => t.company_id),
    ...briefing.reviewing_tasks.map((t) => t.company_id),
    ...briefing.failed_tasks.map((t) => t.company_id),
    // Plans waiting for approval are not in the briefing; delegated ones are counted here.
    ...delegations.filter((d) => delegationLook(d).state === "plan_ready").map((d) => d.company_id),
  ]);
  const delegated = tally(delegations.filter((d) => delegationLook(d).open).map((d) => d.company_id));

  return [...briefing.companies]
    .sort((a, b) => a.name.localeCompare(b.name))
    .map((c) => {
      const n = needs.get(c.id) ?? 0;
      const w = working.get(c.id) ?? 0;
      let status: ConversationStatus;
      if (n > 0) status = { key: "needs_you", label: n === 1 ? t("assistant.state.needs_owner") : t("assistant.line.needsYou", { count: n }), tone: "warn" };
      else if (c.headcount === 0) status = { key: "off", label: t("assistant.line.off"), tone: "neutral" };
      else if (w > 0) status = { key: "working", label: w === 1 ? t("assistant.line.working") : t("assistant.line.nWorking", { count: w }), tone: "accent" };
      else if (c.open_tasks > 0) status = { key: "queued", label: t("assistant.line.queued", { count: c.open_tasks }), tone: "neutral" };
      else status = { key: "ready", label: t("assistant.line.ready"), tone: "neutral" };
      return { id: c.id, name: c.name, status, delegated: delegated.get(c.id) ?? 0 };
    });
}

/** The assistant's own line in the sidebar. */
export function assistantStatus(input: { available: boolean; paused: boolean; thinking: boolean; counts: DelegationCounts }): ConversationStatus {
  if (!input.available) return { key: "off", label: t("assistant.self.off"), tone: "neutral" };
  const { open, needsOwner } = input.counts;
  if (needsOwner > 0) return { key: "needs_you", label: t("assistant.needsYou", { count: needsOwner }), tone: "warn" };
  if (input.thinking) return { key: "working", label: t("assistant.self.replying"), tone: "accent" };
  if (open > 0) return { key: "working", label: t("assistant.self.requests", { count: open }), tone: "accent" };
  if (input.paused) return { key: "ready", label: t("assistant.self.paused"), tone: "warn" };
  return { key: "ready", label: t("assistant.self.ready"), tone: "neutral" };
}
