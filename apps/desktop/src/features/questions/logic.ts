import { MAX_ANSWER_CHARS, type QuestionAnswer, type QuestionView } from "@/lib/api-questions";

/** What is picked on a card: one of the choices, or the owner's own words. */
export type Pick = number | "own";

/** The answer to send, or null while the card is not ready to be sent. */
export function answerFrom(pick: Pick, own: string): QuestionAnswer | null {
  if (pick !== "own") return { kind: "choice", index: pick };
  const text = own.trim();
  return text && text.length <= MAX_ANSWER_CHARS ? { kind: "text", text } : null;
}

export interface QuestionFilter {
  employeeId?: string;
  taskId?: string;
}

/** The questions for one employee or task, in the order given (longest wait first). */
export function filterQuestions(list: readonly QuestionView[], { employeeId, taskId }: QuestionFilter): QuestionView[] {
  return list.filter((q) => (!employeeId || q.employee_id === employeeId) && (!taskId || q.task_id === taskId));
}
