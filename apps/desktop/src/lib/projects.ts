/**
 * Presentation logic for projects and milestones: labels, tones, the status
 * moves the task engine allows, and honest wording for progress. Pure, unit tested.
 */
import type { Completion, MilestoneStatus, ProjectStatus } from "./api-projects";
import { plural } from "./format";
import type { WorkTone } from "./work";

export const PROJECT_STATUS: Record<ProjectStatus, { label: string; tone: WorkTone; meaning: string }> = {
  planning: { label: "Planning", tone: "neutral", meaning: "Being scoped; its tasks are not handed out yet." },
  active: { label: "Active", tone: "accent", meaning: "Work is under way." },
  paused: { label: "Paused", tone: "warn", meaning: "On hold." },
  completed: { label: "Completed", tone: "ok", meaning: "Every task is completed or cancelled." },
  cancelled: { label: "Cancelled", tone: "neutral", meaning: "Abandoned. This cannot be undone." },
};

/** Mirrors `ProjectStatus::allowed_next` (aai-tasks/src/status.rs). The backend still decides. */
export const PROJECT_NEXT: Record<ProjectStatus, readonly ProjectStatus[]> = {
  planning: ["active", "paused", "cancelled"],
  active: ["planning", "paused", "completed", "cancelled"],
  paused: ["planning", "active", "cancelled"],
  completed: ["active"],
  cancelled: [],
};

export const MILESTONE_STATUS: Record<MilestoneStatus, { label: string; tone: WorkTone }> = {
  empty: { label: "No tasks", tone: "neutral" },
  not_started: { label: "Not started", tone: "neutral" },
  in_progress: { label: "In progress", tone: "accent" },
  reached: { label: "Reached", tone: "ok" },
};

/**
 * Progress as the counts behind it, never a bare percentage. `null` means the
 * task engine had nothing to measure (no tasks, or all cancelled).
 */
export function describeCompletion(completion: Completion | null): string {
  if (!completion) return "Nothing to measure yet";
  if (completion.basis === "task_count") return `${completion.done} of ${plural(completion.total, "task")} done`;
  const fmt = (n: number) => (Number.isInteger(n) ? String(n) : n.toFixed(1));
  return `${fmt(completion.done)} of ${fmt(completion.total)} estimated effort done`;
}

/** Objectives typed one per line. */
export function parseObjectives(text: string): string[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
}
