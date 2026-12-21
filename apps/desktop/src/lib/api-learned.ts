/**
 * "What your team has learned" (aai-app learned.rs over aai-workforce
 * improve). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type TaskId, type Uuid } from "./api";

/** `FailureRule`: how the work went wrong, by fixed rules over recorded facts. */
export type FailureRule = "sent_back" | "step_limit" | "loop_breaker" | "tool_failing" | "answer_cut_off" | "request_rejected" | "external_app" | "blocker" | "unknown";

/** A `FailureRule`, or where a lesson from a review came from. */
export type LearnedRule = FailureRule | "accepted" | "corrected" | "repeated_failure";

export type LearnedState = "trying" | "kept" | "retired" | "forgotten";

export type LearnedAction = "learned" | "came_up_again" | "helped" | "did_not_help" | "made_room" | "kept" | "changed" | "forgotten" | "undone" | "shared";

/** `Tally`: tasks with the problem, of tasks that could have had it. */
export interface Tally {
  with_problem: number;
  tasks: number;
}

export interface Measure {
  before: Tally;
  after: Tally;
  /** Later tasks needed before anything is said. */
  needed: number;
  verdict: "not_enough_data" | "helped" | "did_not_help";
}

export interface LearnedEvent {
  at: IsoDateTime;
  by_owner: boolean;
  action: LearnedAction;
  measure: Measure | null;
}

export interface ShareTarget {
  employee_id: EmployeeId;
  name: string;
  title: string;
  same_role: boolean;
  same_project: boolean;
}

export interface LearnedItem {
  id: Uuid;
  company_id: CompanyId;
  employee_id: EmployeeId;
  employee_name: string;
  /** Advice is only shown to the owner; the app never acts on it. */
  kind: "lesson" | "advice";
  rule: LearnedRule;
  tool: string | null;
  state: LearnedState;
  decided_by_owner: boolean;
  /** What the employee is given. Empty for advice. */
  text: string;
  edited: boolean;
  task_id: TaskId | null;
  task_title: string | null;
  created_at: IsoDateTime;
  times: number;
  given_to: number;
  /** `null`: there is nothing to count. */
  measure: Measure | null;
  /** The colleague who learned it first, when the owner passed it on. */
  shared_from: string | null;
  /** Colleagues who could use it too. Only for a lesson that is kept. */
  share_with: ShareTarget[];
  can_undo: LearnedAction | null;
  /** Oldest first. */
  history: LearnedEvent[];
}

export interface FailureItem {
  id: Uuid;
  employee_id: EmployeeId;
  employee_name: string;
  task_id: TaskId;
  task_title: string;
  at: IsoDateTime;
  rule: FailureRule;
  cause: "model" | "instruction" | "tool" | "environment" | "planning" | "unknown";
  facts: { steps: number; tool_calls: number; tool_failures: number; worst_tool: string | null; worst_tool_failures: number; cut_offs: number; model: string | null; external: boolean };
  learned_id: Uuid | null;
}

/** Work done again and again, with a drafted skill that waits for the owner. */
export interface RepeatedWork {
  task_id: TaskId;
  task_title: string;
  times: number;
  proposal_id: string;
  skill_name: string;
}

/** What a usual task took; `null`: not known. Only shown, it does not decide who is named. */
export interface Effort {
  /** Without waiting and review. */
  seconds: number | null;
  tokens: number | null;
  cost_usd: number | null;
}

/** Employees or models side by side for one kind of work. */
export interface BestFor {
  /** A task category, or the word a plan used. */
  work_kind: string;
  compared: "employees" | "models";
  /** Best first; those with too little work last. */
  options: { id: string; name: string; tally: Tally; usual: Effort }[];
  verdict: "not_enough_data" | "no_clear_difference" | "first";
  /** Tasks each needs before anything is said. */
  needed: number;
}

export interface CompanyLearning {
  company_id: CompanyId;
  /** Newest first. */
  items: LearnedItem[];
  /** The latest, newest first. */
  failures: FailureItem[];
  repeated: RepeatedWork[];
  best: BestFor[];
  /** Names of employees whose learning is switched off. */
  switched_off: string[];
}

/** Finished work a message in the chat can be about. */
export interface ChatWork {
  task_id: TaskId;
  title: string;
  finished_at: IsoDateTime;
}

/** aai-app `ChatLessons`: which of the owner's messages to one employee can become a lesson. */
export interface ChatLessons {
  /** False while the employee's learning is off, or when this person may not change what they are told. */
  offered: boolean;
  /** Latest first. */
  work: ChatWork[];
  /** Ids of messages that are lessons already. */
  remembered: string[];
}

/** `LearnedDecision`. */
export type LearnedDecision = { decision: "keep" } | { decision: "change"; text: string } | { decision: "forget" } | { decision: "undo" } | { decision: "share"; with: EmployeeId[] };

/** The backend's `LESSON_MAX_CHARS`. */
export const LESSON_MAX_CHARS = 1500;

export const learnedApi = {
  company: (companyId: CompanyId) => call<CompanyLearning>("company_learning", { companyId }),
  task: (taskId: TaskId) => call<LearnedItem[]>("task_learned", { taskId }),
  chat: (employeeId: EmployeeId) => call<ChatLessons>("chat_lessons", { employeeId }),
  /** Keep the owner's own message as a lesson, in the words given here. */
  fromChat: (employeeId: EmployeeId, messageId: string, taskId: TaskId, text: string) => call<Uuid>("chat_lesson_add", { employeeId, messageId, taskId, text }),
  decide: (id: Uuid, decision: LearnedDecision) => call<null>("learned_decide", { id, decision }),
} as const;
