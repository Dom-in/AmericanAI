/**
 * Schedules in plain words (aai-automation phrase.rs; aai-app automations/plain.rs;
 * src-tauri commands/automations.rs). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime } from "./api";
import type { CheckSource, ModelPick } from "./api-automation-checks";
import type { Workflow } from "./api-automations";
import type { CostPreview, CostRange } from "./api-cost";

/** `Weekday`. */
export const WEEKDAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
export type Weekday = (typeof WEEKDAYS)[number];

/** `ScheduleSpec`: serde `tag = "kind"`. */
export type ScheduleSpec =
  | { kind: "cron"; expression: string }
  | { kind: "every_minutes"; minutes: number }
  | { kind: "every_hours"; hours: number }
  | { kind: "daily_at"; time: string }
  | { kind: "weekdays"; time: string }
  | { kind: "weekly"; days: Weekday[]; time: string };

/** `PhraseProblem`: why a sentence was not turned into a schedule. */
export type PhraseProblem =
  | { kind: "not_repeating" | "missing_day" | "missing_time" | "missing_task" | "more_than_one" | "too_long" }
  | { kind: "bad_time" | "unsupported"; text: string };

/** `PhraseReading`: read in code, without a model. */
export type PhraseReading = { status: "understood"; spec: ScheduleSpec; task: string; language: "english" | "polish" } | { status: "problem"; problem: PhraseProblem };

/** `ScheduledTaskDraft`: exactly what is previewed and then saved. */
export interface ScheduledTaskDraft {
  company_id: CompanyId;
  employee_id: EmployeeId | null;
  task: string;
  spec: ScheduleSpec;
  /** IANA zone. */
  timezone: string;
  /** Work only when this changed; null: every time. */
  check: CheckSource | null;
  /** Null: the employee's usual model. */
  model: ModelPick | null;
}

export interface ScheduledTaskPreview {
  next_runs: IsoDateTime[];
  /** Runs in the next 30 days. */
  runs_per_month: number;
  /** One run. */
  cost: CostPreview;
  /** Null without finished tasks to learn from. Never a guess. */
  month: CostRange | null;
  /** Tools the employee may already use; the schedule adds none. */
  tools: string[];
  /** The owner's reason when the employee is paused. */
  paused: string | null;
}

export const plainScheduleApi = {
  read: (text: string) => call<PhraseReading>("schedule_phrase_read", { text }),
  preview: (draft: ScheduledTaskDraft) => call<ScheduledTaskPreview>("scheduled_task_preview", { draft }),
  /** `enable` switches it on at once; otherwise it waits switched off. */
  create: (draft: ScheduledTaskDraft, enable: boolean) => call<Workflow>("automation_create_scheduled_task", { draft, enable }),
} as const;
