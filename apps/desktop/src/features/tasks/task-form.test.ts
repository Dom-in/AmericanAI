import { describe, expect, it } from "vitest";
import { hasExtras } from "./task-form";

const spec = { kind: null, acceptance_criteria: [], required_skills: [], required_tools: [], required_capabilities: [], estimated_effort: null, budget_usd: null, model_policy: null, attachments: [] };
const plain = { priority: "normal", category: "other", deadline: null, spec } as const;

describe("hasExtras", () => {
  it("is false for a task that only has a title and a description", () => {
    expect(hasExtras(plain)).toBe(false);
  });
  it("is true as soon as one field behind More options is set, so editing never hides it", () => {
    expect(hasExtras({ ...plain, priority: "high" })).toBe(true);
    expect(hasExtras({ ...plain, category: "bug" })).toBe(true);
    expect(hasExtras({ ...plain, deadline: "2026-12-21T23:59:59Z" })).toBe(true);
    expect(hasExtras({ ...plain, spec: { ...spec, acceptance_criteria: ["Works"] } })).toBe(true);
    expect(hasExtras({ ...plain, spec: { ...spec, required_skills: ["sql"] } })).toBe(true);
  });
});
