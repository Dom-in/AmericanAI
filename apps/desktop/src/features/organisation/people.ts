/** Filtering and grouping of the people list. Pure, so it is unit tested. */
import type { Department, EmployeeRow, EmploymentStatus, RoleKind } from "@/lib/api";

export interface PeopleFilter {
  text: string;
  /** A department id, "none" for people without one, "" for everyone. */
  department: string;
  status: EmploymentStatus | "";
  activity: "" | "working" | "idle";
}

export const NO_FILTER: PeopleFilter = { text: "", department: "", status: "", activity: "" };

/** How many of the tucked-away filters are on; the search text is always in view, so it is not counted. */
export function activeFilters(f: PeopleFilter, includeRetired: boolean): number {
  return [f.department, f.status, f.activity, includeRetired].filter(Boolean).length;
}

export function filterPeople(rows: readonly EmployeeRow[], f: PeopleFilter): EmployeeRow[] {
  const needle = f.text.trim().toLowerCase();
  return rows.filter((r) => {
    const e = r.employee;
    if (needle && !`${e.name} ${e.title} ${e.profile.skills.map((s) => s.name).join(" ")}`.toLowerCase().includes(needle)) return false;
    if (f.department && (f.department === "none" ? e.department_id !== null : e.department_id !== f.department)) return false;
    if (f.status && e.status !== f.status) return false;
    if (f.activity === "working" && !r.run) return false;
    if (f.activity === "idle" && r.run) return false;
    return true;
  });
}

export interface PeopleGroup {
  /** The department, or null for people who are in none. */
  department: Department | null;
  people: EmployeeRow[];
}

const RANK: Record<RoleKind, number> = { ceo: 0, director: 1, manager: 2, specialist: 3 };

/**
 * One group per department that has someone to show, in the company's own order, with the most
 * senior person first. People without a department (usually the chief executive) come first.
 */
export function groupPeople(rows: readonly EmployeeRow[], departments: readonly Department[]): PeopleGroup[] {
  const known = new Set(departments.map((d) => d.id));
  const inOrder = (people: EmployeeRow[]) =>
    people.sort((a, b) => RANK[a.employee.role_kind] - RANK[b.employee.role_kind] || a.employee.name.localeCompare(b.employee.name));
  // A department this view does not list must not make its people disappear.
  const loose = rows.filter((r) => r.employee.department_id === null || !known.has(r.employee.department_id));
  const groups: PeopleGroup[] = [{ department: null, people: inOrder(loose) }];
  for (const d of departments) groups.push({ department: d, people: inOrder(rows.filter((r) => r.employee.department_id === d.id)) });
  return groups.filter((g) => g.people.length > 0);
}
