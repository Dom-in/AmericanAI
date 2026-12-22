import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Button, Field, Status, type Tone } from "@/components/ui";
import { LESSON_MAX_CHARS, type LearnedEvent, type LearnedItem } from "@/lib/api-learned";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { lessonText, numbersText, reasonText, verdictText } from "@/lib/learned";
import { ShareDialog } from "./ShareDialog";
import { useDecide } from "./useLearned";

function tone(item: LearnedItem): Tone {
  if (item.measure?.verdict === "helped") return "ok";
  return item.measure?.verdict === "did_not_help" ? "warn" : "neutral";
}

/** One thing learned: what, from which task, whether it helped, and what the owner can do about it. */
export function LearnedCard({ item }: { item: LearnedItem }) {
  const decide = useDecide(item);
  const [editing, setEditing] = useState(false);
  const [sharing, setSharing] = useState(false);
  const advice = item.kind === "advice";
  const inUse = item.state === "trying" || item.state === "kept";
  const numbers = numbersText(item.measure);
  return (
    <li className="learned-card">
      <p className="learned-text selectable">{advice ? t(`learned.advice.${item.rule}`) : lessonText(item)}</p>
      <p className="learned-meta">
        <Link to={`/employees/${item.employee_id}`}>{item.employee_name}</Link>
        {` · ${reasonText(item.rule, item.tool)}`}
        {item.shared_from && ` · ${t("learned.sharedFrom", { name: item.shared_from })}`}
        {item.times > 1 && ` · ${t("learned.times", { count: item.times })}`}
        {item.task_id && item.task_title && (
          <>
            {` · ${t("learned.from")} `}
            <Link to={`/tasks/${item.task_id}`}>{item.task_title}</Link>
          </>
        )}
      </p>
      {!(advice && item.state === "trying") && (
        <p className="learned-result">
          <Status tone={tone(item)}>{verdictText(item.measure, item.rule)}</Status>
          {numbers && <span className="faint">{numbers}</span>}
        </p>
      )}
      <div className="learned-actions">
        {inUse && !item.decided_by_owner && (
          <Button size="sm" disabled={decide.isPending} onClick={() => decide.mutate({ decision: "keep" })}>
            {advice ? t("learned.didThis") : t("learned.keep")}
          </Button>
        )}
        {inUse && !advice && (
          <Button size="sm" variant="ghost" disabled={decide.isPending} onClick={() => setEditing(true)}>
            {t("learned.change")}
          </Button>
        )}
        {item.share_with.length > 0 && (
          <Button size="sm" variant="ghost" disabled={decide.isPending} onClick={() => setSharing(true)}>
            {t("learned.share")}
          </Button>
        )}
        {inUse && (
          <Button size="sm" variant="ghost" disabled={decide.isPending} onClick={() => decide.mutate({ decision: "forget" })}>
            {advice ? t("learned.notNeeded") : t("learned.forget")}
          </Button>
        )}
        {item.can_undo && (
          <Button size="sm" variant="ghost" disabled={decide.isPending} onClick={() => decide.mutate({ decision: "undo" })}>
            {inUse ? t("learned.undo", { step: t(`learned.step.${item.can_undo}`) }) : t("learned.useAgain")}
          </Button>
        )}
      </div>
      {item.history.length > 1 && (
        <Disclosure inline title={t("learned.history")}>
          <ol className="learned-history">
            {item.history.map((e, i) => (
              <Step key={i} step={e} />
            ))}
          </ol>
        </Disclosure>
      )}
      {editing && <ChangeDialog item={item} onClose={() => setEditing(false)} />}
      {sharing && <ShareDialog item={item} onClose={() => setSharing(false)} />}
    </li>
  );
}

function Step({ step }: { step: LearnedEvent }) {
  const numbers = numbersText(step.measure);
  return (
    <li>
      {t(`learned.step.${step.action}`)}
      <span className="faint">
        {` · ${step.by_owner ? t("learned.byYou") : t("learned.byApp")} · ${formatRelative(step.at)}`}
        {numbers && ` · ${numbers}`}
      </span>
    </li>
  );
}

/** The owner's own words for a lesson. The earlier ones stay until the change is undone or the lesson is deleted. */
function ChangeDialog({ item, onClose }: { item: LearnedItem; onClose: () => void }) {
  const decide = useDecide(item, onClose);
  const before = lessonText(item);
  const [text, setText] = useState(before);
  const length = [...text.trim()].length;
  const tooLong = length > LESSON_MAX_CHARS;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (length > 0 && !tooLong && text.trim() !== before) decide.mutate({ decision: "change", text: text.trim() });
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("learned.changeTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="learned-form" busy={decide.isPending} disabled={length === 0 || tooLong || text.trim() === before}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form id="learned-form" className="form" onSubmit={submit}>
        <Field label={t("learned.changeLabel", { name: item.employee_name })} hint={t("learned.changeHint")} error={tooLong ? t("learned.tooLong", { max: LESSON_MAX_CHARS }) : undefined}>
          {(p) => <textarea className="textarea" rows={5} value={text} onChange={(e) => setText(e.target.value)} data-autofocus {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}
