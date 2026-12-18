import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { automationsApi, type AutomationTemplate } from "@/lib/api-automations";
import { ownTimeZone } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { useAutomationTemplates, useCompanies } from "@/lib/queries";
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
    mutationFn: (t: AutomationTemplate) => automationsApi.create(t.key, company || null, zone),
    onSuccess: (wf) => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", `"${wf.name}" created`, "It is switched off. Switch it on when you are ready.");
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
      title={chosen ? `New automation: ${chosen.name}` : "New automation from a starter"}
      footer={
        chosen ? (
          <>
            <Button variant="ghost" onClick={() => setChosen(null)}>
              Back
            </Button>
            <Button variant="primary" busy={create.isPending} disabled={chosen.availability.needs_company && !company} onClick={() => create.mutate(chosen)}>
              Create, switched off
            </Button>
          </>
        ) : (
          <Button variant="ghost" onClick={close}>
            Close
          </Button>
        )
      }
    >
      {templates.error && <ErrorState compact error={templates.error} title="Starters could not be loaded" onRetry={() => void templates.refetch()} />}
      {templates.isPending && <Skeleton lines={4} />}
      {!chosen && templates.data && (
        <ul className="fact-list">
          {templates.data.map((t) => {
            const runnable = t.availability.unavailable.length === 0;
            return (
              <li key={t.key}>
                <span>
                  <strong>{t.name}</strong> <Badge>{t.category}</Badge>
                  <br />
                  <span className="muted">{t.description}</span>
                  <br />
                  <span className="faint">
                    {t.trigger} · {t.steps.join(" → ")}
                  </span>
                  {t.availability.unavailable.map((u) => (
                    <span key={u.step} className="tone-warn">
                      <br />
                      {u.step}: {u.reason}
                    </span>
                  ))}
                  {runnable && t.availability.trigger_note && (
                    <>
                      <br />
                      <span className="muted">{t.availability.trigger_note}</span>
                    </>
                  )}
                </span>
                <span className="row-actions">
                  <Button size="sm" disabled={!runnable} onClick={() => setChosen(t)} title={runnable ? undefined : "Not available in this version"}>
                    {runnable ? "Use" : "Not available"}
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
            {zone ? ` — schedules use your time zone (${zone}).` : "."} It acts as the system, never as you; anything risky waits for your decision, and the emergency stop halts it.
          </p>
          <Field label="Company" optional={!chosen.availability.needs_company} hint={chosen.availability.needs_company ? "It creates tasks or messages, so it belongs to a company." : "Leave empty for an automation that belongs to no company."}>
            {(p) => (
              <select className="select" value={company} onChange={(e) => setCompany(e.target.value)} {...p}>
                <option value="">{chosen.availability.needs_company ? "Choose a company" : "None"}</option>
                {(companies.data ?? []).map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          {create.error && <ErrorState compact error={create.error} title="The automation was not created" />}
        </div>
      )}
    </Dialog>
  );
}
