/**
 * One question from an employee: the choices with the recommended one marked
 * and explained, room for the owner's own words, and how long it has waited.
 * Answering is all it does. It never approves an action, and says so.
 */
import { MessageCircleQuestion, Send } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-router";
import { Badge, Button, Field, cx } from "@/components/ui";
import { MAX_ANSWER_CHARS, type QuestionAnswer, type QuestionView } from "@/lib/api-questions";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { answerFrom, type Pick } from "./logic";
import "./questions.css";
import { taskTitle } from "@/lib/backendText";

export interface QuestionCardProps {
  question: QuestionView;
  /** An answer is being sent. */
  busy?: boolean;
  onAnswer: (answer: QuestionAnswer) => void;
  /** Leave the task link out where the card is already shown on that task. */
  hideTask?: boolean;
}

export function QuestionCard({ question: q, busy, onAnswer, hideTask }: QuestionCardProps) {
  const id = useId();
  const [pick, setPick] = useState<Pick>(q.recommended);
  const [own, setOwn] = useState("");
  const answer = answerFrom(pick, own);
  const tooLong = own.trim().length > MAX_ANSWER_CHARS;
  return (
    <form
      className="question-card"
      aria-labelledby={`${id}-q`}
      onSubmit={(e) => {
        e.preventDefault();
        if (answer && !busy) onAnswer(answer);
      }}
    >
      <header className="question-head">
        <MessageCircleQuestion size={16} aria-hidden className="question-icon" />
        <p className="question-who">
          <strong>{t("questions.asks", { name: q.employee_name })}</strong>
          {!hideTask && (
            <>
              {" · "}
              <Link to={`/tasks/${q.task_id}`}>{taskTitle(q.task_title)}</Link>
            </>
          )}
        </p>
        <time className="faint" dateTime={q.asked_at} title={formatRelative(q.asked_at)}>
          {t("questions.waitingSince", { when: formatDateTime(q.asked_at) })}
        </time>
      </header>
      <h3 id={`${id}-q`} className="question-text selectable">
        {q.question}
      </h3>
      {q.details && <p className="question-details selectable">{q.details}</p>}
      <div className="question-choices" role="radiogroup" aria-labelledby={`${id}-q`}>
        {q.choices.map((c, i) => (
          <label key={i} className={cx("question-choice", pick === i && "is-picked")}>
            <input type="radio" name={id} checked={pick === i} disabled={busy} onChange={() => setPick(i)} />
            <span className="question-choice-text">
              <span className="question-choice-label">
                {c.label} {i === q.recommended && <Badge tone="accent">{t("questions.recommended")}</Badge>}
              </span>
              {c.detail && <span className="muted">{c.detail}</span>}
              {i === q.recommended && <span className="muted">{t("questions.why", { reason: q.recommended_reason })}</span>}
            </span>
          </label>
        ))}
        <label className={cx("question-choice", pick === "own" && "is-picked")}>
          <input type="radio" name={id} checked={pick === "own"} disabled={busy} onChange={() => setPick("own")} />
          <span className="question-choice-text">
            <span className="question-choice-label">{t("questions.own")}</span>
          </span>
        </label>
      </div>
      {pick === "own" && (
        <Field label={t("questions.ownLabel")} error={tooLong ? t("questions.tooLong", { max: MAX_ANSWER_CHARS }) : undefined}>
          {(p) => <textarea className="textarea" rows={3} value={own} disabled={busy} onChange={(e) => setOwn(e.target.value)} {...p} />}
        </Field>
      )}
      <div className="question-actions">
        <Button type="submit" variant="primary" icon={Send} busy={busy} why={!answer && t("whyOff.answer")}>
          {t("questions.send")}
        </Button>
        <Button variant="ghost" disabled={busy} onClick={() => onAnswer({ kind: "leave_to_employee" })}>
          {t("questions.youDecide")}
        </Button>
      </div>
      <p className="faint question-note">{t("questions.notApproval")}</p>
    </form>
  );
}
