/**
 * Work a pause is holding right now: tasks that were asked to start while
 * their assignee was paused. Nothing about them changed; resuming the pause
 * starts them again from where they were.
 */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { ErrorState, Skeleton } from "@/components/ui";
import { pausesApi } from "@/lib/api-pauses";
import { backendLine } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";

export function HeldWorkList({ companyId }: { companyId: string }) {
  const t = useT();
  const held = useQuery({ queryKey: [...queryKeys.work, "held", companyId], queryFn: () => pausesApi.held(companyId), refetchInterval: 15_000 });
  if (held.error) return <ErrorState compact error={held.error} title={t("pauses.heldFailed")} onRetry={() => void held.refetch()} />;
  if (held.isPending) return <Skeleton lines={1} />;
  if (held.data.length === 0) return null;
  return (
    <section aria-labelledby={`pause-held-${companyId}`}>
      <h3 className="pause-subtitle" id={`pause-held-${companyId}`}>
        {t("pauses.heldWork")}
      </h3>
      <p className="muted">{t("pauses.heldWorkBody")}</p>
      <ul className="pause-list">
        {held.data.map((h) => (
          <li key={h.task_id} className="pause-row">
            <Link to={`/tasks/${h.task_id}`} className="truncate">
              {h.task_title}
            </Link>
            <span className="pause-row-end">
              <span className="muted truncate">{h.check_failed ? t("pauses.heldCheckFailed") : backendLine(h.reason)}</span>
              <span className="faint">{formatRelative(h.since)}</span>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
