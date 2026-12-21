/** One button's work: busy while it runs, and the reason beside it when it was refused. */
import { useState, type ReactNode } from "react";
import { ErrorState } from "@/components/ui";
import { useT } from "@/lib/i18n";

export interface Act {
  busy: boolean;
  problem: ReactNode;
  run: (work: () => Promise<unknown>) => void;
}

export function useAct(onDone: () => Promise<void>): Act {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const run = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(e);
    }
    // Also after a refusal: part of it may have been done.
    await onDone();
    setBusy(false);
  };
  return { busy, problem: error !== null && <ErrorState compact error={error} title={t("prGuide.failed")} />, run: (work) => void run(work) };
}
