/**
 * Background work, from any screen: "2 working · next scheduled run at 14:00 · Stop".
 * Shown only while something runs. Stop is the app's emergency stop, the same
 * handler as the title bar's Stop button and Ctrl+Shift+E.
 */
import { useQuery } from "@tanstack/react-query";
import { OctagonX } from "lucide-react";
import { Link } from "react-router";
import { hasBackend, type IsoDateTime } from "@/lib/api";
import { automationsApi } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { formatClock } from "@/lib/format";
import { formatDate, t, useT } from "@/lib/i18n";
import { useEmergencyStop, useWorkCounts } from "@/lib/queries";
import { useActiveTurnCount } from "@/lib/turns";
import { LOOK_AHEAD_MS, nextScheduled, runningCount } from "./logic";
import "./work-bar.css";

interface Props {
  stopPending: boolean;
  onStop: () => void;
}

export function WorkBar({ stopPending, onStop }: Props) {
  useT();
  const work = useWorkCounts();
  const generating = useActiveTurnCount();
  const stop = useEmergencyStop();
  const running = runningCount(work.data?.working, generating, stop.data?.engaged);
  const shown = running > 0;
  const next = useQuery({
    queryKey: [...queryKeys.automations, "calendar", "next"],
    queryFn: async () => {
      const now = new Date();
      const calendar = await automationsApi.calendar(now.toISOString(), new Date(now.getTime() + LOOK_AHEAD_MS).toISOString());
      return nextScheduled(calendar, now);
    },
    enabled: shown && hasBackend(),
    refetchInterval: 60_000,
  });
  return <WorkBarView running={running} next={next.data ?? null} stopPending={stopPending} onStop={onStop} />;
}

interface ViewProps extends Props {
  /** Runs in flight; 0 hides the bar. */
  running: number;
  next: IsoDateTime | null;
}

/** The bar itself, from plain values. */
export function WorkBarView({ running, next, stopPending, onStop }: ViewProps) {
  if (running <= 0) return null;
  return (
    <div className="work-bar" role="group" aria-label={t("workBar.region")}>
      <Link to="/agents" className="work-bar-count" title={t("workBar.open")}>
        <span className="work-bar-dot" aria-hidden />
        {t("workBar.working", { count: running })}
      </Link>
      {next && (
        <>
          <span className="work-bar-sep" aria-hidden>
            ·
          </span>
          <Link to="/automations" className="work-bar-next">
            <time dateTime={next} title={formatDate(next, { dateStyle: "full", timeStyle: "short" })}>
              {t("workBar.next", { time: clockOrDay(next) })}
            </time>
          </Link>
        </>
      )}
      <span className="work-bar-sep" aria-hidden>
        ·
      </span>
      <button type="button" className="work-bar-stop" onClick={onStop} disabled={stopPending} title={`${t("app.stopTitle")} (Ctrl+Shift+E)`} aria-label={t("app.stopAria")}>
        <OctagonX size={13} aria-hidden />
        {t("app.stop")}
      </button>
    </div>
  );
}

/** "14:00" today; with the weekday when it is tomorrow. */
function clockOrDay(iso: string): string {
  const d = new Date(iso);
  return d.toDateString() === new Date().toDateString() ? formatClock(iso) : formatDate(d, { weekday: "short", hour: "numeric", minute: "2-digit" });
}
