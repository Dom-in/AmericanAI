import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { repositoriesApi } from "@/lib/api-repositories";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useAutomations, useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { emptyGitHubForm, GITHUB_ACTIONS, GITHUB_EVENTS, githubProblems, githubTriggersApi, MAX_PER_HOUR, toGitHubSpec, type GitHubForm } from "./model";

/** "From GitHub": a repository, what happens there, by whom, and one thing to do. Created switched off. */
export function GitHubTriggerDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const companies = useCompanies();
  const automations = useAutomations();
  const repositories = useQuery({ queryKey: [...queryKeys.repositories, "github-triggers"], queryFn: repositoriesApi.listRepositories, enabled: open });
  const client = useQueryClient();
  const [form, setForm] = useState<GitHubForm>(emptyGitHubForm);
  const org = useOrgView(form.company || null);
  const set = <K extends keyof GitHubForm>(key: K, value: GitHubForm[K]) => setForm((f) => ({ ...f, [key]: value }));
  const problems = githubProblems(form);
  const targets = (automations.data ?? []).filter((a) => (a.workflow.company ?? "") === form.company);

  const create = useMutation({
    mutationFn: () => githubTriggersApi.create(toGitHubSpec(form)),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t("automations.created", { name: wf.name }), t("automations.createdBody"));
      setForm(emptyGitHubForm());
      onClose();
    },
  });

  const close = () => {
    create.reset();
    onClose();
  };

  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("githubTriggers.title")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.close")}
          </Button>
          <Button variant="primary" busy={create.isPending} why={problems.length > 0 && t("whyOff.missing")} onClick={() => create.mutate()}>
            {t("automations.createOff")}
          </Button>
        </>
      }
    >
      <div className="form">
        <p className="muted">{t("githubTriggers.intro")}</p>
        {repositories.error && <ErrorState compact error={repositories.error} title={t("githubTriggers.repositoriesFailed")} onRetry={() => void repositories.refetch()} />}
        <Field label={t("githubTriggers.repository")} hint={repositories.data?.length === 0 ? t("githubTriggers.noRepositories") : undefined}>
          {(p) => (
            <select className="select" value={form.repository} onChange={(e) => set("repository", e.target.value)} {...p}>
              <option value="">{t("githubTriggers.choose")}</option>
              {(repositories.data ?? []).map((r) => (
                // Started by GitHub's own lists: a repository elsewhere is shown, switched off, with the reason.
                <option key={r.repository_id} value={r.repository_id} disabled={r.provider === "forgejo"}>
                  {r.provider === "forgejo" ? `${r.full_name} · ${t("forgejoAccount.why.events")}` : r.full_name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("githubTriggers.when")}>
          {(p) => (
            <select className="select" value={form.event} onChange={(e) => set("event", e.target.value as GitHubForm["event"])} {...p}>
              {GITHUB_EVENTS.map((ev) => (
                <option key={ev} value={ev}>
                  {t(`githubTriggers.event.${ev}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.event === "label_added" && (
          <Field label={t("githubTriggers.label")}>{(p) => <input className="input" value={form.label} maxLength={50} onChange={(e) => set("label", e.target.value)} {...p} />}</Field>
        )}
        <Field label={t("githubTriggers.people")} hint={t(form.event === "label_added" ? "githubTriggers.peopleHintLabel" : "githubTriggers.peopleHint")}>
          {(p) => <input className="input" value={form.people} autoComplete="off" spellCheck={false} onChange={(e) => set("people", e.target.value)} {...p} />}
        </Field>
        <Field label={t("githubTriggers.then")}>
          {(p) => (
            <select className="select" value={form.action} onChange={(e) => set("action", e.target.value as GitHubForm["action"])} {...p}>
              {GITHUB_ACTIONS.map((a) => (
                <option key={a} value={a}>
                  {t(`githubTriggers.action.${a}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("automations.company")} optional={form.action !== "create_task"}>
          {(p) => (
            <select className="select" value={form.company} onChange={(e) => setForm((f) => ({ ...f, company: e.target.value, target: "", assignee: "" }))} {...p}>
              <option value="">{form.action === "create_task" ? t("githubTriggers.choose") : t("automations.noneOption")}</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.action === "create_task" && (
          <>
            <Field label={t("githubTriggers.instructions")} hint={t("githubTriggers.instructionsHint")}>
              {(p) => <textarea className="textarea" rows={3} maxLength={4000} value={form.instructions} onChange={(e) => set("instructions", e.target.value)} {...p} />}
            </Field>
            <Field label={t("githubTriggers.assignee")} optional hint={t("githubTriggers.assigneeHint")}>
              {(p) => (
                <select className="select" value={form.assignee} disabled={!form.company} onChange={(e) => set("assignee", e.target.value)} {...p}>
                  <option value="">{t("githubTriggers.nobodyYet")}</option>
                  {(org.data?.employees ?? []).map(({ employee }) => (
                    <option key={employee.id} value={employee.id}>
                      {employee.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </>
        )}
        {form.action === "start_automation" && (
          <Field label={t("automationHooks.target")} hint={t("githubTriggers.targetHint")}>
            {(p) => (
              <select className="select" value={form.target} onChange={(e) => set("target", e.target.value)} {...p}>
                <option value="">{t("automationHooks.chooseTarget")}</option>
                {targets.map((a) => (
                  <option key={a.workflow.id} value={a.workflow.id}>
                    {a.workflow.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <Field label={t("automationHooks.name")}>{(p) => <input className="input" value={form.name} maxLength={120} onChange={(e) => set("name", e.target.value)} {...p} />}</Field>
        <details>
          <summary>{t("githubTriggers.more")}</summary>
          <Field label={t("automationHooks.perHour")} hint={t("githubTriggers.perHourHint")}>
            {(p) => <input className="input" type="number" min={1} max={MAX_PER_HOUR} value={form.perHour} onChange={(e) => set("perHour", Number(e.target.value))} {...p} />}
          </Field>
        </details>
        {problems[0] && <p className="muted">{t(`githubTriggers.${problems[0]}`)}</p>}
        <p className="faint">{t("githubTriggers.safety")}</p>
        {create.error && <ErrorState compact error={create.error} title={t("automations.notCreated")} />}
      </div>
    </Dialog>
  );
}
