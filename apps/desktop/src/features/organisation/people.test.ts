import { describe, expect, it } from "vitest";
import type { Department, EmployeeRow, RoleKind } from "@/lib/api";
import { NO_FILTER, activeFilters, filterPeople, groupPeople } from "./people";

const dept = (id: string) => ({ id, name: id }) as Department;
const person = (name: string, role_kind: RoleKind, department_id: string | null, extra: { working?: boolean; skills?: string[]; status?: string } = {}) =>
  ({
    employee: { id: name, name, title: `${name} title`, role_kind, department_id, status: extra.status ?? "available", profile: { skills: (extra.skills ?? []).map((s) => ({ name: s, level: 3 })) } },
    run: extra.working ? { id: `run-${name}` } : null,
  }) as unknown as EmployeeRow;
const names = (rows: EmployeeRow[]) => rows.map((r) => r.employee.name);

describe("groupPeople", () => {
  it("puts people without a department first, then departments in the company's order, seniors first", () => {
    const rows = [person("Zoe", "specialist", "b"), person("Ada", "specialist", "a"), person("Max", "manager", "a"), person("Nora", "ceo", null)];
    const groups = groupPeople(rows, [dept("a"), dept("b")]);
    expect(groups.map((g) => [g.department?.id ?? null, names(g.people)])).toEqual([
      [null, ["Nora"]],
      ["a", ["Max", "Ada"]],
      ["b", ["Zoe"]],
    ]);
  });

  it("leaves out empty departments and never drops a person whose department is unknown", () => {
    const groups = groupPeople([person("Ada", "specialist", "gone")], [dept("a")]);
    expect(groups).toHaveLength(1);
    expect(groups[0]!.department).toBeNull();
    expect(names(groups[0]!.people)).toEqual(["Ada"]);
  });
});

describe("filterPeople", () => {
  const rows = [person("Ada", "specialist", "a", { working: true, skills: ["Writing"] }), person("Max", "manager", null, { status: "suspended" })];
  it("searches names, titles and skills", () => {
    expect(names(filterPeople(rows, { ...NO_FILTER, text: " writ " }))).toEqual(["Ada"]);
    expect(names(filterPeople(rows, { ...NO_FILTER, text: "max title" }))).toEqual(["Max"]);
  });
  it("filters by department, status and activity", () => {
    expect(names(filterPeople(rows, { ...NO_FILTER, department: "none" }))).toEqual(["Max"]);
    expect(names(filterPeople(rows, { ...NO_FILTER, department: "a" }))).toEqual(["Ada"]);
    expect(names(filterPeople(rows, { ...NO_FILTER, status: "suspended" }))).toEqual(["Max"]);
    expect(names(filterPeople(rows, { ...NO_FILTER, activity: "working" }))).toEqual(["Ada"]);
    expect(names(filterPeople(rows, { ...NO_FILTER, activity: "idle" }))).toEqual(["Max"]);
  });
  it("counts only the filters that are out of sight", () => {
    expect(activeFilters({ ...NO_FILTER, text: "a" }, false)).toBe(0);
    expect(activeFilters({ ...NO_FILTER, status: "available" }, true)).toBe(2);
  });
});
