import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { toolLabel } from "@/features/hire-from-profile/logic";
import { queryKeys } from "@/lib/events";
import { t, useT } from "@/lib/i18n";
import { useCompanies } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { agentMarketApi, type WithheldTool } from "./api";
import { withheldKey } from "./logic";

/** What the dialog adds: one official agent, or one agent from an installed package. */
export interface AddTarget {
  key: string;
  name: string;
  /** The library profile, once there is one (always for official agents). */
  profileId: string | null;
  addedTo: string[];
  withheld: WithheldTool[];
}

/**
 * Add an agent to a company's hiring options. This hires nobody: hiring stays
 * the owner's click in Employees, with a model chosen from their own connections.
 */
export function AddToCompanyDialog({ target, onClose }: { target: AddTarget; onClose: () => void }) {
  useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const [companyId, setCompanyId] = useState("");
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const add = useMutation({
    mutationFn: () => agentMarketApi.addToCompany(target.key, companyId),
    onSuccess: () => {
      refresh();
      toast("success", t("marketplaceAgents.addedToast", { name: target.name }), t("marketplaceAgents.addedToastBody"));
      onClose();
    },
  });
  const remove = useMutation({
    mutationFn: (company: string) => agentMarketApi.removeFromCompany(company, target.profileId ?? ""),
    onSuccess: () => {
      refresh();
      toast("success", t("marketplaceAgents.removedToast", { name: target.name }));
      onClose();
    },
    onError: (err) => toast("error", t("marketplaceAgents.notRemoved", { name: target.name }), err.message),
  });
  const list = companies.data ?? [];
  const already = list.filter((c) => target.addedTo.includes(c.id));
  const open = list.filter((c) => !target.addedTo.includes(c.id));
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (companyId) add.mutate();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("marketplaceAgents.addTitle", { name: target.name })}
      description={t("marketplaceAgents.addDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="add-agent" busy={add.isPending} disabled={!companyId}>
            {t("marketplaceAgents.addToCompany")}
          </Button>
        </>
      }
    >
      <form id="add-agent" className="form" onSubmit={submit}>
        {companies.error && <ErrorState compact error={companies.error} title={t("marketplaceAgents.companiesFailed")} />}
        {companies.data && list.length === 0 && <p className="muted">{t("marketplaceAgents.noCompanies")}</p>}
        {open.length > 0 && (
          <Field label={t("marketplaceAgents.forCompany")}>
            {(p) => (
              <select className="input" value={companyId} onChange={(e) => setCompanyId(e.target.value)} {...p}>
                <option value="">{t("marketplaceAgents.pickCompany")}</option>
                {open.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {target.withheld.length > 0 && (
          <div>
            <p className="skill-warning">{t("marketplaceAgents.withheldIntro")}</p>
            <ul className="skill-list">
              {target.withheld.map((w) => (
                <li key={w.tool}>
                  <span className="mono">{w.tool}</span> {toolLabel(w.tool) !== w.tool && <span>({toolLabel(w.tool)})</span>} <span className="muted">{t(withheldKey(w))}</span>
                </li>
              ))}
            </ul>
          </div>
        )}
        <p className="muted">{t("marketplaceAgents.hireNote")}</p>
        {already.length > 0 && (
          <div>
            <h3 className="skill-subhead">{t("marketplaceAgents.alreadyIn")}</h3>
            <ul className="agent-companies">
              {already.map((c) => (
                <li key={c.id}>
                  <span>{c.name}</span>
                  <Button size="sm" busy={remove.isPending && remove.variables === c.id} disabled={!target.profileId} onClick={() => remove.mutate(c.id)} aria-label={t("marketplaceAgents.removeLabel", { name: target.name, company: c.name })}>
                    {t("marketplaceAgents.remove")}
                  </Button>
                </li>
              ))}
            </ul>
          </div>
        )}
        {add.error && <ErrorState compact error={add.error} title={t("marketplaceAgents.notAdded", { name: target.name })} />}
      </form>
    </Dialog>
  );
}
