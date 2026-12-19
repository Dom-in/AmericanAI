import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { api, type Company } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { parseOptionalNumber } from "@/lib/models";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";

export function EditCompanyDialog({ company, onClose }: { company: Company; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(company.name);
  const [mission, setMission] = useState(company.mission);
  const [description, setDescription] = useState(company.description);
  const [budget, setBudget] = useState(company.monthly_budget_usd != null ? String(company.monthly_budget_usd) : "");
  const parsedBudget = parseOptionalNumber(budget);
  const save = useMutation({
    mutationFn: () => api.companyUpdate(company.id, { name: name.trim(), mission: mission.trim(), description: description.trim(), monthly_budget_usd: parsedBudget === "invalid" ? null : parsedBudget }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", tt("companies.updated"));
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("org.editEmployee", { name: company.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="edit-company" busy={save.isPending} disabled={parsedBudget === "invalid"}>
            {tt("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="edit-company"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <Field label={tt("companies.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        <Field label={tt("companies.mission")} optional>
          {(p) => <input className="input" value={mission} onChange={(e) => setMission(e.target.value)} {...p} />}
        </Field>
        <Field label={tt("companies.descriptionLabel")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        <Field label={tt("companies.budgetLabel")} optional error={parsedBudget === "invalid" ? tt("companies.budgetInvalid") : null} hint={tt("companies.budgetHint")}>
          {(p) => <input className="input" inputMode="decimal" value={budget} onChange={(e) => setBudget(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={tt("companies.saveFailed")} />}
      </form>
    </Dialog>
  );
}
