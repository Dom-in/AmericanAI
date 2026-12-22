import { describe, expect, it } from "vitest";
import { PROJECT_STATUSES } from "./api-projects";
import { invalidationsFor, queryKeys } from "./events";
import { MILESTONE_STATUS, PROJECT_NEXT, PROJECT_STATUS, describeCompletion, inProgressSplit, parseObjectives } from "./projects";

describe("project presentation", () => {
  it("counts as in progress only tasks someone works on, and the assigned ones that wait apart", () => {
    expect(inProgressSplit({ by_status: { assigned: 3, in_progress: 1, reviewing: 1, testing: 1, ready: 4, blocked: 2 } })).toEqual({ working: 3, waiting: 3 });
    expect(inProgressSplit({ by_status: { assigned: 2 } })).toEqual({ working: 0, waiting: 2 });
    expect(inProgressSplit({ by_status: {} })).toEqual({ working: 0, waiting: 0 });
  });

  it("labels every project status and mirrors the allowed moves", () => {
    for (const s of PROJECT_STATUSES) expect(PROJECT_STATUS[s].label.length).toBeGreaterThan(0);
    expect(PROJECT_NEXT.cancelled).toEqual([]);
    expect(PROJECT_NEXT.completed).toEqual(["active"]);
    for (const s of PROJECT_STATUSES) expect(PROJECT_NEXT[s]).not.toContain(s);
    expect(PROJECT_STATUSES.filter((s) => PROJECT_STATUS[s].tone === "ok")).toEqual(["completed"]);
    expect(MILESTONE_STATUS.reached.tone).toBe("ok");
  });

  it("states progress as the counts behind it, never as an invented percentage", () => {
    expect(describeCompletion(null)).toBe("Nothing to measure yet");
    expect(describeCompletion({ percent: 50, basis: "task_count", done: 1, total: 2 })).toBe("1 of 2 tasks done");
    expect(describeCompletion({ percent: 25, basis: "effort", done: 1.5, total: 6 })).toBe("1.5 of 6 estimated effort done");
    expect(describeCompletion({ percent: 0, basis: "task_count", done: 0, total: 1 })).not.toContain("%");
  });

  it("reads objectives one per line", () => {
    expect(parseObjectives("  Ship it \n\n Measure it\n")).toEqual(["Ship it", "Measure it"]);
    expect(parseObjectives("   ")).toEqual([]);
  });

  it("keeps project data under the tasks prefix, so task and project events refresh it", () => {
    expect(queryKeys.projectList("c")[0]).toBe("tasks");
    expect(queryKeys.projectDetail("p")[0]).toBe("tasks");
    for (const kind of ["project_created", "project_updated", "milestone_created", "milestone_reached", "task_status_changed"]) {
      expect(invalidationsFor({ kind }).map((p) => p.join("/"))).toContain("tasks");
    }
  });
});
