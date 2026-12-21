import type { IsoDateTime, TaskStatus } from "@/lib/api";
import { isOpenTask } from "@/lib/work";

/** How close an open task is to its deadline. Finished tasks and tasks without a deadline have no state. */
export type DueState = "overdue" | "soon" | "later";

const DAY_MS = 24 * 60 * 60 * 1000;

export function dueState(deadline: IsoDateTime | null, status: TaskStatus, now: Date = new Date()): DueState | null {
  if (!deadline || !isOpenTask(status)) return null;
  const at = Date.parse(deadline);
  if (Number.isNaN(at)) return null;
  const left = at - now.getTime();
  if (left < 0) return "overdue";
  return left <= DAY_MS ? "soon" : "later";
}

/** Text filter shared by the list and the board: title and description, case-insensitive. */
export function matchesText(task: { title: string; description: string }, needle: string): boolean {
  const n = needle.trim().toLowerCase();
  return !n || `${task.title} ${task.description}`.toLowerCase().includes(n);
}

/** Assignee filter: "" is anyone, "none" is unassigned, anything else an employee id. */
export function matchesAssignee(assignee: string | null, filter: string): boolean {
  if (filter === "") return true;
  if (filter === "none") return assignee === null;
  return assignee === filter;
}

/**
 * Tasks the app makes to answer a chat message. They are shown in the chat, so task lists
 * leave them out unless the owner asks for them.
 */
export const isChatAnswer = (task: { spec: { kind: string | null } }): boolean => task.spec.kind === "chat_reply";

/** The three-way switch above the task list. */
export type TaskScope = "open" | "finished" | "all";

export function matchesScope(status: TaskStatus, scope: TaskScope): boolean {
  return scope === "all" || isOpenTask(status) === (scope === "open");
}
