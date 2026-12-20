import { describe, expect, it } from "vitest";
import type { PendingApproval, WorkflowStep } from "@/lib/api-automations";
import { askableSteps, askForm, askProblems, questionBefore, toAskStep, unansweredNote } from "./ask";

const step = (id: string, type: string, rest: Record<string, unknown> = {}): WorkflowStep => ({ id, name: "", type, next: null, ...rest });
const gate = (rest: Record<string, unknown> = {}) => step("ask-send", "approval", { next: "send", prompt: "Send it?", timeout_secs: 7200, if_unanswered: "deny", ...rest });
const wf = (...steps: WorkflowStep[]) => ({ entry: steps[0]!.id, steps });

describe("questionBefore", () => {
  it("finds the question every way to the step goes through", () => {
    expect(questionBefore(wf(step("make", "action", { next: "ask-send" }), gate(), step("send", "action")), "send")?.id).toBe("ask-send");
  });

  it("does not count one that can be passed by", () => {
    expect(questionBefore(wf(step("make", "branch", { then: "ask-send", otherwise: "send" }), gate(), step("send", "action")), "send")).toBeNull();
    expect(questionBefore(wf(gate({ on_reject: "send" }), step("send", "action")), "send")).toBeNull();
    expect(questionBefore({ entry: "send", steps: [gate(), step("send", "action")] }, "send")).toBeNull();
  });
});

describe("the form", () => {
  const asked = (rest: Record<string, unknown>) => askForm(wf(gate(rest), step("send", "action")), "send", "");

  it("suggests a daily reminder for a new question", () => {
    expect(askForm(wf(step("send", "action")), "send", "Go?")).toEqual({ question: "Go?", choice: "remind", hours: 24 });
  });

  it("shows what is set now", () => {
    expect(asked({})).toEqual({ question: "Send it?", choice: "deny", hours: 2 });
    expect(asked({ if_unanswered: "remind" }).choice).toBe("remind");
    expect(asked({ timeout_secs: null }).choice).toBe("wait");
    // Saved before the choice existed: silence means no.
    expect(asked({ if_unanswered: undefined }).choice).toBe("deny");
  });

  it("says what is missing and builds the backend's shape", () => {
    expect(askProblems({ question: " ", choice: "wait", hours: 0 })).toEqual(["needQuestion"]);
    expect(askProblems({ question: "Go?", choice: "remind", hours: 0 })).toEqual(["needHours"]);
    expect(askProblems({ question: "Go?", choice: "deny", hours: 1.5 })).toEqual(["needHours"]);
    expect(toAskStep({ question: " Go? ", choice: "deny", hours: 3 })).toEqual({ question: "Go?", if_unanswered: { type: "deny", hours: 3 } });
    expect(toAskStep({ question: "Go?", choice: "wait", hours: 3 })).toEqual({ question: "Go?", if_unanswered: { type: "wait" } });
  });

  it("offers only steps that do something", () => {
    expect(askableSteps(wf(gate(), step("send", "action"), step("end", "stop"))).map((s) => s.id)).toEqual(["send"]);
  });
});

describe("unansweredNote", () => {
  const held = (if_unanswered: PendingApproval["if_unanswered"], wake_at: string | null) => unansweredNote({ if_unanswered, run: { wake_at } as PendingApproval["run"] });

  it("says what comes next, and nothing when the run just waits", () => {
    expect(held("remind", "2026-12-21T09:00:00Z")).toEqual({ key: "heldRemind", at: "2026-12-21T09:00:00Z" });
    expect(held("deny", "2026-12-21T09:00:00Z")?.key).toBe("heldDeny");
    expect(held(null, "2026-12-21T09:00:00Z")).toBeNull();
    expect(held("deny", null)).toBeNull();
  });
});
