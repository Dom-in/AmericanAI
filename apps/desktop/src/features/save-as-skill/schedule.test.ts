import { describe, expect, it } from "vitest";
import type { ExtensionGrant } from "@/lib/api-extensions";
import type { SkillProposal } from "@/lib/api-skill-proposals";
import { formReady, MAX_TITLE, missingGrants, proposalOfRun, skillGrant, titleFromSkill, toRequest, type ScheduleForm } from "./schedule";

const form: ScheduleForm = { employee: "e1", title: " Release notes ", rhythm: "weekly", day: "mon", time: "09:00" };
const grant = (company_allows: boolean, employee_has: boolean | null): ExtensionGrant => ({ tool: "skill.a/b", kind: "skill", label: "b", known: true, company_allows, employee_has });

describe("scheduling a saved skill", () => {
  it("sends the schedule the backend expects", () => {
    expect(toRequest({ id: "p1" }, form, "Europe/Warsaw")).toEqual({
      proposal_id: "p1",
      employee_id: "e1",
      title: "Release notes",
      schedule: { kind: "weekly", days: ["mon"], time: "09:00", timezone: "Europe/Warsaw" },
    });
    expect(toRequest({ id: "p1" }, { ...form, rhythm: "weekdays" }, "UTC").schedule).toEqual({ kind: "weekdays", time: "09:00", timezone: "UTC" });
  });

  it("is ready only with an employee, a usable title and a time", () => {
    expect(formReady(form)).toBe(true);
    for (const bad of [{ employee: "" }, { title: "  " }, { title: "x".repeat(MAX_TITLE + 1) }, { title: "{{ trigger }}" }, { time: "" }, { time: "25:00" }]) {
      expect(formReady({ ...form, ...bad }), JSON.stringify(bad)).toBe(false);
    }
  });

  it("needs the skill from both the company and the employee", () => {
    expect(missingGrants([grant(true, true)], "skill.a/b")).toEqual({ company: false, employee: false });
    expect(missingGrants([grant(true, false)], "skill.a/b")).toEqual({ company: false, employee: true });
    expect(missingGrants([grant(false, true)], "skill.a/b")).toEqual({ company: true, employee: false });
    expect(missingGrants([], "skill.a/b")).toEqual({ company: true, employee: true });
  });

  it("names the grant only once the skill is installed", () => {
    expect(skillGrant({ package_id: null, skill_name: "notes" })).toBeNull();
    expect(skillGrant({ package_id: "local.learned.notes", skill_name: "notes" })).toBe("skill.local.learned.notes/notes");
  });

  it("finds what was saved from a run and makes a readable title", () => {
    const p = { id: "p1", source_ref: "run:r1" } as SkillProposal;
    expect(proposalOfRun([p], "r1")).toBe(p);
    expect(proposalOfRun([p], "r2")).toBeNull();
    expect(titleFromSkill("release-notes")).toBe("Release notes");
  });
});
