import type { EmergencyStopState } from "@/lib/api";
import { t, useT } from "@/lib/i18n";

/** Beside "stopped": the stop holds, but could not be saved yet. Nothing otherwise. */
export function StopNotSaved({ state }: { state: EmergencyStopState | undefined }) {
  useT();
  if (!state?.engaged || state.saved) return null;
  return (
    <span role="alert">
      <strong>{t("emergencyStop.notSaved")}</strong> {t("emergencyStop.notSavedDetail")}
    </span>
  );
}
