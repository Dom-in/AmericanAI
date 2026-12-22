/** The Activity screen's model: references inside events, names, time ranges and grouping by task. */
import type { AppEvent } from "./api";
import { formatDate, formatRelativeDay, localizeFields, t } from "@/lib/i18n";
import { taskTitle } from "./backendText";

export interface EmployeeName {
  name: string;
  title: string;
  company_id: string;
}

export interface TaskName {
  title: string;
  company_id: string;
}

/** aai-app `ActivityNames`: names of what a page of events refers to. Missing ids were deleted. */
export interface ActivityNames {
  companies: Record<string, string>;
  /** Companies the owner deleted, under the name they had. */
  deleted_companies?: Record<string, string>;
  employees: Record<string, EmployeeName>;
  tasks: Record<string, TaskName>;
}

export const EMPTY_NAMES: ActivityNames = { companies: {}, employees: {}, tasks: {} };

export function mergeNames(pages: readonly { names?: ActivityNames }[]): ActivityNames {
  const out: ActivityNames = { companies: {}, employees: {}, tasks: {} };
  for (const p of pages) {
    if (!p.names) continue;
    // A deleted company is named too, and always as deleted.
    for (const [id, name] of Object.entries(p.names.deleted_companies ?? {})) out.companies[id] = t("companyDelete.deletedName", { name });
    Object.assign(out.companies, p.names.companies);
    Object.assign(out.employees, p.names.employees);
    Object.assign(out.tasks, p.names.tasks);
  }
  return out;
}

export interface EventRefs {
  companyId: string | null;
  /** The employee the event is about, else the task's assignee. */
  employeeId: string | null;
  taskId: string | null;
}

function str(payload: unknown, key: string): string | null {
  if (typeof payload !== "object" || payload === null) return null;
  const v = (payload as Record<string, unknown>)[key];
  return typeof v === "string" && v !== "" ? v : null;
}

export function eventRefs(event: Pick<AppEvent, "payload">, names: ActivityNames = EMPTY_NAMES): EventRefs {
  const taskId = str(event.payload, "task_id");
  const employeeId = str(event.payload, "employee_id") ?? str(event.payload, "assignee_id");
  const companyId =
    str(event.payload, "company_id") ?? (taskId ? names.tasks[taskId]?.company_id : undefined) ?? (employeeId ? names.employees[employeeId]?.company_id : undefined) ?? null;
  return { companyId, employeeId, taskId };
}

export type TimeRange = "hour" | "today" | "week" | "month" | "all";

export const TIME_RANGES: readonly { value: TimeRange; label: string }[] = [
  { value: "hour", label: "Last hour" },
  { value: "today", label: "Today" },
  { value: "week", label: "7 days" },
  { value: "month", label: "30 days" },
  { value: "all", label: "All time" },
];
for (const r of TIME_RANGES) localizeFields(r, `records.time.${r.value}`, ["label"]);

/** The lower bound for a range, as an ISO string, or null for all time. "Today" is the local day. */
export function sinceFor(range: TimeRange, now: Date = new Date()): string | null {
  switch (range) {
    case "hour":
      return new Date(now.getTime() - 3_600_000).toISOString();
    case "today": {
      const d = new Date(now);
      d.setHours(0, 0, 0, 0);
      return d.toISOString();
    }
    case "week":
      return new Date(now.getTime() - 7 * 86_400_000).toISOString();
    case "month":
      return new Date(now.getTime() - 30 * 86_400_000).toISOString();
    case "all":
      return null;
  }
}

export type FeedItem =
  | { type: "event"; event: AppEvent }
  | {
      type: "task";
      /** Stable key: the newest event's id. */
      key: string;
      taskId: string;
      /** Newest first. */
      events: AppEvent[];
      employeeIds: string[];
      failed: number;
      /** From the oldest to the newest event, in milliseconds. */
      spanMs: number;
    };

/**
 * Consecutive events about the same task become one group (two or more);
 * everything else stays a single row. Input and output are newest first.
 */
export function groupByTask(events: readonly AppEvent[], isFailure: (e: AppEvent) => boolean): FeedItem[] {
  const out: FeedItem[] = [];
  let run: AppEvent[] = [];
  let runTask: string | null = null;
  const flush = () => {
    if (run.length === 0) return;
    if (run.length === 1 || runTask === null) {
      for (const event of run) out.push({ type: "event", event });
    } else {
      const employeeIds: string[] = [];
      for (const e of run) {
        const id = eventRefs(e).employeeId;
        if (id && !employeeIds.includes(id)) employeeIds.push(id);
      }
      const newest = new Date(run[0]!.at).getTime();
      const oldest = new Date(run[run.length - 1]!.at).getTime();
      out.push({ type: "task", key: run[0]!.id, taskId: runTask, events: run, employeeIds, failed: run.filter(isFailure).length, spanMs: Math.max(0, newest - oldest) });
    }
    run = [];
    runTask = null;
  };
  for (const event of events) {
    const taskId = eventRefs(event).taskId;
    if (taskId === null || taskId !== runTask) flush();
    run.push(event);
    runTask = taskId;
    if (taskId === null) flush();
  }
  flush();
  return out;
}

/** "2 min 10 s", "45 s", "3 h 5 min". */
export function formatSpan(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return s % 60 === 0 ? `${m} min` : `${m} min ${s % 60} s`;
  const h = Math.floor(m / 60);
  return m % 60 === 0 ? `${h} h` : `${h} h ${m % 60} min`;
}

/** The local calendar day of an event, for day separators: "Today", "Yesterday" or a date. */
export function dayLabel(iso: string, now: Date = new Date()): string {
  const d = new Date(iso);
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((start(now) - start(d)) / 86_400_000);
  if (diff === 0 || diff === 1) return formatRelativeDay(diff);
  return formatDate(d, { weekday: "long", month: "long", day: "numeric", ...(d.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }) });
}

export interface FeedDay {
  /** The newest item's id: stable while older pages load. */
  key: string;
  day: string;
  items: FeedItem[];
}

/** Feed items under their local calendar day. A task group belongs to the day of its newest event. */
export function splitByDay(items: readonly FeedItem[], now: Date = new Date()): FeedDay[] {
  const out: FeedDay[] = [];
  for (const item of items) {
    const newest = item.type === "event" ? item.event : item.events[0]!;
    const day = dayLabel(newest.at, now);
    const last = out[out.length - 1];
    if (last?.day === day) last.items.push(item);
    else out.push({ key: newest.id, day, items: [item] });
  }
  return out;
}

/** Who and what an event is about, in names. Unknown ids read as removed. */
export function describeRefs(refs: EventRefs, names: ActivityNames, show: { company: boolean; employee: boolean; task: boolean }): string[] {
  const parts: string[] = [];
  if (show.employee && refs.employeeId) parts.push(names.employees[refs.employeeId]?.name ?? t("activity.removedEmployee"));
  if (show.task && refs.taskId) parts.push(taskTitle(names.tasks[refs.taskId]?.title) ?? t("activity.removedTask"));
  if (show.company && refs.companyId) parts.push(names.companies[refs.companyId] ?? t("records.activity.removedCompany"));
  return parts;
}
