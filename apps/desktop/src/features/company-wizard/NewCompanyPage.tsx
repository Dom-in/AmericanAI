import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import { Page } from "@/components/ui";
import { companyWizardApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { t as tt } from "@/lib/i18n";
import { CompanyWizard } from "./CompanyWizard";

/** `/companies/new`: the wizard over the staffing commands. */
export function NewCompanyPage() {
  const navigate = useNavigate();
  const client = useQueryClient();
  return (
    <Page title={tt("companies.wizardTitle")} description={tt("companies.wizardDescription")}>
      <CompanyWizard
        api={companyWizardApi}
        onOpenAgents={() => void navigate("/connections")}
        onCreated={() => {
          for (const key of [queryKeys.companies, queryKeys.org, queryKeys.staffing]) void client.invalidateQueries({ queryKey: key });
          void navigate("/companies");
        }}
        onCancel={() => void navigate("/companies")}
      />
    </Page>
  );
}
