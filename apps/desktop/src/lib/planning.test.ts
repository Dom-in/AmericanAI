import { describe, expect, it } from "vitest";
import type { Plan, PlanningSession } from "./api-planning";
import { collectAnswers, describeEstimate, latestRevision, sessionActions, sortSessions, unansweredQuestions } from "./planning";

const plan: Plan = {
  version: 1,
  objective: "Launch the docs site",
  project_name: "Docs site",
  summary: "Write and publish the docs.",
  assumptions: [],
  open_questions: [
    { key: "q1", question: "Which domain?", blocks: ["t2"], answer: null },
    { key: "q2", question: "Who signs off?", blocks: [], answer: "The owner" },
  ],
  risks: [],
  milestones: [],
  tasks: [],
  staffing_gaps: [],
};

function session(id: string, updated_at: string, revisions = 0): PlanningSession {
  return {
    id,
    company: "c",
    requested_by: { kind: "owner", id: "u" },
    objective: "o",
    status: "awaiting_approval",
    failure_reason: null,
    revisions: Array.from({ length: revisions }, (_, i) => ({
      number: i + 1,
      plan,
      critique: { outcome: "not_requested" },
      produced_by: { kind: "initial_draft", requested_by: { kind: "owner", id: "u" } },
      model: null,
      attempts: 1,
      warnings: [],
      notes: [],
      created_at: updated_at,
    })),
    answers: {},
    approval: null,
    project: null,
    created_at: updated_at,
    updated_at,
  };
}

describe("planning", () => {
  it("allows only the moves the planner accepts in each state", () => {
    expect(sessionActions("awaiting_approval")).toEqual({ revise: true, approve: true, reject: true, retry: false });
    expect(sessionActions("needs_answers")).toEqual({ revise: true, approve: false, reject: true, retry: false });
    expect(sessionActions("failed")).toEqual({ revise: false, approve: false, reject: true, retry: true });
    expect(sessionActions("applied")).toEqual({ revise: false, approve: false, reject: false, retry: false });
    expect(sessionActions("rejected")).toEqual({ revise: false, approve: false, reject: false, retry: false });
  });

  it("collects typed answers by question key and lists the open ones", () => {
    expect(unansweredQuestions(plan).map((q) => q.key)).toEqual(["q1"]);
    expect(collectAnswers(plan, { q1: "  docs.example.org ", q2: "   ", zz: "ignored" })).toEqual([{ question: "q1", answer: "docs.example.org" }]);
  });

  it("words estimates with their unit", () => {
    expect(describeEstimate(null)).toBe("No estimate");
    expect(describeEstimate({ value: 1, unit: "days", basis: "b" })).toBe("1 day");
    expect(describeEstimate({ value: 2.5, unit: "hours", basis: "b" })).toBe("2.5 hours");
  });

  it("orders sessions by latest activity and finds the latest revision", () => {
    const sorted = sortSessions([session("a", "2026-01-01T00:00:00Z"), session("b", "2026-02-01T00:00:00Z", 2)]);
    expect(sorted.map((s) => s.id)).toEqual(["b", "a"]);
    expect(latestRevision(sorted[0]!)?.number).toBe(2);
    expect(latestRevision(sorted[1]!)).toBeNull();
  });
});
