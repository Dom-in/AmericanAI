/**
 * Presentation logic for projects and milestones: labels, tones, the status
 * moves the task engine allows, and honest wording for progress. Pure, unit tested.
 */
import type { TaskCounts } from "./api";
import type { Completion, MilestoneStatus, ProjectStatus } from "./api-projects";
import type { WorkTone } from "./work";
import { fixed } from "./format";
import { t as tt, localizeTable } from "@/lib/i18n";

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
  if (!completion) return tt("projects.nothingToMeasure");
  if (completion.basis === "task_count") return tt("projects.tasksDone", { done: completion.done, count: completion.total });
  const fmt = (n: number) => (Number.isInteger(n) ? String(n) : fixed(n, 1));
  return tt("projects.effortDone", { done: fmt(completion.done), total: fmt(completion.total) });
}

/** Objectives typed one per line. */
export function parseObjectives(text: string): string[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
}

localizeTable(PROJECT_STATUS, "projects.status", ["label", "meaning"]);
localizeTable(MILESTONE_STATUS, "projects.milestoneStatus", ["label"]);

/**
 * "In progress" counts only tasks somebody is working on (in progress, in
 * review, being tested). Assigned tasks that have not started only wait, and
 * are counted apart so the label and the number agree.
 */
export function inProgressSplit(c: Pick<TaskCounts, "by_status">): { working: number; waiting: number } {
  const n = (s: keyof TaskCounts["by_status"]) => c.by_status[s] ?? 0;
  return { working: n("in_progress") + n("reviewing") + n("testing"), waiting: n("assigned") };
}
