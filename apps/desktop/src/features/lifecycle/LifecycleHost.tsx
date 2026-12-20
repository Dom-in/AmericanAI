import { useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { toAppError } from "@/lib/api";
import { CLOSE_EVENT, LIFECYCLE_EVENT, LIFECYCLE_KEY, LIFECYCLE_PROBLEM_EVENT, lifecycleApi, type CloseChoice, type ClosePhase } from "@/lib/api-lifecycle";
import { t, useLocale } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { toast } from "@/lib/toast";
import { CloseDialogView } from "./CloseDialog";
import { rememberFlag, trayTexts } from "./closeFlow";

/**
 * Mounted once, beside the app and the lock screen: shows the close question
 * when the backend asks it, keeps the lifecycle status fresh and gives the
 * tray menu its texts in the chosen language.
 */
export function LifecycleHost() {
  const locale = useLocale();
  const client = useQueryClient();
  const [phase, setPhase] = useState<ClosePhase | null>(null);
  const [busy, setBusy] = useState<CloseChoice | null>(null);
  const [error, setError] = useState<string | null>(null);
  const status = useQuery({ queryKey: LIFECYCLE_KEY, queryFn: lifecycleApi.status });

  useEffect(() => {
    lifecycleApi.setTexts(trayTexts()).catch((e: unknown) => console.warn("tray menu texts", e));
  }, [locale]);

  useEffect(() => {
    let disposed = false;
    const offs: (() => void)[] = [];
    const track = (p: Promise<() => void>) => void p.then((off) => (disposed ? off() : offs.push(off))).catch((e: unknown) => toast("error", t("lib.liveUpdatesUnavailable"), String(e)));
    track(
      listen<ClosePhase>(CLOSE_EVENT, ({ payload }) => {
        setPhase(payload);
        setBusy(null);
        setError(null);
        void client.invalidateQueries({ queryKey: LIFECYCLE_KEY });
        // Tells the backend the question is on the screen, so it waits for the answer.
        lifecycleApi.close("seen").catch((e: unknown) => console.warn("close question", e));
      }),
    );
    track(listen(LIFECYCLE_EVENT, () => void client.invalidateQueries({ queryKey: LIFECYCLE_KEY })));
    track(listen<unknown>(LIFECYCLE_PROBLEM_EVENT, ({ payload }) => toast("error", t("lifecycle.trayFailed"), errorText(toAppError(payload), t))));
    return () => {
      disposed = true;
      offs.forEach((off) => off());
    };
  }, [client]);

  const choose = async (choice: CloseChoice, ticked: boolean) => {
    if (!phase) return;
    setBusy(choice);
    setError(null);
    try {
      await lifecycleApi.close(choice, rememberFlag(ticked, choice, phase, status.data));
      // Stopping goes on in this dialog; the backend says how it ends.
      if (choice === "cancel" || choice === "background") setPhase(null);
    } catch (e) {
      setError(errorText(e, t));
    } finally {
      setBusy(null);
    }
  };

  if (!phase) return null;
  return <CloseDialogView phase={phase} status={status.data} busy={busy} error={error} onChoose={(c, ticked) => void choose(c, ticked)} />;
}
