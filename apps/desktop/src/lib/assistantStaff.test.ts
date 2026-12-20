import { describe, expect, it } from "vitest";
import type { StaffProposal } from "./api-assistant-staff";
import { canPickCompany } from "./api-assistant-staff";
import { staffDetail, staffOutcome, todayIsEmpty, todayTarget } from "./assistantStaff";

const C = "0190f000-0000-7000-8000-000000000001";

describe("assistantStaff", () => {
  it("links Today rows to their records", () => {
    const row = { id: "abc", company_id: C, company_name: "Acme", title: "", detail: "", status: "" };
    expect(todayTarget({ ...row, kind: "task" })).toBe("/tasks/abc");
    expect(todayTarget({ ...row, kind: "plan_session" })).toBe("/planning/abc");
    expect(todayTarget({ ...row, kind: "url" })).toBe("/assistant");
    expect(todayIsEmpty({ needs_you: [], in_progress: [], done_today: [] })).toBe(true);
  });

  it("describes each kind of change with before and after", () => {
    expect(staffDetail({ type: "change_instructions", company_id: C, employee_id: "e", employee_name: "Ada", current_description: "", new_description: "Write tests" })).toEqual([
      "New instructions for Ada",
      "Now: (empty)",
      "Proposed: Write tests",
    ]);
    expect(staffDetail({ type: "raise_budget", company_id: C, current_monthly_usd: null, new_monthly_usd: 10 })).toEqual(["Monthly budget no budget to $10.00"]);
    expect(staffDetail({ type: "hire_employee", company_id: C, name: "", title: "Researcher", role_kind: "specialist", description: "", manager_id: null })[0]).toBe(
      "Hire a new employee as Researcher (specialist)",
    );
  });

  it("never reports success without a recorded outcome", () => {
    const base = { status: "accepted", apply_result: null } as unknown as StaffProposal;
    expect(staffOutcome(base).label).toBe("Accepted, not applied yet");
    expect(staffOutcome({ ...base, apply_result: "applied" }).tone).toBe("ok");
    expect(staffOutcome({ ...base, apply_result: "failed" }).tone).toBe("danger");
    expect(staffOutcome({ ...base, status: "pending" }).tone).toBe("warn");
  });

  it("allows picking a company only for an awaiting question with a kept request", () => {
    const c = { status: "awaiting", pending_action: {} } as never;
    expect(canPickCompany(c)).toBe(true);
    expect(canPickCompany({ ...(c as object), status: "answered" } as never)).toBe(false);
  });
});
