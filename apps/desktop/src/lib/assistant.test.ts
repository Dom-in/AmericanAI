import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "./i18n";
import { AppError, toAppError, type Briefing, type RunSummary, type TaskBrief } from "./api";
import { ASSISTANT_COMMANDS, type AssistantMessage, type DelegationView, type Proposal } from "./api-assistant";
import {
  delegationKindLabel,
  proposalReason,
  assistantStatus,
  companyConversations,
  countDelegations,
  delegationLook,
  delegationTarget,
  isAssistantUnavailable,
  isUnknownCommandError,
  linkTarget,
  mergeMessages,
  messageKindLook,
  openProposalCount,
  outcomeLook,
  proposalDecision,
  proposalFor,
  sortDelegations,
  sortMessages,
} from "./assistant";

function view(id: string, status: string | null, extra: Partial<DelegationView> = {}): DelegationView {
  return {
    id,
    conversation_id: "conv",
    request_message_id: null,
    kind: "task",
    company_id: "c1",
    company_name: "Acme",
    title: `Work ${id}`,
    detail: "",
    task_id: null,
    plan_session_id: null,
    last_reported: null,
    outcome: null,
    created_at: "2026-12-18T09:00:00Z",
    updated_at: "2026-12-18T10:00:00Z",
    closed_at: null,
    status,
    status_detail: "",
    ...extra,
  };
}

function message(id: string, created_at: string, extra: Partial<AssistantMessage> = {}): AssistantMessage {
  return { id, conversation_id: "conv", role: "assistant", kind: "answer", body: id, links: [], company_id: null, delegation_id: null, proposal_id: null, created_at, ...extra };
}

describe("unknown-command fallback", () => {
  it("recognises Tauri's missing-command rejections for every assistant command", () => {
    for (const cmd of ASSISTANT_COMMANDS) {
      expect(isAssistantUnavailable(`Command ${cmd} not found`)).toBe(true);
      expect(isAssistantUnavailable(toAppError(`Command ${cmd} not found`))).toBe(true);
      expect(isAssistantUnavailable(toAppError(`Command ${cmd} not allowed by ACL`))).toBe(true);
    }
  });

  it("does not mistake real failures, or other commands, for a missing assistant", () => {
    expect(isAssistantUnavailable(undefined)).toBe(false);
    expect(isAssistantUnavailable(null)).toBe(false);
    expect(isAssistantUnavailable(new AppError({ code: "conflict", message: "you're sending messages faster than I act on them", provider_kind: null, retry_after_secs: null }))).toBe(false);
    expect(isAssistantUnavailable(toAppError({ code: "not_found", message: "Command assistant_send not found in history", provider_kind: null, retry_after_secs: null }))).toBe(false);
    expect(isAssistantUnavailable("Command briefing not found")).toBe(false);
    expect(isUnknownCommandError("Command briefing not found", "")).toBe(true);
    expect(isAssistantUnavailable("assistant_send not allowed. Permissions associated with this command: none")).toBe(false);
  });
});

describe("delegation status mapping", () => {
  it("follows the task's status", () => {
    expect(delegationLook(view("a", "backlog")).state).toBe("queued");
    expect(delegationLook(view("a", "assigned")).state).toBe("queued");
    expect(delegationLook(view("a", "in_progress"))).toMatchObject({ state: "in_progress", tone: "accent", open: true, needsOwner: false });
    expect(delegationLook(view("a", "waiting"))).toMatchObject({ state: "waiting", needsOwner: false });
    expect(delegationLook(view("a", "blocked"))).toMatchObject({ state: "needs_owner", needsOwner: true });
    expect(delegationLook(view("a", "reviewing")).needsOwner).toBe(true);
    expect(delegationLook(view("a", "completed"))).toMatchObject({ state: "done", tone: "ok", open: false });
    expect(delegationLook(view("a", "failed"))).toMatchObject({ state: "failed", tone: "danger", open: false });
  });

  it("follows the planning session's status", () => {
    expect(delegationLook(view("p", "drafting")).state).toBe("in_progress");
    expect(delegationLook(view("p", "needs_answers")).state).toBe("needs_owner");
    expect(delegationLook(view("p", "awaiting_approval"))).toMatchObject({ state: "plan_ready", label: "Plan ready", needsOwner: true });
    expect(delegationLook(view("p", "applied")).state).toBe("done");
    expect(delegationLook(view("p", "rejected")).state).toBe("cancelled");
  });

  it("is being set up before a task or plan exists, and shows unknown words as themselves", () => {
    expect(delegationLook(view("a", null)).state).toBe("starting");
    expect(delegationLook(view("a", "waiting_for_budget"))).toMatchObject({ label: "Waiting for budget", tone: "neutral", open: true });
  });

  it("treats a closed delegation as finished, as its outcome says", () => {
    const closed = (outcome: DelegationView["outcome"], status: string | null = "in_progress") => delegationLook(view("a", status, { closed_at: "2026-12-18T11:00:00Z", outcome }));
    expect(closed("completed")).toMatchObject({ state: "done", label: "Done", tone: "ok", open: false });
    expect(closed("applied", "applied")).toMatchObject({ state: "done", label: "Project created" });
    expect(closed("failed")).toMatchObject({ state: "failed", tone: "danger" });
    expect(closed("cancelled")).toMatchObject({ state: "cancelled", label: "Cancelled" });
    expect(closed("rejected", "rejected")).toMatchObject({ state: "cancelled", label: "Plan rejected" });
    expect(closed("removed", null)).toMatchObject({ state: "closed", label: "Removed", open: false, needsOwner: false });
    // The outcome wins over a stale status word.
    expect(closed("completed", "blocked").needsOwner).toBe(false);
    expect(outcomeLook(null)).toMatchObject({ state: "closed", label: "Closed" });
    expect(outcomeLook("superseded")).toMatchObject({ state: "closed", label: "Closed" });
  });

  it("counts open work and what needs the owner, open proposals included", () => {
    expect(countDelegations([view("a", "ready"), view("b", "blocked"), view("c", "completed", { closed_at: "x" }), view("d", "awaiting_approval")], 1)).toEqual({ open: 3, needsOwner: 3 });
  });

  it("leads to the plan, the task, else the company", () => {
    expect(delegationTarget({ ...view("a", null, { kind: "planning", plan_session_id: "p1" }), state: "plan_ready" })).toEqual({ to: "/planning/p1", label: "Review the plan" });
    expect(delegationTarget(view("a", null, { task_id: "t1" }))).toEqual({ to: "/tasks/t1", label: "Open the task" });
    expect(delegationTarget(view("a", null, { kind: "question", task_id: "t2" })).label).toBe("Open the answer");
    expect(delegationTarget(view("a", null))).toEqual({ to: "/companies", label: "Open Acme" });
  });

  it("routes message links to screens, and leaves external references alone", () => {
    expect(linkTarget({ kind: "task", id: "t" })).toBe("/tasks/t");
    expect(linkTarget({ kind: "plan_session", id: "p" })).toBe("/planning/p");
    expect(linkTarget({ kind: "project", id: "x" })).toBe("/projects/x");
    expect(linkTarget({ kind: "run", id: "r" })).toBe("/agents/r");
    expect(linkTarget({ kind: "url", id: "https://example.com" })).toBeNull();
    expect(linkTarget({ kind: "commit", id: "abc" })).toBeNull();
  });

  it("labels messages; reports take their delegation's tone", () => {
    expect(messageKindLook("confirmation")).toEqual({ label: "Sent", tone: "accent" });
    expect(messageKindLook("report", delegationLook(view("a", "failed")))).toEqual({ label: "Report: failed", tone: "danger" });
    expect(messageKindLook("report")).toEqual({ label: "Report", tone: "neutral" });
    expect(messageKindLook("answer").label).toBeNull();
    expect(messageKindLook("something_new").label).toBeNull();
  });
});

describe("ordering", () => {
  it("orders messages oldest first, ids breaking ties", () => {
    const out = sortMessages([message("c", "2026-12-18T10:00:03Z"), message("b", "2026-12-18T10:00:01Z"), message("a", "2026-12-18T10:00:01Z"), message("z", "2026-12-18T09:00:00Z")]);
    expect(out.map((m) => m.id)).toEqual(["z", "a", "b", "c"]);
  });

  it("merges live and sent messages without duplicates, keeping the newer copy", () => {
    const current = [message("a", "2026-12-18T10:00:00Z"), message("b", "2026-12-18T10:00:01Z")];
    const out = mergeMessages(current, [message("b", "2026-12-18T10:00:01Z", { body: "edited" }), message("c", "2026-12-18T10:00:02Z")]);
    expect(out.map((m) => m.id)).toEqual(["a", "b", "c"]);
    expect(out[1]!.body).toBe("edited");
    expect(current).toHaveLength(2);
  });

  it("puts what needs the owner first, then work in motion, then finished, newest change first", () => {
    const out = sortDelegations([
      view("done", "completed", { closed_at: "x", updated_at: "2026-12-18T12:00:00Z" }),
      view("queued", "ready", { updated_at: "2026-12-18T11:00:00Z" }),
      view("working-old", "in_progress", { updated_at: "2026-12-18T08:00:00Z" }),
      view("working-new", "in_progress", { updated_at: "2026-12-18T09:00:00Z" }),
      view("plan", "awaiting_approval"),
      view("needs", "blocked", { updated_at: "2026-12-18T07:00:00Z" }),
      view("starting", null),
    ]);
    expect(out.map((d) => d.id)).toEqual(["needs", "plan", "working-new", "working-old", "queued", "starting", "done"]);
  });

  it("finds a proposal message's proposal, and says what became of decided ones", () => {
    const p = { id: "p1", status: "open" } as Proposal;
    const q = { id: "p2", status: "confirmed" } as Proposal;
    const r = { id: "p3", status: "dismissed" } as Proposal;
    expect(proposalFor({ proposal_id: "p1" }, [p, q])).toBe(p);
    expect(proposalFor({ proposal_id: "p2" }, [p, q])).toBe(q);
    expect(proposalFor({ proposal_id: "p9" }, [p])).toBeNull();
    expect(proposalFor({ proposal_id: null }, [p])).toBeNull();
    expect(openProposalCount([p, q, r])).toBe(1);
    expect(proposalDecision(p)).toBeNull();
    expect(proposalDecision(q)).toContain("sent");
    expect(proposalDecision(r)).toContain("nothing was sent");
  });
});

describe("sidebar statuses", () => {
  const run = (company_id: string, status: RunSummary["status"]) => ({ company_id, status }) as RunSummary;
  const task = (company_id: string) => ({ company_id }) as TaskBrief;
  const briefing = (over: Partial<Briefing> = {}): Briefing =>
    ({
      companies: [
        { id: "z", name: "Zeta", headcount: 3, open_tasks: 0 },
        { id: "a", name: "Alpha", headcount: 0, open_tasks: 0 },
        { id: "m", name: "Mid", headcount: 2, open_tasks: 4 },
        { id: "w", name: "Works", headcount: 2, open_tasks: 1 },
      ],
      pending_approvals: [],
      reviewing_tasks: [],
      blocked_tasks: [],
      failed_tasks: [],
      waiting_runs: [],
      working: [run("w", "working"), run("w", "coding")],
      work_errors: [],
      recovery: null,
      ...over,
    }) as Briefing;

  it("maps each company to off, ready, queued or working, sorted by name", () => {
    expect(companyConversations(briefing()).map((c) => [c.name, c.status.key, c.status.label])).toEqual([
      ["Alpha", "off", "Off: no employees"],
      ["Mid", "queued", "4 tasks waiting to start"],
      ["Works", "working", "2 working"],
      ["Zeta", "ready", "Ready, waiting for a task"],
    ]);
  });

  it("lets needs-you outrank everything, counting blocked work, approvals and ready plans", () => {
    const out = companyConversations(briefing({ blocked_tasks: [task("w")], waiting_runs: [run("z", "waiting_for_approval"), run("m", "paused")] }), [view("d", "awaiting_approval", { company_id: "w" })]);
    const by = new Map(out.map((c) => [c.id, c]));
    expect(by.get("w")!.status).toMatchObject({ key: "needs_you", label: "Needs you (2)" });
    expect(by.get("z")!.status.key).toBe("needs_you");
    expect(by.get("m")!.status.key).toBe("queued");
  });

  it("counts open delegations per company", () => {
    const out = companyConversations(briefing(), [view("1", "ready", { company_id: "z" }), view("2", "completed", { company_id: "z", closed_at: "x" }), view("3", "in_progress", { company_id: "z" })]);
    expect(out.find((c) => c.id === "z")!.delegated).toBe(2);
  });

  it("describes the assistant itself", () => {
    const base = { available: true, paused: false, thinking: false, counts: { open: 0, needsOwner: 0 } };
    expect(assistantStatus({ ...base, available: false }).label).toBe("Not in this build");
    expect(assistantStatus(base).label).toBe("Ready");
    expect(assistantStatus({ ...base, paused: true }).label).toBe("Automatic paused");
    expect(assistantStatus({ ...base, thinking: true }).label).toBe("Replying");
    expect(assistantStatus({ ...base, counts: { open: 1, needsOwner: 0 } }).label).toBe("1 request in progress");
    expect(assistantStatus({ ...base, counts: { open: 3, needsOwner: 2 } })).toMatchObject({ key: "needs_you", label: "2 need you" });
  });
});

describe("the assistant in another language", () => {
  afterEach(() => setLocale("en"));
  it("leaves no English in statuses, badges and links", async () => {
    await setLocale("pl");
    expect(delegationLook({ status: "in_progress", outcome: null, closed_at: null }).label).toBe("W toku");
    expect(outcomeLook("applied").label).toBe("Utworzono projekt");
    expect(messageKindLook("report", outcomeLook("completed")).label).toBe("Raport: gotowe");
    expect(proposalReason("split")).toContain("Potwierdź");
    expect(proposalReason("from_a_newer_app")).toBeNull();
    expect(delegationKindLabel("question")).toBe("pytanie");
    expect(assistantStatus({ available: true, paused: false, thinking: false, counts: { open: 3, needsOwner: 0 } }).label).toBe("3 prośby w toku");
  });
});
