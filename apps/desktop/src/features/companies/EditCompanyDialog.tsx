import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { api, MAX_REVIEW_BACKLOG_LIMIT, type Company, type OverlapMode } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { parseOptionalNumber } from "@/lib/models";
import { parseReviewLimit } from "./review-limit";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";

type CapField = "max_concurrent_working" | "max_employees" | "max_employees_per_department";
const CAPS: readonly { field: CapField; label: string; hint?: string }[] = [
  { field: "max_concurrent_working", label: "refusals.limits.working", hint: "refusals.limits.workingHint" },
  { field: "max_employees", label: "refusals.limits.employees" },
  { field: "max_employees_per_department", label: "refusals.limits.perDepartment" },
];
const MAX_CAP = 500;

function parseCap(text: string): number | "invalid" {
  const t = text.trim();
  const n = Number(t);
  return /^\d+$/.test(t) && n >= 1 && n <= MAX_CAP ? n : "invalid";
}

/** `atLimits`: opened to raise a limit, so they come first and the keyboard starts there. */
export function EditCompanyDialog({ company, atLimits = false, onClose }: { company: Company; atLimits?: boolean; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(company.name);
  const [mission, setMission] = useState(company.mission);
  const [description, setDescription] = useState(company.description);
  const [budget, setBudget] = useState(company.monthly_budget_usd != null ? String(company.monthly_budget_usd) : "");
  const [overlap, setOverlap] = useState<OverlapMode>(company.policy.parallel_overlap ?? "serialize");
  const storedLimit = company.policy.review_backlog_limit ?? null;
  const [reviewLimit, setReviewLimit] = useState(storedLimit != null ? String(storedLimit) : "");
  const [caps, setCaps] = useState(() => Object.fromEntries(CAPS.map((c) => [c.field, String(company.policy[c.field])])) as Record<CapField, string>);
  const parsedCaps = Object.fromEntries(CAPS.map((c) => [c.field, parseCap(caps[c.field])])) as Record<CapField, number | "invalid">;
  const capsInvalid = CAPS.some((c) => parsedCaps[c.field] === "invalid");
  const capsChanged = CAPS.some((c) => parsedCaps[c.field] !== company.policy[c.field]);
  const parsedBudget = parseOptionalNumber(budget);
  const parsedLimit = parseReviewLimit(reviewLimit);
  const policyChanged = capsChanged || overlap !== (company.policy.parallel_overlap ?? "serialize") || (parsedLimit !== "invalid" && parsedLimit !== storedLimit);
  const save = useMutation({
    mutationFn: () =>
      api.companyUpdate(company.id, {
        name: name.trim(),
        mission: mission.trim(),
        description: description.trim(),
        monthly_budget_usd: parsedBudget === "invalid" ? null : parsedBudget,
        // The policy is sent only when one of its settings changed: it replaces the whole policy.
        ...(policyChanged ? { policy: { ...company.policy, ...(capsInvalid ? {} : (parsedCaps as Record<CapField, number>)), parallel_overlap: overlap, review_backlog_limit: parsedLimit === "invalid" ? storedLimit : parsedLimit } } : {}),
      }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", tt("companies.updated"));
      onClose();
    },
  });
  const limits = (
    <div className="form" role="group" aria-labelledby="company-limits">
      <h3 id="company-limits">{tt("refusals.limits.title")}</h3>
      {CAPS.map((c) => (
        <Field key={c.field} label={tt(c.label)} hint={c.hint && tt(c.hint)} error={parsedCaps[c.field] === "invalid" ? tt("refusals.limits.invalid", { max: MAX_CAP }) : null}>
          {(p) => <input className="input" inputMode="numeric" value={caps[c.field]} onChange={(e) => setCaps({ ...caps, [c.field]: e.target.value })} {...p} />}
        </Field>
      ))}
    </div>
  );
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
          <Button variant="primary" type="submit" form="edit-company" busy={save.isPending} disabled={parsedBudget === "invalid" || parsedLimit === "invalid" || capsInvalid}>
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
        {atLimits && limits}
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
        <Field label={tt("companies.overlapLabel")} hint={tt("companies.overlapHint")}>
          {(p) => (
            <select className="select" value={overlap} onChange={(e) => setOverlap(e.target.value as OverlapMode)} {...p}>
              <option value="serialize">{tt("companies.overlap.serialize")}</option>
              <option value="warn">{tt("companies.overlap.warn")}</option>
            </select>
          )}
        </Field>
        <Field
          label={tt("companies.reviewLimitLabel")}
          optional
          error={parsedLimit === "invalid" ? tt("companies.reviewLimitInvalid", { max: MAX_REVIEW_BACKLOG_LIMIT }) : null}
          hint={tt("companies.reviewLimitHint", { max: MAX_REVIEW_BACKLOG_LIMIT })}
        >
          {(p) => <input className="input" inputMode="numeric" value={reviewLimit} onChange={(e) => setReviewLimit(e.target.value)} {...p} />}
        </Field>
        {!atLimits && limits}
        {save.error && <ErrorState compact error={save.error} title={tt("companies.saveFailed")} />}
      </form>
    </Dialog>
  );
}
