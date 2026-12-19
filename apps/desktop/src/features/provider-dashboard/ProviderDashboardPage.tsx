/** The routed provider dashboard: the screen over the real commands (lib/api-provider-dashboard.ts). */
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import { providerDashboardApi } from "@/lib/api-provider-dashboard";
import { queryKeys } from "@/lib/events";
import { ProviderDashboard } from "./ProviderDashboard";

export function ProviderDashboardPage() {
  const client = useQueryClient();
  const navigate = useNavigate();
  return (
    <ProviderDashboard
      api={providerDashboardApi}
      onOpenFallback={() => void navigate("/employees")}
      onChanged={() => {
        for (const queryKey of [queryKeys.accounts, queryKeys.models, queryKeys.extAgents]) void client.invalidateQueries({ queryKey });
      }}
    />
  );
}
