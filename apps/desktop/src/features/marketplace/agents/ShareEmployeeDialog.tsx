/**
 * Share one of your employees as a template: pick who, read exactly what
 * would be saved and what was taken out, then save it to a folder. Nothing
 * is uploaded; the folder can be added as a source and goes through review.
 */
import { useMutation, useQuery } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { api } from "@/lib/api";
import { t, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { employeeTemplateApi, type EmployeeTemplatePreview, type FoundPiece } from "./api";

/** Everyone employed, in every company. */
async function employeesOfAll(): Promise<{ id: string; label: string }[]> {
  const companies = await api.companiesList();
  const views = await Promise.all(companies.map((c) => api.orgView(c.id, false)));
  return views.flatMap((v, i) => v.employees.map(({ employee: e }) => ({ id: e.id, label: `${e.name}, ${e.title} (${companies[i]!.name})` })));
}

export function ShareEmployeeDialog({ onClose }: { onClose: () => void }) {
  useT();
  const [employeeId, setEmployeeId] = useState("");
  const [folder, setFolder] = useState("");
  const employees = useQuery({ queryKey: ["extensions", "agents", "share-employees"], queryFn: employeesOfAll });
  const preview = useQuery({
    queryKey: ["extensions", "agents", "template", employeeId],
    queryFn: () => employeeTemplateApi.preview(employeeId),
    enabled: employeeId !== "",
    gcTime: 0,
    staleTime: 0,
    retry: false,
  });
  const save = useMutation({
    mutationFn: (p: EmployeeTemplatePreview) => employeeTemplateApi.save(employeeId, folder.trim(), p.files),
    onSuccess: (path) => {
      toast("success", t("marketplaceAgents.share.saved"), path);
      onClose();
    },
  });
  const ready = preview.data && folder.trim() !== "";
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (preview.data && ready) save.mutate(preview.data);
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("marketplaceAgents.share.title")}
      description={t("marketplaceAgents.share.description")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="share-employee" busy={save.isPending} why={!ready && t("whyOff.missing")}>
            {t("marketplaceAgents.share.save")}
          </Button>
        </>
      }
    >
      <form id="share-employee" className="form" onSubmit={submit}>
        {employees.error && <ErrorState compact error={employees.error} title={t("marketplaceAgents.share.employeesFailed")} />}
        {employees.data?.length === 0 && <p className="muted">{t("marketplaceAgents.share.noEmployees")}</p>}
        {(employees.data?.length ?? 0) > 0 && (
          <Field label={t("marketplaceAgents.share.employee")}>
            {(p) => (
              <select className="input" value={employeeId} onChange={(e) => setEmployeeId(e.target.value)} {...p}>
                <option value="">{t("marketplaceAgents.share.pick")}</option>
                {employees.data?.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {employeeId && !preview.data && !preview.error && <Skeleton lines={4} />}
        {preview.error && <ErrorState compact error={preview.error} title={t("marketplaceAgents.share.previewFailed")} />}
        {preview.data && <TemplatePreview preview={preview.data} />}
        {preview.data && (
          <Field label={t("marketplaceAgents.share.folder")} hint={t("marketplaceAgents.share.folderHint")}>
            {(p) => <input className="input mono" value={folder} onChange={(e) => setFolder(e.target.value)} spellCheck={false} {...p} />}
          </Field>
        )}
        {save.error && <ErrorState compact error={save.error} title={t("marketplaceAgents.share.notSaved")} />}
      </form>
    </Dialog>
  );
}

/** Pieces of the employee's own text, each with what it is and where it stood. */
function Pieces({ pieces }: { pieces: FoundPiece[] }) {
  return (
    <ul className="skill-list">
      {pieces.map((p) => (
        <li key={`${p.place} ${p.kind} ${p.text}`}>
          {p.text ? <span className="mono selectable">{p.text}</span> : t("marketplaceAgents.share.secretHidden")}{" "}
          <span className="muted">
            {t(`marketplaceAgents.share.kind.${p.kind}`)}, {t(`marketplaceAgents.share.place.${p.place}`)}
          </span>
        </li>
      ))}
    </ul>
  );
}

/** What was taken out, what to check, and the exact files. Exported for tests. */
export function TemplatePreview({ preview }: { preview: EmployeeTemplatePreview }) {
  useT();
  return (
    <div>
      <p className="skill-warning">{t("marketplaceAgents.share.check")}</p>
      {preview.kept.length > 0 && (
        <>
          <h3 className="skill-subhead">{t("marketplaceAgents.share.kept")}</h3>
          <p className="muted">{t("marketplaceAgents.share.keptHint")}</p>
          <Pieces pieces={preview.kept} />
        </>
      )}
      <h3 className="skill-subhead">{t("marketplaceAgents.share.removed")}</h3>
      {preview.removed.length === 0 ? <p className="muted">{t("marketplaceAgents.share.nothingRemoved")}</p> : <Pieces pieces={preview.removed} />}
      {preview.notes.length > 0 && (
        <ul className="skill-list">
          {preview.notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}
      {preview.license && <p className="muted">{t("marketplaceAgents.share.license", { license: preview.license })}</p>}
      <h3 className="skill-subhead">{t("marketplaceAgents.share.files")}</h3>
      {preview.files.map((f) => (
        <details key={f.path} className="agent-instructions" open={f.path.endsWith(".json")}>
          <summary className="mono">{f.path}</summary>
          <pre className="agent-pre selectable">{f.text}</pre>
        </details>
      ))}
    </div>
  );
}
