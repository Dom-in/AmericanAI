import { ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { safeModeApi } from "./api";
import "./safe-mode.css";

/** How long the app has to stay on screen before it reports that its window is showing. */
const SETTLED_MS = 3000;

/**
 * Mounted once beside the app, in the same React root. It tells the backend that the window is
 * showing: if the app fails while rendering, React removes this too and the report is never sent,
 * so the start counts as failed. During a safe start it says so and offers the way back.
 */
export function StartupSignals() {
  const [safe, setSafe] = useState(false);

  useEffect(() => {
    if (!hasBackend()) return;
    safeModeApi.active().then(setSafe, (e: unknown) => console.error("safe mode state", e));
    const timer = window.setTimeout(() => {
      safeModeApi.ready().catch((e: unknown) => console.error("startup report", e));
    }, SETTLED_MS);
    return () => window.clearTimeout(timer);
  }, []);

  return safe ? <SafeModeNotice /> : null;
}

function SafeModeNotice() {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const leave = () => {
    setBusy(true);
    safeModeApi.leave().catch((e: unknown) => {
      setBusy(false);
      toast("error", t("recovery.startFailed"), e instanceof Error ? e.message : String(e));
    });
  };
  return (
    <aside className="safe-mode" aria-label={t("recovery.safeMode")}>
      <ShieldCheck size={16} aria-hidden />
      <div>
        <strong>{t("recovery.safeMode")}</strong> {t("recovery.safeModeHint")}
      </div>
      <Button size="sm" onClick={leave} busy={busy}>
        {t("recovery.restartNormally")}
      </Button>
    </aside>
  );
}
