/**
 * The questions waiting for the owner, each with its answer form. Self-contained:
 * it loads the open questions, sends the answers and refreshes with run events.
 *
 * Mount it anywhere: pass `employeeId` in a conversation with one employee, or
 * `taskId` (with `hideTask`) on a task, to show only those questions.
 * It renders nothing while there is nothing to answer, unless `empty` is given.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { failText, LoadProblem } from "@/components/LoadProblem";
import { QUESTIONS_KEY, questionsApi, type QuestionAnswer, type QuestionView } from "@/lib/api-questions";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { filterQuestions, type QuestionFilter } from "./logic";
import { QuestionCard } from "./QuestionCard";
import "./questions.css";

export interface QuestionCardsProps extends QuestionFilter {
  hideTask?: boolean;
  /** Shown when nothing waits. Default: nothing. */
  empty?: ReactNode;
  /** Shown while loading. Default: nothing, so a conversation does not jump. */
  loading?: ReactNode;
}

export const useOpenQuestions = () => useQuery({ queryKey: QUESTIONS_KEY, queryFn: () => questionsApi.open() });

export function QuestionCards({ employeeId, taskId, hideTask, empty = null, loading = null }: QuestionCardsProps) {
  const open = useOpenQuestions();
  if (open.error) return <LoadProblem compact error={open.error} title={t("questions.loadFailed")} onRetry={() => void open.refetch()} />;
  if (!open.data) return <>{loading}</>;
  const list = filterQuestions(open.data, { employeeId, taskId });
  if (list.length === 0) return <>{empty}</>;
  return (
    <ul className="question-list" aria-label={t("questions.title")}>
      {list.map((q) => (
        <li key={q.id}>
          <Answerable question={q} hideTask={hideTask} />
        </li>
      ))}
    </ul>
  );
}

function Answerable({ question, hideTask }: { question: QuestionView; hideTask?: boolean }) {
  const client = useQueryClient();
  const name = question.employee_name;
  const send = useMutation({
    mutationFn: (answer: QuestionAnswer) => questionsApi.answer(question.id, answer),
    onSuccess: (done) => {
      if (done.resumed) toast("success", t("questions.sent"), t("questions.resumed", { name }));
      else toast("info", t("questions.sent"), t("questions.notResumed", { name, reason: done.not_resumed_reason ?? "" }));
    },
    onError: (e) => toast("error", t("questions.sendFailed"), failText(e)),
    // Also after a failure: it may have been answered elsewhere.
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.work }),
  });
  return <QuestionCard question={question} busy={send.isPending} onAnswer={(a) => send.mutate(a)} hideTask={hideTask} />;
}
