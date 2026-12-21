import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ApprovalPolicy, EmployeeProfileView } from "@/lib/api";
import { t } from "@/lib/i18n";
import { EmployeeAbilitiesPanel } from "./EmployeeAbilitiesPanel";

const view = (approval_policy: ApprovalPolicy) =>
  ({
    employee: { profile: { skills: [], responsibilities: [], decision_authority: "low", model_policy: { preferred_tier: 3, preferred_models: [] } } },
    effective_tools: [],
    unbacked_tools: [],
    workload: null,
    approval_policy,
    company_approval_policy: approval_policy,
  }) as unknown as EmployeeProfileView;

describe("when an employee asks the owner", () => {
  it("shows the rule that is really applied, not the level the employee may approve", () => {
    for (const p of ["always_ask", "ask_for_high_risk", "allow_within_limits"] as const) {
      const html = renderToStaticMarkup(
        <QueryClientProvider client={new QueryClient()}>
          <EmployeeAbilitiesPanel view={view(p)} />
        </QueryClientProvider>,
      );
      expect(html).toContain(t(`companies.policy.${p}`));
    }
  });
});
