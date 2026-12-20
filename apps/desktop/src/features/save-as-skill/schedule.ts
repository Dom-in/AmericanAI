/**
 * "Run it on a schedule" for a skill saved from a finished run
 * (aai-app automations/skill_schedule.rs). Pure, so it is unit tested. The
 * backend checks everything again, and creates the schedule switched off.
 */
import { call, type EmployeeId, type IsoDateTime } from "@/lib/api";
import type { Workflow } from "@/lib/api-automations";
import type { ExtensionGrant } from "@/lib/api-extensions";
import type { SkillProposal } from "@/lib/api-skill-proposals";

export const WEEKDAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
export type Weekday = (typeof WEEKDAYS)[number];

export const RHYTHMS = ["daily_at", "weekdays", "weekly"] as const;
export type Rhythm = (typeof RHYTHMS)[number];

/** `aai_automation::Schedule`, the kinds a skill may use (at most once a day). */
export type SkillScheduleSpec = ({ kind: "daily_at" | "weekdays"; time: string } | { kind: "weekly"; days: Weekday[]; time: string }) & { timezone: string };

/** `SkillScheduleRequest`. */
export interface SkillScheduleRequest {
  proposal_id: string;
  employee_id: EmployeeId;
  title: string;
  schedule: SkillScheduleSpec;
}

/** `SkillSchedule`: the automation, switched off, and its next times if it were on. */
export interface SkillSchedule {
  workflow: Workflow;
  next_runs: IsoDateTime[];
}

export interface ScheduleForm {
  employee: string;
  title: string;
  rhythm: Rhythm;
  day: Weekday;
  time: string;
}

/** Same limit as the backend (MAX_TITLE_CHARS). */
export const MAX_TITLE = 120;

/** "release-notes" -> "Release notes". */
export function titleFromSkill(name: string): string {
  const words = name.replaceAll("-", " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function formReady(f: ScheduleForm): boolean {
  const title = f.title.trim();
  return f.employee !== "" && title !== "" && title.length <= MAX_TITLE && !title.includes("{{") && /^([01]\d|2[0-3]):[0-5]\d$/.test(f.time);
}

export function toRequest(proposal: Pick<SkillProposal, "id">, f: ScheduleForm, timezone: string): SkillScheduleRequest {
  const schedule: SkillScheduleSpec = f.rhythm === "weekly" ? { kind: "weekly", days: [f.day], time: f.time, timezone } : { kind: f.rhythm, time: f.time, timezone };
  return { proposal_id: proposal.id, employee_id: f.employee, title: f.title.trim(), schedule };
}

/** The permission an employee needs to use the installed skill; `null` until it is installed. */
export function skillGrant(p: Pick<SkillProposal, "package_id" | "skill_name">): string | null {
  return p.package_id ? `skill.${p.package_id}/${p.skill_name}` : null;
}

/** Both halves of the grant are needed: the company allows it and the employee holds it. */
export function missingGrants(grants: readonly ExtensionGrant[], tool: string): { company: boolean; employee: boolean } {
  const g = grants.find((x) => x.tool === tool);
  return { company: !g?.company_allows, employee: g?.employee_has !== true };
}

/** The proposal drafted from this run, if it was saved before. */
export function proposalOfRun(proposals: readonly SkillProposal[], runId: string): SkillProposal | null {
  return proposals.find((p) => p.source_ref === `run:${runId}`) ?? null;
}

export const skillScheduleApi = {
  create: (request: SkillScheduleRequest) => call<SkillSchedule>("skill_schedule_create", { request }),
};
