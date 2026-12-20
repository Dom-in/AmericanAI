/**
 * Questions employees ask the owner (aai-app questions.rs; src-tauri
 * commands/questions.rs). Answering needs a signed-in person and is audited
 * as `question.answer`. An answer is guidance for the employee: it is never a
 * tool approval. Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type RunId, type TaskId } from "./api";
import { queryKeys } from "./events";

export interface QuestionChoice {
  label: string;
  detail: string | null;
}

export type QuestionStatus = "open" | "answered" | "left_to_employee";

/** aai-workforce `EmployeeQuestion`. The texts are the employee's own words. */
export interface EmployeeQuestion {
  id: string;
  company_id: CompanyId;
  employee_id: EmployeeId;
  task_id: TaskId;
  run_id: RunId;
  question: string;
  details: string | null;
  /** Two to five. */
  choices: QuestionChoice[];
  /** Index into `choices`. */
  recommended: number;
  recommended_reason: string;
  asked_at: IsoDateTime;
  status: QuestionStatus;
  answer_choice: number | null;
  answer_text: string | null;
  answered_by: string | null;
  answered_at: IsoDateTime | null;
}

/** aai-app `QuestionView` (the question flattened in). */
export interface QuestionView extends EmployeeQuestion {
  employee_name: string;
  employee_title: string;
  company_name: string;
  task_title: string;
}

/** aai-workforce `QuestionAnswer`. */
export type QuestionAnswer = { kind: "choice"; index: number; text?: string | null } | { kind: "text"; text: string } | { kind: "leave_to_employee" };

export interface AnsweredQuestion {
  question: EmployeeQuestion;
  resumed: boolean;
  not_resumed_reason: string | null;
}

/** Longest answer in the owner's own words (aai-workforce `MAX_ANSWER_CHARS`). */
export const MAX_ANSWER_CHARS = 4000;

/** Under "work", so every run and task event refreshes the open questions. */
export const QUESTIONS_KEY = [...queryKeys.work, "questions"] as const;

export const questionsApi = {
  open: (company: CompanyId | null = null) => call<QuestionView[]>("questions_open", { company }),
  answer: (id: string, answer: QuestionAnswer) => call<AnsweredQuestion>("question_answer", { id, answer }),
};
