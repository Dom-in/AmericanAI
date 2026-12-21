import { Field, Switch } from "@/components/ui";
import type { AskFirst } from "@/lib/api-outcomes";
import { useT } from "@/lib/i18n";
import { ASK_FIRST, CHECK_IN_HOURS, parseDollars, type LimitsDraft } from "@/lib/outcomes";

interface Props {
  draft: LimitsDraft;
  onChange: (draft: LimitsDraft) => void;
  /** Show what is wrong (after the first try to save). */
  touched: boolean;
  deadlineOk: boolean;
}

/** Deadline and spending limit: the two limits every job must have. */
export function MainLimits({ draft, onChange, touched, deadlineOk }: Props) {
  const t = useT();
  return (
    <div className="form-row">
      <Field label={t("outcomes.field.deadline")} error={touched && !deadlineOk ? t("outcomes.field.deadlineBad") : null}>
        {(p) => <input className="input" type="datetime-local" value={draft.deadline} onChange={(e) => onChange({ ...draft, deadline: e.target.value })} {...p} />}
      </Field>
      <Field label={t("outcomes.field.cap")} hint={t("outcomes.field.capHint")} error={touched && parseDollars(draft.dollars) === null ? t("outcomes.field.capBad") : null}>
        {(p) => <input className="input" inputMode="decimal" value={draft.dollars} onChange={(e) => onChange({ ...draft, dollars: e.target.value })} {...p} />}
      </Field>
    </div>
  );
}

/** What it must ask about first, and how often it checks in. */
export function MoreLimits({ draft, onChange }: Pick<Props, "draft" | "onChange">) {
  const t = useT();
  const toggle = (action: AskFirst, on: boolean) => onChange({ ...draft, askFirst: on ? [...draft.askFirst, action] : draft.askFirst.filter((a) => a !== action) });
  return (
    <>
      <fieldset className="outcome-ask">
        <legend className="field-label">{t("outcomes.field.ask")}</legend>
        {ASK_FIRST.map((action) => (
          <Switch key={action} checked={draft.askFirst.includes(action)} onChange={(on) => toggle(action, on)} label={t(`outcomes.ask.${action}`)} />
        ))}
        <p className="field-hint">{t("outcomes.field.askHint")}</p>
      </fieldset>
      <Field label={t("outcomes.field.checkIn")} hint={t("outcomes.field.checkInHint")}>
        {(p) => (
          <select className="select" value={draft.checkIn ?? ""} onChange={(e) => onChange({ ...draft, checkIn: e.target.value ? Number(e.target.value) : null })} {...p}>
            {[...new Set([...CHECK_IN_HOURS, draft.checkIn])].map((hours) => (
              <option key={hours ?? "none"} value={hours ?? ""}>
                {hours === null ? t("outcomes.checkIn.none") : t("outcomes.checkIn.every", { hours })}
              </option>
            ))}
          </select>
        )}
      </Field>
    </>
  );
}
