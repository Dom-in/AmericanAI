import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { automationsApi, type AutomationTemplate } from "@/lib/api-automations";
import { ownTimeZone } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { useAutomationTemplates, useCompanies } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import "../records/records.css";

/** The starter gallery. A starter with a step this version cannot do is shown, marked, and cannot be created. */
export function TemplateDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const templates = useAutomationTemplates();
  const companies = useCompanies();
  const client = useQueryClient();
  const [chosen, setChosen] = useState<AutomationTemplate | null>(null);
  const [company, setCompany] = useState("");
  const zone = ownTimeZone();
  const usable = (templates.data ?? []).filter((x) => x.availability.unavailable.length === 0);
  const missing = (templates.data ?? []).filter((x) => x.availability.unavailable.length > 0);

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
            <Button variant="primary" busy={create.isPending} why={chosen.availability.needs_company && !company && t("whyOff.choose")} onClick={() => create.mutate(chosen)}>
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
        <>
          <ul className="rec-list">
            {usable.map((tpl) => (
              <li key={tpl.key} className="rec-row rec-row-plain">
                <div className="rec-text">
                  <strong>{tpl.name}</strong>
                  <span>{tpl.description}</span>
                  <span className="rec-meta">
                    <span>{tpl.trigger}</span>
                    {tpl.availability.trigger_note && <span>{tpl.availability.trigger_note}</span>}
                  </span>
                </div>
                <Button onClick={() => setChosen(tpl)} aria-label={`${t("automations.use")}: ${tpl.name}`}>
                  {t("automations.use")}
                </Button>
              </li>
            ))}
          </ul>
          {missing.length > 0 && (
            <details className="rec-fold">
              <summary>{t("records.auto.notYet", { count: missing.length })}</summary>
              <ul className="rec-list">
                {missing.map((tpl) => (
                  <li key={tpl.key} className="rec-row rec-row-plain">
                    <div className="rec-text">
                      <strong>{tpl.name}</strong>
                      <span>{tpl.description}</span>
                      {tpl.availability.unavailable.map((u) => (
                        <span key={u.step} className="rec-meta">
                          {u.step}: {u.reason}
                        </span>
                      ))}
                    </div>
                  </li>
                ))}
              </ul>
            </details>
          )}
        </>
      )}
      {chosen && (
        <div className="form">
          <p>{chosen.description}</p>
          <dl className="dl">
            <dt>{t("records.auto.when")}</dt>
            <dd>
              {chosen.trigger}
              {zone ? ` ${t("automations.zone", { zone })}` : "."}
            </dd>
            <dt>{t("records.auto.does")}</dt>
            <dd>{chosen.steps.join(" → ")}</dd>
          </dl>
          <p className="muted">{t("automations.actsAsSystem")}</p>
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
