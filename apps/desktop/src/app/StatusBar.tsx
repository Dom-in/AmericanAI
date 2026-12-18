import { Link } from "react-router";
import { Status } from "@/components/ui";
import { plural } from "@/lib/format";
import { isSelectable } from "@/lib/models";
import { useAccounts, useEmergencyStop, useModels, useSystemInfo, useWorkCounts } from "@/lib/queries";
import { useActiveTurnCount } from "@/lib/turns";

/** One line of live system state, always visible. Every figure is read from the backend. */
export function StatusBar() {
  const accounts = useAccounts();
  const models = useModels();
  const stop = useEmergencyStop();
  const system = useSystemInfo();
  const generating = useActiveTurnCount();
  const work = useWorkCounts();
  const waitingForYou = work.data ? work.data.pending_approvals + work.data.reviewing_tasks : 0;

  const enabled = accounts.data?.filter((a) => a.enabled) ?? [];
  const trouble = enabled.filter((a) => a.health.status === "degraded" || a.health.status === "unavailable").length;
  const usable = models.data?.filter(isSelectable).length;

  return (
    <footer className="statusbar">
      <div className="statusbar-group">
        {accounts.data === undefined ? (
          <span className="faint">Reading accounts…</span>
        ) : enabled.length === 0 ? (
          <Link to="/accounts" className="statusbar-link">
            <Status tone="neutral">No accounts connected</Status>
          </Link>
        ) : (
          <Link to="/accounts" className="statusbar-link">
            <Status tone={trouble > 0 ? "warn" : "ok"}>
              {plural(enabled.length, "account")}
              {trouble > 0 ? `, ${trouble} need attention` : ""}
            </Status>
          </Link>
        )}
        {usable !== undefined && (
          <Link to="/models" className="statusbar-link">
            {plural(usable, "model")} available
          </Link>
        )}
        {generating > 0 && <Status tone="accent">{plural(generating, "reply", "replies")} generating</Status>}
        {work.data && work.data.working > 0 && (
          <Link to="/agents" className="statusbar-link">
            <Status tone="accent">{plural(work.data.working, "employee")} working</Status>
          </Link>
        )}
        {waitingForYou > 0 && (
          <Link to="/reviews" className="statusbar-link">
            <Status tone="warn">{waitingForYou} waiting for you</Status>
          </Link>
        )}
        {work.data && work.data.waiting_runs > 0 && (
          <Link to="/agents" className="statusbar-link">
            {plural(work.data.waiting_runs, "run")} held up
          </Link>
        )}
      </div>
      <div className="statusbar-group">
        {stop.data && <Status tone={stop.data.engaged ? "danger" : "ok"}>{stop.data.engaged ? "Model activity halted" : "Model activity allowed"}</Status>}
        {system.data && (
          <span className="faint num">
            v{system.data.app_version}
            {system.data.debug_build ? " dev" : ""}
          </span>
        )}
      </div>
    </footer>
  );
}
