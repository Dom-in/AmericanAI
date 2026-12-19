import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { sessionApi } from "@/lib/api-session";
import { queryKeys } from "@/lib/events";
import { useSessionState } from "@/lib/queries";
import { idleExpired, idleLockApplies } from "@/lib/session";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";

const INPUT_EVENTS = ["pointerdown", "pointermove", "keydown", "wheel", "touchstart"] as const;
const CHECK_EVERY_MS = 10_000;

/**
 * With the app lock on, lock after the policy's idle timeout without any
 * keyboard or pointer input. Background refreshes do not count as activity.
 * The backend also ends a session that is unused for that long.
 */
export function useIdleLock(): void {
  const client = useQueryClient();
  const session = useSessionState();
  const applies = idleLockApplies(session.data);
  const timeout = session.data?.idle_timeout_secs ?? 0;
  const lastInput = useRef(Date.now());

  useEffect(() => {
    if (!applies) return;
    lastInput.current = Date.now();
    const touch = () => {
      lastInput.current = Date.now();
    };
    for (const e of INPUT_EVENTS) window.addEventListener(e, touch, { passive: true });
    let locking = false;
    const timer = window.setInterval(() => {
      if (locking || !idleExpired(lastInput.current, Date.now(), timeout)) return;
      locking = true;
      sessionApi
        .lock()
        .catch((e: unknown) => toast("error", t("app.lockFailed"), e instanceof Error ? e.message : String(e)))
        .finally(() => {
          locking = false;
          void client.invalidateQueries({ queryKey: queryKeys.session });
        });
    }, CHECK_EVERY_MS);
    return () => {
      window.clearInterval(timer);
      for (const e of INPUT_EVENTS) window.removeEventListener(e, touch);
    };
  }, [applies, timeout, client]);
}
