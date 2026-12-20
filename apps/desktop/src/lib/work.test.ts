import { describe, expect, it } from "vitest";
import { notificationTarget } from "../app/NotificationBell";
import { AGENT_STATUSES, EMPLOYMENT_STATUSES, TASK_STATUSES, type Company, type EmployeeSummary, type OrgNode, type Task } from "./api";
import { pickCompany } from "./company";
import { AGENT_STATUS, EMPLOYMENT, ORG_NODE_H, ORG_NODE_W, ORG_STACK_INDENT, TASK_STATUS, columnKeyId, formatDuration, initials, isOpenTask, layoutOrgChart, orgEdgePath, prettyArguments, runFinished, runHeld, sortTasks } from "./work";

const person = (id: string): EmployeeSummary => ({ id, name: id, title: "t", role_kind: "specialist", status: "available", department_id: null, department_name: null, manager_id: null, avatar: "" });
const node = (id: string, reports: OrgNode[] = []): OrgNode => ({ employee: person(id), span: reports.reduce((n, r) => n + 1 + r.span, 0), reports });

describe("status vocabularies", () => {
  it("give every one of the seventeen run statuses its own label and icon", () => {
    expect(AGENT_STATUSES).toHaveLength(17);
    const looks = AGENT_STATUSES.map((s) => AGENT_STATUS[s]);
    expect(new Set(looks.map((l) => l.label)).size).toBe(17);
    expect(new Set(looks.map((l) => l.icon)).size).toBe(17);
    for (const look of looks) expect(look.meaning.length).toBeGreaterThan(0);
  });

  it("keep green for finished work only", () => {
    expect(AGENT_STATUSES.filter((s) => AGENT_STATUS[s].tone === "ok")).toEqual(["completed"]);
    expect(TASK_STATUSES.filter((s) => TASK_STATUS[s].tone === "ok")).toEqual(["completed"]);
    expect(EMPLOYMENT_STATUSES.filter((s) => EMPLOYMENT[s].tone === "ok")).toEqual([]);
  });

  it("cover every task and employment status", () => {
    for (const s of TASK_STATUSES) expect(TASK_STATUS[s].label).toBeTruthy();
    for (const s of EMPLOYMENT_STATUSES) expect(EMPLOYMENT[s].label).toBeTruthy();
    expect(TASK_STATUSES.filter((s) => !isOpenTask(s))).toEqual(["completed", "failed", "cancelled"]);
  });

  it("tell finished, running and held-up runs apart", () => {
    expect(runFinished("completed")).toBe(true);
    expect(runFinished("paused")).toBe(false);
    expect(runHeld({ status: "waiting_for_resources", executing: false })).toBe(true);
    expect(runHeld({ status: "waiting_for_approval", executing: false })).toBe(true);
    expect(AGENT_STATUS.waiting_for_approval.label).toBe("Waiting for your approval");
    expect(runHeld({ status: "working", executing: true })).toBe(false);
    expect(runHeld({ status: "failed", executing: false })).toBe(false);
  });
});

describe("layoutOrgChart", () => {
  const overlaps = (layout: ReturnType<typeof layoutOrgChart>) =>
    layout.nodes.some((a) => layout.nodes.some((b) => a !== b && Math.abs(a.x - b.x) < ORG_NODE_W && Math.abs(a.y - b.y) < ORG_NODE_H));

  it("is empty for an empty company", () => {
    expect(layoutOrgChart([])).toEqual({ nodes: [], edges: [], width: 0, height: 0 });
  });

  it("centres a manager of managers over their reports and stacks a team under its lead", () => {
    const layout = layoutOrgChart([node("ceo", [node("a", [node("a1"), node("a2"), node("a3")]), node("b"), node("c", [node("c1")])])]);
    const at = (id: string) => layout.nodes.find((n) => n.node.employee.id === id)!;
    expect(layout.nodes).toHaveLength(8);
    expect(layout.edges).toHaveLength(7);
    expect(at("ceo").x).toBe((at("a").x + at("c").x) / 2);
    expect(at("ceo").y).toBe(0);
    // a's three reports manage nobody: one column under a, indented.
    expect([at("a1").x, at("a2").x, at("a3").x]).toEqual(Array(3).fill(at("a").x + ORG_STACK_INDENT));
    expect(at("a1").y).toBeGreaterThan(at("a").y);
    expect(at("a3").y).toBeGreaterThan(at("a2").y);
    expect(layout.edges.filter((e) => e.shape === "stack")).toHaveLength(4);
    expect(overlaps(layout)).toBe(false);
    expect(layout.width).toBe(Math.max(...layout.nodes.map((n) => n.x)) + ORG_NODE_W);
    expect(layout.height).toBe(at("a3").y + ORG_NODE_H);
  });

  it("spreads the reports of a top-level manager side by side, even when they manage nobody", () => {
    const layout = layoutOrgChart([node("ceo", [node("x"), node("y"), node("z")])]);
    const ys = layout.nodes.filter((n) => n.depth === 1).map((n) => n.y);
    expect(new Set(ys).size).toBe(1);
    expect(overlaps(layout)).toBe(false);
  });

  it("hides the people under a collapsed manager", () => {
    const roots = [node("ceo", [node("a", [node("a1"), node("a2")]), node("b", [node("b1")])])];
    const layout = layoutOrgChart(roots, new Set(["a"]));
    expect(layout.nodes.map((n) => n.node.employee.id).sort()).toEqual(["a", "b", "b1", "ceo"]);
    expect(layoutOrgChart(roots, new Set(["ceo"])).nodes).toHaveLength(1);
  });

  it("draws connectors that start under the manager and end at the report", () => {
    expect(orgEdgePath({ shape: "tree", x1: 100, y1: 56, x2: 300, y2: 96 })).toBe("M 100 56 V 76 H 300 V 96");
    expect(orgEdgePath({ shape: "stack", x1: 12, y1: 56, x2: 24, y2: 96 })).toBe("M 12 56 V 96 H 24");
  });
});

describe("sortTasks", () => {
  const task = (title: string, extra: Partial<Task>): Task => ({ title, status: "ready", priority: "normal", assignee: null, deadline: null, updated_at: "2026-01-01T00:00:00Z", ...extra }) as Task;
  const tasks = [task("b", { priority: "low", assignee: "e2", deadline: "2026-03-01T00:00:00Z" }), task("a", { priority: "critical", status: "in_progress" }), task("c", { priority: "high", assignee: "e1", deadline: "2026-02-01T00:00:00Z", updated_at: "2026-02-01T00:00:00Z" })];
  const names = (id: string | null) => ({ e1: "Zed", e2: "Amy" })[id ?? ""] ?? "";
  const titles = (key: Parameters<typeof sortTasks>[1]["key"], dir: "asc" | "desc") => sortTasks(tasks, { key, dir }, names).map((t) => t.title);

  it("orders by priority with the most urgent first when ascending", () => {
    expect(titles("priority", "asc")).toEqual(["a", "c", "b"]);
    expect(titles("priority", "desc")).toEqual(["b", "c", "a"]);
  });

  it("puts work in motion ahead of work not started", () => {
    expect(titles("status", "asc")[0]).toBe("a");
  });

  it("keeps tasks without an assignee or deadline last in both directions", () => {
    expect(titles("assignee", "asc")).toEqual(["b", "c", "a"]);
    expect(titles("assignee", "desc")).toEqual(["c", "b", "a"]);
    expect(titles("deadline", "asc")).toEqual(["c", "b", "a"]);
    expect(titles("deadline", "desc")).toEqual(["b", "c", "a"]);
  });

  it("sorts by title and by last update, without mutating its input", () => {
    expect(titles("title", "asc")).toEqual(["a", "b", "c"]);
    expect(titles("updated", "desc")[0]).toBe("c");
    expect(tasks.map((t) => t.title)).toEqual(["b", "a", "c"]);
  });
});

describe("small helpers", () => {
  it("make initials from the first and last word", () => {
    expect(initials("Ada Lovelace")).toBe("AL");
    expect(initials("  grace  brewster  hopper ")).toBe("GH");
    expect(initials("Plato")).toBe("P");
    expect(initials("")).toBe("?");
  });

  it("format durations without inventing precision", () => {
    expect(formatDuration(42)).toBe("42s");
    expect(formatDuration(60 * 12 + 5)).toBe("12m");
    expect(formatDuration(3 * 3600 + 5 * 60)).toBe("3h 05m");
    expect(formatDuration(Number.NaN)).toBe("—");
  });

  it("show a tool call's arguments exactly", () => {
    expect(prettyArguments({ path: "a.txt" })).toBe('{\n  "path": "a.txt"\n}');
    expect(prettyArguments("raw")).toBe("raw");
    expect(prettyArguments(null)).toBe("");
  });

  it("identify board columns by kind and value", () => {
    expect(columnKeyId({ kind: "core", value: "ready" })).toBe("core:ready");
    expect(columnKeyId({ kind: "phase", value: "ready" })).not.toBe(columnKeyId({ kind: "core", value: "ready" }));
  });

  it("fall back to the first company when the remembered one is gone", () => {
    const companies = [{ id: "1" }, { id: "2" }] as Company[];
    expect(pickCompany(companies, "2")?.id).toBe("2");
    expect(pickCompany(companies, "gone")?.id).toBe("1");
    expect(pickCompany([], "1")).toBeNull();
  });

  it("send a notification to the screen where it can be acted on", () => {
    expect(notificationTarget({ kind: "approval_needed", title: "Approval needed: Ada", entities: { task: "t" } })).toBe("/reviews");
    expect(notificationTarget({ kind: "task_completed", title: "", entities: { task: "t" } })).toBe("/tasks/t");
    expect(notificationTarget({ kind: "agent_failed", title: "", entities: { employee: "e" } })).toBe("/employees/e");
    expect(notificationTarget({ kind: "system_notice", title: "", entities: {} })).toBeNull();
  });

  it("send an automation's question to Automations, where it is answered", () => {
    expect(notificationTarget({ kind: "approval_needed", title: "Automation needs your answer: Weekly post", entities: { company: "c" } })).toBe("/workflows");
    expect(notificationTarget({ kind: "approval_needed", title: "Automation needs your answer", entities: {} })).toBe("/workflows");
  });
});
