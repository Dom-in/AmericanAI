import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Segmented, Skeleton, cx } from "@/components/ui";
import { api, type Company } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useCompanyTemplate, useCompanyTemplates } from "@/lib/queries";
import { useRoving } from "@/lib/roving";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";
import { TemplateIcon } from "./TemplateIcon";
import { TemplateRoster } from "./TemplateRoster";

export function CreateCompanyDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (company: Company) => void }) {
  const templates = useCompanyTemplates();
  const client = useQueryClient();
  const [mode, setMode] = useState<"template" | "blank">("template");
  const [templateId, setTemplateId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [mission, setMission] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const chosenId = templateId ?? templates.data?.[0]?.id ?? null;
  const templateList = templates.data ?? [];
  const templateItem = useRoving({ count: templateList.length, selectedIndex: templateList.findIndex((t) => t.id === chosenId), onMove: (i) => setTemplateId(templateList[i]?.id ?? null) });
  const template = useCompanyTemplate(mode === "template" ? chosenId : null);

  const create = useMutation({
    mutationFn: async (): Promise<{ company: Company; hired: number }> => {
      if (mode === "template") {
        if (!chosenId) throw new Error(tt("companies.chooseTemplate"));
        const made = await api.companyCreateFromTemplate(chosenId, { name: name.trim() || null, mission: mission.trim() || null });
        return { company: made.company, hired: made.employees.length };
      }
      return { company: await api.companyCreate({ name: name.trim(), mission: mission.trim() }), hired: 0 };
    },
    onSuccess: ({ company, hired }) => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      toast("success", tt("companies.created", { name: company.name }), hired > 0 ? tt("companies.hiredFromTemplate", { count: hired }) : tt("companies.noEmployeesYet"));
      onCreated(company);
    },
  });

  const nameError = submitted && mode === "blank" && !name.trim() ? tt("companies.nameRequired") : null;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (mode === "blank" && !name.trim()) return;
    create.mutate();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("companies.newCompany")}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="create-company" busy={create.isPending} why={mode === "template" && !chosenId && tt("whyOff.choose")}>
            {tt("companies.createCompanyBtn")}
          </Button>
        </>
      }
    >
      <form id="create-company" className="form" onSubmit={submit}>
        <Segmented
          label={tt("companies.howToStart")}
          value={mode}
          onChange={setMode}
          options={[
            { value: "template", label: tt("companies.fromTemplate") },
            { value: "blank", label: tt("companies.blank") },
          ]}
        />

        {mode === "template" && (
          <div className="template-picker">
            <div className="template-list" role="radiogroup" aria-label={tt("companies.template")}>
              {templates.isPending && <Skeleton lines={3} />}
              {templates.error && <ErrorState compact error={templates.error} onRetry={() => void templates.refetch()} />}
              {templateList.map((t, i) => (
                <button key={t.id} {...templateItem(i)} type="button" role="radio" aria-checked={t.id === chosenId} className={cx("template-option", t.id === chosenId && "is-selected")} onClick={() => setTemplateId(t.id)}>
                  <span className="template-option-name">
                    <TemplateIcon icon={t.icon} />
                    <strong>{templateText(t.name)}</strong>
                  </span>
                  <small>
                    {tt("org.nEmployees", { count: t.headcount })} · {tt("companies.nDepartments", { count: t.departments.length })}
                  </small>
                  <span className="muted">{templateText(t.description)}</span>
                </button>
              ))}
            </div>
            <div className="template-roster" aria-label={tt("companies.whoWillBeHired")}>
              {template.isPending && chosenId && <Skeleton lines={5} />}
              {template.error && <ErrorState compact error={template.error} onRetry={() => void template.refetch()} />}
              {template.data && <TemplateRoster template={template.data} />}
            </div>
          </div>
        )}

        <div className="form-row">
          <Field label={tt("companies.companyName")} optional={mode === "template"} error={nameError} hint={mode === "template" ? tt("companies.nameHint") : undefined}>
            {(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}
          </Field>
          <Field label={tt("companies.mission")} optional hint={mode === "template" ? tt("companies.missionHintTemplate") : tt("companies.missionHint")}>
            {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
          </Field>
        </div>
        {create.error && <ErrorState compact error={create.error} title={tt("companies.createFailed")} />}
      </form>
    </Dialog>
  );
}
