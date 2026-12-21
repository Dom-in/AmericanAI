/**
 * How hard a model thinks: one small choice, shown only when the current model
 * is known to have levels.
 *
 * For the chat header:
 *   <ThinkingControl scope={{ scope: "conversation", id }} compact />
 * Everything an employee does (also their chat answers):
 *   <ThinkingControl scope={{ scope: "employee", id }} compact />
 * Without `compact` it is a closed section that says the current choice (or
 * what the model got instead) in its summary line, with the cost inside.
 * It loads and saves by itself and renders nothing while there is nothing to
 * choose, so it can be mounted unconditionally. Call
 * `invalidateQueries({ queryKey: ["thinking"] })` after the model changes.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId } from "react";
import { Disclosure } from "@/components/Disclosure";
import { Button } from "@/components/ui";
import { thinkingApi, type ThinkingLevel, type ThinkingScope, type ThinkingView } from "@/lib/api-thinking";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { notesOf, optionsOf, shows } from "./logic";
import "./thinking.css";

export const thinkingKey = (scope: ThinkingScope) => ["thinking", scope.scope, scope.id] as const;

export interface ThinkingFormProps {
  view: ThinkingView;
  compact?: boolean;
  busy?: boolean;
  /** The section starts open. */
  defaultOpen?: boolean;
  onChange: (level: ThinkingLevel | null) => void;
}

/** The control itself, from loaded data. */
export function ThinkingForm({ view, compact = false, busy = false, defaultOpen = false, onChange }: ThinkingFormProps) {
  const t = useT();
  const id = useId();
  if (!shows(view)) return null;
  const notes = notesOf(view);
  const cost = t(`thinking.cost.${view.cost}`);
  const choice =
    view.levels.length > 0 ? (
      <>
        <label htmlFor={id} className={compact ? "thinking-label" : "field-label"}>
          {t("thinking.label")}
        </label>
        <select
          id={id}
          className="select thinking-select"
          value={view.level ?? ""}
          disabled={busy}
          title={compact ? cost : undefined}
          aria-describedby={`${id}-cost`}
          onChange={(e) => onChange(e.target.value === "" ? null : (e.target.value as ThinkingLevel))}
        >
          <option value="">{view.default_level ? t("thinking.ownDefaultIs", { level: t(`thinking.level.${view.default_level}`) }) : t("thinking.ownDefault")}</option>
          <optgroup label={t(`thinking.more.${view.cost}`)}>
            {optionsOf(view).map((o) => (
              <option key={o.level} value={o.level} disabled={!o.available}>
                {o.available ? t(`thinking.level.${o.level}`) : t("thinking.notHere", { level: t(`thinking.level.${o.level}`) })}
              </option>
            ))}
          </optgroup>
        </select>
      </>
    ) : (
      <Button size="sm" variant="ghost" busy={busy} onClick={() => onChange(null)}>
        {t("thinking.clear")}
      </Button>
    );
  const said = notes.map((n) => (
    <span key={n.key} className="thinking-note">
      {t(`thinking.${n.key}`, {
        model: n.model ?? t("thinking.thisModel"),
        asked: t(`thinking.level.${n.asked}`),
        used: n.used ? t(`thinking.level.${n.used}`) : "",
      })}
    </span>
  ));
  if (compact) {
    return (
      <div className="thinking thinking-compact">
        {choice}
        <span id={`${id}-cost`} className="sr-only">
          {cost}
        </span>
        {said}
      </div>
    );
  }
  return (
    <Disclosure title={t("thinking.title")} summary={said.length > 0 ? said : view.level ? t(`thinking.level.${view.level}`) : t("thinking.ownDefault")} defaultOpen={defaultOpen}>
      <div className="thinking">
        {choice}
        <p id={`${id}-cost`} className="muted">
          {view.model ? t("thinking.forModel", { model: view.model }) : ""} {cost}
        </p>
      </div>
    </Disclosure>
  );
}

export function ThinkingControl({ scope, compact }: { scope: ThinkingScope; compact?: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const view = useQuery({ queryKey: thinkingKey(scope), queryFn: () => thinkingApi.get(scope) });
  const save = useMutation({
    mutationFn: (level: ThinkingLevel | null) => thinkingApi.set(scope, level),
    onSuccess: (saved) => client.setQueryData(thinkingKey(scope), saved),
    onError: (e) => {
      toast("error", t("thinking.notSaved"), e.message);
      void client.invalidateQueries({ queryKey: thinkingKey(scope) });
    },
  });
  // Not known (still loading, or it could not be read): no control.
  if (!view.data) return null;
  return <ThinkingForm view={view.data} compact={compact} busy={save.isPending} onChange={(l) => save.mutate(l)} />;
}
