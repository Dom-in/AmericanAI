import { useQuery } from "@tanstack/react-query";
import { Dialog } from "@/components/Dialog";
import { ErrorState, Skeleton } from "@/components/ui";
import { t } from "@/lib/i18n";
import { loadLicence } from "./notices";

/** The full licence, from the copy inside the app. */
export function LicenceDialog({ onClose }: { onClose: () => void }) {
  const licence = useQuery({ queryKey: ["about", "licence"], queryFn: loadLicence, staleTime: Infinity });
  return (
    <Dialog open size="lg" onClose={onClose} title={t("about.licenceTitle")} description={t("about.licenceDesc")}>
      {licence.error ? (
        <ErrorState compact error={licence.error} title={t("about.loadFailed")} onRetry={() => void licence.refetch()} />
      ) : !licence.data ? (
        <Skeleton lines={6} />
      ) : (
        <pre className="about-text selectable" lang="en" tabIndex={0} role="region" aria-label={t("about.licenceTitle")}>
          {licence.data}
        </pre>
      )}
    </Dialog>
  );
}
