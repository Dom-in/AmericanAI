import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { ApprovalPolicy, EmployeeProfileView } from "@/lib/api";
import { t } from "@/lib/i18n";
import { EmployeeAbilitiesPanel } from "./EmployeeAbilitiesPanel";

const view = (approval_policy: ApprovalPolicy) =>
  ({
    employee: { id: "e1", name: "Ada", company_id: "c1", profile: { skills: [], responsibilities: [], decision_authority: "low", model_policy: { preferred_tier: 3, preferred_models: [] } } },
    effective_tools: ["message.send"],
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
          <MemoryRouter>
            <EmployeeAbilitiesPanel view={view(p)} />
          </MemoryRouter>
        </QueryClientProvider>,
      );
      expect(html).toContain(t(`companies.policy.${p}`));
      expect(html).toContain('href="/permissions?employee=e1"');
      expect(html).toContain('title="message.send">Send messages<');
    }
  });
});
