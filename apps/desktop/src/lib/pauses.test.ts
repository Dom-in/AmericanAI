import { afterEach, describe, expect, it } from "vitest";
import { MAX_PAUSE_HISTORY, MAX_PAUSE_TEXT, type PauseRecord, type PauseScope } from "./api-pauses";
import { setLocale } from "./i18n";
import { activePauseFor, departmentHold, employeePause, heldBecause, historyLimit, pauseTextProblem, sameScope, scopeText, sortHistory, splitHistory } from "./pauses";

const human = { user_id: "u1", session_id: "s1" };
function record(id: string, scope: PauseScope, over: Partial<PauseRecord> = {}): PauseRecord {
  return { id, company_id: "c1", scope, reason: `why ${id}`, paused_by: human, paused_at: "2026-12-18T10:00:00Z", resumed_by: null, resumed_at: null, resume_note: "", ...over };
}
const company: PauseScope = { kind: "company", id: "c1" };
const sales: PauseScope = { kind: "department", id: "d-sales" };
const ada: PauseScope = { kind: "employee", id: "e-ada" };

describe("pause logic", () => {
  afterEach(() => setLocale("en"));

  it("matches scopes by kind and id", () => {
    expect(sameScope(sales, { kind: "department", id: "d-sales" })).toBe(true);
    expect(sameScope(sales, { kind: "employee", id: "d-sales" })).toBe(false);
  });

  it("finds only the active pause on exactly this scope", () => {
    const pauses = [record("p1", company), record("p2", ada, { resumed_at: "2026-12-18T11:00:00Z" })];
    expect(activePauseFor(pauses, company)?.id).toBe("p1");
    expect(activePauseFor(pauses, ada)).toBeNull();
    expect(activePauseFor(undefined, company)).toBeNull();
  });

  it("finds what holds a department: its own, a parent's, then the company's", () => {
    const tree = [
      { id: "d-sales", parent_id: null },
      { id: "d-north", parent_id: "d-sales" },
      { id: "d-city", parent_id: "d-north" },
      { id: "d-ops", parent_id: null },
    ];
    expect(departmentHold([record("p1", sales)], tree, "d-city")?.id).toBe("p1");
    expect(departmentHold([record("p1", sales)], tree, "d-ops")).toBeNull();
    expect(departmentHold([record("p1", sales), record("p2", company)], tree, "d-ops")?.id).toBe("p2");
    expect(departmentHold([record("p2", company), record("p3", { kind: "department", id: "d-north" })], tree, "d-city")?.id).toBe("p3");
    expect(departmentHold([], tree, "d-city")).toBeNull();
    // A cycle in bad data ends instead of looping.
    const loop = [
      { id: "a", parent_id: "b" },
      { id: "b", parent_id: "a" },
    ];
    expect(departmentHold([record("p2", company)], loop, "a")?.id).toBe("p2");
  });

  it("reads an employee's hold from the paused-employees map", () => {
    const map = { "e-ada": { pause_id: "p1", scope: sales, reason: "Audit", since: "2026-12-18T10:00:00Z", by: human } };
    expect(employeePause(map, "e-ada")?.pause_id).toBe("p1");
    expect(employeePause(map, "e-bob")).toBeNull();
    expect(employeePause(undefined, "e-ada")).toBeNull();
  });

  it("checks reason and note text as the backend does", () => {
    expect(pauseTextProblem("   ", true)).toBe("empty");
    expect(pauseTextProblem("   ", false)).toBeNull();
    expect(pauseTextProblem("Budget", true)).toBeNull();
    expect(pauseTextProblem("x".repeat(MAX_PAUSE_TEXT), true)).toBeNull();
    expect(pauseTextProblem("x".repeat(MAX_PAUSE_TEXT + 1), true)).toBe("tooLong");
    // Characters, not UTF-16 units: 500 emoji are allowed, as in Rust.
    expect(pauseTextProblem("😀".repeat(MAX_PAUSE_TEXT), true)).toBeNull();
    expect(pauseTextProblem(`  ${"x".repeat(MAX_PAUSE_TEXT)}  `, true)).toBeNull();
  });

  it("keeps history requests within what the backend accepts", () => {
    expect(historyLimit(20)).toBe(20);
    expect(historyLimit(0)).toBe(1);
    expect(historyLimit(10_000)).toBe(MAX_PAUSE_HISTORY);
    expect(historyLimit(Number.NaN)).toBe(MAX_PAUSE_HISTORY);
    expect(historyLimit(7.9)).toBe(7);
  });

  it("orders history newest first and puts active pauses first", () => {
    const old = record("p1", company, { paused_at: "2026-12-01T09:00:00Z", resumed_at: "2026-12-02T09:00:00Z" });
    const mid = record("p2", sales, { paused_at: "2026-12-10T09:00:00.5Z" });
    const recent = record("p3", ada, { paused_at: "2026-12-17T09:00:00Z", resumed_at: "2026-12-17T10:00:00Z" });
    expect(sortHistory([old, recent, mid]).map((r) => r.id)).toEqual(["p3", "p2", "p1"]);
    const { active, ended } = splitHistory([old, recent, mid]);
    expect(active.map((r) => r.id)).toEqual(["p2"]);
    expect(ended.map((r) => r.id)).toEqual(["p3", "p1"]);
  });

  it("names scopes and says why something is held", async () => {
    const names = { company: "Acme", departments: new Map([["d-sales", "Sales"]]) };
    expect(scopeText(company, names)).toBe("Company: Acme");
    expect(scopeText(sales, names)).toBe("Department: Sales");
    expect(scopeText(ada, names)).toBe("Employee");
    expect(heldBecause({ scope: ada, reason: "Leave" }, ada, names)).toBe("Paused: Leave");
    expect(heldBecause({ scope: sales, reason: "Audit" }, ada, names)).toBe("Paused with Department: Sales. Reason: Audit");
    await setLocale("de");
    expect(scopeText(company, names)).toBe("Unternehmen: Acme");
    expect(heldBecause({ scope: ada, reason: "Urlaub" }, ada)).toBe("Pausiert: Urlaub");
    await setLocale("en");
  }, 30_000);
});
