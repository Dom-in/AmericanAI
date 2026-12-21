import { describe, expect, it } from "vitest";
import { SIGNAL_LABEL, firstPassText, memoryKindLabel, memorySourceLabel, reviewerLabel, splitMemory } from "./learning";

describe("lessons and review numbers", () => {
  it("shows no rate before anything was reviewed", () => {
    expect(firstPassText({ tasks_reviewed: 0, first_pass_accepted: 0, first_pass_rate: null })).toBeNull();
  });

  it("shows the counts the rate comes from", () => {
    expect(firstPassText({ tasks_reviewed: 4, first_pass_accepted: 3, first_pass_rate: 0.75 })).toBe("3 of 4 reviewed tasks accepted at the first review (75%)");
    expect(firstPassText({ tasks_reviewed: 1, first_pass_accepted: 0, first_pass_rate: 0 })).toBe("0 of 1 reviewed task accepted at the first review (0%)");
  });

  it("names every signal and reviewer", () => {
    expect(Object.keys(SIGNAL_LABEL).sort()).toEqual(["accepted", "corrected", "failure", "repeated_failure", "sent_back"]);
    expect(reviewerLabel({ kind: "owner" })).toBe("you");
    expect(reviewerLabel({ kind: "employee", id: "e1" }, new Map([["e1", "Grace"]]))).toBe("Grace");
    expect(reviewerLabel({ kind: "employee", id: "e2" })).toBe("a manager");
  });
});

describe("the employee's memory", () => {
  it("separates lessons from the employee's own notes", () => {
    const items = [{ kind: "lesson" as const }, { kind: "fact" as const }, { kind: "convention" as const }];
    const { lessons, notes } = splitMemory(items);
    expect(lessons).toHaveLength(1);
    expect(notes.map((n) => n.kind)).toEqual(["fact", "convention"]);
  });

  it("names every kind and source in words, never as a raw key", () => {
    for (const k of ["decision", "known_bug", "failed_approach", "task_outcome", "lesson"] as const) {
      expect(memoryKindLabel(k)).not.toContain("memory.kind");
    }
    expect(memoryKindLabel("known_bug")).toBe("Known bug");
    expect(memorySourceLabel("user")).toBe("from you");
    expect(memorySourceLabel("url")).not.toContain("memory.source");
  });
});
