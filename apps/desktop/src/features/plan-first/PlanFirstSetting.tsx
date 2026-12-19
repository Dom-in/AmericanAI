/** The plan-first option for one company, employee or task. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Button, Field } from "@/components/ui";
import { planFirstApi, type PlanFirstMode, type PlanScope } from "@/lib/api-plan-first";
import { t } from "@/lib/i18n";
import { DEFAULT_MIN_EFFORT, choiceOf, modeOf, type ModeChoice } from "./logic";

export const planFirstKey = (scope: PlanScope) => ["plan-first", scope.scope, scope.id] as const;

export interface PlanFirstFormProps {
  /** The option set at this scope (`null`: the wider one applies). */
  current: PlanFirstMode | null;
  /** Whether "use the wider setting" is offered (not for a company). */
  canInherit: boolean;
  busy?: boolean;
  error?: string | null;
  onSave: (mode: PlanFirstMode | null) => void;
}

export function PlanFirstForm({ current, canInherit, busy, error, onSave }: PlanFirstFormProps) {
  const [choice, setChoice] = useState<ModeChoice>(choiceOf(current));
  const [effort, setEffort] = useState(String(current?.mode === "large" ? (current.min_effort ?? "") : DEFAULT_MIN_EFFORT));
  useEffect(() => setChoice(choiceOf(current)), [current]);
  const options: ModeChoice[] = canInherit ? ["inherit", "off", "always", "large"] : ["off", "always", "large"];
  const value = canInherit ? choice : choice === "inherit" ? "off" : choice;
  return (
    <div className="plan-first-form">
      <Field label={t("planFirst.when")} hint={t("planFirst.whenHint")} error={error ?? undefined}>
        {(p) => (
          <select className="select" value={value} onChange={(e) => setChoice(e.target.value as ModeChoice)} {...p}>
            {options.map((o) => (
              <option key={o} value={o}>
                {t(`planFirst.choice.${o}`)}
              </option>
            ))}
          </select>
        )}
      </Field>
      {value === "large" && (
        <Field label={t("planFirst.minEffort")} hint={t("planFirst.minEffortHint")} optional>
          {(p) => <input className="input" inputMode="decimal" value={effort} onChange={(e) => setEffort(e.target.value)} {...p} />}
        </Field>
      )}
      <Button size="sm" variant="primary" busy={busy} onClick={() => onSave(modeOf(value, effort))}>
        {t("planFirst.save")}
      </Button>
    </div>
  );
}

/** Loads and saves the option at `scope`. */
export function PlanFirstSetting({ scope }: { scope: PlanScope }) {
  const client = useQueryClient();
  const current = useQuery({ queryKey: planFirstKey(scope), queryFn: () => planFirstApi.get(scope) });
  const save = useMutation({
    mutationFn: (mode: PlanFirstMode | null) => planFirstApi.set(scope, mode),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["plan-first"] }),
  });
  if (current.isPending) return null;
  return <PlanFirstForm current={current.data ?? null} canInherit={scope.scope !== "company"} busy={save.isPending} error={save.error ? save.error.message : null} onSave={(m) => save.mutate(m)} />;
}
