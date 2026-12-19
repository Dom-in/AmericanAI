/** Pure helpers for plan-first: mode <-> form values, and a held plan as text. */
import type { ApprovalRequest } from "@/lib/api";
import { PLAN_SUBMIT, type PlanFirstMode } from "@/lib/api-plan-first";

export type ModeChoice = "inherit" | "off" | "always" | "large";

export const DEFAULT_MIN_EFFORT = 8;

export function choiceOf(mode: PlanFirstMode | null): ModeChoice {
  return mode ? mode.mode : "inherit";
}

/** The mode a form choice stands for; `null` means "use the wider setting". */
export function modeOf(choice: ModeChoice, minEffort: string): PlanFirstMode | null {
  switch (choice) {
    case "inherit":
      return null;
    case "off":
      return { mode: "off" };
    case "always":
      return { mode: "always" };
    case "large": {
      const n = Number(minEffort.trim());
      return { mode: "large", min_effort: minEffort.trim() === "" || !Number.isFinite(n) || n < 0 ? null : n };
    }
  }
}

/** Translation key and params describing a mode. */
export function describeMode(mode: PlanFirstMode): { key: string; params?: Record<string, number> } {
  if (mode.mode === "large") return mode.min_effort == null ? { key: "planFirst.modeLargeCriticalOnly" } : { key: "planFirst.modeLargeValue", params: { effort: mode.min_effort } };
  return { key: mode.mode === "always" ? "planFirst.modeAlways" : "planFirst.modeOff" };
}

/** The plan the employee handed in and that is waiting for a decision, if any. */
export function pendingPlan(approvals: ApprovalRequest[]): ApprovalRequest | null {
  return approvals.find((a) => a.tool === PLAN_SUBMIT && a.status === "pending") ?? null;
}

function strings(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((s): s is string => typeof s === "string" && s.trim() !== "").map((s) => s.trim()) : [];
}

/** A submitted plan's parts, read defensively from the held call's arguments (the model wrote them). */
export function planParts(args: unknown): { summary: string; steps: string[]; files: string[]; tools: string[]; risks: string } {
  const a = (args && typeof args === "object" ? args : {}) as Record<string, unknown>;
  const text = (v: unknown) => (typeof v === "string" ? v.trim() : "");
  return { summary: text(a.summary), steps: strings(a.steps), files: strings(a.files), tools: strings(a.tools), risks: text(a.risks) };
}

/** The plan as editable text (the starting point of an owner edit). */
export function planText(args: unknown): string {
  const p = planParts(args);
  const out: string[] = [];
  if (p.summary) out.push(p.summary, "");
  p.steps.forEach((s, i) => out.push(`${i + 1}. ${s}`));
  if (p.files.length) out.push("", ...p.files.map((f) => `- ${f}`));
  if (p.risks) out.push("", p.risks);
  return out.join("\n").trim();
}
