import { describe, expect, it } from "vitest";
import type { ApprovalRequest } from "@/lib/api";
import { choiceOf, describeMode, modeOf, pendingPlan, planParts, planText } from "./logic";

describe("plan-first form values", () => {
  it("round-trips every choice", () => {
    expect(modeOf("inherit", "")).toBeNull();
    expect(modeOf("off", "")).toEqual({ mode: "off" });
    expect(modeOf("always", "3")).toEqual({ mode: "always" });
    expect(modeOf("large", "8")).toEqual({ mode: "large", min_effort: 8 });
    expect(modeOf("large", "")).toEqual({ mode: "large", min_effort: null });
    expect(modeOf("large", "-2")).toEqual({ mode: "large", min_effort: null });
    expect(choiceOf(null)).toBe("inherit");
    expect(choiceOf({ mode: "large", min_effort: 5 })).toBe("large");
  });

  it("describes modes with translation keys", () => {
    expect(describeMode({ mode: "always" }).key).toBe("planFirst.modeAlways");
    expect(describeMode({ mode: "large", min_effort: 5 })).toEqual({ key: "planFirst.modeLargeValue", params: { effort: 5 } });
    expect(describeMode({ mode: "large", min_effort: null }).key).toBe("planFirst.modeLargeCriticalOnly");
  });
});

describe("held plans", () => {
  const held = (tool: string, status: ApprovalRequest["status"]) => ({ tool, status, arguments: {} }) as unknown as ApprovalRequest;

  it("finds only an undecided plan submission", () => {
    expect(pendingPlan([held("fs.write", "pending"), held("plan.submit", "rejected")])).toBeNull();
    expect(pendingPlan([held("plan.submit", "pending")])?.tool).toBe("plan.submit");
  });

  it("reads the model's arguments defensively and renders editable text", () => {
    expect(planParts(null)).toEqual({ summary: "", steps: [], files: [], tools: [], risks: "" });
    const args = { summary: " Split notes ", steps: ["Read", 3, "Write"], files: ["notes.md"], risks: "None" };
    expect(planParts(args).steps).toEqual(["Read", "Write"]);
    expect(planText(args)).toBe("Split notes\n\n1. Read\n2. Write\n\n- notes.md\n\nNone");
  });
});
