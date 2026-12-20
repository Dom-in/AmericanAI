import { describe, expect, it } from "vitest";
import type { CompanyGoals, Goal, TaskGoal } from "./api-goals";
import { goalOfTask, goalRows } from "./goals";

const goal = (id: string, status: Goal["status"] = "active"): Goal => ({ id, company_id: "c", title: id, why: "", status, created_at: "", updated_at: "" });
const task = (task_id: string, goal_id: string, over: Partial<TaskGoal> = {}): TaskGoal => ({ task_id, goal_id, via: "task", done: false, cancelled: false, ...over });
const data: CompanyGoals = {
  company_id: "c",
  goals: [goal("a"), goal("b", "dropped"), goal("empty")],
  projects: [{ project_id: "p", goal_id: "a" }],
  tasks: [task("t1", "a", { done: true }), task("t2", "a", { via: "project" }), task("t3", "a", { via: "project", cancelled: true }), task("t4", "b")],
  title_max_chars: 160,
  why_max_chars: 1000,
};

describe("goalRows", () => {
  it("lists only direct links, counts all work and leaves cancelled tasks out", () => {
    const [a, , empty] = goalRows(data);
    expect(a).toMatchObject({ projectIds: ["p"], taskIds: ["t1"], total: 2, done: 1 });
    expect(empty).toMatchObject({ projectIds: [], taskIds: [], total: 0, done: 0 });
  });
});

describe("goalOfTask", () => {
  it("finds the goal a task works towards, however it is linked", () => {
    expect(goalOfTask(data, "t2")?.id).toBe("a");
  });
  it("gives nothing for a dropped goal, an unlinked task or missing data", () => {
    expect(goalOfTask(data, "t4")).toBeNull();
    expect(goalOfTask(data, "nope")).toBeNull();
    expect(goalOfTask(undefined, "t1")).toBeNull();
  });
});
