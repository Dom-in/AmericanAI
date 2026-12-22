import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import { Page } from "@/components/ui";
import { firstRunDone, markFirstRunDone } from "@/features/first-run/gate";
import { api, toAppError } from "@/lib/api";
import { setOnboardingDismissed } from "@/lib/onboarding";
import { toast } from "@/lib/toast";
import { companyWizardApi } from "@/lib/api-staffing";
import { useCurrentCompany } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t as tt } from "@/lib/i18n";
import { CompanyWizard } from "./CompanyWizard";

async function chatWithBoss(companyId: string): Promise<string> {
  const { employees } = await api.orgView(companyId, false);
  const boss = employees.find((e) => e.employee.role_kind === "ceo")?.employee;
  return boss ? `/chat/${boss.id}` : "/companies";
}

/** `/companies/new`: the wizard over the staffing commands. */
export function NewCompanyPage() {
  const navigate = useNavigate();
  const client = useQueryClient();
  const { select } = useCurrentCompany();
  return (
    <Page title={tt("companies.wizardTitle")} description={tt("companies.wizardDescription")}>
      <CompanyWizard
        api={companyWizardApi}
        onOpenAgents={() => void navigate("/connections")}
        onCreated={(made) => {
          for (const key of [queryKeys.companies, queryKeys.org, queryKeys.staffing]) void client.invalidateQueries({ queryKey: key });
          // The next screen shows the company that was just made, not the one before it.
          select(made.company_id);
          // Came here from the guided start: it ends in a chat, as it does there.
          if (!firstRunDone()) {
            markFirstRunDone();
            setOnboardingDismissed(true);
            chatWithBoss(made.company_id).then(
              (path) => navigate(path),
              (e: unknown) => {
                toast("error", tt("firstRun.problem.begin"), toAppError(e).message);
                void navigate("/companies");
              },
            );
            return;
          }
          // Straight to the one thing left to do: give the boss a goal.
          void navigate("/planning");
        }}
        onCancel={() => void navigate("/companies")}
      />
    </Page>
  );
}
