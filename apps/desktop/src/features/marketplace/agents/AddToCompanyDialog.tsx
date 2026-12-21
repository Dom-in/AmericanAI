import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { toolLabel } from "@/features/hire-from-profile/logic";
import { queryKeys } from "@/lib/events";
import { t, useT } from "@/lib/i18n";
import { useCompanies } from "@/lib/queries";
import { HireAdded } from "./HireAdded";
import { toast } from "@/lib/toast";
import { agentMarketApi, type WithheldTool } from "./api";
import { withheldKey } from "./logic";

/** What the dialog adds: one official agent, or one agent from an installed package. */
export interface AddTarget {
  key: string;
  name: string;
  addedTo: string[];
  withheld: WithheldTool[];
}

/**
 * Add an agent to a company's hiring options, and go on to hire it. Adding alone
 * hires nobody: the hire dialog asks for a name and a model from the owner's own
 * connections, and its last button hires.
 */
export function AddToCompanyDialog({ target, onClose }: { target: AddTarget; onClose: () => void }) {
  useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const [picked, setPicked] = useState("");
  const [hiring, setHiring] = useState<{ companyId: string; profileId: string } | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const add = useMutation({
    // For a company that already has it, this gives back its existing option.
    mutationFn: ({ company }: { then: "hire" | "later"; company: string }) => agentMarketApi.addToCompany(target.key, company),
    onSuccess: (option, { then }) => {
      refresh();
      if (then === "hire" && !option.problem) {
        setHiring({ companyId: option.company_id, profileId: option.profile.id });
        return;
      }
      toast("success", t("marketplaceAgents.addedToast", { name: target.name }), option.problem ?? t("marketplaceAgents.addedToastBody"));
      onClose();
    },
  });
  const remove = useMutation({
    mutationFn: (company: string) => agentMarketApi.removeFromCompany(company, target.key),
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
  const everywhere = already.length > 0 && open.length === 0;
  // One company left to choose from: choose it.
  const companyId = picked || (open.length === 1 ? open[0]!.id : "");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (companyId) add.mutate({ then: "hire", company: companyId });
  };
  if (hiring) return <HireAdded {...hiring} onClose={onClose} />;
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
          {!everywhere && (
            <>
              <Button onClick={() => add.mutate({ then: "later", company: companyId })} busy={add.isPending && add.variables.then === "later"} why={!companyId && t("whyOff.choose")} disabled={add.isPending}>
                {t("marketplaceAgents.onlyAdd")}
              </Button>
              <Button variant="primary" type="submit" form="add-agent" busy={add.isPending && add.variables.then === "hire" && add.variables.company === companyId} why={!companyId && t("whyOff.choose")} disabled={add.isPending}>
                {t("marketplaceAgents.addAndHire")}
              </Button>
            </>
          )}
        </>
      }
    >
      <form id="add-agent" className="form" onSubmit={submit}>
        {companies.error && <ErrorState compact error={companies.error} title={t("marketplaceAgents.companiesFailed")} />}
        {companies.data && list.length === 0 && <p className="muted">{t("marketplaceAgents.noCompanies")}</p>}
        {open.length > 0 && (
          <Field label={t("marketplaceAgents.forCompany")}>
            {(p) => (
              <select className="select" value={companyId} onChange={(e) => setPicked(e.target.value)} {...p}>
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
                  <span className="agent-company-name">{c.name}</span>
                  <Button
                    size="sm"
                    variant={everywhere ? "primary" : "secondary"}
                    busy={add.isPending && add.variables.company === c.id}
                    disabled={add.isPending || remove.isPending}
                    onClick={() => add.mutate({ then: "hire", company: c.id })}
                    aria-label={t("marketplaceAgents.hireLabel", { name: target.name, company: c.name })}
                  >
                    {t("org.hire")}
                  </Button>
                  <Button size="sm" variant="ghost" disabled={add.isPending} busy={remove.isPending && remove.variables === c.id} onClick={() => remove.mutate(c.id)} aria-label={t("marketplaceAgents.removeLabel", { name: target.name, company: c.name })}>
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
