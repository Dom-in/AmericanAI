import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApplySelect, Panel } from "@/components/ui";
import { api, type ApprovalPolicy, type EmployeeId } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** From the loosest to the one that asks most. */
const POLICIES: readonly ApprovalPolicy[] = ["allow_within_limits", "ask_for_high_risk", "always_ask"];
const UNCLEAR_KEY = [...queryKeys.org, "job-rules-unclear"];

/** What the owner can choose: follow the company, or a rule that asks more than it does. */
export function askChoices(company: ApprovalPolicy): { value: ApprovalPolicy; label: string }[] {
  const rule = (p: ApprovalPolicy) => t(`companies.policy.${p}`);
  return [
    // The loosest rule of their own means that only the company's counts.
    { value: "allow_within_limits", label: t("org.askCompany", { rule: rule(company) }) },
    ...POLICIES.slice(POLICIES.indexOf(company) + 1).map((p) => ({ value: p, label: rule(p) })),
  ];
}

/** When an employee asks the owner. `rule` is the one in force; without it nothing is chosen yet. */
export function AskRuleSelect({ id, name, company, rule }: { id: EmployeeId; name: string; company: ApprovalPolicy; rule: ApprovalPolicy | null }) {
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: (approval_policy: ApprovalPolicy) => api.employeeUpdate(id, { approval_policy }),
    onSuccess: () => {
      toast("success", t("org.askSaved", { name }));
      return client.invalidateQueries({ queryKey: queryKeys.org });
    },
    onError: (e) => toast("error", t("org.askFailed"), e.message),
  });
  const now = rule === null ? "" : rule === company ? "allow_within_limits" : rule;
  return (
    <ApplySelect className="select" label={`${name}: ${t("org.mayDecide")}`} value={now} busy={save.isPending} onApply={(value) => save.mutate(value as ApprovalPolicy)}>
      {rule === null && (
        <option value="" disabled>
          {t("org.askChoose")}
        </option>
      )}
      {askChoices(company).map((c) => (
        <option key={c.value} value={c.value}>
          {c.label}
        </option>
      ))}
    </ApplySelect>
  );
}

/** Employees from before the update whose job is gone, so nobody knows its rule. Renders nothing when there are none. */
export function UnclearJobRules() {
  const list = useQuery({ queryKey: UNCLEAR_KEY, queryFn: api.jobRulesUnclear });
  if (!list.data || list.data.length === 0) return null;
  return (
    <Panel title={t("org.unclearTitle")}>
      <p className="muted">{t("org.unclearBody")}</p>
      <ul className="fact-list">
        {list.data.map((e) => (
          <li key={e.employee_id}>
            <span className="cell-stack">
              <strong>{e.employee_name}</strong>
              <span className="faint">{t("org.unclearHiredAs", { job: e.job, company: e.company_name })}</span>
            </span>
            <AskRuleSelect id={e.employee_id} name={e.employee_name} company={e.company_approval_policy} rule={null} />
          </li>
        ))}
      </ul>
    </Panel>
  );
}
