import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Field, Switch } from "@/components/ui";
import { outcomesApi } from "@/lib/api-outcomes";
import { useT } from "@/lib/i18n";
import { ASK_FIRST_DEFAULT, limitsOf, outcomesKey, parseCriteria, parseDeadline, toLocalInput, type LimitsDraft } from "@/lib/outcomes";
import { useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { MainLimits, MoreLimits } from "./LimitsFields";

const WEEK_MS = 7 * 24 * 3_600_000;

/** Writes a job down. It is saved as not started: starting is a second, separate click. */
export function NewOutcomeDialog({ companyId, onClose }: { companyId: string; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const org = useOrgView(companyId);
  const staff = (org.data?.employees ?? []).map((r) => r.employee);
  const [result, setResult] = useState("");
  const [who, setWho] = useState("");
  const [proof, setProof] = useState("");
  const [details, setDetails] = useState("");
  const [planFirst, setPlanFirst] = useState(true);
  const [limits, setLimits] = useState<LimitsDraft>(() => ({ deadline: toLocalInput(new Date(Date.now() + WEEK_MS)), dollars: "", askFirst: [...ASK_FIRST_DEFAULT], checkIn: 24 }));
  const [touched, setTouched] = useState(false);
  const employee = who || staff[0]?.id || "";
  const criteria = parseCriteria(proof);
  const ready = limitsOf(limits);
  const save = useMutation({
    mutationFn: () => {
      if (!ready) throw new Error(t("outcomes.checkFields"));
      return outcomesApi.create({ company_id: companyId, employee_id: employee, result: result.trim(), details: details.trim(), criteria, plan_first: planFirst, limits: ready });
    },
    onSuccess: () => {
      toast("success", t("outcomes.saved"), t("outcomes.savedBody"));
      void client.invalidateQueries({ queryKey: outcomesKey(companyId) });
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("outcomes.new")}
      description={t("outcomes.newBody")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="outcome-new" busy={save.isPending}>
            {t("outcomes.saveJob")}
          </Button>
        </>
      }
    >
      <form
        id="outcome-new"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (result.trim() && employee && criteria.length > 0 && ready) save.mutate();
        }}
      >
        <Field label={t("outcomes.field.result")} error={touched && !result.trim() ? t("outcomes.field.resultBad") : null}>
          {(p) => <input className="input" maxLength={200} placeholder={t("outcomes.field.resultExample")} value={result} onChange={(e) => setResult(e.target.value)} {...p} />}
        </Field>
        <Field label={t("outcomes.field.who")} hint={t("outcomes.field.whoHint")} error={touched && !employee ? t("outcomes.field.whoBad") : null}>
          {(p) => (
            <select className="select" value={employee} onChange={(e) => setWho(e.target.value)} {...p}>
              {staff.map((e) => (
                <option key={e.id} value={e.id}>
                  {e.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("outcomes.field.proof")} hint={t("outcomes.field.proofHint")} error={touched && criteria.length === 0 ? t("outcomes.field.proofBad") : null}>
          {(p) => <textarea className="textarea" rows={3} placeholder={t("outcomes.field.proofExample")} value={proof} onChange={(e) => setProof(e.target.value)} {...p} />}
        </Field>
        <MainLimits draft={limits} onChange={setLimits} touched={touched} deadlineOk={parseDeadline(limits.deadline) !== null} />
        <details className="outcome-more">
          <summary>{t("outcomes.more")}</summary>
          <div className="form">
            <Switch checked={planFirst} onChange={setPlanFirst} label={t("outcomes.field.planFirst")} />
            <MoreLimits draft={limits} onChange={setLimits} />
            <Field label={t("outcomes.field.details")} optional>
              {(p) => <textarea className="textarea" rows={3} maxLength={8000} value={details} onChange={(e) => setDetails(e.target.value)} {...p} />}
            </Field>
          </div>
        </details>
        {save.error && <LoadProblem compact error={save.error} title={t("outcomes.saveFailed")} />}
      </form>
    </Dialog>
  );
}
