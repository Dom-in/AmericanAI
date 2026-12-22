/**
 * Lessons learned from reviews (aai-memory lessons.rs, aai-workforce
 * learning.rs; aai-app learning.rs). Same mirroring rules as `api.ts`.
 * Memory fields the screen does not use are left out.
 */
import { call, type EmployeeId, type IsoDateTime, type TaskId, type Uuid } from "./api";

export type MemoryId = Uuid;

/** `LessonSignal`. */
export type LessonSignal = "sent_back" | "accepted" | "repeated_failure" | "failure" | "corrected";

/** `LessonReviewer` (adjacently tagged `kind`/`id`). */
export type LessonReviewer = { kind: "owner" } | { kind: "system" } | { kind: "employee"; id: EmployeeId };

export interface LessonOccurrence {
  signal: LessonSignal;
  task: TaskId | null;
  decision_ref: string | null;
  reviewer: LessonReviewer;
  note: string | null;
  recorded_at: IsoDateTime;
}

/** The parts of aai-memory `Memory` the screen shows. */
export interface LessonMemory {
  id: MemoryId;
  title: string;
  content: string;
}

export interface Lesson {
  memory: LessonMemory;
  employee: EmployeeId;
  count: number;
  signal: LessonSignal;
  /** Oldest first. */
  occurrences: LessonOccurrence[];
  first_recorded_at: IsoDateTime;
  last_recorded_at: IsoDateTime;
}

export interface ReviewPeriodStats {
  start: IsoDateTime;
  tasks_reviewed: number;
  first_pass_accepted: number;
  /** `null` without reviews. */
  first_pass_rate: number | null;
  send_backs: number;
}

/** `ReviewStats`, weekly periods. */
export interface ReviewStats {
  employee: EmployeeId;
  tasks_reviewed: number;
  first_pass_accepted: number;
  first_pass_rate: number | null;
  send_backs: number;
  acceptances: number;
  periods: ReviewPeriodStats[];
  lessons: number;
  learning_enabled: boolean;
  computed_at: IsoDateTime;
}

/** aai-memory `Kind`. */
export type MemoryKind =
  | "decision"
  | "research"
  | "discovery"
  | "convention"
  | "instruction"
  | "known_bug"
  | "solution"
  | "failed_approach"
  | "skill"
  | "task_outcome"
  | "architecture"
  | "documentation"
  | "fact"
  | "lesson";

/** aai-memory `SourceKind`. */
export type MemorySourceKind = "task" | "run" | "message" | "document" | "url" | "user";

/** `EmployeeMemoryItem` (aai-app employee_memory.rs). */
export interface EmployeeMemoryItem {
  id: MemoryId;
  kind: MemoryKind;
  title: string;
  content: string;
  tags: string[];
  source: { kind: MemorySourceKind; reference: string };
  more_sources: number;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  version: number;
  superseded: boolean;
  expired: boolean;
  access_count: number;
  last_accessed_at: IsoDateTime | null;
}

/** `EmployeeMemory`: newest first; `total` can be more than `items`. */
export interface EmployeeMemory {
  employee: EmployeeId;
  items: EmployeeMemoryItem[];
  total: number;
}

/** `MemoryEdit`: `null` leaves a field as it is. */
export interface MemoryEdit {
  title: string | null;
  content: string | null;
}

export const learningApi = {
  lessons: (employeeId: EmployeeId) => call<Lesson[]>("employee_lessons", { employeeId }),
  reviewStats: (employeeId: EmployeeId) => call<ReviewStats>("employee_review_stats", { employeeId }),
  deleteLesson: (employeeId: EmployeeId, lessonId: MemoryId) => call<null>("lesson_delete", { employeeId, lessonId }),
  setEnabled: (employeeId: EmployeeId, enabled: boolean) => call<null>("learning_set_enabled", { employeeId, enabled }),
  memory: (employeeId: EmployeeId) => call<EmployeeMemory>("employee_memory", { employeeId }),
  updateMemory: (employeeId: EmployeeId, memoryId: MemoryId, edit: MemoryEdit) => call<EmployeeMemoryItem>("employee_memory_update", { employeeId, memoryId, edit }),
  deleteMemory: (employeeId: EmployeeId, memoryId: MemoryId) => call<null>("employee_memory_delete", { employeeId, memoryId }),
  forgetAll: (employeeId: EmployeeId) => call<number>("employee_memory_forget_all", { employeeId }),
} as const;
