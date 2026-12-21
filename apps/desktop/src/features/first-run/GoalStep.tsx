/** Step 2, "What do you want help with?": one box in plain words and a few examples. */
import { useState, type FormEvent } from "react";
import { Button, Field } from "@/components/ui";
import { t } from "@/lib/i18n";
import { EXAMPLES } from "./flow";

export function GoalStep({ goal, onGoal, onNext, onBack }: { goal: string; onGoal: (text: string) => void; onNext: () => void; onBack: () => void }) {
  const [asked, setAsked] = useState(false);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setAsked(true);
    if (goal.trim()) onNext();
  };
  return (
    <form className="start-form" onSubmit={submit} noValidate>
      <Field label={t("firstRun.goal.label")} labelHidden hint={t("firstRun.goal.hint")} error={asked && !goal.trim() ? t("firstRun.goal.missing") : null}>
        {(p) => <textarea className="textarea start-goal" rows={3} maxLength={2000} autoFocus placeholder={t("firstRun.goal.placeholder")} value={goal} onChange={(e) => onGoal(e.target.value)} {...p} />}
      </Field>
      <ul className="start-examples" aria-label={t("firstRun.goal.examples")}>
        {EXAMPLES.map((e) => (
          <li key={e}>
            <button type="button" className="start-example" onClick={() => onGoal(t(`firstRun.example.${e}`))}>
              {t(`firstRun.example.${e}`)}
            </button>
          </li>
        ))}
      </ul>
      <div className="start-actions">
        <Button type="submit" variant="primary">
          {t("firstRun.continue")}
        </Button>
        <Button variant="ghost" onClick={onBack}>
          {t("firstRun.back")}
        </Button>
      </div>
    </form>
  );
}
