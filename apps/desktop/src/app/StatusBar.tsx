import { useEffect, useRef } from "react";
import { Link } from "react-router";
import { Status } from "@/components/ui";
import { AwakeStatus } from "@/features/lifecycle/AwakeStatus";
import { VersionControl } from "@/features/updates/VersionControl";
import { announce } from "@/lib/announce";
import { isSelectable } from "@/lib/models";
import { useSignedInApps } from "@/features/external-agents/signedInApps";
import { useAccounts, useEmergencyStop, useModels, useWorkCounts } from "@/lib/queries";
import { useActiveTurnCount } from "@/lib/turns";
import { t, useT } from "@/lib/i18n";

/**
 * One line of live system state, always visible. Every figure is read from the backend.
 * It starts quiet: what needs attention, who is working and the version. `showAll` adds the rest.
 */
export function StatusBar({ showAll }: { showAll: boolean }) {
  useT();
  const accounts = useAccounts();
  const models = useModels();
  const stop = useEmergencyStop();
  const generating = useActiveTurnCount();
  const work = useWorkCounts();
  const waitingForYou = work.data ? work.data.pending_approvals + work.data.reviewing_tasks : 0;

  const enabled = accounts.data?.filter((a) => a.enabled) ?? [];
  const apps = useSignedInApps(accounts.data !== undefined && enabled.length === 0);
  const trouble = enabled.filter((a) => a.health.status === "degraded" || a.health.status === "unavailable").length;
  const usable = models.data?.filter(isSelectable).length;

  // Only two changes are spoken: the emergency stop and more work waiting for you.
  // The bar itself is not live; it changes too often.
  const engaged = stop.data?.engaged;
  const seenEngaged = useRef<boolean | undefined>(undefined);
  useEffect(() => {
    if (engaged === undefined) return;
    if (seenEngaged.current !== undefined && seenEngaged.current !== engaged) announce(engaged ? t("app.announceStopEngaged") : t("app.announceStopReleased"), "assertive");
    seenEngaged.current = engaged;
  }, [engaged]);
  const seenWaiting = useRef<number | null>(null);
  useEffect(() => {
    if (!work.data) return;
    if (seenWaiting.current !== null && waitingForYou > seenWaiting.current) announce(t("app.waitingForYou", { count: waitingForYou }));
    seenWaiting.current = waitingForYou;
  }, [work.data, waitingForYou]);

  return (
    <footer className="statusbar">
      <div className="statusbar-group">
        {accounts.data === undefined || (enabled.length === 0 && apps === undefined) ? (
          showAll && <span className="faint">{t("app.readingAccounts")}</span>
        ) : enabled.length === 0 && apps && apps.length > 0 ? (
          showAll && (
            <Link to="/external-agents" className="statusbar-link">
              <Status tone="ok">{t("app.signedInApp", { apps: apps.join(", ") })}</Status>
            </Link>
          )
        ) : enabled.length === 0 ? (
          <Link to="/accounts" className="statusbar-link">
            <Status tone="neutral">{t("app.noAccounts")}</Status>
          </Link>
        ) : enabled.length === 0 || (!showAll && trouble === 0) ? null : (
          <Link to="/accounts" className="statusbar-link">
            <Status tone={trouble > 0 ? "warn" : "ok"}>
              {t("app.accountCount", { count: enabled.length })}
              {trouble > 0 ? `, ${t("app.needAttention", { count: trouble })}` : ""}
            </Status>
          </Link>
        )}
        {showAll && usable !== undefined && (
          <Link to="/models" className="statusbar-link">
            {t("app.modelsAvailable", { count: usable })}
          </Link>
        )}
        {showAll && generating > 0 && <Status tone="accent">{t("app.repliesGenerating", { count: generating })}</Status>}
        {work.data && work.data.working > 0 && (
          <Link to="/agents" className="statusbar-link">
            <Status tone="accent">{t("app.employeesWorking", { count: work.data.working })}</Status>
          </Link>
        )}
        {waitingForYou > 0 && (
          <Link to="/reviews" className="statusbar-link">
            <Status tone="warn">{t("app.waitingForYou", { count: waitingForYou })}</Status>
          </Link>
        )}
        {work.data && work.data.waiting_runs > 0 && (
          <Link to="/agents" className="statusbar-link">
            {t("app.runsHeldUp", { count: work.data.waiting_runs })}
          </Link>
        )}
      </div>
      <div className="statusbar-group">
        {stop.data && (showAll || stop.data.engaged) && <Status tone={stop.data.engaged ? "danger" : "ok"}>{stop.data.engaged ? t("app.activityHalted") : t("app.activityAllowed")}</Status>}
        <AwakeStatus />
        <VersionControl />
      </div>
    </footer>
  );
}
