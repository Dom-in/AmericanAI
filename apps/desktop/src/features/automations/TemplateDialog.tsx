import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { automationsApi, type AutomationTemplate } from "@/lib/api-automations";
import { ownTimeZone } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { useAutomationTemplates, useCompanies } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** The starter gallery. A starter with a step this version cannot do is shown, marked, and cannot be created. */
export function TemplateDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const templates = useAutomationTemplates();
  const companies = useCompanies();
  const client = useQueryClient();
  const [chosen, setChosen] = useState<AutomationTemplate | null>(null);
  const [company, setCompany] = useState("");
  const zone = ownTimeZone();

  const create = useMutation({
    mutationFn: (tpl: AutomationTemplate) => automationsApi.create(tpl.key, company || null, zone),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", t("automations.created", { name: wf.name }), t("automations.createdBody"));
      setChosen(null);
      onClose();
    },
  });

  const close = () => {
    setChosen(null);
    create.reset();
    onClose();
  };

  return (
    <Dialog
      open={open}
      onClose={close}
      size="lg"
      title={chosen ? t("automations.newNamed", { name: chosen.name }) : t("automations.newFromStarterTitle")}
      footer={
        chosen ? (
          <>
            <Button variant="ghost" onClick={() => setChosen(null)}>
              {t("automations.back")}
            </Button>
            <Button variant="primary" busy={create.isPending} disabled={chosen.availability.needs_company && !company} onClick={() => create.mutate(chosen)}>
              {t("automations.createOff")}
            </Button>
          </>
        ) : (
          <Button variant="ghost" onClick={close}>
            {t("common.close")}
          </Button>
        )
      }
    >
      {templates.error && <ErrorState compact error={templates.error} title={t("automations.startersFailed")} onRetry={() => void templates.refetch()} />}
      {templates.isPending && <Skeleton lines={4} />}
      {!chosen && templates.data && (
        <ul className="fact-list">
          {templates.data.map((tpl) => {
            const runnable = tpl.availability.unavailable.length === 0;
            return (
              <li key={tpl.key}>
                <span>
                  <strong>{tpl.name}</strong> <Badge>{tpl.category}</Badge>
                  <br />
                  <span className="muted">{tpl.description}</span>
                  <br />
                  <span className="faint">
                    {tpl.trigger} · {tpl.steps.join(" → ")}
                  </span>
                  {tpl.availability.unavailable.map((u) => (
                    <span key={u.step} className="tone-warn">
                      <br />
                      {u.step}: {u.reason}
                    </span>
                  ))}
                  {runnable && tpl.availability.trigger_note && (
                    <>
                      <br />
                      <span className="muted">{tpl.availability.trigger_note}</span>
                    </>
                  )}
                </span>
                <span className="row-actions">
                  <Button size="sm" disabled={!runnable} onClick={() => setChosen(tpl)} title={runnable ? undefined : t("automations.notAvailableVersion")}>
                    {runnable ? t("automations.use") : t("automations.notAvailable")}
                  </Button>
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {chosen && (
        <div className="form">
          <p>{chosen.description}</p>
          <p className="muted">
            {chosen.trigger}
            {zone ? ` ${t("automations.zone", { zone })}` : "."} {t("automations.actsAsSystem")}
          </p>
          <Field label={t("automations.company")} optional={!chosen.availability.needs_company} hint={chosen.availability.needs_company ? t("automations.needsCompanyHint") : t("automations.noCompanyHint")}>
            {(p) => (
              <select className="select" value={company} onChange={(e) => setCompany(e.target.value)} {...p}>
                <option value="">{chosen.availability.needs_company ? t("automations.chooseCompany") : t("automations.noneOption")}</option>
                {(companies.data ?? []).map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          {create.error && <ErrorState compact error={create.error} title={t("automations.notCreated")} />}
        </div>
      )}
    </Dialog>
  );
}
