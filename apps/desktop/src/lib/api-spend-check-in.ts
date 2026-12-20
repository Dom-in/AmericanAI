/**
 * Spend check-ins (aai-budget check_in.rs, aai-app spend_check_in.rs; src-tauri
 * commands/spend_check_in.rs): a task asks the owner once when it passes an amount.
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime, type TaskId } from "./api";
import type { Money } from "./api-budget";

export type CheckInAnswer = "keep_going" | "keep_paused";

/** A task that waits on a check-in. Amounts are micros (millionths of a US dollar). */
export interface SpendCheckIn {
  task: TaskId;
  task_title: string;
  company: CompanyId;
  amount_micros: number;
  /** Known spend when the task asked; a lower bound when `unpriced_requests > 0`. */
  spent_micros: number;
  unpriced_requests: number;
  asked_at: IsoDateTime;
  /** Null while unanswered. */
  answer: CheckInAnswer | null;
  answered_by: string | null;
  answered_at: IsoDateTime | null;
}

export interface CheckInReply {
  check_in: SpendCheckIn;
  resumed: boolean;
  /** Why the task did not start again after "keep going". The answer is stored either way. */
  not_resumed: string | null;
}

export const spendCheckInApi = {
  /** Micros of a US dollar; null when check-ins are off. */
  amount: (companyId: CompanyId) => call<number | null>("spend_check_in_amount", { companyId }),
  /** Null turns check-ins off. */
  setAmount: (companyId: CompanyId, amount: Money | null) => call<null>("spend_check_in_set", { companyId, amount }),
  /** Unanswered first, then the ones the owner kept paused. */
  waiting: (companyId: CompanyId) => call<SpendCheckIn[]>("spend_check_ins", { companyId }),
  answer: (taskId: TaskId, answer: CheckInAnswer) => call<CheckInReply>("spend_check_in_answer", { taskId, answer }),
};
