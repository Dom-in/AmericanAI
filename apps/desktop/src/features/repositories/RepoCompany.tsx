/** Which company works in a repository, and optionally which one of its projects. */
import { useState } from "react";
import { Link } from "react-router";
import { Button, Field, Panel } from "@/components/ui";
import { toast } from "@/lib/toast";
import { plural, useT } from "@/lib/i18n";
import { Loaded, useAdapterLoad } from "./common";
import type { CompanyRef, RepoSyncView, RepositoriesApi, RepositoryHold } from "./types";

export interface CompanyChoice {
  companyId: string;
  /** "" = the whole company. */
  projectId: string;
}

/** The two selects, shared by connecting and by the settings. The project shows only when the company has any. */
export function CompanyFields({ companies, value, error, onChange }: { companies: readonly CompanyRef[]; value: CompanyChoice; error?: string | null; onChange: (v: CompanyChoice) => void }) {
  const t = useT();
  const projects = companies.find((c) => c.id === value.companyId)?.projects ?? [];
  return (
    <>
      <Field label={t("repositories.company.label")} hint={t("repositories.company.hint")} error={error ?? null}>
        {(p) => (
          <select {...p} className="select" value={value.companyId} onChange={(e) => onChange({ companyId: e.currentTarget.value, projectId: "" })}>
            {!value.companyId && <option value="">{t("repositories.company.choose")}</option>}
            {companies.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        )}
      </Field>
      {projects.length > 0 && (
        <Field label={t("repositories.company.project")} hint={t("repositories.company.projectHint")}>
          {(p) => (
            <select {...p} className="select" value={value.projectId} onChange={(e) => onChange({ ...value, projectId: e.currentTarget.value })}>
              <option value="">{t("repositories.company.whole")}</option>
              {projects.map((x) => (
                <option key={x.id} value={x.id}>
                  {x.name}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
    </>
  );
}

/** Nothing to choose: one company without projects. */
export const nothingToChoose = (companies: readonly CompanyRef[]) => companies.length === 0 || (companies.length === 1 && companies[0]!.projects.length === 0);

export function RepoCompany({ api, view, onSaved }: { api: RepositoriesApi; view: RepoSyncView; onSaved: () => void }) {
  const t = useT();
  const { load, reload } = useAdapterLoad(() => api.listCompanies(), "companies");
  if (load.status === "ready" && view.company_id && nothingToChoose(load.data)) return null;
  return (
    <Panel title={t(view.company_id ? "repositories.company.label" : "repositories.company.question")}>
      <Loaded load={load} title={t("repositories.company.loadFailed")} onRetry={reload} lines={2}>
        {(companies) => <RepoCompanyForm key={`${view.company_id}:${view.project_id}`} api={api} view={view} companies={companies} onSaved={onSaved} />}
      </Loaded>
    </Panel>
  );
}

export function RepoCompanyForm({ api, view, companies, onSaved }: { api: RepositoriesApi; view: RepoSyncView; companies: readonly CompanyRef[]; onSaved: () => void }) {
  const t = useT();
  const saved: CompanyChoice = { companyId: view.company_id ?? "", projectId: view.project_id ?? "" };
  const [choice, setChoice] = useState(saved);
  const [busy, setBusy] = useState(false);
  const [held, setHeld] = useState<readonly RepositoryHold[]>([]);
  const dirty = choice.companyId !== saved.companyId || choice.projectId !== saved.projectId;

  const save = async () => {
    setBusy(true);
    try {
      const done = await api.assignRepository(view.repository_id, choice.companyId, choice.projectId || null);
      setHeld(done.held_by);
      if (done.held_by.length > 0) return;
      const company = companies.find((c) => c.id === choice.companyId)?.name ?? "";
      toast("success", t("repositories.company.saved", { company, name: view.full_name }), done.started.length > 0 ? plural("repositories.company.started", done.started.length) : undefined);
      onSaved();
    } catch (e) {
      toast("error", t("repositories.company.failed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="rp-form">
      <CompanyFields
        companies={companies}
        value={choice}
        onChange={(v) => {
          setChoice(v);
          setHeld([]);
        }}
      />
      {held.length > 0 && <CompanyHeld held={held} />}
      <div className="rp-actions">
        <Button variant="primary" disabled={!choice.companyId || !dirty} busy={busy} onClick={() => void save()}>
          {t("repositories.company.save")}
        </Button>
      </div>
    </div>
  );
}

/** Why the repository stays where it is, with the work to finish first. */
export function CompanyHeld({ held }: { held: readonly RepositoryHold[] }) {
  const t = useT();
  return (
    <div className="rp-warn" role="alert">
      <strong>{t("repositories.company.heldTitle")}</strong>
      <p>{t("repositories.company.heldBody")}</p>
      <ul>
        {held.map((h) => (
          <li key={h.task_id}>
            <Link to={`/tasks/${h.task_id}`}>{h.title}</Link>
          </li>
        ))}
      </ul>
    </div>
  );
}
