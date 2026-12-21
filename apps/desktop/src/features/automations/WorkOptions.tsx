import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { automationChecksApi, type ModelPick } from "@/lib/api-automation-checks";
import type { AutomationView } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { modelKey } from "@/lib/models";
import { useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { checkForm, modelGroups, sameModel, sameSource, sourceOf, type CheckForm } from "./work-options";

/** Every time, or only when a page, a file or folder, or a repository changed. */
export function CheckFields({ companyId, value, onChange }: { companyId: string | null; value: CheckForm; onChange: (form: CheckForm) => void }) {
  const listId = useId();
  const set = (part: Partial<CheckForm>) => onChange({ ...value, ...part });
  const choices = useQuery({
    queryKey: [...queryKeys.automations, "check-choices", companyId],
    queryFn: () => automationChecksApi.choices(companyId!),
    enabled: companyId !== null && (value.watch === "path" || value.watch === "repository"),
  });
  const repositories = choices.data?.repositories ?? [];
  const lostRepository = value.repository !== "" && !!choices.data && !repositories.some((r) => r.id === value.repository);
  return (
    <>
      <Field label={t("automationCheck.doWork")} hint={value.watch === "every" ? undefined : t("automationCheck.how")}>
        {(p) => (
          <select className="select" value={value.watch} onChange={(e) => set({ watch: e.target.value as CheckForm["watch"] })} {...p}>
            {(["every", "web", "path", "repository"] as const).map((w) => (
              <option key={w} value={w}>
                {t(`automationCheck.watch.${w}`)}
              </option>
            ))}
          </select>
        )}
      </Field>
      {value.watch === "web" && (
        <Field label={t("automationCheck.url")} hint={t("automationCheck.urlHint")}>
          {(p) => <input className="input" type="url" inputMode="url" placeholder="https://" spellCheck={false} value={value.url} onChange={(e) => set({ url: e.target.value })} {...p} />}
        </Field>
      )}
      {value.watch === "path" && (
        <Field label={t("automationCheck.path")} hint={t("automationCheck.pathHint")}>
          {(p) => (
            <>
              <input className="input" list={listId} spellCheck={false} value={value.path} onChange={(e) => set({ path: e.target.value })} {...p} />
              <datalist id={listId}>
                {(choices.data?.files ?? []).map((f) => (
                  <option key={f.path} value={f.path} />
                ))}
              </datalist>
            </>
          )}
        </Field>
      )}
      {value.watch === "repository" && (
        <Field label={t("automationCheck.repository")} hint={choices.data && repositories.length === 0 ? t("automationCheck.noRepositories") : t("automationCheck.repositoryHint")}>
          {(p) => (
            <select className="select" disabled={!companyId || (repositories.length === 0 && !lostRepository)} value={value.repository} onChange={(e) => set({ repository: e.target.value })} {...p}>
              <option value="">{t("automationCheck.chooseRepository")}</option>
              {lostRepository && <option value={value.repository}>{t("automationCheck.repoGone")}</option>}
              {repositories.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {choices.error && <ErrorState compact error={choices.error} title={t("automationCheck.choicesFailed")} onRetry={() => void choices.refetch()} />}
    </>
  );
}

/** The employee's usual model, or one of the connected ones for this automation only. */
export function ModelField({ value, stored, onChange }: { value: ModelPick | null; /** How a stored choice was called, to name one that is gone. */ stored?: string; onChange: (model: ModelPick | null) => void }) {
  const models = useModels();
  const groups = modelGroups(models.data ?? []);
  const key = value ? modelKey(value.account_id, value.model_id) : "";
  const listed = groups.flatMap((g) => g.models);
  const find = (k: string) => listed.find((m) => modelKey(m.account_id, m.info.model_id) === k);
  return (
    <>
      <Field label={t("automationCheck.model")} hint={value ? t("automationCheck.modelHint") : undefined}>
        {(p) => (
          <select
            className="select"
            value={key}
            onChange={(e) => {
              const m = find(e.target.value);
              if (m) onChange({ account_id: m.account_id, model_id: m.info.model_id });
              else if (e.target.value === "") onChange(null);
            }}
            {...p}
          >
            <option value="">{t("automationCheck.usual")}</option>
            {value && !find(key) && <option value={key}>{models.data ? t("automationCheck.modelMissing", { model: stored ?? value.model_id }) : (stored ?? value.model_id)}</option>}
            {groups.map((g) => (
              <optgroup key={g.id} label={g.name}>
                {g.models.map((m) => (
                  <option key={m.info.model_id} value={modelKey(m.account_id, m.info.model_id)}>
                    {m.info.display_name}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        )}
      </Field>
      {models.error && <ErrorState compact error={models.error} title={t("automationCheck.modelsFailed")} onRetry={() => void models.refetch()} />}
    </>
  );
}

/** Both choices for an automation that exists. Mount it to open it. */
export function WorkOptionsDialog({ view, onClose }: { view: AutomationView; onClose: () => void }) {
  const client = useQueryClient();
  const wf = view.workflow;
  const [source, setSource] = useState(view.check?.source ?? null);
  const [form, setForm] = useState<CheckForm>(checkForm(source));
  const [savedModel, setSavedModel] = useState<ModelPick | null>(view.model);
  const [model, setModel] = useState<ModelPick | null>(view.model);
  const wanted = sourceOf(form);
  const checkChanged = wanted !== undefined && !sameSource(source, wanted);
  const modelChanged = !sameModel(savedModel, model);

  const save = useMutation({
    mutationFn: async () => {
      if (modelChanged) {
        await automationChecksApi.setModel(wf.id, model);
        setSavedModel(model);
      }
      if (checkChanged) {
        await automationChecksApi.setCheck(wf.id, wanted);
        setSource(wanted);
      }
    },
    // Also after an error: the first of the two may have been saved.
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.automations }),
    onSuccess: () => {
      toast("success", t("automationCheck.saved", { name: wf.name }));
      onClose();
    },
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("automationCheck.title", { name: wf.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={save.isPending} disabled={wanted === undefined || !(checkChanged || modelChanged)} onClick={() => save.mutate()}>
            {t("automationCheck.save")}
          </Button>
        </>
      }
    >
      <div className="form">
        {(view.can_check || view.check) && <CheckFields companyId={wf.company} value={form} onChange={setForm} />}
        {(view.can_choose_model || view.model) && <ModelField value={model} stored={view.model?.model_name} onChange={setModel} />}
        {save.error && <ErrorState compact error={save.error} title={t("automationCheck.notSaved")} />}
      </div>
    </Dialog>
  );
}
