/** Editing the check plan that mirrors the repository's CI locally: steps, order, triggers and save. */
import { ArrowDown, ArrowUp, Plus, Save, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Badge, Button, EmptyState, IconButton, Panel, Switch } from "@/components/ui";
import { announce } from "@/lib/announce";
import { toast } from "@/lib/toast";
import { DerivedFrom } from "./common";
import { isConflict, moveStep, newStep, removeStep, stepsKey, triggerLabel, updateStep, validatePlan } from "./logic";
import type { CheckPlan, CheckStep, PlanRecord, RepoSyncView, RepositoriesApi } from "./types";
import { useT, plural, tr } from "@/lib/i18n";

// ---- Check plan ---------------------------------------------------------------------

export function CheckPlanEditor({ api, view, record, onSaved, onReload }: { api: RepositoriesApi; view: RepoSyncView; record: PlanRecord; onSaved: (plan: PlanRecord) => void; onReload: () => void }) {
  const current = record.effective;
  const t = useT();
  const [steps, setSteps] = useState<CheckStep[]>(current.steps);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  const dirty = stepsKey(steps) !== stepsKey(current.steps);
  const plan: CheckPlan = { ...current, steps };
  const errors = validatePlan(plan);
  const errorCount = Object.keys(errors).length;

  const listRef = useRef<HTMLOListElement>(null);
  /** The Move button pressed last: it keeps focus after the list re-renders in the new order. */
  const refocus = useRef<string | null>(null);
  useEffect(() => {
    const key = refocus.current;
    if (!key) return;
    refocus.current = null;
    const button = listRef.current?.querySelector<HTMLElement>(`[data-move="${CSS.escape(key)}"]`);
    if (button && document.activeElement !== button) button.focus();
  }, [steps]);

  const move = (from: number, to: number, focusKey: string) => {
    if (to < 0 || to >= steps.length) return;
    refocus.current = focusKey;
    setSteps(moveStep(steps, from, to));
    announce(t("repositories.plan.moved", { position: to + 1, total: steps.length }));
  };

  const save = async () => {
    setBusy(true);
    try {
      onSaved(await api.saveCheckPlan(view.repository_id, plan, record.revision));
      toast("success", t("repositories.plan.saved"));
    } catch (e) {
      if (isConflict(e)) setConflict(true);
      else toast("error", t("repositories.plan.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const useDetected = async () => {
    setBusy(true);
    try {
      onSaved(await api.resetCheckPlan(view.repository_id));
      toast("success", t("repositories.plan.usingDetected"));
    } catch (e) {
      toast("error", t("repositories.plan.resetFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Panel
      title={t("repositories.plan.title")}
      actions={
        <Button size="sm" icon={Plus} disabled={steps.length >= 60} onClick={() => setSteps((s) => [...s, newStep(s)])}>
          {t("repositories.plan.addStep")}
        </Button>
      }
    >
      <p className="muted rp-intro">{t("repositories.plan.intro")}</p>
      {record.owner_edited && record.detected_differs && (
        <div className="rp-warn" role="status">
          {t("repositories.plan.ciChanged")}{" "}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void useDetected()}>
            {t("repositories.plan.useDetected")}
          </Button>
        </div>
      )}
      {conflict && (
        <div className="rp-warn" role="alert">
          {t("repositories.plan.conflict")}{" "}
          <Button size="sm" variant="ghost" onClick={onReload}>
            {t("repositories.plan.reload")}
          </Button>
        </div>
      )}
      {steps.length === 0 ? (
        <EmptyState compact title={t("repositories.plan.noChecks")}>
          {t("repositories.plan.noChecksBody")}
        </EmptyState>
      ) : (
        <ol className="rp-steps" ref={listRef}>
          {steps.map((s, i) => (
            <li key={s.id} className={s.enabled ? "rp-step" : "rp-step is-off"}>
              <div className="rp-step-head">
                <span className="rp-step-n num">{i + 1}</span>
                <input className="input rp-step-title" aria-label={t("repositories.plan.stepTitle", { n: i + 1 })} value={s.title} onChange={(e) => setSteps(updateStep(steps, s.id, { title: e.currentTarget.value }))} />
                <Badge>{tr(`repositories.stepKind.${s.kind}`, s.kind)}</Badge>
                <Switch compact checked={s.enabled} label={t("repositories.plan.runStep", { n: i + 1 })} onChange={(v) => setSteps(updateStep(steps, s.id, { enabled: v, needs_review: v ? null : s.needs_review }))} />
                {/* aria-disabled, not disabled: a button disabled by its own move would drop focus to the page. */}
                <IconButton icon={ArrowUp} label={t("repositories.plan.moveUp", { n: i + 1 })} aria-disabled={i === 0 || undefined} data-move={`${s.id}:up`} onClick={() => move(i, i - 1, `${s.id}:up`)} />
                <IconButton icon={ArrowDown} label={t("repositories.plan.moveDown", { n: i + 1 })} aria-disabled={i === steps.length - 1 || undefined} data-move={`${s.id}:down`} onClick={() => move(i, i + 1, `${s.id}:down`)} />
                <IconButton icon={Trash2} label={t("repositories.plan.remove", { n: i + 1 })} onClick={() => setSteps(removeStep(steps, s.id))} />
              </div>
              <textarea
                className="textarea mono rp-step-cmd"
                aria-label={t("repositories.plan.command", { n: i + 1 })}
                aria-invalid={errors[s.id] ? true : undefined}
                aria-describedby={errors[s.id] ? `rp-step-${s.id}-err` : undefined}
                rows={Math.min(6, Math.max(1, s.command.split("\n").length))}
                spellCheck={false}
                value={s.command}
                onChange={(e) => setSteps(updateStep(steps, s.id, { command: e.currentTarget.value }))}
              />
              <div className="rp-step-meta">
                <span>{triggerLabel(s.trigger)}</span>
                {s.working_directory && <span className="mono">{t("repositories.plan.inFolder", { folder: s.working_directory })}</span>}
                {s.shell !== "direct" && <span>{s.shell}</span>}
                <DerivedFrom sources={s.sources} />
              </div>
              {s.needs_review && <p className="rp-warn">{t("repositories.plan.needsReview", { reason: s.needs_review })}</p>}
              {/* Linked to the command, not an alert: it changes as the owner types. */}
              {errors[s.id] && (
                <p className="field-error" id={`rp-step-${s.id}-err`}>
                  {errors[s.id]}
                </p>
              )}
            </li>
          ))}
        </ol>
      )}
      {current.skipped.length > 0 && (
        <details className="rp-details">
          <summary>{t("repositories.plan.leftOut", { count: current.skipped.length })}</summary>
          <ul className="rp-plain">
            {current.skipped.map((sk, i) => (
              <li key={i}>
                {sk.what}: {sk.reason} <DerivedFrom sources={[sk.source]} />
              </li>
            ))}
          </ul>
        </details>
      )}
      <div className="rp-actions">
        {errors[""] && <span className="field-error">{errors[""]}</span>}
        {errorCount > 0 && !errors[""] && <span className="field-error">{plural("repositories.plan.fixSteps", errorCount)}</span>}
        {record.owner_edited && !record.detected_differs && (
          <Button variant="ghost" disabled={busy} onClick={() => void useDetected()}>
            {t("repositories.plan.useDetected")}
          </Button>
        )}
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setSteps(current.steps)}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || errorCount > 0 || conflict} busy={busy} onClick={() => void save()}>
          {t("repositories.plan.save")}
        </Button>
      </div>
    </Panel>
  );
}
