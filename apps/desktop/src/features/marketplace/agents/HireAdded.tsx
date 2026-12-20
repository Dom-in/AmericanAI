/** Right after adding: the ordinary hire dialog on that agent (name, AI, confirm). Closing it keeps the agent added. */
import { useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { Dialog } from "@/components/Dialog";
import { ErrorState, Skeleton } from "@/components/ui";
import { hireOrg } from "@/features/hire-by-describing/logic";
import { HireDialog } from "@/features/hire-from-profile/HireDialog";
import { hireApi } from "@/lib/api-jobs";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";

export function HireAdded({ companyId, profileId, onClose }: { companyId: string; profileId: string; onClose: () => void }) {
  const client = useQueryClient();
  const org = useOrgView(companyId);
  const forHire = useMemo(() => (org.data ? hireOrg(companyId, org.data) : null), [companyId, org.data]);
  if (!forHire) {
    return (
      <Dialog open onClose={onClose} title={t("hireFromProfile.hireTitle")} size="lg">
        {org.error ? <ErrorState error={org.error} onRetry={() => void org.refetch()} /> : <Skeleton lines={4} />}
      </Dialog>
    );
  }
  return (
    <HireDialog
      open
      api={hireApi}
      org={forHire}
      initial={{ profileId, step: "details" }}
      onClose={onClose}
      onHired={() => {
        for (const queryKey of [queryKeys.org, queryKeys.companies]) void client.invalidateQueries({ queryKey });
      }}
    />
  );
}
