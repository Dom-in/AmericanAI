import { useQuery } from "@tanstack/react-query";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { githubTriggersApi, type GitHubWatch } from "./model";

/** Checks publish no events: read again at about the pace the backend checks. */
const REFRESH_MS = 60_000;

const useGitHubWatches = () => useQuery({ queryKey: [...queryKeys.automations, "github"], queryFn: githubTriggersApi.list, refetchInterval: REFRESH_MS });

function checkText(w: GitHubWatch, enabled: boolean): string {
  if (!enabled) return t("githubTriggers.off");
  if (w.rate_limited_until && new Date(w.rate_limited_until) > new Date()) return t("githubTriggers.limited", { time: formatDateTime(w.rate_limited_until) });
  if (!w.watching || !w.last_checked_at) return t("githubTriggers.notChecked");
  return t("githubTriggers.checked", { time: formatRelative(w.last_checked_at) });
}

/**
 * What a GitHub automation waits for and what it did with the newest events.
 * Renders nothing for other automations. All text from GitHub is plain text.
 */
export function GitHubTriggerStatus({ workflowId, enabled }: { workflowId: string; enabled: boolean }) {
  const watches = useGitHubWatches();
  const w = watches.data?.find((x) => x.workflow_id === workflowId);
  if (!w) return null;
  return (
    <div className="faint">
      {[w.repository, w.label, w.people.join(", "), checkText(w, enabled)].filter(Boolean).join(" · ")}
      {enabled && w.last_error && <div className="tone-warn">{w.last_error}</div>}
      {w.recent.length > 0 && (
        <details>
          <summary>{t("githubTriggers.recent")}</summary>
          <ul>
            {w.recent.map((i, n) => (
              <li key={n}>
                {[`#${i.number}`, i.actor, formatRelative(i.at), t(`githubTriggers.outcome.${i.outcome}`)].filter(Boolean).join(" · ")}
                {i.reason && ` (${i.reason})`}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
