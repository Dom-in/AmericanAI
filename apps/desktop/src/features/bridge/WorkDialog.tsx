import { useQuery } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton, Switch } from "@/components/ui";
import { bridgeApi, type PairedComputer, type WorkModel, type WorkSetup } from "@/lib/api-bridge";
import { useT } from "@/lib/i18n";
import { chosenModel, modelKey, workModels, workRules, type WorkDraft } from "./logic";
import { BRIDGE_KEY, type BridgeAction } from "./useBridge";

/** The terms on which this PC does tasks for the main one: one folder, one AI model, what it may cost. */
export function WorkDialog({ c, before, action, onClose }: { c: PairedComputer; before: WorkSetup | null; action: BridgeAction; onClose: () => void }) {
  const t = useT();
  const models = useQuery({ queryKey: [...BRIDGE_KEY, "models"], queryFn: bridgeApi.workModels, staleTime: 0, refetchOnWindowFocus: false });
  return (
    <Dialog open={!action.asksPassphrase} onClose={onClose} title={t("bridge.work.take", { name: c.name })}>
      {models.error && <ErrorState compact error={models.error} title={t("bridge.work.noModels")} onRetry={() => void models.refetch()} />}
      {models.isLoading && <Skeleton lines={4} />}
      {models.data && <WorkForm c={c} before={before} models={models.data} action={action} onClose={onClose} />}
    </Dialog>
  );
}

export function WorkForm({ c, before, models, action, onClose }: { c: PairedComputer; before: WorkSetup | null; models: WorkModel[]; action: BridgeAction; onClose: () => void }) {
  const t = useT();
  const [draft, setDraft] = useState<WorkDraft>({
    folder: before?.folder ?? "",
    changeFiles: before?.change_files ?? true,
    model: before ? modelKey(before) : "",
    paid: before?.paid ?? false,
    limit: String(before?.monthly_limit_usd ?? 5),
  });
  const set = (part: Partial<WorkDraft>) => setDraft((d) => ({ ...d, ...part }));
  const choice = workModels(models, draft.paid);
  const model = chosenModel(draft, choice);
  const names = { company_name: t("bridge.work.companyName", { name: c.name }), employee_name: t("bridge.work.employeeName"), employee_title: t("bridge.work.employeeTitle") };
  const rules = workRules(draft, choice, names);
  const pick = () =>
    action.run(async () => {
      const folder = await bridgeApi.pickFolder();
      if (folder) set({ folder });
    });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!rules) return;
    action.run(async () => {
      await bridgeApi.workAllow(c.id, rules);
      onClose();
    });
  };
  return (
    <form className="bridge-form" onSubmit={submit}>
      <p>{t("bridge.work.intro", { name: c.name })}</p>
      {action.error && <ErrorState compact error={action.error} title={t("bridge.notChanged")} />}
      <Field label={t("bridge.work.folder")} hint={t("bridge.work.folderHint")}>
        {(p) => (
          <div className="toolbar">
            <input className="input" value={draft.folder} spellCheck={false} onChange={(e) => set({ folder: e.target.value })} {...p} />
            <Button onClick={pick} disabled={action.busy}>
              {t("bridge.work.pick")}
            </Button>
          </div>
        )}
      </Field>
      <Switch checked={draft.changeFiles} label={t("bridge.work.changeFiles")} onChange={(changeFiles) => set({ changeFiles })} />
      {!model ? (
        <p>
          {t("bridge.work.noOwnModel")} <Link to="/local">{t("bridge.setUpLocal")}</Link>
        </p>
      ) : (
        <Field label={t("bridge.work.model")}>
          {(p) => (
            <select className="select" value={modelKey(model)} onChange={(e) => set({ model: e.target.value })} {...p}>
              {choice.map((m) => (
                <option key={modelKey(m)} value={modelKey(m)}>
                  {m.display_name} ({m.account_name})
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {model && !model.tools_checked && (
        <p role="status">
          {t("bridge.work.unchecked")} {model.on_this_computer ? <Link to="/local">{t("bridge.work.checkLocal", { page: t("nav.area.local.label"), run: t("localProbe.run") })}</Link> : t("bridge.work.checkOnline")}
        </p>
      )}
      {(draft.paid || models.some((m) => !m.on_this_computer)) && <Switch checked={draft.paid} label={t("bridge.work.paid")} onChange={(paid) => set({ paid })} />}
      {draft.paid && (
        <Field label={t("bridge.work.limit")} hint={t("bridge.work.limitHint")}>
          {(p) => <input className="input" type="number" min="0.01" step="0.01" value={draft.limit} onChange={(e) => set({ limit: e.target.value })} {...p} />}
        </Field>
      )}
      <p className="bridge-pc-note">{t("bridge.work.noPrograms")}</p>
      <div className="toolbar">
        <Button type="submit" variant="primary" busy={action.busy} disabled={!rules}>
          {t("bridge.work.allow")}
        </Button>
        <Button onClick={onClose}>{t("common.cancel")}</Button>
      </div>
    </form>
  );
}
